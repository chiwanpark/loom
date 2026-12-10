use thiserror::Error;

pub type Result<T, E = CoreError> = std::result::Result<T, E>;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("the session is busy with another turn")]
    Busy,
    #[error("no model selected; set llm.default_model or choose a model for the session")]
    NoModel,
    #[error("unknown session {0}")]
    UnknownSession(String),
    #[error("no pending approval for tool call {0}")]
    UnknownApproval(String),
    #[error("no message {0} waits to be delivered")]
    UnknownPending(u64),
    #[error("prompt must not be empty")]
    EmptyPrompt,
    #[error("there is nothing to compact in this session yet")]
    NothingToCompact,
    #[error("there is nothing to continue: the last turn was not interrupted and did not fail")]
    NothingToContinue,
    #[error("event {0} is not a user message of this conversation")]
    UnknownMessage(u64),
    #[error(
        "this message was summarized when the context was compacted, so the conversation cannot go back to it"
    )]
    MessageCompacted,
    #[error("the conversation does not match its events, so it cannot go back to this message")]
    HistoryMismatch,
    #[error(
        "the notes would be {size} bytes, more than the {max}-byte limit (tools.notes.max_bytes)"
    )]
    NotesTooLarge { size: usize, max: u64 },
    #[error("the notes changed since they were read")]
    NotesChanged,
    #[error("the task list would have more than {max} tasks (tools.tasks.max_items)")]
    TooManyTasks { max: u32 },
    #[error("there is no task #{id}")]
    NoSuchTask { id: u32 },
    #[error("a task's text must not be empty")]
    EmptyTask,
    #[error("the configuration was rejected: {0}")]
    ConfigRejected(String),
    #[error("this agent was started without a configuration file to reload")]
    NoConfigFile,
    #[error("the working directory {0} of the session is missing; change it with /cd")]
    DirectoryMissing(String),
    #[error("{0}")]
    BadDirectory(String),
    #[error("{0}")]
    Worktree(String),
    #[error(transparent)]
    Llm(#[from] loom_llm::LlmError),
    #[error(transparent)]
    Tool(#[from] loom_tools::ToolError),
}
