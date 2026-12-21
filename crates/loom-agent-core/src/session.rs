use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use futures::StreamExt;
use loom_llm::{
    AssistantMessage, CompletionChunk, CompletionRequest, Message, ModelCapabilities, ModelRef,
    ReasoningEffort, StopReason, ToolCall as LlmToolCall, ToolDefinition,
};
use loom_proto::{
    ContentPart, ContextWindow, Decision, Delivery, JobId, JobInfo, PendingMessage, SequencedEvent,
    SessionEvent, SessionId, SessionInfo, SessionState, Task, TaskChange, TasksContent, ToolCall,
    ToolResult, TurnOutcome,
};
use loom_tools::jobs::{
    JOB_NOTICE_PREFIX, JobScope, Jobs, NOTICE_LIMITS, job_notice, job_reminder, job_report,
    waits_for_job,
};
use loom_tools::{FileTracker, TasksAccess, ToolContext, ToolError, ToolSpec, Workspace};
use tokio::sync::{broadcast, mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::agent::AgentNotice;
use crate::compaction;
use crate::convert;
use crate::directories;
use crate::environment::Environment;
use crate::error::{CoreError, Result};
use crate::events::{EventHub, Subscription};
use crate::harmful;
use crate::instructions::{PromptInputs, SystemPrompt, build_system_prompt};
use crate::metrics::Metrics;
use crate::notes::{AgentNotes, NOTES_EDIT_TOOL, NOTES_READ_TOOL, NOTES_WRITE_TOOL, NotesBook};
use crate::notes_cleanup::CleanupInput;
use crate::observer::{RequestReport, RequestSource, RequestStatus, SessionObserver};
use crate::policy::{self, SessionPolicy};
use crate::runtime::{Runtime, RuntimeCell};
use crate::skills::{Catalog, SKILL_TOOL};
use crate::store::{
    EventStore, SessionState as StoredState, StoredSession, UsedModel, WorktreeOrigin, now_unix,
};
use crate::tasks::TaskList;
use loom_config::{CommentGuardMode, PolicyAction};

const CHARS_PER_TOKEN: usize = 4;
const OUTPUT_CHANNEL: usize = 64;
const CONTINUE_NOTE: &str =
    "The last turn stopped before it was complete. Continue the work from where it stopped.";
const CUT_OFF_ERROR: &str =
    "the response hit the output token limit before it was complete; send /continue to go on";
const CUT_OFF_CALL: &str = "not run: the response hit the output token limit, so the \
     arguments of this call can be incomplete. Make the response shorter: send smaller \
     calls, for example write a large file in several parts. The limit counts the reasoning \
     and the text of the response too.";
const WORKTREE_NOTICE_PREFIX: &str = "[Worktree made again]";

struct Turn {
    cancel: CancellationToken,
    task: Option<JoinHandle<()>>,
}

struct State {
    model: Option<ModelRef>,
    reasoning: ReasoningEffort,
    history: Vec<Message>,
    policy: SessionPolicy,
    turn: Option<Turn>,
    approvals: HashMap<String, oneshot::Sender<Decision>>,
    context_tokens: Option<u64>,
    archived: bool,
    title: Option<String>,
    last_used: Option<UsedModel>,
    /// The task list, saved apart from the rest of the state.
    tasks: TaskList,
    /// Messages sent while a turn ran, waiting to be delivered, in order.
    pending: Vec<PendingMessage>,
    /// The ID of the next waiting message.
    next_pending: u64,
    comment_guard: bool,
    job_notices: Vec<(JobId, String)>,
    wrote_notes: bool,
    directory: PathBuf,
    notes_directory: String,
    worktree: Option<WorktreeOrigin>,
}

/// What became of a message sent to a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sent {
    /// It started a turn.
    Started,
    /// It waits, with this ID, for the running turn.
    Pending(u64),
}

struct Core {
    id: SessionId,
    created_at: u64,
    updated_at: AtomicU64,
    store: Option<EventStore>,
    /// The notes of each directory, which the sessions in it share.
    notes: Arc<NotesBook>,
    metrics: Arc<Metrics>,
    hub: EventHub,
    state: Mutex<State>,
    runtime: RuntimeCell,
    /// The agent's workspace, and the same in the session's directory.
    root: Arc<Workspace>,
    workspace: Mutex<Arc<Workspace>>,
    files: Arc<FileTracker>,
    system_agents_md: PathBuf,
    repository_dirs: Arc<Vec<PathBuf>>,
    /// The directories of the skills that the last system prompt listed,
    /// which the read tool may read.
    skill_dirs: Mutex<Arc<Vec<PathBuf>>>,
    removed: CancellationToken,
    notices: Option<broadcast::Sender<AgentNotice>>,
    /// The environment of the commands the session runs.
    environment: Arc<Environment>,
    jobs: Jobs,
    steering: watch::Sender<bool>,
}

#[derive(Clone)]
pub struct Session {
    core: Arc<Core>,
}

pub(crate) struct SessionParams {
    pub runtime: RuntimeCell,
    pub workspace: Arc<Workspace>,
    pub system_agents_md: PathBuf,
    pub repository_dirs: Arc<Vec<PathBuf>>,
    pub model: Option<ModelRef>,
    pub store: Option<EventStore>,
    pub notes: Arc<NotesBook>,
    pub metrics: Arc<Metrics>,
    pub observer: Option<Arc<dyn SessionObserver>>,
    /// Where the session reports changes of its tasks.
    pub notices: Option<broadcast::Sender<AgentNotice>>,
    pub environment: Arc<Environment>,
    pub jobs: Jobs,
}

enum TurnError {
    Interrupted,
    Failed(String),
}

impl From<CoreError> for TurnError {
    fn from(err: CoreError) -> Self {
        Self::Failed(err.to_string())
    }
}

impl Core {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn workspace(&self) -> Arc<Workspace> {
        self.workspace
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn notes(&self) -> Arc<AgentNotes> {
        let directory = self.lock().notes_directory.clone();
        self.notes.get(&directory)
    }

    fn emit(&self, event: SessionEvent) {
        self.metrics.observe(&event);
        self.hub.emit(event);
    }

    fn persist_state(&self, state: &State) {
        self.updated_at.store(now_unix(), Ordering::Relaxed);
        let steering = state
            .pending
            .iter()
            .any(|message| message.delivery == Delivery::Steer);
        self.steering
            .send_if_modified(|waiting| std::mem::replace(waiting, steering) != steering);
        if let Some(store) = &self.store {
            store.save_session(
                &self.id,
                self.created_at,
                &StoredState {
                    model: state.model.as_ref().map(|m| m.to_string()),
                    reasoning: state.reasoning,
                    policy: state.policy.clone(),
                    history: state.history.clone(),
                    archived: state.archived,
                    title: state.title.clone(),
                    last_used: state.last_used.clone(),
                    pending: state.pending.clone(),
                    comment_guard: state.comment_guard,
                    wrote_notes: state.wrote_notes,
                    directory: Some(state.directory.clone()),
                    worktree: state.worktree.clone(),
                },
            );
        }
    }

    fn persist(&self) {
        let state = self.lock();
        self.persist_state(&state);
    }

    /// Tells clients when this request uses another model or effort than the
    /// session's last one did.
    fn note_model(&self, model: &ModelRef, reasoning: ReasoningEffort) {
        let used = UsedModel {
            model: model.to_string(),
            reasoning,
        };
        let previous = self.lock().last_used.replace(used.clone());
        if previous.is_some_and(|previous| previous != used) {
            self.emit(SessionEvent::ModelChanged {
                model: used.model,
                reasoning: convert::reasoning_to_proto(used.reasoning),
            });
        }
    }

    fn tasks_limit(&self) -> u32 {
        self.runtime.current().config.tools.tasks.max_items
    }

    /// Whether clients should hear of a change: not once the session is gone.
    fn notify(&self, notice: impl FnOnce() -> AgentNotice) {
        if let Some(notices) = &self.notices
            && !self.removed.is_cancelled()
        {
            let _ = notices.send(notice());
        }
    }

    /// Applies `changes` to the task list, all or none, during a turn too,
    /// and returns the new list.
    fn update_tasks(&self, changes: Vec<TaskChange>) -> Result<Vec<Task>> {
        let max = self.tasks_limit();
        let mut state = self.lock();
        let mut list = state.tasks.clone();
        list.apply(changes, max)?;
        if list != state.tasks {
            if let Some(store) = &self.store {
                store.save_tasks(&self.id, &list);
            }
            self.notify(|| AgentNotice::TasksChanged {
                session: self.id.clone(),
                tasks: list.tasks.clone(),
            });
            state.tasks = list;
        }
        Ok(state.tasks.tasks.clone())
    }

    /// Starts a turn with `content` as the user's message. The caller holds
    /// the lock and has checked that no turn runs.
    fn start_turn(self: &Arc<Self>, state: &mut State, content: Vec<ContentPart>) {
        self.deliver_jobs(state);
        state.history.push(Message::User {
            content: content.iter().map(convert::input_content).collect(),
        });
        self.persist_state(state);
        self.emit(SessionEvent::UserMessage { content });
        self.spawn_turn(state);
    }

    fn spawn_turn(self: &Arc<Self>, state: &mut State) {
        let cancel = CancellationToken::new();
        let task = tokio::spawn(run_turn(self.clone(), cancel.clone()));
        state.turn = Some(Turn {
            cancel,
            task: Some(task),
        });
    }

    fn deliver_jobs(&self, state: &mut State) -> bool {
        let reports: Vec<(JobInfo, String)> = std::mem::take(&mut state.job_notices)
            .into_iter()
            .filter_map(|(id, output)| self.jobs.claim(id).map(|job| (job, output)))
            .collect();
        if reports.is_empty() {
            return false;
        }
        let texts: Vec<String> = reports
            .iter()
            .map(|(job, output)| job_report(job, output))
            .collect();
        let running: Vec<JobId> = self
            .jobs
            .list(Some(&self.id))
            .into_iter()
            .filter(JobInfo::is_running)
            .map(|job| job.id)
            .collect();
        state.history.push(Message::User {
            content: vec![loom_llm::InputContent::text(job_notice(&texts, &running))],
        });
        for (job, output) in reports {
            self.emit(SessionEvent::JobFinished { job, output });
        }
        true
    }

    fn job_reminder(&self) -> Option<String> {
        let running: Vec<JobInfo> = self
            .jobs
            .list(Some(&self.id))
            .into_iter()
            .filter(JobInfo::is_running)
            .collect();
        if running.is_empty() {
            return None;
        }
        Some(job_reminder(&running))
    }

    fn can_run(&self) -> bool {
        let runtime = self.runtime.current();
        self.model()
            .is_ok_and(|model| runtime.providers.get(&model.provider).is_ok())
    }

    fn start_job_turn(self: &Arc<Self>) -> bool {
        if self.removed.is_cancelled() || !self.can_run() {
            return false;
        }
        let mut state = self.lock();
        if state.turn.is_some() || state.archived {
            return false;
        }
        if !self.deliver_jobs(&mut state) {
            return false;
        }
        self.persist_state(&state);
        self.spawn_turn(&mut state);
        true
    }

    /// Starts the next turn with the first waiting message, unless a turn
    /// runs or none waits. Tells whether it started one.
    fn start_next_pending(self: &Arc<Self>) -> bool {
        let mut state = self.lock();
        if state.turn.is_some() || state.pending.is_empty() {
            return false;
        }
        let message = state.pending.remove(0);
        self.emit(SessionEvent::PendingRemoved { id: message.id });
        self.start_turn(&mut state, message.content);
        true
    }

    /// Puts the waiting steering messages into the conversation, in order,
    /// and tells whether there were any. Called between the steps of a
    /// turn, where a user message may follow.
    fn deliver_steering(&self) -> bool {
        let mut state = self.lock();
        let jobs = self.deliver_jobs(&mut state);
        let (steering, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut state.pending)
            .into_iter()
            .partition(|message| message.delivery == Delivery::Steer);
        state.pending = rest;
        if steering.is_empty() {
            if jobs {
                self.persist_state(&state);
            }
            return jobs;
        }
        for message in &steering {
            state.history.push(Message::User {
                content: message.content.iter().map(convert::input_content).collect(),
            });
        }
        self.persist_state(&state);
        // Under the lock, like a prompt, so clients see them in order.
        for message in steering {
            self.emit(SessionEvent::PendingRemoved { id: message.id });
            self.emit(SessionEvent::UserMessage {
                content: message.content,
            });
        }
        true
    }

    fn model(&self) -> Result<ModelRef> {
        self.lock().model.clone().ok_or(CoreError::NoModel)
    }
}

impl Session {
    pub(crate) fn new(params: SessionParams, directory: PathBuf) -> Self {
        let id = SessionId(uuid::Uuid::new_v4().to_string());
        let observer = params.observer.clone();
        let runtime = params.runtime.current();
        let config = &runtime.config;
        let state = StoredState {
            reasoning: convert::reasoning_from_config(config.llm.default_reasoning_effort),
            policy: SessionPolicy {
                default: config.policy.default,
                rules: Vec::new(),
            },
            comment_guard: config.tools.comment_guard.mode != CommentGuardMode::Off,
            directory: Some(directory),
            ..StoredState::default()
        };
        let now = now_unix();
        let session = Self::build(params, id, now, now, state, Vec::new(), TaskList::default());
        session.core.persist();
        session.observe(observer);
        session
    }

    pub(crate) fn restore(params: SessionParams, stored: StoredSession) -> Self {
        let StoredSession {
            id,
            created_at,
            updated_at,
            mut state,
            events,
            tasks,
            ..
        } = stored;
        let model = state.model.as_deref().and_then(|m| ModelRef::parse(m).ok());
        let unfinished = turn_unfinished(&events);
        let repaired = repair_history(&mut state.history);
        if state.last_used.is_none() {
            // Saved before the agent kept this: the last response's model,
            // with the effort the session has now.
            state.last_used = last_response_model(&events).map(|model| UsedModel {
                model,
                reasoning: state.reasoning,
            });
        }
        let observer = params.observer.clone();
        let session = Self::build(params, id, created_at, updated_at, state, events, tasks);
        if let Some(model) = model {
            session.core.lock().model = Some(model);
        }
        if unfinished || repaired {
            session.core.emit(SessionEvent::Warning {
                message: "the agent stopped during this turn".into(),
            });
            session.core.emit(SessionEvent::TurnFinished {
                outcome: TurnOutcome::Interrupted,
            });
            session.core.emit(SessionEvent::StateChanged {
                state: SessionState::Idle,
            });
            session.core.persist();
        }
        session.observe(observer);
        session
    }

    /// Reports later events to `observer`; called once the session's stored
    /// history is in place, so replayed and repair events are not reported.
    fn observe(&self, observer: Option<Arc<dyn SessionObserver>>) {
        if let Some(observer) = observer {
            self.core.hub.observe(self.core.id.clone(), observer);
        }
    }

    fn build(
        params: SessionParams,
        id: SessionId,
        created_at: u64,
        updated_at: u64,
        state: StoredState,
        events: Vec<SequencedEvent>,
        tasks: TaskList,
    ) -> Self {
        let hub = EventHub::restore(params.store.clone().map(|s| (s, id.clone())), events);
        let steering = state
            .pending
            .iter()
            .any(|message| message.delivery == Delivery::Steer);
        let root = params.workspace;
        let directory = state
            .directory
            .clone()
            .unwrap_or_else(|| root.root().to_path_buf());
        let workspace = Arc::new(root.with_dir(&directory).unwrap_or_else(|err| {
            tracing::warn!(error = %err, directory = %directory.display(), "the working directory of a session is missing");
            (*root).clone()
        }));
        let notes_directory = match &state.worktree {
            Some(origin) if !directory.exists() => origin.repository.display().to_string(),
            _ => directories::notes_key(root.root(), &directory),
        };
        Self {
            core: Arc::new(Core {
                id,
                created_at,
                updated_at: AtomicU64::new(updated_at),
                store: params.store,
                notes: params.notes,
                metrics: params.metrics,
                hub,
                state: Mutex::new(State {
                    model: params.model,
                    reasoning: state.reasoning,
                    history: state.history,
                    policy: state.policy,
                    turn: None,
                    approvals: HashMap::new(),
                    context_tokens: None,
                    archived: state.archived,
                    title: state.title,
                    last_used: state.last_used,
                    tasks,
                    next_pending: state.pending.iter().map(|m| m.id + 1).max().unwrap_or(1),
                    pending: state.pending,
                    comment_guard: state.comment_guard,
                    job_notices: Vec::new(),
                    wrote_notes: state.wrote_notes,
                    directory,
                    notes_directory,
                    worktree: state.worktree,
                }),
                runtime: params.runtime,
                root,
                workspace: Mutex::new(workspace),
                files: Arc::new(FileTracker::default()),
                system_agents_md: params.system_agents_md,
                repository_dirs: params.repository_dirs,
                skill_dirs: Mutex::default(),
                removed: CancellationToken::new(),
                notices: params.notices,
                environment: params.environment,
                jobs: params.jobs,
                steering: watch::channel(steering).0,
            }),
        }
    }

    pub fn created_at(&self) -> u64 {
        self.core.created_at
    }

    pub fn updated_at(&self) -> u64 {
        self.core.updated_at.load(Ordering::Relaxed)
    }

    pub(crate) fn model_ref(&self) -> Option<ModelRef> {
        self.core.lock().model.clone()
    }

    pub fn is_empty(&self) -> bool {
        let state = self.core.lock();
        state.history.is_empty() && state.pending.is_empty()
    }

    pub fn id(&self) -> &SessionId {
        &self.core.id
    }

    pub fn info(&self) -> SessionInfo {
        let (model, reasoning, policy_default, comment_guard, title, archived, directory) = {
            let state = self.core.lock();
            (
                state.model.as_ref().map(|m| m.to_string()),
                state.reasoning,
                state.policy.default,
                state.comment_guard,
                state.title.clone().or_else(|| title(&state.history)),
                state.archived,
                state.directory.display().to_string(),
            )
        };
        SessionInfo {
            id: self.core.id.clone(),
            model,
            reasoning: convert::reasoning_to_proto(reasoning),
            policy_default: convert::policy_to_proto(policy_default),
            comment_guard,
            created_at: self.core.created_at,
            title,
            archived,
            state: self.core.hub.state(),
            last_seq: self.core.hub.last_seq(),
            directory,
        }
    }

    pub fn directory(&self) -> PathBuf {
        self.core.lock().directory.clone()
    }

    pub(crate) fn notes(&self) -> Arc<AgentNotes> {
        self.core.notes()
    }

    pub fn set_directory(&self, directory: &Path) -> Result<()> {
        let workspace = self
            .core
            .root
            .with_dir(directory)
            .map_err(|err| CoreError::BadDirectory(err.to_string()))?;
        let mut state = self.core.lock();
        if state.turn.is_some() {
            return Err(CoreError::Busy);
        }
        let notes_directory = directories::notes_key(self.core.root.root(), workspace.dir());
        if notes_directory != state.notes_directory {
            self.core
                .notes
                .get(&state.notes_directory)
                .unsee(&self.core.id);
        }
        state.directory = workspace.dir().to_path_buf();
        state.notes_directory = notes_directory;
        state.worktree = None;
        *self
            .core
            .workspace
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Arc::new(workspace);
        self.core.files.clear();
        self.core.persist_state(&state);
        Ok(())
    }

    pub(crate) fn worktree_origin(&self) -> Option<WorktreeOrigin> {
        self.core.lock().worktree.clone()
    }

    pub(crate) fn set_worktree_origin(&self, origin: WorktreeOrigin) {
        let mut state = self.core.lock();
        state.worktree = Some(origin);
        self.core.persist_state(&state);
    }

    pub(crate) fn warn(&self, message: String) {
        self.core.emit(SessionEvent::Warning { message });
    }

    pub(crate) fn tell_worktree_notice(&self, message: String) {
        let mut state = self.core.lock();
        state.history.push(Message::User {
            content: vec![loom_llm::InputContent::text(format!(
                "{WORKTREE_NOTICE_PREFIX} The user did not write this message. {message}"
            ))],
        });
        self.core.persist_state(&state);
        self.core.emit(SessionEvent::Warning { message });
    }

    pub fn subscribe(&self, since_seq: Option<u64>) -> Subscription {
        self.core.hub.subscribe(since_seq)
    }

    /// Like [`Session::subscribe`], with a new window bounded to the events of
    /// about the last `tail` conversation items; see [`EventHub::subscribe_tail`].
    pub fn subscribe_tail(&self, since_seq: Option<u64>, tail: Option<u32>) -> Subscription {
        self.core.hub.subscribe_tail(since_seq, tail)
    }

    /// The events of about `items` conversation items before `before_seq`.
    pub fn older_events(&self, before_seq: u64, items: u32) -> loom_proto::History {
        self.core.hub.history(before_seq, items)
    }

    /// The session's tasks, in order.
    pub fn tasks(&self) -> Vec<Task> {
        self.core.lock().tasks.tasks.clone()
    }

    /// The task list with its limit, for clients.
    pub fn tasks_content(&self) -> TasksContent {
        TasksContent {
            tasks: self.tasks(),
            max_tasks: self.core.tasks_limit(),
        }
    }

    /// Applies `changes` to the task list, all or none, and returns the new
    /// list. Fails when a change names a task that is gone, leaves a task
    /// without text, or would go over `tools.tasks.max_items`.
    pub fn update_tasks(&self, changes: Vec<TaskChange>) -> Result<TasksContent> {
        Ok(TasksContent {
            tasks: self.core.update_tasks(changes)?,
            max_tasks: self.core.tasks_limit(),
        })
    }

    pub fn history(&self) -> Vec<Message> {
        self.core.lock().history.clone()
    }

    pub fn set_model(&self, model: &str) -> Result<()> {
        let runtime = self.core.runtime.current();
        let model = runtime.parse_model(model)?;
        self.core.lock().model = Some(model);
        self.core.persist();
        Ok(())
    }

    pub fn set_reasoning(&self, effort: ReasoningEffort) {
        self.core.lock().reasoning = effort;
        self.core.persist();
    }

    pub fn set_policy_default(&self, default: PolicyAction) {
        self.core.lock().policy.default = default;
        self.core.persist();
    }

    pub fn set_comment_guard(&self, comment_guard: bool) {
        self.core.lock().comment_guard = comment_guard;
        self.core.persist();
    }

    pub(crate) fn mark_removed(&self) {
        self.core.removed.cancel();
        self.interrupt();
    }

    pub fn removed(&self) -> CancellationToken {
        self.core.removed.clone()
    }

    pub fn is_archived(&self) -> bool {
        self.core.lock().archived
    }

    pub fn set_archived(&self, archived: bool) {
        if archived {
            self.interrupt();
            self.stop_jobs();
        }
        self.core.lock().archived = archived;
        self.core.persist();
    }

    fn stop_jobs(&self) {
        self.core.jobs.stop_session(&self.core.id, false);
        self.core.lock().job_notices.clear();
    }

    pub fn running_jobs(&self) -> usize {
        self.core.jobs.running(&self.core.id)
    }

    pub(crate) fn job_ended(&self, job: &JobInfo) {
        let output = self.core.jobs.tail(job.id, NOTICE_LIMITS);
        {
            let mut state = self.core.lock();
            if state.archived || self.core.removed.is_cancelled() {
                return;
            }
            state.job_notices.push((job.id, output));
        }
        self.core.start_job_turn();
    }

    pub(crate) fn take_notes_cleanup(&self) -> Option<CleanupInput> {
        let mut state = self.core.lock();
        if !state.wrote_notes {
            return None;
        }
        let model = state.model.clone()?;
        state.wrote_notes = false;
        let input = CleanupInput {
            model,
            title: state.title.clone().or_else(|| title(&state.history)),
            tasks: state.tasks.tasks.clone(),
            history: state.history.clone(),
        };
        self.core.persist_state(&state);
        Some(input)
    }

    pub fn set_title(&self, title: Option<String>) {
        let title = title
            .map(|t| t.trim().chars().take(TITLE_CHARS).collect::<String>())
            .filter(|t| !t.is_empty());
        self.core.lock().title = title;
        self.core.persist();
    }

    pub fn is_busy(&self) -> bool {
        self.core.lock().turn.is_some()
    }

    /// Starts a turn with `content`; fails with [`CoreError::Busy`] while
    /// one runs.
    pub fn send_prompt(&self, content: Vec<ContentPart>) -> Result<()> {
        self.send_message(content, Delivery::Now).map(drop)
    }

    /// Sends the user's message: it starts a turn when none runs, and
    /// otherwise waits as `delivery` says; see [`Delivery`].
    pub fn send_message(&self, content: Vec<ContentPart>, delivery: Delivery) -> Result<Sent> {
        let empty = content.iter().all(|part| match part {
            ContentPart::Text { text } => text.trim().is_empty(),
            ContentPart::Image { .. } => false,
        });
        if empty {
            return Err(CoreError::EmptyPrompt);
        }
        let runtime = self.core.runtime.current();
        let model = self.core.model()?;
        runtime.providers.get(&model.provider)?;
        let directory = self.directory();
        if self.core.workspace().dir() != directory {
            let Ok(workspace) = self.core.root.with_dir(&directory) else {
                return Err(CoreError::DirectoryMissing(directory.display().to_string()));
            };
            *self
                .core
                .workspace
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Arc::new(workspace);
        }
        let mut state = self.core.lock();
        if state.turn.is_none() {
            self.core.start_turn(&mut state, content);
            return Ok(Sent::Started);
        }
        if delivery == Delivery::Now {
            return Err(CoreError::Busy);
        }
        let id = state.next_pending;
        state.next_pending += 1;
        let message = PendingMessage {
            id,
            content,
            delivery,
        };
        state.pending.push(message.clone());
        self.core.persist_state(&state);
        self.core.emit(SessionEvent::PendingAdded { message });
        Ok(Sent::Pending(id))
    }

    /// The messages waiting to be delivered, in order.
    pub fn pending(&self) -> Vec<PendingMessage> {
        self.core.lock().pending.clone()
    }

    /// Takes back a waiting message and returns it.
    pub fn cancel_pending(&self, id: u64) -> Result<PendingMessage> {
        let mut state = self.core.lock();
        let index = state
            .pending
            .iter()
            .position(|message| message.id == id)
            .ok_or(CoreError::UnknownPending(id))?;
        let message = state.pending.remove(index);
        self.core.persist_state(&state);
        self.core.emit(SessionEvent::PendingRemoved { id });
        Ok(message)
    }

    /// Compacts the context now, whatever its size. Like a turn it runs in the
    /// background, makes the session busy, and stops on `interrupt`. The
    /// `instructions` tell the summary what to focus on.
    pub fn compact(&self, instructions: Option<String>) -> Result<()> {
        let runtime = self.core.runtime.current();
        let model = self.core.model()?;
        runtime.providers.get(&model.provider)?;
        let mut state = self.core.lock();
        if state.turn.is_some() {
            return Err(CoreError::Busy);
        }
        if compaction::plan(&state.history) == compaction::Plan::Nothing {
            return Err(CoreError::NothingToCompact);
        }
        let cancel = CancellationToken::new();
        let task = tokio::spawn(run_compaction(
            self.core.clone(),
            cancel.clone(),
            instructions,
        ));
        state.turn = Some(Turn {
            cancel,
            task: Some(task),
        });
        Ok(())
    }

    pub fn continue_turn(&self) -> Result<()> {
        let runtime = self.core.runtime.current();
        let model = self.core.model()?;
        runtime.providers.get(&model.provider)?;
        let mut state = self.core.lock();
        if state.turn.is_some() {
            return Err(CoreError::Busy);
        }
        if state.history.is_empty() || !can_continue(&self.core.hub.events()) {
            return Err(CoreError::NothingToContinue);
        }
        if matches!(state.history.last(), Some(Message::Assistant(_))) {
            state.history.push(Message::User {
                content: vec![loom_llm::InputContent::text(CONTINUE_NOTE)],
            });
        }
        self.core.deliver_jobs(&mut state);
        self.core.persist_state(&state);
        self.core.emit(SessionEvent::TurnContinued);
        self.core.spawn_turn(&mut state);
        Ok(())
    }

    /// Starts the conversation over, as in a new session: forgets the history,
    /// the events, the context size, and the files read. Keeps the settings
    /// (model, reasoning effort, policy), the notes and tasks, and the title,
    /// which stays the first prompt's when the session was never renamed.
    pub fn clear(&self) -> Result<()> {
        let mut state = self.core.lock();
        if state.turn.is_some() {
            return Err(CoreError::Busy);
        }
        if state.title.is_none() {
            state.title = title(&state.history);
        }
        state.history.clear();
        state.context_tokens = None;
        state.last_used = None;
        state.job_notices.clear();
        self.core.jobs.stop_session(&self.core.id, false);
        self.core.notes.unsee(&self.core.id);
        self.core.files.clear();
        self.core.persist_state(&state);
        // Under the lock, like a prompt, so no prompt lands between the two.
        self.core.emit(SessionEvent::Cleared);
        // The waiting messages stay, so the new log tells of them again.
        for message in &state.pending {
            self.core.emit(SessionEvent::PendingAdded {
                message: message.clone(),
            });
        }
        Ok(())
    }

    /// Takes the conversation back to before the user message of event
    /// `seq`, and returns that message. The history and the events lose the
    /// message and all that came after it. The files, the tasks, the notes,
    /// and the settings stay. Messages that wait stay waiting.
    pub fn rewind(&self, seq: u64) -> Result<Vec<ContentPart>> {
        let mut state = self.core.lock();
        if state.turn.is_some() {
            return Err(CoreError::Busy);
        }
        let events = self.core.hub.events();
        let index = events
            .iter()
            .position(|e| e.seq == seq)
            .ok_or(CoreError::UnknownMessage(seq))?;
        let SessionEvent::UserMessage { content } = &events[index].event else {
            return Err(CoreError::UnknownMessage(seq));
        };
        let content = content.clone();
        let later = events[index + 1..]
            .iter()
            .filter(|e| matches!(e.event, SessionEvent::UserMessage { .. }))
            .count();
        // The user messages of the history are the last ones of the events:
        // a compaction replaces the ones before it with a summary.
        let users: Vec<usize> = state
            .history
            .iter()
            .enumerate()
            .filter(|(i, m)| {
                matches!(m, Message::User { .. })
                    && !(*i == 0 && compaction::is_summary(m))
                    && !is_agent_notice(m)
                    && !is_continue_note(m)
            })
            .map(|(i, _)| i)
            .collect();
        let cut = users
            .len()
            .checked_sub(later + 1)
            .map(|n| users[n])
            .ok_or(CoreError::MessageCompacted)?;
        let expected: Vec<_> = content.iter().map(convert::input_content).collect();
        if !matches!(&state.history[cut], Message::User { content } if *content == expected) {
            return Err(CoreError::HistoryMismatch);
        }
        if state.title.is_none() {
            state.title = title(&state.history);
        }
        state.history.truncate(cut);
        state.context_tokens = None;
        // What the session read may be in the messages it forgot.
        self.core.notes.unsee(&self.core.id);
        self.core.files.clear();
        self.core.persist_state(&state);
        // Under the lock, like a prompt, so no prompt lands between these.
        self.core.emit(SessionEvent::Rewound { seq });
        let logged = self.core.hub.logged_pending();
        for message in &logged {
            if !state.pending.iter().any(|m| m.id == message.id) {
                self.core
                    .emit(SessionEvent::PendingRemoved { id: message.id });
            }
        }
        for message in &state.pending {
            if !logged.contains(message) {
                self.core.emit(SessionEvent::PendingAdded {
                    message: message.clone(),
                });
            }
        }
        Ok(content)
    }

    /// A person saw the session: a completed session becomes idle.
    pub fn mark_seen(&self) {
        // Observers read the session, so the state changes outside its lock.
        let idle = self.core.lock().turn.is_none();
        if idle && self.core.hub.state() == SessionState::Completed {
            self.core.hub.set_state(SessionState::Idle);
        }
        self.core.hub.seen();
    }

    /// The system prompt and the tools that the session's next model call
    /// would send.
    pub async fn system_prompt(&self) -> loom_proto::SystemPrompt {
        let runtime = self.core.runtime.current();
        let (prompt, specs) = prompt_and_tools(&self.core, &runtime).await;
        loom_proto::SystemPrompt {
            text: prompt.text,
            warnings: prompt.warnings,
            tools: specs
                .into_iter()
                .map(|spec| loom_proto::ToolDefinition {
                    parameters: serde_json::to_string_pretty(&spec.parameters)
                        .unwrap_or_else(|_| spec.parameters.to_string()),
                    name: spec.name,
                    description: spec.description,
                })
                .collect(),
        }
    }

    pub fn interrupt(&self) -> bool {
        match &self.core.lock().turn {
            Some(turn) => {
                turn.cancel.cancel();
                true
            }
            None => false,
        }
    }

    pub fn resolve_approval(&self, call_id: &str, decision: Decision) -> Result<()> {
        let sender = self
            .core
            .lock()
            .approvals
            .remove(call_id)
            .ok_or_else(|| CoreError::UnknownApproval(call_id.to_owned()))?;
        sender
            .send(decision)
            .map_err(|_| CoreError::UnknownApproval(call_id.to_owned()))?;
        self.core.emit(SessionEvent::ApprovalResolved {
            call_id: call_id.to_owned(),
            decision,
        });
        Ok(())
    }

    pub async fn wait_idle(&self) {
        let task = self
            .core
            .lock()
            .turn
            .as_mut()
            .and_then(|turn| turn.task.take());
        if let Some(task) = task {
            let _ = task.await;
        }
        while self.is_busy() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }

    pub async fn shutdown(&self) {
        self.interrupt();
        self.wait_idle().await;
    }
}

async fn run_turn(core: Arc<Core>, cancel: CancellationToken) {
    let outcome = match turn_loop(&core, &cancel).await {
        Ok(()) => TurnOutcome::Completed,
        Err(TurnError::Interrupted) => TurnOutcome::Interrupted,
        Err(TurnError::Failed(message)) => {
            core.emit(SessionEvent::Error { message });
            TurnOutcome::Failed
        }
    };
    let mut state = core.lock();
    state.turn = None;
    state.approvals.clear();
    core.persist_state(&state);
    // Observers may read the session, so they must not run under its lock.
    drop(state);
    core.emit(SessionEvent::TurnFinished { outcome });
    // Waiting messages go on after a completed turn, and are held after an
    // interrupted or failed one.
    if outcome == TurnOutcome::Completed && core.start_next_pending() {
        return;
    }
    if outcome == TurnOutcome::Completed && core.start_job_turn() {
        return;
    }
    if core.lock().turn.is_none() {
        core.hub.set_state(if outcome == TurnOutcome::Completed {
            SessionState::Completed
        } else {
            SessionState::Idle
        });
    }
}

async fn run_compaction(core: Arc<Core>, cancel: CancellationToken, instructions: Option<String>) {
    let result = async {
        let runtime = core.runtime.current();
        let model = core.model()?;
        let provider = runtime
            .providers
            .get(&model.provider)
            .map_err(CoreError::from)?;
        let capabilities = runtime
            .models
            .capabilities(provider.as_ref(), &model.model)
            .await;
        compact(
            &core,
            &model,
            &capabilities,
            provider.as_ref(),
            &cancel,
            instructions.as_deref(),
        )
        .await
    }
    .await;
    match &result {
        Ok(()) => {}
        Err(TurnError::Interrupted) => core.emit(SessionEvent::Warning {
            message: "compaction was interrupted".into(),
        }),
        Err(TurnError::Failed(message)) => core.emit(SessionEvent::Warning {
            message: format!("could not compact the context: {message}"),
        }),
    }
    let completed = result.is_ok();
    let mut state = core.lock();
    state.turn = None;
    core.persist_state(&state);
    drop(state);
    if completed && core.start_next_pending() {
        return;
    }
    if completed && core.start_job_turn() {
        return;
    }
    if core.lock().turn.is_none() {
        core.hub.set_state(SessionState::Idle);
    }
}

/// The system prompt and the tools of a model call with `runtime`.
async fn prompt_and_tools(core: &Core, runtime: &Runtime) -> (SystemPrompt, Vec<ToolSpec>) {
    let mut specs = runtime.tools.available_specs().await;
    let workspace = core.workspace();
    let repositories: Arc<Vec<PathBuf>> = Arc::new(
        core.repository_dirs
            .iter()
            .filter(|dir| dir.starts_with(workspace.dir()))
            .cloned()
            .collect(),
    );
    let catalog = if runtime.skills.enabled() {
        let sources = runtime.skills.clone();
        let directory = workspace.dir().to_path_buf();
        let repositories = repositories.clone();
        tokio::task::spawn_blocking(move || {
            sources.discover_with(&directory, repositories.as_slice())
        })
        .await
        .unwrap_or_default()
    } else {
        Catalog::default()
    };
    *core.skill_dirs.lock().unwrap_or_else(|e| e.into_inner()) = Arc::new(catalog.dirs());
    // Without skills, the skill tool has nothing to load.
    if catalog.skills.is_empty() {
        specs.retain(|spec| spec.name != SKILL_TOOL);
    }
    let environment = core.environment.snapshot(&runtime.config.environment);
    let git_branch = crate::git::branch(workspace.dir()).await;
    let prompt = build_system_prompt(&PromptInputs {
        system_agents_md: &core.system_agents_md,
        workspace_root: workspace.root(),
        working_dir: workspace.dir(),
        git_branch: git_branch.as_deref(),
        repository_dirs: repositories.as_slice(),
        max_bytes: runtime.config.instructions.max_bytes.as_usize(),
        tools: &specs,
        skills: Some(&catalog),
        environment: Some(&environment),
        parallel_calls: runtime.config.tools.parallel_calls,
    })
    .await;
    (prompt, specs)
}

async fn turn_loop(core: &Arc<Core>, cancel: &CancellationToken) -> Result<(), TurnError> {
    let mut rounds: u32 = 0;
    loop {
        if cancel.is_cancelled() {
            return Err(TurnError::Interrupted);
        }
        let runtime = core.runtime.current();
        // Read every round, so that a config reload applies to a long turn.
        let max_rounds = runtime.config.limits.max_rounds_per_turn;
        if max_rounds != 0 && rounds >= max_rounds {
            return Err(TurnError::Failed(format!(
                "stopped after {rounds} model calls in one turn \
                 (limits.max_rounds_per_turn); send a message to go on"
            )));
        }
        let first = rounds == 0;
        rounds += 1;
        let model = core.model()?;
        let provider = runtime
            .providers
            .get(&model.provider)
            .map_err(CoreError::from)?;
        let (prompt, specs) = prompt_and_tools(core, &runtime).await;
        if first {
            for message in prompt.warnings {
                core.emit(SessionEvent::Warning { message });
            }
        }
        let capabilities = runtime
            .models
            .capabilities(provider.as_ref(), &model.model)
            .await;
        maybe_compact(
            core,
            &runtime,
            &model,
            &capabilities,
            provider.as_ref(),
            cancel,
        )
        .await?;
        let window = ContextWindow {
            model: model.to_string(),
            tokens: window_tokens(&runtime.config.context, &capabilities),
        };
        if core.hub.logged_context_window().as_ref() != Some(&window) {
            core.emit(SessionEvent::ContextWindow { window });
        }
        let (messages, reasoning) = {
            let state = core.lock();
            (state.history.clone(), state.reasoning)
        };
        core.note_model(&model, reasoning);
        let request = CompletionRequest {
            model: model.model.clone(),
            system: Some(prompt.text),
            messages,
            tools: specs
                .into_iter()
                .map(|spec| ToolDefinition {
                    name: spec.name,
                    description: spec.description,
                    parameters: spec.parameters,
                })
                .collect(),
            reasoning: Some(reasoning),
            max_output_tokens: None,
            session_id: Some(core.id.0.clone()),
            capabilities,
            trace: Default::default(),
        };
        // Until the first output, the model counts as thinking; the stream
        // then tells reasoning from the answer.
        core.hub.set_state(SessionState::Thinking);
        let mut meter = RequestMeter::new(&model, RequestSource::Main, &request);
        let result = tokio::select! {
            result = stream_response(core, provider.as_ref(), request, &mut meter) => Some(result),
            _ = cancel.cancelled() => None,
        };
        let message = match result {
            Some(Ok(message)) => message,
            Some(Err(err)) => {
                if let TurnError::Failed(error) = &err {
                    meter.failed(core, error.clone());
                }
                return Err(err);
            }
            None => {
                meter.cancelled(core);
                return Err(TurnError::Interrupted);
            }
        };
        core.emit(SessionEvent::AssistantMessage {
            text: message.text(),
            reasoning: convert::reasoning_summary(&message),
            model: model.to_string(),
        });
        core.emit(SessionEvent::Usage {
            usage: convert::usage(&message.usage),
        });
        meter.completed(core, &message.usage);
        let cut_off = message.stop_reason == StopReason::Length;
        let calls: Vec<LlmToolCall> = message.tool_calls().cloned().collect();
        {
            let mut state = core.lock();
            let usage = &message.usage;
            state.context_tokens = Some(usage.context_tokens()).filter(|&tokens| tokens > 0);
            state.history.push(Message::Assistant(message));
        }
        core.persist();
        if cut_off {
            for call in &calls {
                let result = skip_tool_call(core, call, CUT_OFF_CALL);
                core.lock().history.push(Message::ToolResult {
                    call_id: call.call_id.clone(),
                    tool_name: call.name.clone(),
                    content: vec![loom_llm::InputContent::text(result.content)],
                    is_error: true,
                });
            }
            core.persist();
            return Err(TurnError::Failed(CUT_OFF_ERROR.into()));
        }
        if calls.is_empty() {
            // A steering message sent during the answer goes on the turn.
            if core.deliver_steering() {
                continue;
            }
            return Ok(());
        }
        let max_chars = runtime.config.context.max_tool_output_tokens as usize * CHARS_PER_TOKEN;
        let states = CallStates::new(core, calls.len());
        let outcomes =
            if runtime.config.tools.parallel_calls {
                futures::future::join_all(calls.iter().enumerate().map(|(index, call)| {
                    run_tool_call(core, &runtime, call, cancel, &states, index)
                }))
                .await
            } else {
                let mut outcomes = Vec::with_capacity(calls.len());
                let mut interrupted = false;
                for (index, call) in calls.iter().enumerate() {
                    if interrupted {
                        outcomes.push((
                            convert::error_result("not run: the turn was interrupted"),
                            Vec::new(),
                            true,
                        ));
                        continue;
                    }
                    let outcome = run_tool_call(core, &runtime, call, cancel, &states, index).await;
                    interrupted = outcome.2 || cancel.is_cancelled();
                    outcomes.push(outcome);
                }
                outcomes
            };
        let interrupted =
            cancel.is_cancelled() || outcomes.iter().any(|(_, _, cancelled)| *cancelled);
        let mut state = core.lock();
        for (call, (result, images, _)) in calls.iter().zip(outcomes) {
            // The notes are capped by their own limit, and a cut-off read
            // would lose their end if the agent wrote the notes back.
            let content = if call.name == NOTES_READ_TOOL {
                result.content
            } else {
                convert::cap_chars(&result.content, max_chars.max(1))
            };
            if !result.is_error && (call.name == NOTES_EDIT_TOOL || call.name == NOTES_WRITE_TOOL) {
                state.wrote_notes = true;
            }
            let mut content = vec![loom_llm::InputContent::text(content)];
            content.extend(images);
            state.history.push(Message::ToolResult {
                call_id: call.call_id.clone(),
                tool_name: call.name.clone(),
                content,
                is_error: result.is_error,
            });
        }
        drop(state);
        core.persist();
        if interrupted {
            return Err(TurnError::Interrupted);
        }
        core.deliver_steering();
    }
}

async fn maybe_compact(
    core: &Arc<Core>,
    runtime: &Runtime,
    model: &ModelRef,
    capabilities: &ModelCapabilities,
    provider: &dyn loom_llm::LlmProvider,
    cancel: &CancellationToken,
) -> Result<(), TurnError> {
    let context = &runtime.config.context;
    let window = window_tokens(context, capabilities);
    let limit = window as f64 * context.compaction_threshold;
    let used = {
        let state = core.lock();
        state
            .context_tokens
            .unwrap_or_else(|| compaction::estimate_tokens(&state.history))
    };
    if (used as f64) < limit {
        return Ok(());
    }
    compact(core, model, capabilities, provider, cancel, None).await
}

/// The context window to compact against: the configured one, else the one
/// the provider reports for the model, else a default.
fn window_tokens(context: &loom_config::ContextConfig, capabilities: &ModelCapabilities) -> u64 {
    context
        .window_tokens
        .or(capabilities.context_window)
        .unwrap_or(loom_config::DEFAULT_WINDOW_TOKENS)
}

/// Summarizes the earlier turns, or trims old tool output when there is nothing
/// to summarize. A failed summary is reported as a warning.
async fn compact(
    core: &Arc<Core>,
    model: &ModelRef,
    capabilities: &ModelCapabilities,
    provider: &dyn loom_llm::LlmProvider,
    cancel: &CancellationToken,
    focus: Option<&str>,
) -> Result<(), TurnError> {
    let history = core.lock().history.clone();
    match compaction::plan(&history) {
        compaction::Plan::Nothing => Ok(()),
        compaction::Plan::Elide => {
            let removed = {
                let mut state = core.lock();
                let removed = compaction::elide_tool_results(&mut state.history);
                state.context_tokens = None;
                // The notes' text may have been in the removed results.
                core.notes.unsee(&core.id);
                core.persist_state(&state);
                removed
            };
            core.emit(SessionEvent::ContextCompacted {
                removed_messages: removed as u32,
                summarized: false,
            });
            Ok(())
        }
        compaction::Plan::Summarize { split } => {
            core.hub.set_state(SessionState::Responding);
            let mut request = compaction::summary_request(&model.model, &history[..split], focus);
            request.capabilities = capabilities.clone();
            let mut meter = RequestMeter::new(model, RequestSource::Compact, &request);
            let summary = tokio::select! {
                result = collect_metered(provider, request, &mut meter) => Some(result),
                _ = cancel.cancelled() => None,
            };
            let Some(summary) = summary else {
                meter.cancelled(core);
                return Err(TurnError::Interrupted);
            };
            match &summary {
                Ok(message) => meter.completed(core, &message.usage),
                Err(err) => {
                    meter.note_error(err);
                    meter.failed(core, err.to_string());
                }
            }
            match summary {
                Ok(message) if !message.text().trim().is_empty() => {
                    {
                        let mut state = core.lock();
                        if state.history.len() >= split {
                            let mut summary = message.text().trim().to_owned();
                            if let Some(reminder) = core.job_reminder() {
                                summary.push_str("\n\n");
                                summary.push_str(&reminder);
                            }
                            compaction::apply_summary(&mut state.history, split, &summary);
                        }
                        state.context_tokens = None;
                        core.notes.unsee(&core.id);
                        core.persist_state(&state);
                    }
                    core.emit(SessionEvent::ContextCompacted {
                        removed_messages: split as u32,
                        summarized: true,
                    });
                }
                Ok(_) => core.emit(SessionEvent::Warning {
                    message: "could not compact the context: the summary was empty".into(),
                }),
                Err(err) => core.emit(SessionEvent::Warning {
                    message: format!("could not compact the context: {err}"),
                }),
            }
            Ok(())
        }
    }
}

struct RequestMeter {
    model: String,
    source: RequestSource,
    trace: loom_llm::RequestTrace,
    started: Instant,
    first_chunk: Option<Duration>,
    usage: Option<loom_llm::Usage>,
    output_chars: u64,
    status_code: Option<u16>,
}

impl RequestMeter {
    fn new(model: &ModelRef, source: RequestSource, request: &CompletionRequest) -> Self {
        Self {
            model: model.to_string(),
            source,
            trace: request.trace.clone(),
            started: Instant::now(),
            first_chunk: None,
            usage: None,
            output_chars: 0,
            status_code: None,
        }
    }

    fn chunk(&mut self, chunk: &CompletionChunk) {
        if self.first_chunk.is_none() {
            self.first_chunk = Some(self.started.elapsed());
        }
        match chunk {
            CompletionChunk::Usage(usage) => self.usage = Some(*usage),
            CompletionChunk::TextDelta { delta, .. }
            | CompletionChunk::ReasoningDelta { delta, .. }
            | CompletionChunk::ToolCallDelta { delta, .. } => {
                self.output_chars += delta.chars().count() as u64;
            }
            _ => {}
        }
    }

    fn note_error(&mut self, error: &loom_llm::LlmError) {
        if let loom_llm::LlmError::Api { status, .. } = error {
            self.status_code = Some(*status);
        }
    }

    fn completed(&self, core: &Core, usage: &loom_llm::Usage) {
        self.report(core, RequestStatus::Completed, Some(usage));
    }

    fn cancelled(&self, core: &Core) {
        self.report(core, RequestStatus::Cancelled, None);
    }

    fn failed(&self, core: &Core, error: String) {
        self.report(
            core,
            RequestStatus::Failed {
                error,
                status_code: self.status_code,
            },
            None,
        );
    }

    fn report(&self, core: &Core, status: RequestStatus, usage: Option<&loom_llm::Usage>) {
        let usage = match usage {
            Some(usage) => convert::usage(usage),
            None => {
                let mut usage = convert::usage(&self.usage.unwrap_or_default());
                usage.output = usage.output.max(self.output_chars.div_ceil(4));
                usage.total = usage.context_tokens();
                usage
            }
        };
        core.hub.report_request(&RequestReport {
            model: self.model.clone(),
            source: self.source,
            status,
            usage,
            duration: self.started.elapsed(),
            first_chunk: self.first_chunk,
            trace: self.trace.get(),
        });
    }
}

async fn collect_metered(
    provider: &dyn loom_llm::LlmProvider,
    request: CompletionRequest,
    meter: &mut RequestMeter,
) -> loom_llm::Result<AssistantMessage> {
    let mut stream = provider.stream(request).await?;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        meter.chunk(&chunk);
        if let CompletionChunk::Done(message) = chunk {
            return Ok(message);
        }
    }
    loom_llm::collect(stream).await
}

async fn stream_response(
    core: &Core,
    provider: &dyn loom_llm::LlmProvider,
    request: CompletionRequest,
    meter: &mut RequestMeter,
) -> Result<AssistantMessage, TurnError> {
    let failed = |error: loom_llm::LlmError, meter: &mut RequestMeter| {
        meter.note_error(&error);
        TurnError::Failed(error.to_string())
    };
    let mut stream = match provider.stream(request).await {
        Ok(stream) => stream,
        Err(error) => return Err(failed(error, meter)),
    };
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|error| failed(error, meter))?;
        meter.chunk(&chunk);
        match chunk {
            CompletionChunk::ReasoningStart { .. } => core.hub.set_state(SessionState::Thinking),
            CompletionChunk::TextDelta { delta, .. } => {
                core.hub.set_state(SessionState::Responding);
                core.emit(SessionEvent::AssistantDelta { text: delta })
            }
            CompletionChunk::ReasoningDelta { delta, .. } => {
                core.hub.set_state(SessionState::Thinking);
                core.emit(SessionEvent::ReasoningDelta { text: delta })
            }
            CompletionChunk::TextStart { .. }
            | CompletionChunk::ToolCallStart { .. }
            | CompletionChunk::ToolCallDelta { .. } => core.hub.set_state(SessionState::Responding),
            CompletionChunk::Done(message) => return Ok(message),
            _ => {}
        }
    }
    Err(TurnError::Failed(
        "the model stream ended without a final message".into(),
    ))
}

fn skip_tool_call(core: &Core, call: &LlmToolCall, reason: &str) -> ToolResult {
    core.emit(SessionEvent::ToolCallRequested {
        call: ToolCall {
            call_id: call.call_id.clone(),
            name: call.name.clone(),
            arguments: match &call.arguments {
                serde_json::Value::String(raw) => raw.clone(),
                other => other.to_string(),
            },
            risk: None,
        },
    });
    let result = convert::error_result(reason);
    core.emit(SessionEvent::ToolCallFinished {
        call_id: call.call_id.clone(),
        result: result.clone(),
    });
    result
}

struct CallStates<'a> {
    core: &'a Core,
    states: Mutex<Vec<Option<SessionState>>>,
}

impl<'a> CallStates<'a> {
    fn new(core: &'a Core, calls: usize) -> Self {
        Self {
            core,
            states: Mutex::new(vec![None; calls]),
        }
    }

    fn set(&self, index: usize, state: Option<SessionState>) {
        let mut states = self.states.lock().unwrap_or_else(|e| e.into_inner());
        states[index] = state;
        let shown = [
            SessionState::WaitingApproval,
            SessionState::RunningTool,
            SessionState::WaitingForJob,
        ]
        .into_iter()
        .find(|shown| states.contains(&Some(*shown)));
        if let Some(shown) = shown {
            self.core.hub.set_state(shown);
        }
    }
}

async fn run_tool_call(
    core: &Arc<Core>,
    runtime: &Runtime,
    call: &LlmToolCall,
    cancel: &CancellationToken,
    states: &CallStates<'_>,
    index: usize,
) -> (ToolResult, Vec<loom_llm::InputContent>, bool) {
    let environment = core.environment.snapshot(&runtime.config.environment);
    let redactor = environment.command.redactor.clone();
    let tool = runtime.tools.get(&call.name).cloned();
    let risk = tool
        .as_ref()
        .map(|t| convert::risk(t.risk(&call.arguments)));
    let call_id = call.call_id.clone();
    core.emit(SessionEvent::ToolCallRequested {
        call: ToolCall {
            call_id: call_id.clone(),
            name: call.name.clone(),
            arguments: match &call.arguments {
                serde_json::Value::String(raw) => raw.clone(),
                other => other.to_string(),
            },
            risk,
        },
    });
    let finish_with_images = |result: ToolResult, images, cancelled: bool| {
        let result = convert::redact_result(&redactor, result);
        states.set(index, None);
        core.emit(SessionEvent::ToolCallFinished {
            call_id: call_id.clone(),
            result: result.clone(),
        });
        (result, images, cancelled)
    };
    let finish =
        |result: ToolResult, cancelled: bool| finish_with_images(result, Vec::new(), cancelled);
    let Some(tool) = tool else {
        return finish(
            convert::error_result(format!("unknown tool: {}", call.name)),
            false,
        );
    };
    if !call.arguments.is_object() {
        let message = match &call.arguments {
            // A provider passes arguments it could not parse as the raw text.
            serde_json::Value::String(raw) => {
                match serde_json::from_str::<serde_json::Value>(raw) {
                    Err(err) => format!(
                        "not run: the tool arguments are not valid JSON ({err}); \
                         check the escaping in strings and send the call again"
                    ),
                    Ok(_) => format!("tool arguments must be a JSON object, got: {raw}"),
                }
            }
            other => format!("tool arguments must be a JSON object, got: {other}"),
        };
        return finish(convert::error_result(message), false);
    }
    // Refused before asking for an approval it could not use.
    if let Some(reason) = tool.blocked().await {
        return finish(
            convert::error_result(format!("{} is unavailable: {reason}", call.name)),
            false,
        );
    }

    let mut verdict = {
        let state = core.lock();
        policy::evaluate(
            &runtime.config.policy,
            &state.policy,
            &call.name,
            &call.arguments,
        )
    };
    if matches!(verdict.action, PolicyAction::Allow | PolicyAction::Ask) {
        let config = runtime.config.policy.harmful.clone();
        let skill_dirs = core
            .skill_dirs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let workspace = core.workspace();
        let env = environment.command.clone();
        let (name, args) = (call.name.clone(), call.arguments.clone());
        let checked = tokio::task::spawn_blocking(move || {
            harmful::check(&config, &skill_dirs, workspace, &env, &name, &args)
        })
        .await
        .unwrap_or_else(|err| Err(format!("the check failed: {err}")));
        if let Err(reason) = checked {
            verdict = policy::Verdict {
                action: PolicyAction::Ask,
                reason: format!("{} ({reason})", harmful::POSSIBLY_HARMFUL),
            };
        }
    }
    match verdict.action {
        PolicyAction::Deny => {
            return finish(
                convert::error_result(format!("{} ({})", policy::DENIED_BY_POLICY, verdict.reason)),
                false,
            );
        }
        PolicyAction::Ask => {
            let (tx, rx) = oneshot::channel();
            core.lock().approvals.insert(call_id.clone(), tx);
            states.set(index, Some(SessionState::WaitingApproval));
            core.emit(SessionEvent::ApprovalRequired {
                call_id: call_id.clone(),
                reason: verdict.reason,
            });
            let decision = tokio::select! {
                decision = rx => decision.unwrap_or(Decision::Deny),
                _ = cancel.cancelled() => {
                    core.lock().approvals.remove(&call_id);
                    return finish(convert::error_result("cancelled before approval"), true);
                }
            };
            match decision {
                Decision::Deny => {
                    return finish(
                        convert::error_result("the user denied this tool call"),
                        false,
                    );
                }
                Decision::AllowForSession => {
                    let mut state = core.lock();
                    state.policy.allow_for_session(&call.name, &call.arguments);
                    core.persist_state(&state);
                }
                Decision::Allow => {}
            }
        }
        PolicyAction::Allow | PolicyAction::AllowHarmful => {}
    }

    core.emit(SessionEvent::ToolCallStarted {
        call_id: call_id.clone(),
    });
    states.set(
        index,
        Some(if waits_for_job(&call.name, &call.arguments) {
            SessionState::WaitingForJob
        } else {
            SessionState::RunningTool
        }),
    );
    let (output_tx, mut output_rx) = mpsc::channel(OUTPUT_CHANNEL);
    let comment_guard = core.lock().comment_guard;
    let ctx = ToolContext::new(core.workspace())
        .with_comment_guard(Some(comment_guard))
        .with_notes(core.notes().access(core.id.clone()))
        .with_tasks(Arc::new(SessionTasks(core.clone())))
        .with_files(core.files.clone())
        .with_env(environment.command.clone())
        .with_jobs(
            JobScope::new(core.jobs.clone(), core.id.clone())
                .with_steering(core.steering.subscribe()),
        )
        .with_cancel(cancel.child_token())
        .with_output(output_tx);
    let args = call.arguments.clone();
    let run = async move {
        let result = tool.call(&ctx, args).await;
        drop(ctx);
        result
    };
    let forward = async {
        while let Some(chunk) = output_rx.recv().await {
            core.emit(SessionEvent::ToolOutput {
                call_id: call_id.clone(),
                chunk: convert::output_chunk(chunk),
            });
        }
    };
    let (result, ()) = tokio::join!(run, forward);
    match result {
        Ok(mut output) => {
            let cancelled = matches!(
                output.details,
                loom_tools::ToolDetails::Shell {
                    cancelled: true,
                    ..
                }
            );
            let images = output.images.drain(..).map(convert::tool_image).collect();
            finish_with_images(convert::tool_result(output), images, cancelled)
        }
        Err(ToolError::Cancelled) => finish(
            convert::error_result("the tool call was cancelled by the user"),
            true,
        ),
        Err(err) => finish(convert::error_result(err.to_string()), false),
    }
}

/// A session's task list as the tasks tools see it.
struct SessionTasks(Arc<Core>);

impl std::fmt::Debug for SessionTasks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("SessionTasks").field(&self.0.id).finish()
    }
}

impl TasksAccess for SessionTasks {
    fn read(&self) -> Vec<Task> {
        self.0.lock().tasks.tasks.clone()
    }

    fn update(&self, changes: Vec<TaskChange>) -> loom_tools::Result<Vec<Task>> {
        self.0
            .update_tasks(changes)
            .map_err(|err| ToolError::failed(err.to_string()))
    }
}

const TITLE_CHARS: usize = 80;

pub(crate) fn title(history: &[Message]) -> Option<String> {
    history.iter().find_map(|message| match message {
        Message::User { content } if !is_agent_notice(message) && !is_continue_note(message) => {
            content.iter().find_map(|part| match part {
                loom_llm::InputContent::Text { text } => {
                    let line = text.lines().map(str::trim).find(|l| !l.is_empty())?;
                    Some(line.chars().take(TITLE_CHARS).collect())
                }
                _ => None,
            })
        }
        _ => None,
    })
}

fn is_agent_notice(message: &Message) -> bool {
    match message {
        Message::User { content } => content.iter().any(|part| match part {
            loom_llm::InputContent::Text { text } => {
                text.starts_with(JOB_NOTICE_PREFIX) || text.starts_with(WORKTREE_NOTICE_PREFIX)
            }
            _ => false,
        }),
        _ => false,
    }
}

fn is_continue_note(message: &Message) -> bool {
    match message {
        Message::User { content } => content.iter().any(|part| match part {
            loom_llm::InputContent::Text { text } => text == CONTINUE_NOTE,
            _ => false,
        }),
        _ => false,
    }
}

fn can_continue(events: &[SequencedEvent]) -> bool {
    for event in events.iter().rev() {
        match &event.event {
            SessionEvent::TurnFinished { outcome } => return *outcome != TurnOutcome::Completed,
            SessionEvent::UserMessage { .. }
            | SessionEvent::JobFinished { .. }
            | SessionEvent::TurnContinued
            | SessionEvent::Cleared
            | SessionEvent::Rewound { .. } => return false,
            _ => {}
        }
    }
    false
}

fn turn_unfinished(events: &[SequencedEvent]) -> bool {
    let last_user = events.iter().rposition(|e| {
        matches!(
            e.event,
            SessionEvent::UserMessage { .. }
                | SessionEvent::JobFinished { .. }
                | SessionEvent::TurnContinued
        )
    });
    let last_finish = events
        .iter()
        .rposition(|e| matches!(e.event, SessionEvent::TurnFinished { .. }));
    match (last_user, last_finish) {
        (Some(user), Some(finish)) => user > finish,
        (Some(_), None) => true,
        _ => false,
    }
}

/// The model of the last response in `events`.
fn last_response_model(events: &[SequencedEvent]) -> Option<String> {
    events.iter().rev().find_map(|e| match &e.event {
        SessionEvent::AssistantMessage { model, .. } => Some(model.clone()),
        _ => None,
    })
}

fn repair_history(history: &mut Vec<Message>) -> bool {
    let Some(index) = history
        .iter()
        .rposition(|m| matches!(m, Message::Assistant(_)))
    else {
        return false;
    };
    let Message::Assistant(message) = &history[index] else {
        return false;
    };
    let answered: std::collections::HashSet<String> = history[index + 1..]
        .iter()
        .filter_map(|m| match m {
            Message::ToolResult { call_id, .. } => Some(call_id.clone()),
            _ => None,
        })
        .collect();
    let missing: Vec<(String, String)> = message
        .tool_calls()
        .filter(|c| !answered.contains(&c.call_id))
        .map(|c| (c.call_id.clone(), c.name.clone()))
        .collect();
    let repaired = !missing.is_empty();
    for (call_id, tool_name) in missing {
        history.push(Message::ToolResult {
            call_id,
            tool_name,
            content: vec![loom_llm::InputContent::text(
                "not run: the agent stopped during this turn",
            )],
            is_error: true,
        });
    }
    repaired
}
