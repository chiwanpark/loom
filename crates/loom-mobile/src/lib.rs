//! The Rust core of the Loom Android client. Kotlin sees it through UniFFI:
//! [`Loom`] keeps the device's key and the paired hosts and connects to
//! agents; [`AgentConnection`] follows an agent's sessions and
//! conversations, built by the same view model as the desktop client's.
//!
//! Async calls run on the core's own Tokio runtime. Cancelling the Kotlin
//! coroutine that waits for one aborts it; [`AgentConnection::disconnect`] ends
//! a connection and its update loop.

uniffi::setup_scaffolding!();

mod agent;
mod changes;
mod error;
mod files;
mod highlight;
mod hosts;
mod jobs;
mod oracle;
mod ports;
mod records;
mod runtime;
mod slash;
mod terminal;

pub use agent::AgentConnection;
pub use changes::{ChangeKind, DiffKind, DiffRow, DiffView, GitChange, GitChanges, SessionChange};
pub use error::LoomError;
pub use files::{DirectoryListing, EntryKind, FileEntry, FileView};
pub use highlight::{CodeLine, Highlight, Span};
pub use hosts::{CLIENT_NAME, Loom};
pub use jobs::{JobSummary, JobsStop, jobs_warning};
pub use oracle::{
    Codespace, CodespaceSession, CodespaceStatus, CreatedWorkspace, FoundRepository, HostVolume,
    NewCodespaceForm, NewCodespaceRequest, NewWorkspaceForm, NewWorkspaceRequest, OracleConnection,
    OracleHost, OracleLists, OracleModel, OracleModels, OraclePreset, OracleRepository,
    OracleWorkspace, PullRequestOutcome, RepositoryChoice, RepositorySearchResult, RepositoryState,
    WorkspaceMount, WorkspaceRepository, close_plan, repository_directory, repository_url,
};
pub use ports::{Forward, HostPort};
pub use records::*;
pub use slash::{
    SlashCommand, SlashInvocation, SlashParse, SlashStatus, SlashSuggestion, parse_slash,
    slash_suggestions,
};
pub use terminal::{
    KeyModifiers, Terminal, TerminalColor, TerminalCursor, TerminalCursorShape, TerminalFrame,
    TerminalKey, TerminalPlace, TerminalRun, TerminalSelection, TerminalSelectionEdge,
    TerminalSummary,
};
