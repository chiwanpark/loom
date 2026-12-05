use std::collections::HashSet;
use std::sync::Arc;

use loom_llm::{CompletionRequest, InputContent, Message, ModelRef};
use loom_proto::{Task, TaskStatus};
use loom_tools::patch::{Hunk, parse_hunks};

use crate::compaction;
use crate::notes::{AgentNotes, NOTES_EDIT_TOOL, NOTES_WRITE_TOOL};
use crate::runtime::RuntimeCell;

pub(crate) const NO_CHANGES: &str = "NO CHANGES";
const CHANGES_CHARS: usize = 12_000;
const CONVERSATION_CHARS: usize = 12_000;

const INTRO: &str = "\
You keep the notes of a coding agent short and current. The notes are a \
Markdown text with the knowledge about a workspace that all sessions of the \
agent and the user share: how to set up, build, test, and run the project; \
the conventions, the user's preferences, and the decisions that stay true; \
and known problems with their causes and workarounds. Each fact is under a \
heading for its topic. The notes do not keep the progress or the history of \
the work.";

const CLEANUP: &str = "\
The user archived a session, so its work is \
finished, abandoned, or paused. Change the notes so that they keep only what \
later work needs:
- Find the lines that the archived session added or changed from its changes \
to the notes, its tasks, and its conversation.
- Of those lines, remove the progress and the history of the work: statuses, \
plans, branches, commits, pull requests, CI results, and records of what was \
done or when. Also remove what the code, git, or a pull request records, and \
facts that its conversation shows are no longer true.
- Keep the facts that stay true and that later work in the workspace needs. \
When such a fact is under a heading for a task or a request, move it under \
the heading for its topic, and remove the headings that become empty.
- Remove lines that repeat a fact that the notes already have.
- Do not change other lines, except to remove lines that repeat other lines. \
Do not add new facts.";

const MERGE: &str = "\
The agents of other codespaces of the same workspace share the notes too, \
through a shared copy. This agent's notes started from the shared notes in \
<base_shared_notes>; since then, others changed the shared notes to \
<latest_shared_notes>. Change the notes so that they also have the changes \
from the base to the latest shared notes:
- Add the lines that the others added or changed, in the sections where \
they belong.
- Remove the lines that the others removed, unless this agent changed them.
- When this agent and the others changed the same facts, keep the newest \
facts of both and remove the facts that they replace.
- Keep this agent's own changes.";

const ANSWER: &str = "\
Answer with the hunks of a patch to the notes in unified diff format, without \
file headers. Each hunk starts with an `@@ -<line>,<count> +<line>,<count> @@` \
line, and each of its lines starts with ' ' (unchanged), '-' (removed) or '+' \
(added). Copy the unchanged and removed lines exactly from the notes, and \
include a few unchanged lines around each change. When the notes need no \
change, answer NO CHANGES. Do not write anything else.";

#[derive(Debug, Clone)]
pub(crate) struct CleanupInput {
    pub model: ModelRef,
    pub title: Option<String>,
    pub tasks: Vec<Task>,
    pub history: Vec<Message>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Merge<'a> {
    pub base: &'a str,
    pub latest: &'a str,
}

fn user_text(message: &Message) -> Option<String> {
    let Message::User { content } = message else {
        return None;
    };
    let text: Vec<&str> = content
        .iter()
        .filter_map(|part| match part {
            InputContent::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    Some(text.join("\n")).filter(|text| !text.trim().is_empty())
}

fn changes(history: &[Message]) -> Vec<String> {
    let failed: HashSet<&str> = history
        .iter()
        .filter_map(|message| match message {
            Message::ToolResult {
                call_id,
                is_error: true,
                ..
            } => Some(call_id.as_str()),
            _ => None,
        })
        .collect();
    history
        .iter()
        .filter_map(|message| match message {
            Message::Assistant(message) => Some(message.tool_calls()),
            _ => None,
        })
        .flatten()
        .filter(|call| !failed.contains(call.call_id.as_str()))
        .filter_map(|call| {
            let field = |name: &str| call.arguments.get(name).and_then(|v| v.as_str());
            match call.name.as_str() {
                NOTES_EDIT_TOOL => field("patch").map(|patch| format!("Edited:\n{patch}")),
                NOTES_WRITE_TOOL => field("text")
                    .or_else(|| field("content"))
                    .map(|text| format!("Replaced all of the notes with:\n{text}")),
                _ => None,
            }
        })
        .collect()
}

fn conversation(history: &[Message]) -> Vec<String> {
    history
        .iter()
        .filter_map(|message| match message {
            Message::User { .. } => {
                let text = user_text(message)?;
                if compaction::is_summary(message) {
                    Some(text)
                } else {
                    Some(format!("User: {text}"))
                }
            }
            Message::Assistant(message) => {
                let text = message.text();
                (!text.trim().is_empty()).then(|| format!("Agent: {}", text.trim()))
            }
            _ => None,
        })
        .collect()
}

fn last_within(items: Vec<String>, max_chars: usize) -> String {
    let mut kept = Vec::new();
    let mut used = 0;
    for item in items.into_iter().rev() {
        let chars = item.chars().count();
        if used + chars > max_chars {
            let room = max_chars.saturating_sub(used);
            if room > 0 {
                let tail: String = item.chars().skip(chars - room).collect();
                kept.push(format!("…{tail}"));
            }
            break;
        }
        used += chars;
        kept.push(item);
    }
    kept.reverse();
    kept.join("\n\n")
}

fn status(status: TaskStatus) -> &'static str {
    match status {
        TaskStatus::Created => "created",
        TaskStatus::InProgress => "in_progress",
        TaskStatus::Done => "done",
    }
}

fn session_text(input: &CleanupInput) -> String {
    let tasks: Vec<String> = input
        .tasks
        .iter()
        .map(|task| format!("#{} [{}] {}", task.id, status(task.status), task.text))
        .collect();
    format!(
        "<session_title>\n{}\n</session_title>\n\n<session_tasks>\n{}\n</session_tasks>\n\n<session_changes_to_the_notes>\n{}\n</session_changes_to_the_notes>\n\n<end_of_session_conversation>\n{}\n</end_of_session_conversation>\n\n",
        input.title.as_deref().unwrap_or("(none)"),
        if tasks.is_empty() {
            "(none)".to_owned()
        } else {
            tasks.join("\n")
        },
        last_within(changes(&input.history), CHANGES_CHARS),
        last_within(conversation(&input.history), CONVERSATION_CHARS),
    )
}

pub(crate) fn request(
    model: &ModelRef,
    cleanup: Option<&CleanupInput>,
    merge: Option<Merge<'_>>,
    notes: &str,
) -> CompletionRequest {
    let mut system = vec![INTRO];
    let mut text = String::new();
    let mut asks = Vec::new();
    if let Some(input) = cleanup {
        system.push(CLEANUP);
        text.push_str(&session_text(input));
        asks.push("The session above was archived.");
    }
    if let Some(merge) = merge {
        system.push(MERGE);
        text.push_str(&format!(
            "<base_shared_notes>\n{}\n</base_shared_notes>\n\n<latest_shared_notes>\n{}\n</latest_shared_notes>\n\n",
            merge.base.trim_end(),
            merge.latest.trim_end(),
        ));
        asks.push("Others changed the shared notes.");
    }
    system.push(ANSWER);
    text.push_str(&format!(
        "<notes>\n{}\n</notes>\n\n{} Answer with a patch to the notes, or with {NO_CHANGES}.",
        notes.trim_end(),
        asks.join(" "),
    ));
    CompletionRequest {
        model: model.model.clone(),
        system: Some(system.join("\n")),
        messages: vec![Message::User {
            content: vec![InputContent::text(text)],
        }],
        tools: Vec::new(),
        reasoning: None,
        max_output_tokens: None,
        session_id: None,
        capabilities: Default::default(),
    }
}

pub(crate) fn parse(answer: &str) -> loom_tools::Result<Option<Vec<Hunk>>> {
    let Some(start) = answer.lines().position(|line| line.starts_with("@@")) else {
        if answer
            .trim()
            .trim_end_matches('.')
            .eq_ignore_ascii_case(NO_CHANGES)
        {
            return Ok(None);
        }
        return Err(loom_tools::ToolError::failed(
            "the answer has neither hunks nor NO CHANGES",
        ));
    };
    let patch: Vec<&str> = answer
        .lines()
        .skip(start)
        .filter(|line| !line.trim_start().starts_with("```"))
        .collect();
    parse_hunks(&format!("{}\n", patch.join("\n"))).map(Some)
}

pub(crate) async fn pass(
    notes: &AgentNotes,
    runtime: &RuntimeCell,
    model: &ModelRef,
    cleanup: Option<&CleanupInput>,
    merge: Option<Merge<'_>>,
) -> Result<bool, String> {
    let runtime = runtime.current();
    let provider = runtime
        .providers
        .get(&model.provider)
        .map_err(|err| err.to_string())?;
    let mut request = request(model, cleanup, merge, &notes.text());
    request.capabilities = runtime
        .models
        .capabilities(provider.as_ref(), &model.model)
        .await;
    let answer = async {
        let stream = provider.stream(request).await?;
        loom_llm::collect(stream).await
    }
    .await
    .map_err(|err| err.to_string())?
    .text();
    match parse(&answer).map_err(|err| err.to_string())? {
        None => Ok(false),
        Some(hunks) => notes.apply(&hunks).map_err(|err| err.to_string()),
    }
}

pub(crate) async fn run(notes: Arc<AgentNotes>, runtime: RuntimeCell, input: CleanupInput) {
    if notes.text().trim().is_empty() {
        return;
    }
    match pass(&notes, &runtime, &input.model, Some(&input), None).await {
        Ok(changed) => tracing::info!(changed, "cleaned up the notes"),
        Err(err) => tracing::warn!(error = %err, "cannot clean up the notes"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use loom_llm::{AssistantContent, AssistantMessage, ProviderId, StopReason, ToolCall};
    use serde_json::json;

    fn assistant(content: AssistantContent) -> Message {
        Message::Assistant(AssistantMessage {
            provider: ProviderId::from_static("test"),
            model: "m".into(),
            content: vec![content],
            usage: Default::default(),
            stop_reason: StopReason::Stop,
            response_id: None,
        })
    }

    fn call(id: &str, name: &str, arguments: serde_json::Value) -> Message {
        assistant(AssistantContent::ToolCall(ToolCall {
            call_id: id.into(),
            name: name.into(),
            arguments,
            provider_data: None,
        }))
    }

    fn result(id: &str, is_error: bool) -> Message {
        Message::ToolResult {
            call_id: id.into(),
            tool_name: String::new(),
            content: vec![InputContent::text("x")],
            is_error,
        }
    }

    #[test]
    fn the_changes_are_the_successful_notes_edits_and_writes() {
        let history = vec![
            Message::User {
                content: vec![InputContent::text("fix the parser")],
            },
            call("a", NOTES_EDIT_TOOL, json!({"patch": "@@\n+- plan\n"})),
            result("a", false),
            call("b", NOTES_EDIT_TOOL, json!({"patch": "@@\n-absent\n"})),
            result("b", true),
            call("c", NOTES_WRITE_TOOL, json!({"text": "# Parser\n"})),
            result("c", false),
            call("d", "read", json!({"path": "x"})),
            result("d", false),
            assistant(AssistantContent::text("Merged as abc123.")),
        ];
        assert_eq!(
            changes(&history),
            [
                "Edited:\n@@\n+- plan\n",
                "Replaced all of the notes with:\n# Parser\n"
            ]
        );
        assert_eq!(
            conversation(&history),
            ["User: fix the parser", "Agent: Merged as abc123."]
        );
    }

    #[test]
    fn only_the_end_of_long_text_is_kept() {
        let items = vec!["a".repeat(10), "b".repeat(10), "c".repeat(10)];
        assert_eq!(last_within(items.clone(), 100), items.join("\n\n"));
        assert_eq!(
            last_within(items, 15),
            format!("…{}\n\n{}", "b".repeat(5), "c".repeat(10))
        );
    }

    #[test]
    fn answers_are_hunks_or_no_changes() {
        assert!(parse("NO CHANGES").unwrap().is_none());
        assert!(parse(" no changes.\n").unwrap().is_none());
        assert!(parse("I would remove it.").is_err());
        let hunks = parse("Here:\n```diff\n@@ -1,2 +1,1 @@\n # A\n-- old\n```\n")
            .unwrap()
            .unwrap();
        assert_eq!(hunks.len(), 1);
    }
}
