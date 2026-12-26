use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use loom_config::{AgentConfig, Dirs};
use loom_llm::{Auth, CredentialStore, HttpClient, LlmProvider, ModelRef, http_client};
use loom_proto::{
    ArchivedLocation, ArchivedSessionInfo, ConfigReload, FileVersion, NewWorktree, SessionEvent,
    SessionId, SessionInfo, Task,
};
use loom_tools::Workspace;
use loom_tools::jobs::Jobs;
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

use crate::directories;
use crate::environment::{EnvSnapshot, Environment};
use crate::error::{CoreError, Result};
use crate::metrics::Metrics;
use crate::notes::{NotesBook, join_slash_notes, merge_session_notes};
use crate::notes_cleanup;
use crate::observer::{Observers, SessionObserver};
use crate::request_meter::RequestReporter;
use crate::runtime::{Runtime, RuntimeCell};
use crate::session::{Session, SessionParams};
use crate::shared_notes::{self, NotesSync, SharedNotes, SyncOutcome};
use crate::store::{EventStore, Stored, StoredSession, jobs_dir, store_path};
use crate::terminals::Terminals;

const JOBS_SHUTDOWN: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AgentNotice {
    ConfigReloaded {
        restart_required: Vec<String>,
    },
    ConfigRejected {
        message: String,
    },
    ShuttingDown,
    SessionUpdated(Box<SessionInfo>),
    SessionRemoved(SessionId),
    NotesChanged {
        directory: String,
        version: FileVersion,
    },
    TasksChanged {
        session: SessionId,
        tasks: Vec<Task>,
    },
}

pub struct AgentOptions {
    pub workspace: PathBuf,
    pub config: AgentConfig,
    pub dirs: Dirs,
    pub http: Option<HttpClient>,
    pub providers: Vec<Arc<dyn LlmProvider>>,
    pub persist: bool,
    /// Sees the events of every live session, for exporters.
    pub observer: Option<Arc<dyn SessionObserver>>,
    /// Reports the OpenTelemetry export; without it telemetry is off.
    pub telemetry: Option<TelemetryReport>,
    /// The file `config` came from, which [`Agent::reload_config`] reads
    /// again; without it the agent cannot reload on request.
    pub config_path: Option<PathBuf>,
    /// The environment that commands start from, in place of the agent's
    /// own.
    pub env_vars: Option<Vec<(std::ffi::OsString, std::ffi::OsString)>>,
    pub credentials: Option<CredentialStore>,
    pub config_loader: Option<ConfigLoader>,
    pub repository_dirs: Vec<PathBuf>,
    pub shared_notes: Option<Arc<dyn SharedNotes>>,
    pub legacy_notes_directory: Option<PathBuf>,
}

pub type ConfigLoader = Arc<
    dyn Fn(&Path, &Dirs) -> std::result::Result<AgentConfig, loom_config::ConfigError>
        + Send
        + Sync,
>;

/// Reports the state of the agent's OpenTelemetry export on request.
pub type TelemetryReport = Arc<dyn Fn() -> loom_proto::TelemetryStatus + Send + Sync>;

impl AgentOptions {
    pub fn new(workspace: impl Into<PathBuf>, config: AgentConfig, dirs: Dirs) -> Self {
        Self {
            workspace: workspace.into(),
            config,
            dirs,
            http: None,
            providers: Vec::new(),
            persist: true,
            observer: None,
            telemetry: None,
            config_path: None,
            env_vars: None,
            credentials: None,
            config_loader: None,
            repository_dirs: Vec::new(),
            shared_notes: None,
            legacy_notes_directory: None,
        }
    }
}

struct Inner {
    workspace: Arc<Workspace>,
    dirs: Dirs,
    config_path: Option<PathBuf>,
    config_loader: Option<ConfigLoader>,
    repository_dirs: Arc<Vec<PathBuf>>,
    auth: Auth,
    overrides: Vec<Arc<dyn LlmProvider>>,
    runtime: RuntimeCell,
    sessions: Mutex<BTreeMap<SessionId, Session>>,
    notices: broadcast::Sender<AgentNotice>,
    store: Option<EventStore>,
    notes: Arc<NotesBook>,
    notes_sync: Option<Arc<NotesSync>>,
    metrics: Arc<Metrics>,
    observer: Arc<dyn SessionObserver>,
    telemetry: Option<TelemetryReport>,
    terminals: Terminals,
    environment: Arc<Environment>,
    jobs: Jobs,
    worktrees: tokio::sync::Mutex<()>,
}

#[derive(Clone)]
pub struct Agent {
    inner: Arc<Inner>,
}

pub fn data_dir(config: &AgentConfig, dirs: &Dirs) -> PathBuf {
    config
        .storage
        .data_dir
        .clone()
        .unwrap_or_else(|| dirs.default_data_dir())
}

fn new_session_model(
    runtime: &Runtime,
    model: Option<&str>,
) -> std::result::Result<Option<ModelRef>, loom_llm::LlmError> {
    model
        .or(runtime.config.llm.default_model.as_deref())
        .map(|m| runtime.parse_model(m))
        .transpose()
}

fn restart_required(current: &AgentConfig, next: &AgentConfig) -> Vec<String> {
    let mut changed = Vec::new();
    if current.relay != next.relay {
        changed.push("relay");
    }
    if current.socket != next.socket {
        changed.push("socket");
    }
    if current.storage != next.storage {
        changed.push("storage");
    }
    if current.lifecycle != next.lifecycle {
        changed.push("lifecycle");
    }
    if current.telemetry != next.telemetry {
        changed.push("telemetry");
    }
    changed.into_iter().map(str::to_owned).collect()
}

/// Tells clients when a session's state changes, so they can show what every
/// session is doing without subscribing to its events.
struct StateNotices(Weak<Inner>);

impl SessionObserver for StateNotices {
    fn event(&self, session: &SessionId, event: &SessionEvent) {
        if !matches!(event, SessionEvent::StateChanged { .. }) {
            return;
        }
        let Some(inner) = self.0.upgrade() else {
            return;
        };
        let agent = Agent { inner };
        if let Ok(session) = agent.session(session) {
            agent.notify(AgentNotice::SessionUpdated(Box::new(session.info())));
        }
    }
}

fn open_jobs(persist: bool, data: &Path, workspace: &Path) -> Result<Jobs> {
    if persist {
        match Jobs::open(jobs_dir(data, workspace)) {
            Ok(jobs) => return Ok(jobs),
            Err(err) => {
                tracing::error!(error = %err, "the logs of background jobs go to a temporary directory");
            }
        }
    }
    Jobs::temporary().map_err(|err| {
        loom_tools::ToolError::io("cannot make a directory for job logs", err).into()
    })
}

fn job_ended(inner: &Weak<Inner>, job: &loom_proto::JobInfo) {
    let Some(inner) = inner.upgrade() else {
        return;
    };
    let agent = Agent { inner };
    if let Ok(session) = agent.session(&job.session) {
        session.job_ended(job);
    }
}

fn log_sync(result: &std::result::Result<SyncOutcome, String>) {
    match result {
        Ok(SyncOutcome::Refused) => {
            tracing::warn!("the shared notes changed on each try; they keep their version")
        }
        Ok(outcome) => tracing::info!(?outcome, "synced the notes with the shared notes"),
        Err(err) => tracing::warn!(error = %err, "cannot sync the notes with the shared notes"),
    }
}

impl Agent {
    pub fn new(options: AgentOptions) -> Result<Self> {
        let workspace = Arc::new(Workspace::new(&options.workspace)?);
        let http = options.http.unwrap_or_else(http_client);
        let store = options
            .credentials
            .unwrap_or_else(|| CredentialStore::in_dir(&data_dir(&options.config, &options.dirs)));
        let auth = Auth::new(store, http);
        let data = data_dir(&options.config, &options.dirs);
        let runtime = Runtime::build(options.config, &auth, &options.dirs, &options.providers)?;
        let (notices, _) = broadcast::channel(64);
        let (store, stored) = if options.persist {
            let path = store_path(&data, workspace.root());
            match EventStore::open(&path, workspace.root()) {
                Ok((store, stored)) => (Some(store), stored),
                Err(err) => {
                    tracing::error!(error = %err, "sessions will not be saved");
                    (None, Stored::default())
                }
            }
        } else {
            (None, Stored::default())
        };
        let jobs = open_jobs(options.persist, &data, workspace.root())?;
        let runtime = RuntimeCell::new(runtime);
        let mut texts = stored.directory_notes;
        for (directory, text) in join_slash_notes(&mut texts) {
            if let Some(store) = &store {
                store.save_directory_notes(&directory, &text);
            }
        }
        if texts.is_empty() {
            // A store from before the notes of each directory: they start
            // from the agent's notes, or from the sessions' own notes.
            let legacy = match stored.notes {
                Some(notes) => notes,
                None => {
                    let titled: Vec<(String, &str)> = stored
                        .sessions
                        .iter()
                        .map(|session| (session_title(session), session.notes.as_str()))
                        .collect();
                    merge_session_notes(
                        titled.iter().map(|(title, notes)| (title.as_str(), *notes)),
                    )
                }
            };
            if !legacy.is_empty() {
                let directory = options
                    .legacy_notes_directory
                    .as_deref()
                    .filter(|dir| dir.starts_with(workspace.root()))
                    .unwrap_or(workspace.root())
                    .display()
                    .to_string();
                if let Some(store) = &store {
                    store.save_directory_notes(&directory, &legacy);
                }
                texts.insert(directory, legacy);
            }
        }
        let notes = Arc::new(NotesBook::new(
            texts,
            store.clone(),
            Some(notices.clone()),
            runtime.clone(),
        ));
        let external = options.observer;
        let environment = Arc::new(match options.env_vars {
            Some(vars) => Environment::with_vars(workspace.root(), vars),
            None => Environment::new(workspace.root()),
        });
        let agent = Self {
            inner: Arc::new_cyclic(|inner| Inner {
                workspace,
                dirs: options.dirs,
                config_path: options.config_path,
                config_loader: options.config_loader,
                repository_dirs: Arc::new(options.repository_dirs),
                auth,
                overrides: options.providers,
                runtime,
                sessions: Mutex::new(BTreeMap::new()),
                notices,
                store,
                notes,
                notes_sync: options.shared_notes.map(|shared| {
                    Arc::new(NotesSync {
                        shared,
                        lock: tokio::sync::Mutex::new(()),
                    })
                }),
                metrics: Arc::new(Metrics::default()),
                observer: Arc::new(Observers(
                    std::iter::once(
                        Arc::new(StateNotices(inner.clone())) as Arc<dyn SessionObserver>
                    )
                    .chain(external)
                    .collect(),
                )),
                telemetry: options.telemetry,
                terminals: Terminals::default(),
                environment,
                jobs,
                worktrees: tokio::sync::Mutex::new(()),
            }),
        };
        let weak = Arc::downgrade(&agent.inner);
        agent
            .inner
            .jobs
            .set_on_end(Arc::new(move |job| job_ended(&weak, job)));
        for stored in stored.sessions {
            let session = Session::restore(agent.session_params(None), stored);
            agent.insert(session);
        }
        Ok(agent)
    }

    fn session_params(&self, model: Option<ModelRef>) -> SessionParams {
        SessionParams {
            runtime: self.inner.runtime.clone(),
            workspace: self.inner.workspace.clone(),
            system_agents_md: self.inner.dirs.system_agents_md(),
            repository_dirs: self.inner.repository_dirs.clone(),
            model,
            store: self.inner.store.clone(),
            notes: self.inner.notes.clone(),
            metrics: self.inner.metrics.clone(),
            observer: Some(self.inner.observer.clone()),
            notices: Some(self.inner.notices.clone()),
            environment: self.inner.environment.clone(),
            jobs: self.inner.jobs.clone(),
        }
    }

    fn insert(&self, session: Session) {
        self.inner
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(session.id().clone(), session);
    }

    pub fn workspace_root(&self) -> &Path {
        self.inner.workspace.root()
    }

    /// The workspace with the file locks that tool calls take.
    pub(crate) fn workspace(&self) -> &Arc<Workspace> {
        &self.inner.workspace
    }

    pub fn auth(&self) -> &Auth {
        &self.inner.auth
    }

    pub(crate) fn terminals(&self) -> &Terminals {
        &self.inner.terminals
    }

    pub fn jobs(&self) -> &Jobs {
        &self.inner.jobs
    }

    /// The environment of commands as the current configuration makes it.
    pub fn environment(&self) -> Arc<EnvSnapshot> {
        let config = self.config();
        self.inner.environment.snapshot(&config.environment)
    }

    pub fn config(&self) -> Arc<AgentConfig> {
        self.inner.runtime.current().config.clone()
    }

    pub fn runtime(&self) -> Arc<Runtime> {
        self.inner.runtime.current()
    }

    pub fn notices(&self) -> broadcast::Receiver<AgentNotice> {
        self.inner.notices.subscribe()
    }

    pub(crate) fn notify(&self, notice: AgentNotice) {
        let _ = self.inner.notices.send(notice);
    }

    pub fn apply_config(&self, mut next: AgentConfig) -> Result<Vec<String>> {
        let current = self.config();
        let restart = restart_required(&current, &next);
        next.relay = current.relay.clone();
        next.socket = current.socket.clone();
        next.storage = current.storage.clone();
        next.lifecycle = current.lifecycle.clone();
        next.telemetry = current.telemetry.clone();
        let runtime = Runtime::build(
            next,
            &self.inner.auth,
            &self.inner.dirs,
            &self.inner.overrides,
        )?;
        self.inner.runtime.replace(runtime);
        self.notify(AgentNotice::ConfigReloaded {
            restart_required: restart.clone(),
        });
        Ok(restart)
    }

    /// Reads the agent's configuration file again and applies it; see
    /// [`Agent::reload_config_from`].
    pub async fn reload_config(&self) -> Result<ConfigReload> {
        let path = self
            .inner
            .config_path
            .clone()
            .ok_or(CoreError::NoConfigFile)?;
        let dirs = self.inner.dirs.clone();
        self.reload_config_from(&path, &dirs).await
    }

    /// Reads the configuration at `path` and applies it unless it is the one
    /// in use. Clients hear of a change with a `ConfigReloaded` notice, and
    /// of a rejected file with a `ConfigRejected` notice; the agent then
    /// keeps the configuration it has.
    pub async fn reload_config_from(&self, path: &Path, dirs: &Dirs) -> Result<ConfigReload> {
        let (load_path, load_dirs) = (path.to_path_buf(), dirs.clone());
        let loader = self.inner.config_loader.clone();
        let loaded = tokio::task::spawn_blocking(move || match loader {
            Some(loader) => loader(&load_path, &load_dirs),
            None => AgentConfig::load(&load_path, &load_dirs),
        })
        .await
        .map_err(|err| {
            tracing::warn!(error = %err, "configuration reload failed");
            CoreError::ConfigRejected(format!("could not read the configuration: {err}"))
        })?;
        let applied = match loaded {
            Ok(config) if *self.config() == config => return Ok(ConfigReload::Unchanged),
            Ok(config) => self.apply_config(config).map_err(|err| err.to_string()),
            Err(err) => Err(err.to_string()),
        };
        match applied {
            Ok(restart_required) => {
                tracing::info!(restart = ?restart_required, "configuration reloaded");
                Ok(ConfigReload::Applied { restart_required })
            }
            Err(message) => {
                tracing::warn!(error = %message, "configuration rejected");
                self.notify(AgentNotice::ConfigRejected {
                    message: message.clone(),
                });
                Err(CoreError::ConfigRejected(message))
            }
        }
    }

    pub fn create_session(&self, model: Option<&str>) -> Result<Session> {
        self.create_session_at(model, self.workspace_root().to_path_buf())
    }

    pub async fn create_session_in(
        &self,
        model: Option<&str>,
        directory: Option<&str>,
        worktree: Option<NewWorktree>,
    ) -> Result<Session> {
        let root = self.workspace_root();
        let directory = directories::resolve(root, directory.unwrap_or_default())?;
        let directory = match worktree {
            Some(worktree) => {
                let _guard = self.inner.worktrees.lock().await;
                directories::add_worktree(
                    root,
                    &directory,
                    &worktree.branch,
                    worktree.base.as_deref(),
                )
                .await?
            }
            None => self
                .inner
                .workspace
                .with_dir(&directory)
                .map_err(|err| CoreError::BadDirectory(err.to_string()))?
                .dir()
                .to_path_buf(),
        };
        self.create_session_at(model, directory)
    }

    fn create_session_at(&self, model: Option<&str>, directory: PathBuf) -> Result<Session> {
        let runtime = self.inner.runtime.current();
        let model = new_session_model(&runtime, model)?;
        let session = Session::new(self.session_params(model), directory);
        self.insert(session.clone());
        self.inner.observer.session_created(session.id());
        self.notify(AgentNotice::SessionUpdated(Box::new(session.info())));
        Ok(session)
    }

    pub fn set_session_directory(&self, id: &SessionId, directory: &str) -> Result<SessionInfo> {
        let session = self.session(id)?;
        let directory = directories::resolve(self.workspace_root(), directory)?;
        session.set_directory(&directory)?;
        let info = session.info();
        self.notify(AgentNotice::SessionUpdated(Box::new(info.clone())));
        Ok(info)
    }

    fn worktree_in_use(&self, worktree: &Path) -> bool {
        self.sessions().iter().any(|session| {
            let directory = session.directory();
            directory.starts_with(worktree) && (!session.is_archived() || directory != worktree)
        })
    }

    async fn remove_unused_worktree(&self, directory: PathBuf) {
        let root = self.workspace_root().to_path_buf();
        if !directories::is_worktree(&root, &directory) || self.worktree_in_use(&directory) {
            return;
        }
        let _guard = self.inner.worktrees.lock().await;
        if self.worktree_in_use(&directory) {
            return;
        }
        match directories::remove_worktree(&root, &directory).await {
            Ok(Some(origin)) => {
                for session in self.sessions() {
                    if session.directory() == directory {
                        session.set_worktree_origin(origin.clone());
                    }
                }
                tracing::info!(directory = %directory.display(), "removed the worktree of a closed session");
            }
            Ok(None) => {
                tracing::info!(directory = %directory.display(), "kept the worktree of a closed session: it has changes")
            }
            Err(err) => {
                tracing::warn!(error = %err, "cannot remove the worktree of a closed session")
            }
        }
    }

    async fn restore_worktree(&self, session: &Session) {
        let Some(origin) = session.worktree_origin() else {
            return;
        };
        let directory = session.directory();
        match directories::restore_worktree(self.workspace_root(), &directory, &origin).await {
            Ok(restored) => {
                if let Err(err) = session.set_directory(&restored.path) {
                    tracing::warn!(error = %err, directory = %restored.path.display(), "cannot move a session to its worktree");
                }
                if let Some(notice) = restored.notice {
                    session.tell_worktree_notice(notice);
                }
            }
            Err(err) => {
                tracing::warn!(error = %err, directory = %directory.display(), "cannot make the worktree of a session again");
                session.warn(format!(
                    "cannot make the worktree {} again: {err}",
                    directory.display()
                ));
            }
        }
    }

    fn remove_session(&self, id: &SessionId) -> Result<Session> {
        let session = self
            .inner
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id)
            .ok_or_else(|| CoreError::UnknownSession(id.0.clone()))?;
        session.mark_removed();
        self.inner.jobs.stop_session(id, true);
        self.inner.notes.unsee(id);
        if let Some(store) = &self.inner.store {
            store.delete_session(id);
        }
        self.notify(AgentNotice::SessionRemoved(id.clone()));
        Ok(session)
    }

    pub fn delete_session(&self, id: &SessionId) -> Result<()> {
        let session = self.remove_session(id)?;
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let agent = self.clone();
            handle.spawn(async move {
                agent.remove_unused_worktree(session.directory()).await;
            });
        }
        Ok(())
    }

    pub async fn set_archived(&self, id: &SessionId, archived: bool) -> Result<SessionInfo> {
        let session = self.session(id)?;
        if archived && session.is_empty() {
            self.sync_notes_after(&session);
            let mut info = session.info();
            info.archived = true;
            self.remove_session(id)?;
            self.remove_unused_worktree(session.directory()).await;
            return Ok(info);
        }
        let info;
        if archived {
            session.set_archived(true);
            self.sync_notes_after(&session);
            info = session.info();
            self.notify(AgentNotice::SessionUpdated(Box::new(info.clone())));
            self.remove_unused_worktree(session.directory()).await;
        } else {
            let _guard = self.inner.worktrees.lock().await;
            self.restore_worktree(&session).await;
            session.set_archived(false);
            info = session.info();
            self.notify(AgentNotice::SessionUpdated(Box::new(info.clone())));
        }
        Ok(info)
    }

    fn sync_notes_after(&self, session: &Session) {
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let enabled = self.inner.runtime.current().config.tools.notes.cleanup;
        let cleanup = (enabled && !session.is_empty())
            .then(|| session.take_notes_cleanup())
            .flatten();
        let notes = session.notes();
        let runtime = self.inner.runtime.clone();
        let reporter = self.request_reporter(session.id().clone());
        let Some(sync) = self.inner.notes_sync.clone() else {
            if let Some(input) = cleanup {
                handle.spawn(notes_cleanup::run(notes, runtime, input, reporter));
            }
            return;
        };
        let model = session.model_ref();
        handle.spawn(async move {
            log_sync(&shared_notes::sync(&sync, &notes, &runtime, model, cleanup, &reporter).await);
        });
    }

    fn request_reporter(&self, session: SessionId) -> RequestReporter {
        RequestReporter {
            observer: self.inner.observer.clone(),
            session,
        }
    }

    pub async fn save_shared_notes(&self) -> std::result::Result<SyncOutcome, String> {
        let Some(sync) = &self.inner.notes_sync else {
            return Ok(SyncOutcome::Unchanged);
        };
        let latest = self
            .sessions()
            .into_iter()
            .filter_map(|session| Some((session.model_ref()?, session)))
            .max_by_key(|(_, session)| session.updated_at());
        let (model, id) = match latest {
            Some((model, session)) => (Some(model), session.id().clone()),
            None => {
                let runtime = self.inner.runtime.current();
                (
                    new_session_model(&runtime, None).ok().flatten(),
                    SessionId(uuid::Uuid::new_v4().to_string()),
                )
            }
        };
        let reporter = self.request_reporter(id);
        let mut outcome = SyncOutcome::Unchanged;
        let mut failed = None;
        for notes in self.inner.notes.all() {
            let result = shared_notes::sync(
                sync,
                &notes,
                &self.inner.runtime,
                model.clone(),
                None,
                &reporter,
            )
            .await;
            log_sync(&result);
            match result {
                Ok(SyncOutcome::Unchanged) => {}
                Ok(SyncOutcome::Saved) if outcome == SyncOutcome::Unchanged => {
                    outcome = SyncOutcome::Saved
                }
                Ok(SyncOutcome::Saved) => {}
                Ok(SyncOutcome::Refused) => outcome = SyncOutcome::Refused,
                Err(err) => {
                    failed.get_or_insert(format!("{}: {err}", notes.directory()));
                }
            }
        }
        failed.map_or(Ok(outcome), Err)
    }

    pub fn archived_sessions(&self) -> Vec<ArchivedSessionInfo> {
        let mut sessions: Vec<ArchivedSessionInfo> = self
            .sessions()
            .iter()
            .filter(|session| session.is_archived())
            .map(|session| {
                let info = session.info();
                ArchivedSessionInfo {
                    id: info.id,
                    title: info.title,
                    model: info.model,
                    created_at: info.created_at,
                    updated_at: session.updated_at(),
                    location: ArchivedLocation::Agent,
                }
            })
            .collect();
        sessions.sort_by(|a, b| (b.updated_at, &b.id).cmp(&(a.updated_at, &a.id)));
        sessions
    }

    pub async fn import_session(&self, mut stored: StoredSession) -> Result<SessionInfo> {
        let taken = self
            .inner
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(&stored.id);
        if taken {
            stored.id = SessionId(uuid::Uuid::new_v4().to_string());
        }
        stored.state.archived = false;
        let mut warning = None;
        let mut notice = None;
        let _guard = self.inner.worktrees.lock().await;
        if let (Some(directory), Some(origin)) = (&stored.state.directory, &stored.state.worktree) {
            match directories::restore_worktree(self.workspace_root(), directory, origin).await {
                Ok(restored) => {
                    stored.state.directory = Some(restored.path);
                    stored.state.worktree = None;
                    notice = restored.notice;
                }
                Err(err) => {
                    tracing::warn!(error = %err, "cannot make the worktree of a resumed session");
                    warning = Some(format!(
                        "cannot make the worktree {} again: {err}",
                        directory.display()
                    ));
                }
            }
        }
        if let Some(directory) = &stored.state.directory
            && (!directory.starts_with(self.workspace_root()) || !directory.is_dir())
        {
            stored.state.directory = None;
            stored.state.worktree = None;
        }
        if let Some(store) = &self.inner.store {
            store.save_session(&stored.id, stored.created_at, &stored.state);
            for event in &stored.events {
                store.append(&stored.id, event);
            }
            store.save_tasks(&stored.id, &stored.tasks);
        }
        let session = Session::restore(self.session_params(None), stored);
        self.insert(session.clone());
        self.inner.observer.session_created(session.id());
        if let Some(warning) = warning {
            session.warn(warning);
        }
        if let Some(notice) = notice {
            session.tell_worktree_notice(notice);
        }
        let info = session.info();
        self.notify(AgentNotice::SessionUpdated(Box::new(info.clone())));
        Ok(info)
    }

    pub fn rename_session(&self, id: &SessionId, title: Option<String>) -> Result<SessionInfo> {
        let session = self.session(id)?;
        session.set_title(title);
        let info = session.info();
        self.notify(AgentNotice::SessionUpdated(Box::new(info.clone())));
        Ok(info)
    }

    /// The directory whose notes the sessions in `directory`, absolute or
    /// relative to the workspace, share: a worktree shares the notes of its
    /// repository.
    pub fn notes_directory(&self, directory: Option<&str>) -> Result<String> {
        let root = self.workspace_root();
        let directory = directories::resolve(root, directory.unwrap_or_default())?;
        if !directory.exists()
            && let Some(session) = self.sessions().into_iter().find(|session| {
                session.worktree_origin().is_some() && session.directory() == directory
            })
        {
            return Ok(session.notes().directory().to_owned());
        }
        Ok(directories::notes_key(root, &directory))
    }

    pub fn notes(&self) -> String {
        self.inner
            .notes
            .get(&self.workspace_root().display().to_string())
            .text()
    }

    pub fn set_notes(&self, text: String) -> Result<()> {
        self.set_notes_in(None, text)
    }

    pub fn notes_in(&self, directory: Option<&str>) -> Result<String> {
        Ok(self
            .inner
            .notes
            .get(&self.notes_directory(directory)?)
            .text())
    }

    /// The notes with their version and size limit, for clients.
    pub fn notes_content(&self, directory: Option<&str>) -> Result<loom_proto::NotesContent> {
        Ok(self
            .inner
            .notes
            .get(&self.notes_directory(directory)?)
            .content())
    }

    /// Replaces the notes for the user, so a session's agent has to read
    /// them again before replacing all of them. Refused when the text is
    /// over `tools.notes.max_bytes`.
    pub fn set_notes_in(&self, directory: Option<&str>, text: String) -> Result<()> {
        let directory = self.notes_directory(directory)?;
        self.inner.notes.get(&directory).set(text, None).map(drop)
    }

    /// Like [`Agent::set_notes`], but fails with [`CoreError::NotesChanged`]
    /// unless the notes still have the `expected` version; returns the new
    /// version.
    pub fn write_notes(
        &self,
        directory: Option<&str>,
        text: String,
        expected: FileVersion,
    ) -> Result<FileVersion> {
        let directory = self.notes_directory(directory)?;
        self.inner.notes.get(&directory).set(text, Some(expected))
    }

    pub fn session(&self, id: &SessionId) -> Result<Session> {
        self.inner
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .cloned()
            .ok_or_else(|| CoreError::UnknownSession(id.0.clone()))
    }

    pub fn metrics(&self) -> &Arc<Metrics> {
        &self.inner.metrics
    }

    pub fn open_terminals(&self) -> u64 {
        self.terminals().count() as u64
    }

    pub fn telemetry_status(&self) -> loom_proto::TelemetryStatus {
        self.inner
            .telemetry
            .as_ref()
            .map_or(loom_proto::TelemetryStatus::Off, |report| report())
    }

    pub fn metrics_snapshot(&self) -> loom_proto::AgentMetrics {
        let sessions = self.sessions();
        let busy = sessions.iter().filter(|s| s.is_busy()).count();
        self.inner
            .metrics
            .snapshot(sessions.len() as u64, busy as u64)
    }

    pub fn list_sessions(&self) -> Vec<SessionInfo> {
        let mut sessions: Vec<SessionInfo> = self.sessions().iter().map(Session::info).collect();
        sessions.sort_by(|a, b| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)));
        sessions
    }

    fn sessions(&self) -> Vec<Session> {
        self.inner
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect()
    }

    pub async fn shutdown(&self) {
        self.notify(AgentNotice::ShuttingDown);
        self.inner.jobs.shutdown(JOBS_SHUTDOWN).await;
        let sessions = self.sessions();
        for session in &sessions {
            session.interrupt();
        }
        for session in &sessions {
            session.wait_idle().await;
        }
        self.flush().await;
    }

    pub async fn flush(&self) {
        if let Some(store) = &self.inner.store {
            store.flush().await;
        }
    }
}

/// A session's title for the heading of its notes in the agent's notes.
fn session_title(session: &crate::store::StoredSession) -> String {
    session
        .state
        .title
        .clone()
        .or_else(|| crate::session::title(&session.state.history))
        .unwrap_or_else(|| session.id.0.clone())
}

#[cfg(test)]
mod tests {
    use loom_llm::{InputContent, Message};

    use super::*;
    use crate::store::SessionState as StoredState;

    /// An agent on a store from before the agent's notes starts from the
    /// sessions' own notes, each under its session's title, and keeps its
    /// notes from then on.
    #[tokio::test]
    async fn the_notes_start_from_the_sessions_notes_once() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("ws");
        std::fs::create_dir_all(&workspace).unwrap();
        let workspace = workspace.canonicalize().unwrap();
        let dirs = Dirs {
            home: dir.path().to_path_buf(),
            config_home: dir.path().join("config"),
            data_home: dir.path().join("data"),
            state_home: dir.path().join("state"),
            runtime_dir: None,
        };
        let config = AgentConfig::default();
        let path = store_path(&data_dir(&config, &dirs), &workspace);
        {
            let (store, _) = EventStore::open(&path, &workspace).unwrap();
            let titled = StoredState {
                title: Some("Fix the parser".into()),
                ..StoredState::default()
            };
            let untitled = StoredState {
                history: vec![Message::User {
                    content: vec![InputContent::text("\nAdd a CLI flag\nplease")],
                }],
                ..StoredState::default()
            };
            let id = |name: &str| SessionId(name.into());
            store.save_session(&id("a"), 1, &titled);
            store.save_session(&id("b"), 2, &untitled);
            store.save_session(&id("c"), 3, &StoredState::default());
            store.save_notes(&id("a"), "- parser plan\n");
            store.save_notes(&id("b"), "- flag done");
            store.flush().await;
        }
        let open = || Agent::new(AgentOptions::new(&workspace, config.clone(), dirs.clone()));
        let agent = open().unwrap();
        assert_eq!(
            agent.notes(),
            "## Session: Fix the parser\n\n- parser plan\n\n## Session: Add a CLI flag\n\n- flag done\n"
        );
        agent.set_notes("mine".into()).unwrap();
        agent.flush().await;
        drop(agent);
        assert_eq!(open().unwrap().notes(), "mine");
    }

    #[test]
    fn detects_restart_only_changes() {
        let current = AgentConfig::default();
        let mut next = current.clone();
        next.policy.default = loom_config::PolicyAction::Allow;
        assert!(restart_required(&current, &next).is_empty());
        next.socket.dir = Some(PathBuf::from("/tmp/x"));
        next.lifecycle.default_workspace = Some(PathBuf::from("/tmp"));
        next.telemetry.enabled = true;
        assert_eq!(
            restart_required(&current, &next),
            ["socket", "lifecycle", "telemetry"]
        );
    }
}
