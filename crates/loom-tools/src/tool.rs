use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use loom_proto::{PatchedFile, Task, TaskChange};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::env::CommandEnv;
use crate::error::{Result, ToolError};
use crate::jobs::JobScope;
use crate::workspace::{FileAccess, FileGuard, FileTracker, Workspace};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Risk {
    ReadOnly,
    Write,
    Exec,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputStream {
    Stdout,
    Stderr,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputChunk {
    pub stream: OutputStream,
    pub data: Vec<u8>,
}

pub type OutputSink = mpsc::Sender<OutputChunk>;

/// The notes of the session a tool call runs in: the agent's knowledge about
/// its workspace, as text that the user can edit too.
pub trait NotesAccess: Send + Sync + std::fmt::Debug {
    /// The notes' text, which the agent has now seen.
    fn read(&self) -> String;

    fn peek(&self) -> String;

    /// Replaces the notes with what `change` makes of their current text,
    /// with no other change in between, and returns the new text.
    fn edit(&self, change: &mut dyn FnMut(&str) -> Result<String>) -> Result<String>;

    /// Replaces the notes with `text`. Refused when the notes have text the
    /// agent has not seen, such as the user's changes.
    fn write(&self, text: String) -> Result<()>;
}

/// The task list of the session a tool call runs in, which the user can
/// change too.
pub trait TasksAccess: Send + Sync + std::fmt::Debug {
    /// The tasks, in order.
    fn read(&self) -> Vec<Task>;

    /// Applies `changes` in order, all or none, and returns the new list.
    fn update(&self, changes: Vec<TaskChange>) -> Result<Vec<Task>>;
}

#[derive(Debug, Clone)]
pub struct ToolContext {
    pub workspace: Arc<Workspace>,
    pub files: Arc<FileTracker>,
    pub cancel: CancellationToken,
    pub output: Option<OutputSink>,
    /// The session's notes; `None` outside a session.
    pub notes: Option<Arc<dyn NotesAccess>>,
    /// The session's task list; `None` outside a session.
    pub tasks: Option<Arc<dyn TasksAccess>>,
    /// Directories outside the workspace that the read tool may read, such
    /// as the directories of skills. Canonical paths.
    pub readable: Arc<Vec<PathBuf>>,
    /// Directories outside the workspace that the file tools may read and
    /// change. Canonical paths.
    pub allowed: Arc<Vec<PathBuf>>,
    /// The environment of the commands the call runs, and what to hide from
    /// the model; `None` runs commands with the agent's own environment.
    pub env: Option<Arc<CommandEnv>>,
    pub comment_guard: Option<bool>,
    pub jobs: Option<JobScope>,
}

impl ToolContext {
    pub fn new(workspace: Arc<Workspace>) -> Self {
        Self {
            workspace,
            files: Arc::new(FileTracker::default()),
            cancel: CancellationToken::new(),
            output: None,
            notes: None,
            tasks: None,
            readable: Arc::default(),
            allowed: Arc::default(),
            env: None,
            comment_guard: None,
            jobs: None,
        }
    }

    pub fn with_notes(mut self, notes: Arc<dyn NotesAccess>) -> Self {
        self.notes = Some(notes);
        self
    }

    pub fn with_tasks(mut self, tasks: Arc<dyn TasksAccess>) -> Self {
        self.tasks = Some(tasks);
        self
    }

    pub fn with_readable(mut self, readable: Arc<Vec<PathBuf>>) -> Self {
        self.readable = readable;
        self
    }

    pub fn with_allowed(mut self, allowed: Arc<Vec<PathBuf>>) -> Self {
        self.allowed = allowed;
        self
    }

    pub fn with_env(mut self, env: Arc<CommandEnv>) -> Self {
        self.env = Some(env);
        self
    }

    pub fn with_jobs(mut self, jobs: JobScope) -> Self {
        self.jobs = Some(jobs);
        self
    }

    /// Resolves a path that the file tools may change: one in the workspace
    /// or in an allowed directory.
    pub fn resolve(&self, input: &str) -> Result<PathBuf> {
        self.workspace.resolve_in(input, &self.allowed)
    }

    /// Resolves a path that the read tool may read: one that
    /// [`ToolContext::resolve`] accepts, or one in a readable directory.
    pub fn resolve_readable(&self, input: &str) -> Result<PathBuf> {
        let extra: Vec<PathBuf> = self
            .allowed
            .iter()
            .chain(self.readable.iter())
            .cloned()
            .collect();
        self.workspace.resolve_in(input, &extra)
    }

    pub fn with_comment_guard(mut self, comment_guard: Option<bool>) -> Self {
        self.comment_guard = comment_guard;
        self
    }

    /// Whether `path`, an absolute path, holds secrets that the model must
    /// not change.
    pub fn is_protected(&self, path: &std::path::Path) -> bool {
        self.env.as_ref().is_some_and(|env| env.is_read_only(path))
    }

    pub async fn lock_file(&self, path: &std::path::Path, access: FileAccess) -> FileGuard {
        self.workspace.locks().lock_file(path, access).await
    }

    /// Locks several files at once, in an order that cannot deadlock.
    pub async fn lock_files(&self, paths: &[&std::path::Path], access: FileAccess) -> FileGuard {
        self.workspace.locks().lock_files(paths, access).await
    }

    pub fn with_cancel(mut self, cancel: CancellationToken) -> Self {
        self.cancel = cancel;
        self
    }

    pub fn with_output(mut self, output: OutputSink) -> Self {
        self.output = Some(output);
        self
    }

    pub fn with_files(mut self, files: Arc<FileTracker>) -> Self {
        self.files = files;
        self
    }

    pub(crate) fn ensure_not_cancelled(&self) -> Result<()> {
        if self.cancel.is_cancelled() {
            Err(ToolError::Cancelled)
        } else {
            Ok(())
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolOutput {
    pub content: String,
    pub is_error: bool,
    pub details: ToolDetails,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<ToolImage>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolImage {
    pub mime_type: String,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToolDetails {
    Read {
        path: PathBuf,
        start_line: usize,
        end_line: usize,
        total_lines: usize,
        truncated: bool,
    },
    Image {
        path: PathBuf,
        mime_type: String,
        width: u32,
        height: u32,
    },
    /// The files a patch changed.
    Patch {
        files: Vec<PatchedFile>,
    },
    Write {
        path: PathBuf,
        bytes: usize,
        created: bool,
        #[serde(default)]
        diff: Option<String>,
    },
    Shell {
        exit_code: Option<i32>,
        signal: Option<i32>,
        timed_out: bool,
        cancelled: bool,
        truncated: bool,
        total_lines: usize,
        total_bytes: u64,
        full_output_path: Option<PathBuf>,
        duration_ms: u64,
    },
    WebSearch {
        query: String,
        sources: usize,
    },
    /// The notes after a notes tool read or changed them.
    Notes {
        bytes: usize,
    },
    /// The task list after a tasks tool read or changed it.
    Tasks {
        tasks: usize,
    },
    /// A skill's instructions.
    Skill {
        name: String,
    },
    Job {
        id: Option<loom_proto::JobId>,
    },
}

#[async_trait]
pub trait Tool: Send + Sync {
    fn spec(&self) -> ToolSpec;

    fn risk(&self, args: &Value) -> Risk;

    /// Why the tool can't be used right now, if it can't: it is then not
    /// offered to the model, and a call to it fails.
    async fn blocked(&self) -> Option<String> {
        None
    }

    async fn call(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput>;
}

pub(crate) fn parse_args<T: DeserializeOwned>(args: Value) -> Result<T> {
    serde_json::from_value(args).map_err(|err| ToolError::InvalidArguments(err.to_string()))
}

/// Reads an optional non-negative integer that a model may send as a float or
/// a string.
pub fn lenient_opt_u64<'de, D>(deserializer: D) -> std::result::Result<Option<u64>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Option::<Value>::deserialize(deserializer)?;
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(number)) => {
            if let Some(value) = number.as_u64() {
                Ok(Some(value))
            } else if let Some(value) = number.as_f64().filter(|v| *v >= 0.0 && v.fract() == 0.0) {
                Ok(Some(value as u64))
            } else {
                Err(serde::de::Error::custom(format!(
                    "expected a non-negative integer, got {number}"
                )))
            }
        }
        Some(Value::String(text)) => text
            .trim()
            .parse::<u64>()
            .map(Some)
            .map_err(|_| serde::de::Error::custom(format!("expected an integer, got {text:?}"))),
        Some(other) => Err(serde::de::Error::custom(format!(
            "expected an integer, got {other}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[derive(Debug, Deserialize)]
    struct Args {
        #[serde(default, deserialize_with = "lenient_opt_u64")]
        value: Option<u64>,
    }

    #[test]
    fn lenient_numbers_accept_common_shapes() {
        let parse = |value: Value| parse_args::<Args>(value).map(|args| args.value);
        assert_eq!(parse(json!({})).unwrap(), None);
        assert_eq!(parse(json!({"value": null})).unwrap(), None);
        assert_eq!(parse(json!({"value": 3})).unwrap(), Some(3));
        assert_eq!(parse(json!({"value": 3.0})).unwrap(), Some(3));
        assert_eq!(parse(json!({"value": "7"})).unwrap(), Some(7));
        assert!(parse(json!({"value": -1})).is_err());
        assert!(parse(json!({"value": 1.5})).is_err());
        assert!(parse(json!({"value": "x"})).is_err());
    }
}
