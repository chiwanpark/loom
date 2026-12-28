use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use loom_proto::{JobId, JobInfo, JobOutput, JobState, SessionId};
use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStderr, ChildStdout, Command};
use tokio::sync::watch;
use tokio::time::{Instant, sleep_until};
use tokio_util::sync::CancellationToken;

use crate::env::{Redactor, StreamRedactor};
use crate::error::{Result, ToolError};
use crate::pty::{PtyExit, PtyOutput, PtyProcess};
use crate::tool::{Risk, Tool, ToolContext, ToolDetails, ToolOutput, ToolSpec, lenient_opt_u64};
use crate::truncate::{Limits, format_size, tail};
use crate::vtext::PlainText;

pub const JOB_STATUS_TOOL: &str = "job_status";
pub const JOB_STOP_TOOL: &str = "job_stop";

const INDEX_FILE: &str = "jobs.json";
const KEEP_ENDED: usize = 100;
const STOP_GRACE: Duration = Duration::from_secs(3);
const DRAIN_GRACE: Duration = Duration::from_millis(500);
const READ_BUFFER_BYTES: usize = 8192;
const DEFAULT_STATUS_LINES: usize = 50;
const MAX_LISTED_JOBS: usize = 10;
const MAX_LISTED_COMMAND: usize = 100;
pub const NOTICE_LIMITS: Limits = Limits {
    max_lines: 20,
    max_bytes: 4096,
};

pub fn is_job_tool(name: &str) -> bool {
    name == JOB_STATUS_TOOL || name == JOB_STOP_TOOL
}

pub fn waits_for_job(name: &str, args: &Value) -> bool {
    name == JOB_STATUS_TOOL && args.get("wait").is_some_and(|wait| !wait.is_null())
}

pub struct JobSpawn {
    pub session: SessionId,
    pub command: String,
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub cwd: PathBuf,
    pub env: Option<Vec<(OsString, OsString)>>,
    pub redactor: Redactor,
    pub max_jobs: usize,
    pub max_duration: Option<Duration>,
    pub max_output: Option<u64>,
}

pub struct JobAdopt {
    pub session: SessionId,
    pub command: String,
    pub process: JobProcess,
    pub ran_for: Duration,
    pub earlier: EarlierOutput,
    pub redaction: JobRedaction,
    pub max_duration: Option<Duration>,
    pub max_output: Option<u64>,
}

pub enum EarlierOutput {
    Bytes(Vec<u8>),
    File(PathBuf),
}

pub struct JobRedaction {
    streams: [StreamRedactor; 2],
    text: Option<PlainText>,
}

impl JobRedaction {
    pub fn pipes(streams: [StreamRedactor; 2]) -> Self {
        Self {
            streams,
            text: None,
        }
    }

    pub fn pty(stream: StreamRedactor, text: PlainText, redactor: &Redactor) -> Self {
        Self {
            streams: [stream, redactor.stream()],
            text: Some(text),
        }
    }
}

pub struct JobProcess {
    pgid: Option<Pid>,
    exited: bool,
    source: Source,
}

enum Source {
    Pipes {
        child: Box<Child>,
        stdout: Option<ChildStdout>,
        stderr: Option<ChildStderr>,
        buffers: [Vec<u8>; 2],
    },
    Pty {
        _process: PtyProcess,
        output: PtyOutput,
        data_open: bool,
    },
}

enum Event {
    Data(usize, Vec<u8>),
    End(usize),
    Exit(PtyExit),
}

impl JobProcess {
    pub fn pipes(child: Child, stdout: Option<ChildStdout>, stderr: Option<ChildStderr>) -> Self {
        Self {
            pgid: child
                .id()
                .and_then(|pid| i32::try_from(pid).ok())
                .map(Pid::from_raw),
            exited: false,
            source: Source::Pipes {
                child: Box::new(child),
                stdout,
                stderr,
                buffers: [vec![0; READ_BUFFER_BYTES], vec![0; READ_BUFFER_BYTES]],
            },
        }
    }

    pub fn pty(process: PtyProcess, output: PtyOutput, data_open: bool) -> Self {
        Self {
            pgid: i32::try_from(process.pid()).ok().map(Pid::from_raw),
            exited: false,
            source: Source::Pty {
                _process: process,
                output,
                data_open,
            },
        }
    }

    fn finished(&self) -> bool {
        self.exited
            && match &self.source {
                Source::Pipes { stdout, stderr, .. } => stdout.is_none() && stderr.is_none(),
                Source::Pty { data_open, .. } => !data_open,
            }
    }

    async fn next(&mut self) -> Event {
        let exited = self.exited;
        let lost = PtyExit {
            code: None,
            signal: None,
        };
        let event = match &mut self.source {
            Source::Pipes {
                child,
                stdout,
                stderr,
                buffers: [out_buffer, err_buffer],
            } => tokio::select! {
                read = read_opt(stdout, out_buffer), if stdout.is_some() => match read {
                    Ok(n) if n > 0 => Event::Data(0, out_buffer[..n].to_vec()),
                    _ => {
                        *stdout = None;
                        Event::End(0)
                    }
                },
                read = read_opt(stderr, err_buffer), if stderr.is_some() => match read {
                    Ok(n) if n > 0 => Event::Data(1, err_buffer[..n].to_vec()),
                    _ => {
                        *stderr = None;
                        Event::End(1)
                    }
                },
                result = child.wait(), if !exited => Event::Exit(result.map_or(lost, |status| {
                    use std::os::unix::process::ExitStatusExt;
                    PtyExit { code: status.code(), signal: status.signal() }
                })),
                else => std::future::pending().await,
            },
            Source::Pty {
                output, data_open, ..
            } => tokio::select! {
                chunk = output.data.recv(), if *data_open => match chunk {
                    Some(data) => Event::Data(0, data),
                    None => {
                        *data_open = false;
                        Event::End(0)
                    }
                },
                status = &mut output.exit, if !exited => Event::Exit(status.unwrap_or(lost)),
                else => std::future::pending().await,
            },
        };
        if matches!(event, Event::Exit(_)) {
            self.exited = true;
        }
        event
    }

    fn kill(&self) {
        if let Some(pgid) = self.pgid {
            let _ = killpg(pgid, Signal::SIGKILL);
        }
    }
}

struct Launch {
    id: JobId,
    session: SessionId,
    command: String,
    started_at: u64,
    log: PathBuf,
    file: std::fs::File,
    written: u64,
    process: JobProcess,
    redaction: JobRedaction,
    max_duration: Option<Duration>,
    max_output: Option<u64>,
}

fn write_earlier(log: &Path, earlier: EarlierOutput) -> std::io::Result<std::fs::File> {
    match earlier {
        EarlierOutput::Bytes(bytes) => {
            let mut file = std::fs::File::create(log)?;
            std::io::Write::write_all(&mut file, &bytes)?;
            Ok(file)
        }
        EarlierOutput::File(path) => {
            std::fs::copy(&path, log)?;
            let _ = std::fs::remove_file(&path);
            std::fs::OpenOptions::new().append(true).open(log)
        }
    }
}

pub type JobEnded = Arc<dyn Fn(&JobInfo) + Send + Sync>;

#[derive(Clone)]
pub struct Jobs {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Jobs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Jobs")
            .field("dir", &self.inner.dir)
            .finish()
    }
}

#[derive(Debug, Clone)]
pub struct JobScope {
    pub jobs: Jobs,
    pub session: SessionId,
    pub steering: Option<watch::Receiver<bool>>,
}

impl JobScope {
    pub fn new(jobs: Jobs, session: SessionId) -> Self {
        Self {
            jobs,
            session,
            steering: None,
        }
    }

    pub fn with_steering(mut self, steering: watch::Receiver<bool>) -> Self {
        self.steering = Some(steering);
        self
    }

    fn steered(&self) -> bool {
        self.steering
            .as_ref()
            .is_some_and(|steering| *steering.borrow())
    }
}

struct Inner {
    dir: PathBuf,
    state: Mutex<State>,
    changes: watch::Sender<u64>,
    on_end: Mutex<Option<JobEnded>>,
    _temporary: Option<tempfile::TempDir>,
}

#[derive(Default)]
struct State {
    next_id: JobId,
    jobs: BTreeMap<JobId, Job>,
}

struct Job {
    info: JobInfo,
    leader: Option<Leader>,
    reported: bool,
    forget: bool,
    stop: CancellationToken,
    done: CancellationToken,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Leader {
    pid: i32,
    start: Option<u64>,
}

#[derive(Serialize, Deserialize)]
struct SavedJob {
    info: JobInfo,
    leader: Option<Leader>,
}

impl Jobs {
    pub fn open(dir: impl Into<PathBuf>) -> std::io::Result<Self> {
        let dir = dir.into();
        std::fs::create_dir_all(&dir)?;
        Ok(Self::with_dir(dir, None))
    }

    pub fn temporary() -> std::io::Result<Self> {
        let temp = tempfile::Builder::new().prefix("loom-jobs-").tempdir()?;
        Ok(Self::with_dir(temp.path().to_path_buf(), Some(temp)))
    }

    fn with_dir(dir: PathBuf, temporary: Option<tempfile::TempDir>) -> Self {
        let saved: Vec<SavedJob> = std::fs::read(dir.join(INDEX_FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let now = now_unix();
        let mut state = State {
            next_id: 1,
            jobs: BTreeMap::new(),
        };
        for SavedJob { mut info, leader } in saved {
            if info.is_running() {
                if let Some(leader) = leader {
                    kill_leftover(leader);
                }
                info.state = JobState::Lost;
                info.ended_at = Some(now);
            }
            state.next_id = state.next_id.max(info.id + 1);
            let done = CancellationToken::new();
            done.cancel();
            state.jobs.insert(
                info.id,
                Job {
                    info,
                    leader: None,
                    reported: true,
                    forget: false,
                    stop: CancellationToken::new(),
                    done,
                },
            );
        }
        let jobs = Self {
            inner: Arc::new(Inner {
                dir,
                state: Mutex::new(state),
                changes: watch::channel(0).0,
                on_end: Mutex::new(None),
                _temporary: temporary,
            }),
        };
        {
            let mut state = jobs.lock();
            jobs.prune(&mut state);
            jobs.save(&state);
        }
        jobs
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.inner.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn dir(&self) -> &Path {
        &self.inner.dir
    }

    pub fn set_on_end(&self, on_end: JobEnded) {
        *self.inner.on_end.lock().unwrap_or_else(|e| e.into_inner()) = Some(on_end);
    }

    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.inner.changes.subscribe()
    }

    fn changed(&self) {
        self.inner.changes.send_modify(|n| *n += 1);
    }

    fn save(&self, state: &State) {
        let saved: Vec<SavedJob> = state
            .jobs
            .values()
            .filter(|job| !job.forget)
            .map(|job| SavedJob {
                info: job.info.clone(),
                leader: job.leader,
            })
            .collect();
        let path = self.inner.dir.join(INDEX_FILE);
        let temp = self.inner.dir.join(format!("{INDEX_FILE}.tmp"));
        let written = serde_json::to_vec(&saved)
            .map_err(std::io::Error::other)
            .and_then(|bytes| std::fs::write(&temp, bytes))
            .and_then(|()| std::fs::rename(&temp, &path));
        if let Err(err) = written {
            tracing::warn!(error = %err, "cannot save the jobs");
        }
    }

    fn prune(&self, state: &mut State) {
        let ended: Vec<JobId> = state
            .jobs
            .values()
            .filter(|job| !job.info.is_running())
            .map(|job| job.info.id)
            .collect();
        for id in ended.iter().take(ended.len().saturating_sub(KEEP_ENDED)) {
            if let Some(job) = state.jobs.remove(id) {
                let _ = std::fs::remove_file(&job.info.log);
            }
        }
    }

    pub fn start(&self, spawn: JobSpawn) -> Result<JobInfo> {
        let state = self.lock();
        let running = state.jobs.values().filter(|j| j.info.is_running()).count();
        if running >= spawn.max_jobs {
            return Err(ToolError::failed(format!(
                "{running} background jobs are running, the most allowed \
                 (tools.shell.background.max_jobs); stop one with {JOB_STOP_TOOL} or wait for one to end"
            )));
        }
        let id = state.next_id;
        let log = self.log_path(id);
        let file = std::fs::File::create(&log)
            .map_err(|err| ToolError::io("cannot make the log of the job", err))?;
        let mut command = Command::new(&spawn.program);
        if let Some(env) = &spawn.env {
            command.env_clear().envs(env.iter().cloned());
        }
        let mut child = command
            .args(&spawn.args)
            .current_dir(&spawn.cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .kill_on_drop(true)
            .spawn()
            .map_err(|err| {
                let _ = std::fs::remove_file(&log);
                ToolError::io(format!("cannot start `{}`", spawn.program.display()), err)
            })?;
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        Ok(self.launch(
            state,
            Launch {
                id,
                session: spawn.session,
                command: spawn.command,
                started_at: now_unix(),
                log,
                file,
                written: 0,
                process: JobProcess::pipes(child, stdout, stderr),
                redaction: JobRedaction::pipes([spawn.redactor.stream(), spawn.redactor.stream()]),
                max_duration: spawn.max_duration,
                max_output: spawn.max_output,
            },
        ))
    }

    pub fn adopt(&self, adopt: JobAdopt) -> Result<JobInfo> {
        let state = self.lock();
        let id = state.next_id;
        let log = self.log_path(id);
        let file = match write_earlier(&log, adopt.earlier) {
            Ok(file) => file,
            Err(err) => {
                adopt.process.kill();
                let _ = std::fs::remove_file(&log);
                return Err(ToolError::io("cannot make the log of the job", err));
            }
        };
        let written = file.metadata().map_or(0, |meta| meta.len());
        Ok(self.launch(
            state,
            Launch {
                id,
                session: adopt.session,
                command: adopt.command,
                started_at: now_unix().saturating_sub(adopt.ran_for.as_secs()),
                log,
                file,
                written,
                process: adopt.process,
                redaction: adopt.redaction,
                max_duration: adopt.max_duration,
                max_output: adopt.max_output,
            },
        ))
    }

    fn log_path(&self, id: JobId) -> PathBuf {
        self.inner.dir.join(format!("{id}.log"))
    }

    fn launch(&self, mut state: MutexGuard<'_, State>, launch: Launch) -> JobInfo {
        let Launch {
            id,
            session,
            command,
            started_at,
            log,
            file,
            written,
            process,
            redaction,
            max_duration,
            max_output,
        } = launch;
        state.next_id += 1;
        let leader = process.pgid.map(|pgid| Leader {
            pid: pgid.as_raw(),
            start: process_start(pgid.as_raw()),
        });
        let info = JobInfo {
            id,
            session,
            command,
            state: JobState::Running,
            started_at,
            ended_at: None,
            log,
        };
        let stop = CancellationToken::new();
        let done = CancellationToken::new();
        state.jobs.insert(
            id,
            Job {
                info: info.clone(),
                leader,
                reported: false,
                forget: false,
                stop: stop.clone(),
                done,
            },
        );
        self.save(&state);
        drop(state);
        self.changed();
        let log = LogWriter {
            file: tokio::fs::File::from_std(file),
            redaction,
            written,
            max: max_output,
            cut: false,
        };
        tokio::spawn(run(self.clone(), id, process, log, stop, max_duration));
        info
    }

    fn finish(&self, id: JobId, end: JobState) {
        let mut state = self.lock();
        let Some(job) = state.jobs.get_mut(&id) else {
            return;
        };
        job.info.state = end;
        job.info.ended_at = Some(now_unix());
        job.leader = None;
        job.done.cancel();
        let info = job.info.clone();
        let notify = !job.reported;
        if job.forget {
            state.jobs.remove(&id);
            let _ = std::fs::remove_file(&info.log);
        }
        self.prune(&mut state);
        self.save(&state);
        drop(state);
        if notify {
            let on_end = self
                .inner
                .on_end
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            if let Some(on_end) = on_end {
                on_end(&info);
            }
        }
        self.changed();
    }

    pub fn get(&self, id: JobId) -> Option<JobInfo> {
        self.lock().jobs.get(&id).map(|job| job.info.clone())
    }

    pub fn list(&self, session: Option<&SessionId>) -> Vec<JobInfo> {
        self.lock()
            .jobs
            .values()
            .filter(|job| !job.forget)
            .filter(|job| session.is_none_or(|s| job.info.session == *s))
            .map(|job| job.info.clone())
            .collect()
    }

    pub fn running(&self, session: &SessionId) -> usize {
        self.lock()
            .jobs
            .values()
            .filter(|job| job.info.is_running() && job.info.session == *session)
            .count()
    }

    pub fn ended_unreported(&self, session: &SessionId) -> Vec<JobId> {
        self.lock()
            .jobs
            .values()
            .filter(|job| {
                job.info.session == *session
                    && !job.info.is_running()
                    && !job.reported
                    && !job.forget
            })
            .map(|job| job.info.id)
            .collect()
    }

    fn ended_signal(&self, id: JobId) -> Option<CancellationToken> {
        self.lock().jobs.get(&id).map(|job| job.done.clone())
    }

    pub fn claim(&self, id: JobId) -> Option<JobInfo> {
        let mut state = self.lock();
        let job = state.jobs.get_mut(&id)?;
        if job.info.is_running() || job.reported {
            return None;
        }
        job.reported = true;
        Some(job.info.clone())
    }

    pub fn stop(&self, id: JobId, session: Option<&SessionId>) -> Result<JobInfo> {
        let state = self.lock();
        let job = state
            .jobs
            .get(&id)
            .filter(|job| session.is_none_or(|s| job.info.session == *s) && !job.forget)
            .ok_or_else(|| ToolError::failed(format!("there is no job {id}")))?;
        if !job.info.is_running() {
            return Err(ToolError::failed(format!(
                "job {id} is not running: {}",
                describe_state(&job.info)
            )));
        }
        job.stop.cancel();
        Ok(job.info.clone())
    }

    pub fn stop_session(&self, session: &SessionId, forget: bool) -> usize {
        let mut state = self.lock();
        let mut stopped = 0;
        let mut forgotten = Vec::new();
        for job in state.jobs.values_mut() {
            if job.info.session != *session {
                continue;
            }
            if job.info.is_running() {
                job.reported = true;
                job.forget |= forget;
                job.stop.cancel();
                stopped += 1;
            } else if forget {
                forgotten.push(job.info.id);
            }
        }
        for id in forgotten {
            if let Some(job) = state.jobs.remove(&id) {
                let _ = std::fs::remove_file(&job.info.log);
            }
        }
        self.save(&state);
        drop(state);
        self.changed();
        stopped
    }

    pub async fn shutdown(&self, timeout: Duration) {
        let done: Vec<CancellationToken> = {
            let mut state = self.lock();
            state
                .jobs
                .values_mut()
                .filter(|job| job.info.is_running())
                .map(|job| {
                    job.reported = true;
                    job.stop.cancel();
                    job.done.clone()
                })
                .collect()
        };
        let all = async {
            for token in done {
                token.cancelled().await;
            }
        };
        let _ = tokio::time::timeout(timeout, all).await;
    }

    pub async fn wait(&self, id: JobId, timeout: Duration) -> Option<JobInfo> {
        let done = self.lock().jobs.get(&id)?.done.clone();
        let _ = tokio::time::timeout(timeout, done.cancelled()).await;
        self.get(id)
    }

    pub fn read_output(&self, id: JobId, offset: Option<u64>, max_bytes: u32) -> Result<JobOutput> {
        let log = self
            .get(id)
            .ok_or_else(|| ToolError::failed(format!("there is no job {id}")))?
            .log;
        let failed = |err| ToolError::io("cannot read the log of the job", err);
        let mut file = std::fs::File::open(&log).map_err(failed)?;
        let size = file.metadata().map_err(failed)?.len();
        let max = u64::from(max_bytes);
        let offset = offset.unwrap_or_else(|| size.saturating_sub(max)).min(size);
        let length = (size - offset).min(max);
        file.seek(SeekFrom::Start(offset)).map_err(failed)?;
        let mut data = vec![0; length as usize];
        file.read_exact(&mut data).map_err(failed)?;
        Ok(JobOutput { offset, data, size })
    }

    pub fn tail(&self, id: JobId, limits: Limits) -> String {
        let max = u32::try_from(limits.max_bytes.saturating_mul(2)).unwrap_or(u32::MAX);
        let Ok(output) = self.read_output(id, None, max) else {
            return String::new();
        };
        let mut text = String::from_utf8_lossy(&output.data).into_owned();
        if output.offset > 0
            && let Some(newline) = text.find('\n')
        {
            text.drain(..=newline);
        }
        tail(&text, limits).text
    }
}

struct LogWriter {
    file: tokio::fs::File,
    redaction: JobRedaction,
    written: u64,
    max: Option<u64>,
    cut: bool,
}

impl LogWriter {
    async fn push(&mut self, stream: usize, data: &[u8]) {
        let data = self.redaction.streams[stream].push(data);
        self.render(data).await;
    }

    async fn end(&mut self, stream: usize) {
        let rest = self.redaction.streams[stream].finish();
        self.render(rest).await;
    }

    async fn close(&mut self) {
        self.end(0).await;
        self.end(1).await;
        if let Some(text) = &mut self.redaction.text {
            let rest = text.finish();
            self.write(rest.as_bytes()).await;
        }
        let _ = self.file.flush().await;
    }

    async fn render(&mut self, data: Vec<u8>) {
        match &mut self.redaction.text {
            Some(text) => {
                let text = text.feed(&data);
                self.write(text.as_bytes()).await;
            }
            None => self.write(&data).await,
        }
    }

    async fn write(&mut self, data: &[u8]) {
        if self.cut || data.is_empty() {
            return;
        }
        let room = self
            .max
            .map_or(data.len() as u64, |max| max.saturating_sub(self.written));
        let take = (data.len() as u64).min(room) as usize;
        let _ = self.file.write_all(&data[..take]).await;
        self.written += take as u64;
        if take < data.len() {
            self.cut = true;
            let note = format!(
                "\n[The log stops here: it reached {}.]\n",
                format_size(self.written)
            );
            let _ = self.file.write_all(note.as_bytes()).await;
        }
    }
}

async fn run(
    jobs: Jobs,
    id: JobId,
    mut process: JobProcess,
    mut log: LogWriter,
    stop: CancellationToken,
    max_duration: Option<Duration>,
) {
    let pgid = process.pgid;
    let signal = |signal: Signal| {
        if let Some(pgid) = pgid {
            let _ = killpg(pgid, signal);
        }
    };
    let deadline = max_duration.map(|limit| Instant::now() + limit);
    let mut ending: Option<JobState> = None;
    let mut kill_at = None;
    let mut drain = None;
    let mut status: Option<PtyExit> = None;
    loop {
        if process.finished() {
            break;
        }
        tokio::select! {
            _ = stop.cancelled(), if ending.is_none() && status.is_none() => {
                ending = Some(JobState::Stopped);
                signal(Signal::SIGTERM);
                kill_at = Some(Instant::now() + STOP_GRACE);
            }
            _ = sleep_opt(deadline), if ending.is_none() && status.is_none() => {
                ending = Some(JobState::TimedOut);
                signal(Signal::SIGTERM);
                kill_at = Some(Instant::now() + STOP_GRACE);
            }
            _ = sleep_opt(kill_at), if kill_at.is_some() && status.is_none() => {
                signal(Signal::SIGKILL);
                kill_at = None;
            }
            _ = sleep_opt(drain), if drain.is_some() => break,
            event = process.next() => match event {
                Event::Data(stream, data) => log.push(stream, &data).await,
                Event::End(stream) => log.end(stream).await,
                Event::Exit(exit) => {
                    if ending.is_some() {
                        signal(Signal::SIGKILL);
                    }
                    status = Some(exit);
                    drain = Some(Instant::now() + DRAIN_GRACE);
                }
            },
        }
    }
    log.close().await;
    let end = match (ending, status) {
        (Some(ending), _) => ending,
        (None, Some(status)) => match (status.code, status.signal) {
            (Some(code), _) => JobState::Exited { code },
            (None, Some(signal)) => JobState::Signaled { signal },
            (None, None) => JobState::Lost,
        },
        (None, None) => JobState::Lost,
    };
    jobs.finish(id, end);
}

async fn sleep_opt(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

async fn read_opt<R: AsyncRead + Unpin>(
    reader: &mut Option<R>,
    buffer: &mut [u8],
) -> std::io::Result<usize> {
    match reader {
        Some(reader) => reader.read(buffer).await,
        None => std::future::pending().await,
    }
}

fn process_start(pid: i32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let rest = &stat[stat.rfind(')')? + 1..];
    rest.split_whitespace().nth(19)?.parse().ok()
}

fn kill_leftover(leader: Leader) {
    if let Some(start) = process_start(leader.pid)
        && leader.start != Some(start)
    {
        return;
    }
    let _ = killpg(Pid::from_raw(leader.pid), Signal::SIGKILL);
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub fn format_duration(seconds: u64) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}h {minutes}m")
    } else if minutes > 0 {
        format!("{minutes}m {seconds}s")
    } else {
        format!("{seconds}s")
    }
}

fn elapsed(info: &JobInfo) -> u64 {
    info.ended_at
        .unwrap_or_else(now_unix)
        .saturating_sub(info.started_at)
}

pub fn describe_state(info: &JobInfo) -> String {
    let time = format_duration(elapsed(info));
    match info.state {
        JobState::Running => format!("running for {time}"),
        JobState::Exited { code } => format!("ended with exit code {code} after {time}"),
        JobState::Signaled { signal } => format!("killed by signal {signal} after {time}"),
        JobState::Stopped => format!("stopped after {time}"),
        JobState::TimedOut => format!("stopped at its time limit after {time}"),
        JobState::Lost => "lost: the agent stopped while it ran".to_string(),
    }
}

pub fn job_report(info: &JobInfo, output: &str) -> String {
    let mut text = format!(
        "Job {}: {}\nCommand: {}\nFull output: `{}`\n",
        info.id,
        describe_state(info),
        info.command,
        info.log.display()
    );
    if output.is_empty() {
        text.push_str("(no output)\n");
    } else {
        text.push_str("Output (end):\n");
        text.push_str(output);
        if !output.ends_with('\n') {
            text.push('\n');
        }
    }
    text
}

pub fn job_list(ids: &[JobId]) -> String {
    let names: Vec<String> = ids.iter().map(ToString::to_string).collect();
    match names.as_slice() {
        [] => String::new(),
        [one] => format!("job {one}"),
        [first, second] => format!("jobs {first} and {second}"),
        [rest @ .., last] => format!("jobs {}, and {last}", rest.join(", ")),
    }
}

pub fn job_notice(reports: &[String], running: &[JobId]) -> String {
    let mut text = String::from(JOB_NOTICE_PREFIX);
    text.push_str(" The user did not write this message.\n");
    for report in reports {
        text.push('\n');
        text.push_str(report);
    }
    if !running.is_empty() {
        text.push_str(&format!("\nStill running: {}.\n", job_list(running)));
    }
    text
}

pub const JOB_NOTICE_PREFIX: &str = "[Background jobs ended]";

pub const JOB_STARTED_PREFIX: &str = "Started job ";

pub const JOB_MOVED_PREFIX: &str = "Moved the command to job ";

pub const JOB_REMINDER_PREFIX: &str = "[Background jobs still running]";

pub fn job_reminder(jobs: &[JobInfo]) -> String {
    let mut text = format!(
        "{JOB_REMINDER_PREFIX} These background jobs of this session ran when the context was \
         compacted. You will hear when each one ends. Check a job with `{JOB_STATUS_TOOL}`, or \
         stop it with `{JOB_STOP_TOOL}`.\n"
    );
    for job in jobs {
        text.push_str(&format!(
            "\nJob {}: {}\nOutput: `{}`",
            job.id,
            job.command,
            job.log.display()
        ));
    }
    text
}

fn scope(ctx: &ToolContext) -> Result<&JobScope> {
    ctx.jobs
        .as_ref()
        .ok_or_else(|| ToolError::failed("background jobs are not available here"))
}

fn job_line(job: &JobInfo, command: &str) -> String {
    format!("Job {}: {}: {command}", job.id, describe_state(job))
}

fn own_job(scope: &JobScope, id: JobId) -> Result<JobInfo> {
    scope
        .jobs
        .get(id)
        .filter(|info| info.session == scope.session)
        .ok_or_else(|| unknown_job(scope, id))
}

fn unknown_job(scope: &JobScope, id: JobId) -> ToolError {
    let jobs = scope.jobs.list(Some(&scope.session));
    if jobs.is_empty() {
        return ToolError::failed(format!("this session has no job {id}, and no other jobs"));
    }
    let lines: Vec<String> = jobs[jobs.len().saturating_sub(MAX_LISTED_JOBS)..]
        .iter()
        .map(|job| {
            let command: String = job.command.chars().take(MAX_LISTED_COMMAND).collect();
            job_line(job, command.lines().next().unwrap_or_default())
        })
        .collect();
    ToolError::failed(format!(
        "this session has no job {id}. Its latest jobs are:\n{}",
        lines.join("\n")
    ))
}

#[derive(Debug, Clone, Default)]
pub struct JobStatusTool;

#[derive(Debug, Deserialize)]
struct StatusArgs {
    #[serde(default, deserialize_with = "lenient_opt_u64")]
    id: Option<u64>,
    #[serde(default, deserialize_with = "lenient_opt_u64")]
    lines: Option<u64>,
    #[serde(default, deserialize_with = "lenient_opt_u64")]
    wait: Option<u64>,
}

#[async_trait]
impl Tool for JobStatusTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: JOB_STATUS_TOOL.into(),
            description: "Show the background jobs of this session, or one job with the end of its output. With `wait`, wait up to that many seconds for the job to end first. A wait stops early when the user sends a message or another job ends.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "id": {
                        "type": "integer",
                        "description": "The job to show; without it, all jobs are listed"
                    },
                    "lines": {
                        "type": "integer",
                        "minimum": 1,
                        "description": format!("The number of last output lines to show (default {DEFAULT_STATUS_LINES})")
                    },
                    "wait": {
                        "type": "integer",
                        "minimum": 1,
                        "description": "Wait up to this many seconds for the job to end; needs `id`"
                    }
                }
            }),
        }
    }

    fn risk(&self, _args: &Value) -> Risk {
        Risk::ReadOnly
    }

    async fn call(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput> {
        let args: StatusArgs = crate::tool::parse_args(args)?;
        let scope = scope(ctx)?;
        let Some(id) = args.id else {
            if args.wait.is_some() {
                return Err(ToolError::InvalidArguments("`wait` needs an `id`".into()));
            }
            let jobs = scope.jobs.list(Some(&scope.session));
            let content = if jobs.is_empty() {
                "This session has no background jobs.".to_string()
            } else {
                jobs.iter()
                    .map(|job| job_line(job, &job.command))
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            return Ok(ToolOutput {
                content,
                is_error: false,
                details: ToolDetails::Job { id: None },
                images: Vec::new(),
            });
        };
        own_job(scope, id)?;
        if let Some(seconds) = args.wait
            && let Some(stopped) = wait_for(ctx, scope, id, Duration::from_secs(seconds)).await?
        {
            return Ok(ToolOutput {
                content: stopped,
                is_error: false,
                details: ToolDetails::Job { id: Some(id) },
                images: Vec::new(),
            });
        }
        let info = own_job(scope, id)?;
        if !info.is_running() {
            scope.jobs.claim(id);
        }
        let lines = args
            .lines
            .map_or(DEFAULT_STATUS_LINES, |n| n.clamp(1, 2000) as usize);
        let output = scope.jobs.tail(
            id,
            Limits {
                max_lines: lines,
                max_bytes: crate::truncate::DEFAULT_MAX_BYTES,
            },
        );
        Ok(ToolOutput {
            content: job_report(&info, &output),
            is_error: false,
            details: ToolDetails::Job { id: Some(id) },
            images: Vec::new(),
        })
    }
}

async fn steered(steering: &mut Option<watch::Receiver<bool>>) {
    if let Some(steering) = steering
        && steering.wait_for(|steered| *steered).await.is_ok()
    {
        return;
    }
    std::future::pending::<()>().await;
}

fn stopped_waiting(id: JobId, steered: bool, ended: &[JobId]) -> String {
    let mut reasons = Vec::new();
    if steered {
        reasons.push("the user sent a message".to_string());
    }
    if !ended.is_empty() {
        reasons.push(format!("{} ended", job_list(ended)));
    }
    let next = match (steered, ended.len()) {
        (true, 0) => "The message comes",
        (false, 1) => "Its report comes",
        (false, _) => "Their reports come",
        (true, _) => "The message and the reports come",
    };
    format!(
        "Stopped waiting: {}. {next} after this result. Job {id} still runs, so its result is not available yet. Call {JOB_STATUS_TOOL} with `wait` again when you need it.",
        reasons.join(", and ")
    )
}

async fn wait_for(
    ctx: &ToolContext,
    scope: &JobScope,
    id: JobId,
    limit: Duration,
) -> Result<Option<String>> {
    let done = scope
        .jobs
        .ended_signal(id)
        .ok_or_else(|| unknown_job(scope, id))?;
    let mut changes = scope.jobs.subscribe();
    let mut steering = scope.steering.clone();
    let deadline = tokio::time::sleep(limit);
    tokio::pin!(deadline);
    loop {
        if done.is_cancelled() {
            return Ok(None);
        }
        let steered_now = scope.steered();
        let ended: Vec<JobId> = scope
            .jobs
            .ended_unreported(&scope.session)
            .into_iter()
            .filter(|&other| other != id)
            .collect();
        if steered_now || !ended.is_empty() {
            return Ok(Some(stopped_waiting(id, steered_now, &ended)));
        }
        tokio::select! {
            _ = done.cancelled() => {}
            _ = steered(&mut steering) => {}
            _ = changes.changed() => {}
            _ = &mut deadline => return Ok(None),
            _ = ctx.cancel.cancelled() => return Err(ToolError::Cancelled),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct JobStopTool;

#[derive(Debug, Deserialize)]
struct StopArgs {
    #[serde(deserialize_with = "lenient_u64")]
    id: u64,
}

fn lenient_u64<'de, D>(deserializer: D) -> std::result::Result<u64, D::Error>
where
    D: serde::Deserializer<'de>,
{
    lenient_opt_u64(deserializer)?.ok_or_else(|| serde::de::Error::custom("expected an integer"))
}

#[async_trait]
impl Tool for JobStopTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: JOB_STOP_TOOL.into(),
            description:
                "Stop a background job with SIGTERM, and with SIGKILL a few seconds later.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "id": {
                        "type": "integer",
                        "description": "The job to stop"
                    }
                },
                "required": ["id"]
            }),
        }
    }

    fn risk(&self, _args: &Value) -> Risk {
        Risk::Exec
    }

    async fn call(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput> {
        let args: StopArgs = crate::tool::parse_args(args)?;
        let scope = scope(ctx)?;
        own_job(scope, args.id)?;
        scope.jobs.stop(args.id, Some(&scope.session))?;
        let wait = STOP_GRACE + Duration::from_secs(2);
        let info = tokio::select! {
            info = scope.jobs.wait(args.id, wait) => info,
            _ = ctx.cancel.cancelled() => return Err(ToolError::Cancelled),
        };
        let info = info.ok_or_else(|| ToolError::failed(format!("job {} is gone", args.id)))?;
        if !info.is_running() {
            scope.jobs.claim(args.id);
        }
        Ok(ToolOutput {
            content: format!("Job {}: {}", info.id, describe_state(&info)),
            is_error: false,
            details: ToolDetails::Job { id: Some(info.id) },
            images: Vec::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::workspace::Workspace;

    fn session(name: &str) -> SessionId {
        SessionId(name.into())
    }

    fn spawn(jobs_dir: &Path, session_name: &str, command: &str) -> JobSpawn {
        JobSpawn {
            session: session(session_name),
            command: command.into(),
            program: PathBuf::from("/bin/sh"),
            args: vec!["-c".into(), command.into()],
            cwd: jobs_dir.to_path_buf(),
            env: None,
            redactor: Redactor::new([("TOKEN", "secret-value-123")]),
            max_jobs: 4,
            max_duration: None,
            max_output: None,
        }
    }

    fn counter(jobs: &Jobs) -> Arc<AtomicUsize> {
        let ended = Arc::new(AtomicUsize::new(0));
        let count = ended.clone();
        jobs.set_on_end(Arc::new(move |_| {
            count.fetch_add(1, Ordering::SeqCst);
        }));
        ended
    }

    async fn ended(jobs: &Jobs, id: JobId) -> JobInfo {
        let info = jobs.wait(id, Duration::from_secs(10)).await.unwrap();
        assert!(!info.is_running(), "{info:?}");
        info
    }

    #[tokio::test]
    async fn a_job_writes_its_redacted_output_to_its_log_and_tells_of_its_end() {
        let dir = tempfile::tempdir().unwrap();
        let jobs = Jobs::open(dir.path().join("jobs")).unwrap();
        let count = counter(&jobs);
        let job = jobs
            .start(spawn(
                dir.path(),
                "a",
                "echo out secret-value-123; echo err >&2; exit 3",
            ))
            .unwrap();
        assert!(job.is_running());
        let info = ended(&jobs, job.id).await;
        assert_eq!(info.state, JobState::Exited { code: 3 });
        let log = std::fs::read_to_string(&info.log).unwrap();
        assert!(log.contains("out [REDACTED:TOKEN]\n"), "{log}");
        assert!(log.contains("err\n"), "{log}");
        assert_eq!(count.load(Ordering::SeqCst), 1);
        assert_eq!(jobs.claim(job.id).unwrap().id, job.id);
        assert!(jobs.claim(job.id).is_none());
        let output = jobs.read_output(job.id, Some(4), 3).unwrap();
        assert_eq!(output.offset, 4);
        assert_eq!(output.data, log.as_bytes()[4..7]);
        assert_eq!(output.size, log.len() as u64);
        assert!(jobs.tail(job.id, NOTICE_LIMITS).contains("err"));
    }

    #[tokio::test]
    async fn stopping_a_job_kills_its_processes_without_telling_when_the_session_stops_it() {
        let dir = tempfile::tempdir().unwrap();
        let jobs = Jobs::open(dir.path().join("jobs")).unwrap();
        let count = counter(&jobs);
        let marker = dir.path().join("marker");
        let command = format!("(sleep 2; touch {}) & sleep 30", marker.display());
        let first = jobs.start(spawn(dir.path(), "a", &command)).unwrap();
        let second = jobs.start(spawn(dir.path(), "b", "sleep 30")).unwrap();
        assert!(jobs.stop(first.id, Some(&session("b"))).is_err());
        jobs.stop(first.id, Some(&session("a"))).unwrap();
        assert_eq!(ended(&jobs, first.id).await.state, JobState::Stopped);
        assert_eq!(count.load(Ordering::SeqCst), 1);
        assert_eq!(jobs.stop_session(&session("b"), false), 1);
        assert_eq!(ended(&jobs, second.id).await.state, JobState::Stopped);
        assert_eq!(count.load(Ordering::SeqCst), 1);
        assert!(jobs.stop(first.id, None).is_err());
        tokio::time::sleep(Duration::from_millis(2500)).await;
        assert!(!marker.exists());
    }

    #[tokio::test]
    async fn jobs_have_a_limit_and_a_time_limit() {
        let dir = tempfile::tempdir().unwrap();
        let jobs = Jobs::open(dir.path().join("jobs")).unwrap();
        let mut long = spawn(dir.path(), "a", "sleep 30");
        long.max_jobs = 1;
        long.max_duration = Some(Duration::from_millis(300));
        let job = jobs.start(long).unwrap();
        let mut more = spawn(dir.path(), "a", "true");
        more.max_jobs = 1;
        let err = jobs.start(more).unwrap_err();
        assert!(err.to_string().contains("max_jobs"), "{err}");
        assert_eq!(ended(&jobs, job.id).await.state, JobState::TimedOut);
    }

    #[tokio::test]
    async fn forgetting_a_session_removes_its_jobs_and_logs() {
        let dir = tempfile::tempdir().unwrap();
        let jobs = Jobs::open(dir.path().join("jobs")).unwrap();
        let done = jobs.start(spawn(dir.path(), "a", "true")).unwrap();
        ended(&jobs, done.id).await;
        let running = jobs.start(spawn(dir.path(), "a", "sleep 30")).unwrap();
        jobs.stop_session(&session("a"), true);
        assert!(jobs.list(None).iter().all(|job| job.id != done.id));
        assert!(!done.log.exists());
        jobs.wait(running.id, Duration::from_secs(10)).await;
        assert!(jobs.list(None).is_empty());
        assert!(!running.log.exists());
    }

    #[tokio::test]
    async fn jobs_left_running_are_killed_and_lost_when_the_jobs_open_again() {
        let dir = tempfile::tempdir().unwrap();
        let jobs_dir = dir.path().join("jobs");
        let ids = {
            let jobs = Jobs::open(&jobs_dir).unwrap();
            let done = jobs.start(spawn(dir.path(), "a", "true")).unwrap();
            ended(&jobs, done.id).await;
            (
                done.id,
                jobs.start(spawn(dir.path(), "a", "sleep 30")).unwrap(),
            )
        };
        let (done, left) = ids;
        let index: Vec<SavedJob> =
            serde_json::from_slice(&std::fs::read(jobs_dir.join(INDEX_FILE)).unwrap()).unwrap();
        let leader = index
            .iter()
            .find(|saved| saved.info.id == left.id)
            .and_then(|saved| saved.leader)
            .unwrap();
        let reopened = Jobs::open(&jobs_dir).unwrap();
        let lost = reopened.get(left.id).unwrap();
        assert_eq!(lost.state, JobState::Lost);
        assert!(reopened.get(done).is_some());
        assert!(reopened.claim(left.id).is_none());
        let next = reopened.start(spawn(dir.path(), "a", "true")).unwrap();
        assert_eq!(next.id, left.id + 1);
        for _ in 0..50 {
            let alive = std::fs::read_to_string(format!("/proc/{}/stat", leader.pid))
                .is_ok_and(|stat| !stat.contains(") Z "));
            if !alive {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("the job left running was not killed");
    }

    #[tokio::test]
    async fn the_shell_tool_runs_a_job_and_reports_a_quick_end_itself() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = Arc::new(Workspace::new(dir.path()).unwrap());
        let jobs = Jobs::temporary().unwrap();
        let ctx = ToolContext::new(workspace).with_jobs(JobScope::new(jobs.clone(), session("a")));
        let tool = crate::ShellTool::new(crate::ShellConfig {
            background: Some(crate::BackgroundConfig {
                startup_wait: Duration::from_millis(1500),
                ..Default::default()
            }),
            ..Default::default()
        });
        assert!(tool.spec().parameters["properties"]["background"].is_object());
        let quick = tool
            .call(
                &ctx,
                json!({"command": "echo quick; exit 2", "background": true}),
            )
            .await
            .unwrap();
        assert!(quick.is_error);
        assert!(quick.content.contains("exit code 2"), "{}", quick.content);
        assert!(quick.content.contains("quick"), "{}", quick.content);
        assert!(jobs.claim(1).is_none());
        let slow = tool
            .call(&ctx, json!({"command": "sleep 30", "background": true}))
            .await
            .unwrap();
        assert!(!slow.is_error);
        assert!(
            slow.content.starts_with("Started job 2"),
            "{}",
            slow.content
        );
        assert!(matches!(slow.details, ToolDetails::Job { id: Some(2) }));
        let status = JobStatusTool.call(&ctx, json!({})).await.unwrap();
        assert!(
            status.content.contains("Job 2: running"),
            "{}",
            status.content
        );
        let other = ctx
            .clone()
            .with_jobs(JobScope::new(jobs.clone(), session("b")));
        assert!(JobStopTool.call(&other, json!({"id": 2})).await.is_err());
        let stopped = JobStopTool.call(&ctx, json!({"id": "2"})).await.unwrap();
        assert!(stopped.content.contains("stopped"), "{}", stopped.content);
        assert!(jobs.claim(2).is_none());
        let off = crate::ShellTool::default()
            .call(&ctx, json!({"command": "true", "background": true}))
            .await;
        assert!(matches!(off, Err(ToolError::InvalidArguments(_))));
    }

    fn moving_tool(pty: bool) -> crate::ShellTool {
        crate::ShellTool::new(crate::ShellConfig {
            foreground_limit: Some(Duration::from_secs(1)),
            pty,
            background: Some(crate::BackgroundConfig::default()),
            ..Default::default()
        })
    }

    fn jobs_context(dir: &Path, jobs: &Jobs) -> ToolContext {
        let workspace = Arc::new(Workspace::new(dir).unwrap());
        ToolContext::new(workspace)
            .with_env(Arc::new(crate::env::CommandEnv {
                vars: vec![
                    ("PATH".into(), std::env::var_os("PATH").unwrap()),
                    ("TOKEN".into(), "secret-value-123".into()),
                ],
                redactor: Redactor::new([("TOKEN", "secret-value-123")]),
                ..Default::default()
            }))
            .with_jobs(JobScope::new(jobs.clone(), session("a")))
    }

    #[tokio::test]
    async fn a_command_that_runs_past_the_foreground_limit_moves_to_a_job() {
        for pty in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let jobs = Jobs::temporary().unwrap();
            let count = counter(&jobs);
            let ctx = jobs_context(dir.path(), &jobs);
            let command = "echo before $TOKEN; sleep 2; echo after $TOKEN; exit 3";
            let started = std::time::Instant::now();
            let moved = moving_tool(pty)
                .call(&ctx, json!({"command": command}))
                .await
                .unwrap();
            assert!(started.elapsed() < Duration::from_secs(2), "pty {pty}");
            assert!(!moved.is_error, "pty {pty}");
            assert!(
                moved.content.starts_with(&format!("{JOB_MOVED_PREFIX}1:")),
                "pty {pty}: {}",
                moved.content
            );
            assert!(matches!(moved.details, ToolDetails::Job { id: Some(1) }));
            let info = ended(&jobs, 1).await;
            assert_eq!(info.state, JobState::Exited { code: 3 }, "pty {pty}");
            assert_eq!(info.command, command);
            let log = std::fs::read_to_string(&info.log).unwrap();
            assert_eq!(
                log.trim_end(),
                "before [REDACTED:TOKEN]\nafter [REDACTED:TOKEN]",
                "pty {pty}"
            );
            assert_eq!(count.load(Ordering::SeqCst), 1);
        }
    }

    #[tokio::test]
    async fn a_timeout_still_stops_a_command_in_the_foreground_and_as_a_moved_job() {
        let dir = tempfile::tempdir().unwrap();
        let jobs = Jobs::temporary().unwrap();
        let ctx = jobs_context(dir.path(), &jobs);
        let tool = moving_tool(false);
        let stopped = tool
            .call(&ctx, json!({"command": "sleep 30", "timeout": 1}))
            .await
            .unwrap();
        assert!(stopped.is_error);
        assert!(stopped.content.ends_with("[Command timed out after 1s]"));
        let moved = tool
            .call(&ctx, json!({"command": "sleep 30", "timeout": 2}))
            .await
            .unwrap();
        assert!(matches!(moved.details, ToolDetails::Job { id: Some(1) }));
        assert_eq!(ended(&jobs, 1).await.state, JobState::TimedOut);
    }

    #[tokio::test]
    async fn without_jobs_the_foreground_limit_is_the_longest_timeout() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = Arc::new(Workspace::new(dir.path()).unwrap());
        let ctx = ToolContext::new(workspace);
        let output = crate::ShellTool::new(crate::ShellConfig {
            foreground_limit: Some(Duration::from_secs(1)),
            ..Default::default()
        })
        .call(&ctx, json!({"command": "sleep 30", "timeout": 20}))
        .await
        .unwrap();
        assert!(output.content.ends_with("[Command timed out after 1s]"));
    }

    #[tokio::test]
    async fn a_wait_returns_the_report_of_its_job_when_it_ends() {
        let dir = tempfile::tempdir().unwrap();
        let jobs = Jobs::temporary().unwrap();
        let count = counter(&jobs);
        let ctx = jobs_context(dir.path(), &jobs);
        let job = jobs
            .start(spawn(dir.path(), "a", "sleep 0.5; echo done"))
            .unwrap();
        let wait = json!({"id": job.id, "wait": 60});
        let output = JobStatusTool.call(&ctx, wait.clone()).await.unwrap();
        assert!(!output.is_error);
        assert!(output.content.contains("exit code 0"), "{}", output.content);
        assert!(output.content.contains("done"), "{}", output.content);
        assert_eq!(count.load(Ordering::SeqCst), 1);
        assert!(jobs.claim(job.id).is_none());
        let again = JobStatusTool.call(&ctx, wait).await.unwrap();
        assert!(again.content.contains("done"), "{}", again.content);
        let other = jobs.start(spawn(dir.path(), "b", "true")).unwrap();
        assert!(
            JobStatusTool
                .call(&ctx, json!({"id": other.id, "wait": 60}))
                .await
                .is_err()
        );
        assert!(
            JobStatusTool
                .call(&ctx, json!({"id": 99, "wait": 60}))
                .await
                .is_err()
        );
        assert!(matches!(
            JobStatusTool.call(&ctx, json!({"wait": 60})).await,
            Err(ToolError::InvalidArguments(_))
        ));

        let long = jobs.start(spawn(dir.path(), "a", "sleep 30")).unwrap();
        let started = std::time::Instant::now();
        let output = JobStatusTool
            .call(&ctx, json!({"id": long.id, "wait": 1}))
            .await
            .unwrap();
        assert!(started.elapsed() >= Duration::from_secs(1));
        assert!(
            output
                .content
                .starts_with(&format!("Job {}: running", long.id)),
            "{}",
            output.content
        );
        jobs.stop(long.id, None).unwrap();
    }

    #[tokio::test]
    async fn an_unknown_job_id_lists_the_jobs_of_the_session() {
        let dir = tempfile::tempdir().unwrap();
        let jobs = Jobs::temporary().unwrap();
        let ctx = jobs_context(dir.path(), &jobs);
        let other = jobs.start(spawn(dir.path(), "b", "echo other")).unwrap();
        let error = JobStatusTool
            .call(&ctx, json!({"id": other.id}))
            .await
            .unwrap_err()
            .to_string();
        assert!(error.ends_with("and no other jobs"), "{error}");

        let mine = jobs.start(spawn(dir.path(), "a", "sleep 30")).unwrap();
        for error in [
            JobStatusTool.call(&ctx, json!({"id": other.id})).await,
            JobStopTool.call(&ctx, json!({"id": 99})).await,
        ] {
            let error = error.unwrap_err().to_string();
            assert!(
                error.contains(&format!("Job {}: running", mine.id)),
                "{error}"
            );
            assert!(
                error.contains("sleep 30") && !error.contains("other"),
                "{error}"
            );
        }
        jobs.stop(mine.id, None).unwrap();
    }

    #[tokio::test]
    async fn a_wait_stops_for_a_steering_message_another_job_or_a_cancel() {
        let dir = tempfile::tempdir().unwrap();
        let jobs = Jobs::temporary().unwrap();
        let (steer, steering) = watch::channel(false);
        let mut ctx = jobs_context(dir.path(), &jobs);
        ctx.jobs = ctx.jobs.map(|scope| scope.with_steering(steering));
        let long = jobs.start(spawn(dir.path(), "a", "sleep 30")).unwrap();
        let args = json!({"id": long.id, "wait": 60});
        let wait = JobStatusTool.call(&ctx, args.clone());
        let steer_later = async {
            tokio::time::sleep(Duration::from_millis(300)).await;
            steer.send_replace(true);
        };
        let (output, ()) = tokio::join!(wait, steer_later);
        let output = output.unwrap();
        assert_eq!(
            output.content,
            format!(
                "Stopped waiting: the user sent a message. The message comes after this result. Job {} still runs, so its result is not available yet. Call job_status with `wait` again when you need it.",
                long.id
            )
        );
        steer.send_replace(false);

        let short = jobs.start(spawn(dir.path(), "a", "sleep 0.3")).unwrap();
        let output = JobStatusTool.call(&ctx, args.clone()).await.unwrap();
        assert!(
            output.content.starts_with(&format!(
                "Stopped waiting: job {} ended. Its report comes after this result. Job {} still runs",
                short.id, long.id
            )),
            "{}",
            output.content
        );
        assert!(jobs.get(long.id).unwrap().is_running());
        jobs.claim(short.id);

        let cancel = CancellationToken::new();
        let cancelled = ctx.clone().with_cancel(cancel.clone());
        cancel.cancel();
        let output = JobStatusTool.call(&cancelled, args).await;
        assert!(matches!(output, Err(ToolError::Cancelled)));
        jobs.stop(long.id, None).unwrap();
    }

    #[test]
    fn job_lists_read_as_english() {
        assert_eq!(job_list(&[3]), "job 3");
        assert_eq!(job_list(&[3, 5]), "jobs 3 and 5");
        assert_eq!(job_list(&[3, 5, 7]), "jobs 3, 5, and 7");
        assert_eq!(
            stopped_waiting(3, true, &[5, 7]),
            "Stopped waiting: the user sent a message, and jobs 5 and 7 ended. The message and the reports come after this result. Job 3 still runs, so its result is not available yet. Call job_status with `wait` again when you need it."
        );
    }
}
