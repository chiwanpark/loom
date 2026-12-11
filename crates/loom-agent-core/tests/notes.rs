mod common;

use common::{Harness, MODEL_REF, calls, collect_until, run_turn, test_config, text};
use loom_agent_core::notes::version;
use loom_agent_core::policy::DENIED_BY_POLICY;
use loom_agent_core::{AgentNotice, CoreError};
use loom_config::{ByteSize, PolicyAction, PolicyRule};
use loom_llm::{InputContent, Message};
use loom_proto::{SessionEvent, ToolResult};
use serde_json::json;

/// The results of the turn's tool calls, by call ID.
fn results(events: &[SessionEvent]) -> Vec<(String, ToolResult)> {
    events
        .iter()
        .filter_map(|e| match e {
            SessionEvent::ToolCallFinished { call_id, result } => {
                Some((call_id.clone(), result.clone()))
            }
            _ => None,
        })
        .collect()
}

fn result<'a>(results: &'a [(String, ToolResult)], id: &str) -> &'a ToolResult {
    &results.iter().find(|(call, _)| call == id).unwrap().1
}

/// The text the model got back for `tool_name` in its latest request.
fn sent_result(h: &Harness, tool_name: &str) -> String {
    let request = h.provider.requests().pop().unwrap();
    request
        .messages
        .iter()
        .find_map(|m| match m {
            Message::ToolResult {
                tool_name: name,
                content,
                ..
            } if name == tool_name => content.iter().find_map(|c| match c {
                InputContent::Text { text } => Some(text.clone()),
                _ => None,
            }),
            _ => None,
        })
        .unwrap()
}

#[tokio::test]
async fn the_notes_outlast_compaction_clearing_and_a_restart() {
    let config = test_config(PolicyAction::Allow);
    let h = Harness::new(
        config.clone(),
        vec![text("one"), text("two"), text("SUMMARY: two turns")],
    );
    let session = h.agent.create_session(Some(MODEL_REF)).unwrap();
    assert_eq!(h.agent.notes(), "");
    h.agent.set_notes("- plan".into()).unwrap();
    let mut sub = session.subscribe(None);
    run_turn(&session, &mut sub, "first").await;
    h.agent
        .set_notes("- plan\n- first step done".into())
        .unwrap();
    run_turn(&session, &mut sub, "second").await;

    session.compact(None).unwrap();
    collect_until(&mut sub, |e| {
        matches!(
            e,
            SessionEvent::ContextCompacted {
                summarized: true,
                ..
            }
        )
    })
    .await;
    session.wait_idle().await;
    assert_eq!(h.agent.notes(), "- plan\n- first step done");

    session.clear().unwrap();
    assert!(session.history().is_empty());
    assert_eq!(h.agent.notes(), "- plan\n- first step done");
    let id = session.id().clone();
    let other = h
        .agent
        .create_session(Some(MODEL_REF))
        .unwrap()
        .id()
        .clone();
    h.agent.shutdown().await;
    drop(session);

    let (agent, _) = h.reopen(config, vec![]);
    assert!(agent.session(&id).is_ok());
    assert!(agent.session(&other).is_ok());
    assert_eq!(agent.notes(), "- plan\n- first step done");
}

#[tokio::test]
async fn the_notes_have_a_size_limit() {
    let mut config = test_config(PolicyAction::Allow);
    config.tools.notes.max_bytes = ByteSize::bytes(8);
    let h = Harness::new(config, vec![]);
    h.agent.set_notes("12345678".into()).unwrap();
    let err = h.agent.set_notes("123456789".into()).unwrap_err();
    assert!(
        matches!(err, CoreError::NotesTooLarge { size: 9, max: 8 }),
        "{err}"
    );
    assert!(err.to_string().contains("tools.notes.max_bytes"));
    assert_eq!(h.agent.notes(), "12345678");
}

/// Under a policy that asks for everything else, the agent reads, edits, and
/// writes the notes without asking, and the results are not file changes.
#[tokio::test]
async fn the_agent_reads_edits_and_writes_the_notes_without_asking() {
    let mut config = test_config(PolicyAction::Ask);
    config.tools.parallel_calls = false;
    let h = Harness::new(
        config,
        vec![
            calls(&[
                ("r1", "notes_read", json!({})),
                (
                    "e",
                    "notes_edit",
                    json!({"patch": "@@ -1,2 +1,2 @@\n - plan\n-- todo\n+- done\n"}),
                ),
                ("r2", "notes_read", json!({})),
            ]),
            calls(&[("w", "notes_write", json!({"text": "rewritten"}))]),
            text("ok"),
        ],
    );
    let session = h.agent.create_session(Some(MODEL_REF)).unwrap();
    h.agent.set_notes("- plan\n- todo".into()).unwrap();
    let mut sub = session.subscribe(None);
    let events = run_turn(&session, &mut sub, "go").await;
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, SessionEvent::ApprovalRequired { .. }))
    );
    let results = results(&events);
    assert_eq!(results.len(), 4);
    for (id, result) in &results {
        assert!(!result.is_error, "{id}: {}", result.content);
        assert_eq!(result.details, None, "{id}");
    }
    assert_eq!(result(&results, "r1").content, "- plan\n- todo");
    assert_eq!(result(&results, "r2").content, "- plan\n- done");
    assert_eq!(h.agent.notes(), "rewritten");
}

/// The agent may replace all of the notes only while its conversation holds
/// them as they are; editing a part works regardless.
#[tokio::test]
async fn writing_all_the_notes_needs_them_read_first() {
    let config = test_config(PolicyAction::Allow);
    let write = |id: &str, text: &str| (id.to_owned(), json!({ "text": text }));
    let script = |calls_: Vec<(String, serde_json::Value)>| {
        let refs: Vec<(&str, &str, serde_json::Value)> = calls_
            .iter()
            .map(|(id, args)| {
                let tool = if id.starts_with('r') {
                    "notes_read"
                } else if id.starts_with('e') {
                    "notes_edit"
                } else {
                    "notes_write"
                };
                (id.as_str(), tool, args.clone())
            })
            .collect();
        calls(&refs)
    };
    let read = |id: &str| (id.to_owned(), json!({}));
    let h = Harness::new(
        config,
        vec![
            // Empty notes hold nothing to lose.
            script(vec![write("w1", "mine")]),
            text("ok"),
            script(vec![
                write("w2", "lost"),
                (
                    "e1".into(),
                    json!({"patch": "@@\n-user notes\n+the user's notes\n"}),
                ),
                // An edit shows the agent only what it replaced.
                write("w2b", "lost too"),
                read("r1"),
                write("w3", "after reading"),
            ]),
            text("ok"),
            script(vec![write("w4", "after clearing")]),
            text("ok"),
            script(vec![read("r2")]),
            text("ok"),
            text("SUMMARY"),
            script(vec![write("w5", "after compacting")]),
            text("ok"),
        ],
    );
    let session = h.agent.create_session(Some(MODEL_REF)).unwrap();
    let mut sub = session.subscribe(None);
    let first = results(&run_turn(&session, &mut sub, "one").await);
    assert!(!result(&first, "w1").is_error);
    assert_eq!(h.agent.notes(), "mine");

    h.agent.set_notes("user notes".into()).unwrap();
    let second = results(&run_turn(&session, &mut sub, "two").await);
    let refused = result(&second, "w2");
    assert!(refused.is_error);
    assert!(
        refused.content.contains("notes_read"),
        "{}",
        refused.content
    );
    assert!(!result(&second, "e1").is_error);
    assert!(result(&second, "w2b").is_error);
    assert_eq!(result(&second, "r1").content, "the user's notes");
    assert!(!result(&second, "w3").is_error);
    assert_eq!(h.agent.notes(), "after reading");

    session.clear().unwrap();
    let third = results(&run_turn(&session, &mut sub, "three").await);
    assert!(result(&third, "w4").is_error);
    assert_eq!(h.agent.notes(), "after reading");

    run_turn(&session, &mut sub, "four").await;
    session.compact(None).unwrap();
    collect_until(&mut sub, |e| {
        matches!(e, SessionEvent::ContextCompacted { .. })
    })
    .await;
    session.wait_idle().await;
    let fifth = results(&run_turn(&session, &mut sub, "five").await);
    assert!(result(&fifth, "w5").is_error);
    assert_eq!(h.agent.notes(), "after reading");
}

#[tokio::test]
async fn notes_changes_are_checked() {
    let mut config = test_config(PolicyAction::Allow);
    config.tools.notes.max_bytes = ByteSize::bytes(16);
    config.tools.parallel_calls = false;
    let h = Harness::new(
        config,
        vec![
            calls(&[
                (
                    "missing",
                    "notes_edit",
                    json!({"patch": "@@\n-absent\n+x\n"}),
                ),
                (
                    "large-edit",
                    "notes_edit",
                    json!({"patch": "@@\n-0123456789\n+0123456789abcdefghi\n"}),
                ),
                ("read", "notes_read", json!({})),
                (
                    "large-write",
                    "notes_write",
                    json!({"text": "x".repeat(17)}),
                ),
                ("bad", "notes_write", json!({"txt": "x"})),
            ]),
            text("ok"),
        ],
    );
    let session = h.agent.create_session(Some(MODEL_REF)).unwrap();
    h.agent.set_notes("0123456789".into()).unwrap();
    let mut sub = session.subscribe(None);
    let results = results(&run_turn(&session, &mut sub, "go").await);
    let missing = result(&results, "missing");
    assert!(missing.is_error);
    assert!(
        missing.content.contains("does not match the notes"),
        "{}",
        missing.content
    );
    for id in ["large-edit", "large-write"] {
        let large = result(&results, id);
        assert!(large.is_error, "{id}");
        assert!(
            large.content.contains("tools.notes.max_bytes"),
            "{id}: {}",
            large.content
        );
    }
    assert!(result(&results, "bad").is_error);
    assert_eq!(h.agent.notes(), "0123456789");
}

#[tokio::test]
async fn a_deny_rule_still_blocks_notes_tools() {
    let mut config = test_config(PolicyAction::Allow);
    config.policy.rules.push(PolicyRule {
        tool: "notes_write".into(),
        action: PolicyAction::Deny,
        command_prefix: Vec::new(),
    });
    let h = Harness::new(
        config,
        vec![
            calls(&[("w", "notes_write", json!({"text": "x"}))]),
            text("ok"),
        ],
    );
    let session = h.agent.create_session(Some(MODEL_REF)).unwrap();
    let mut sub = session.subscribe(None);
    let results = results(&run_turn(&session, &mut sub, "go").await);
    let denied = result(&results, "w");
    assert!(denied.is_error);
    assert!(denied.content.starts_with(DENIED_BY_POLICY));
    assert_eq!(h.agent.notes(), "");
}

/// A read returns all of the notes to the model, even where other tool output
/// is cut off, so writing them back loses nothing.
#[tokio::test]
async fn notes_reads_are_not_cut_off() {
    let mut config = test_config(PolicyAction::Allow);
    config.context.max_tool_output_tokens = 10;
    let long = format!("{}END", "x".repeat(100));
    let h = Harness::new(
        config,
        vec![
            calls(&[
                ("t", "notes_read", json!({})),
                ("f", "read", json!({"path": "long.txt"})),
            ]),
            text("ok"),
        ],
    );
    std::fs::write(h.workspace.join("long.txt"), &long).unwrap();
    let session = h.agent.create_session(Some(MODEL_REF)).unwrap();
    h.agent.set_notes(long.clone()).unwrap();
    let mut sub = session.subscribe(None);
    run_turn(&session, &mut sub, "go").await;
    assert_eq!(sent_result(&h, "notes_read"), long);
    assert!(!sent_result(&h, "read").contains("END"));
}

#[tokio::test]
async fn long_notes_are_read_by_their_headings() {
    let mut config = test_config(PolicyAction::Allow);
    config.tools.parallel_calls = false;
    let long = format!(
        "# Parser\n- Status: done\n{}\n# Flags\n- Status: waiting\n- END\n",
        "- detail\n".repeat(1000)
    );
    let h = Harness::new(
        config,
        vec![
            calls(&[
                ("outline", "notes_read", json!({})),
                ("section", "notes_read", json!({"section": "flags"})),
                ("missing", "notes_read", json!({"section": "lexer"})),
                ("w1", "notes_write", json!({"text": "lost"})),
                ("all", "notes_read", json!({"all": true})),
                ("w2", "notes_write", json!({"text": "short"})),
            ]),
            text("ok"),
        ],
    );
    let session = h.agent.create_session(Some(MODEL_REF)).unwrap();
    h.agent.set_notes(long.clone()).unwrap();
    let mut sub = session.subscribe(None);
    let results = results(&run_turn(&session, &mut sub, "go").await);

    let outline = &result(&results, "outline").content;
    assert!(
        outline.starts_with(&format!("The notes are {} bytes", long.len())),
        "{outline}"
    );
    assert!(outline.contains("\n# Parser ("), "{outline}");
    assert!(outline.contains("\n  Status: waiting"), "{outline}");
    assert!(!outline.contains("END"), "{outline}");
    assert_eq!(
        result(&results, "section").content,
        "# Flags\n- Status: waiting\n- END\n"
    );
    let missing = result(&results, "missing");
    assert!(missing.is_error);
    assert!(missing.content.contains("headings"), "{}", missing.content);
    let refused = result(&results, "w1");
    assert!(refused.is_error);
    assert!(
        refused.content.contains("{\"all\": true}"),
        "{}",
        refused.content
    );
    assert_eq!(result(&results, "all").content, long);
    assert!(!result(&results, "w2").is_error);
    assert_eq!(h.agent.notes(), "short");
}

async fn next_notes_change(notices: &mut tokio::sync::broadcast::Receiver<AgentNotice>) {
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if let Ok(AgentNotice::NotesChanged { .. }) = notices.recv().await {
                return;
            }
        }
    })
    .await
    .expect("no change of the notes");
}

#[tokio::test]
async fn archiving_a_session_that_wrote_the_notes_cleans_them_up() {
    let config = test_config(PolicyAction::Allow);
    let notes = "# Parser\n- Status: working\n- plan v1\n\n# Flags\n- Status: waiting\n";
    let h = Harness::new(
        config,
        vec![
            calls(&[(
                "e",
                "notes_edit",
                json!({"patch": "@@\n-- Status: working\n+- Status: done, merged as abc123\n"}),
            )]),
            text("Merged as abc123."),
            text(
                "```diff\n@@ -1,4 +1,2 @@\n-# Parser\n-- Status: done, merged as abc123\n-- plan v1\n-\n # Flags\n```",
            ),
        ],
    );
    h.agent.set_notes(notes.into()).unwrap();
    let session = h.agent.create_session(Some(MODEL_REF)).unwrap();
    let mut sub = session.subscribe(None);
    run_turn(&session, &mut sub, "fix the parser").await;
    assert_eq!(h.provider.requests().len(), 2);

    let mut notices = h.agent.notices();
    h.agent.set_archived(session.id(), true).await.unwrap();
    next_notes_change(&mut notices).await;
    assert_eq!(h.agent.notes(), "# Flags\n- Status: waiting\n");

    let requests = h.provider.requests();
    assert_eq!(requests.len(), 3);
    let request = requests.last().unwrap();
    assert!(request.tools.is_empty());
    assert!(request.system.as_deref().unwrap().contains("NO CHANGES"));
    let Message::User { content } = &request.messages[0] else {
        panic!("{:?}", request.messages);
    };
    let InputContent::Text { text: sent } = &content[0] else {
        panic!("{content:?}");
    };
    for part in [
        "<session_title>\nfix the parser\n</session_title>",
        "+- Status: done, merged as abc123",
        "User: fix the parser",
        "Agent: Merged as abc123.",
        "<notes>\n# Parser\n- Status: done, merged as abc123\n- plan v1",
    ] {
        assert!(sent.contains(part), "{part:?} in {sent}");
    }

    h.agent.set_archived(session.id(), false).await.unwrap();
    h.agent.set_archived(session.id(), true).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(h.provider.requests().len(), 3);
}

#[tokio::test]
async fn no_cleanup_without_notes_changes_or_when_it_is_off() {
    let mut config = test_config(PolicyAction::Allow);
    let script = || {
        vec![
            calls(&[("e", "notes_edit", json!({"patch": "@@\n-a\n+b\n"}))]),
            text("ok"),
        ]
    };
    let h = Harness::new(config.clone(), vec![text("ok")]);
    h.agent.set_notes("a".into()).unwrap();
    let session = h.agent.create_session(Some(MODEL_REF)).unwrap();
    run_turn(&session, &mut session.subscribe(None), "go").await;
    h.agent.set_archived(session.id(), true).await.unwrap();

    config.tools.notes.cleanup = false;
    let off = Harness::new(config, script());
    off.agent.set_notes("a".into()).unwrap();
    let written = off.agent.create_session(Some(MODEL_REF)).unwrap();
    run_turn(&written, &mut written.subscribe(None), "go").await;
    assert_eq!(off.agent.notes(), "b");
    off.agent.set_archived(written.id(), true).await.unwrap();

    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(h.provider.requests().len(), 1);
    assert_eq!(off.provider.requests().len(), 2);
}

/// Clients hear of every change in order, and of nothing else.
#[tokio::test]
async fn notes_changes_are_announced() {
    let config = test_config(PolicyAction::Allow);
    let h = Harness::new(
        config,
        vec![
            calls(&[("r", "notes_read", json!({}))]),
            text("ok"),
            calls(&[("w", "notes_write", json!({"text": "by the agent"}))]),
            text("ok"),
        ],
    );
    let session = h.agent.create_session(Some(MODEL_REF)).unwrap();
    let mut notices = h.agent.notices();
    let mut changes = move || {
        let mut versions = Vec::new();
        while let Ok(notice) = notices.try_recv() {
            if let AgentNotice::NotesChanged { version, .. } = notice {
                versions.push(version);
            }
        }
        versions
    };

    let empty = h.agent.notes_content(None).unwrap();
    assert_eq!(empty.version, version(""));
    assert_eq!(
        empty.directory,
        h.agent.workspace_root().display().to_string()
    );
    // Any change makes another version, whitespace too.
    assert_ne!(version("a"), version("a\n"));
    let v1 = h
        .agent
        .write_notes(None, "a".into(), empty.version)
        .unwrap();
    assert_eq!(v1, version("a"));
    h.agent.set_notes("b".into()).unwrap();
    assert_eq!(changes(), [v1, version("b")]);

    let err = h.agent.write_notes(None, "c".into(), v1).unwrap_err();
    assert!(matches!(err, CoreError::NotesChanged), "{err}");
    assert_eq!(h.agent.notes(), "b");
    assert_eq!(changes(), []);

    // Saving the same text changes nothing: no notice, and the agent, which
    // read it, may still replace it.
    let mut sub = session.subscribe(None);
    run_turn(&session, &mut sub, "read").await;
    assert_eq!(
        h.agent.write_notes(None, "b".into(), version("b")).unwrap(),
        version("b")
    );
    assert_eq!(changes(), []);
    let results = results(&run_turn(&session, &mut sub, "write").await);
    assert!(!result(&results, "w").is_error);
    assert_eq!(changes(), [version("by the agent")]);

    // The notes are the agent's, so they outlast the session.
    h.agent.delete_session(session.id()).unwrap();
    assert_eq!(h.agent.notes(), "by the agent");
    h.agent.set_notes("after deletion".into()).unwrap();
    assert_eq!(changes(), [version("after deletion")]);
}

/// The sessions of an agent share its notes. A session may replace all of
/// them only while its own conversation holds them as they are: not after
/// another session changed them.
#[tokio::test]
async fn sessions_share_the_notes_and_see_each_others_changes() {
    let mut config = test_config(PolicyAction::Allow);
    config.tools.parallel_calls = false;
    let h = Harness::new(
        config,
        vec![
            // First session: reads the notes.
            calls(&[("a-read", "notes_read", json!({}))]),
            text("ok"),
            // Second session: adds a line, which the first has not seen.
            calls(&[(
                "b-edit",
                "notes_edit",
                json!({"patch": "@@\n - plan\n+- found by b\n"}),
            )]),
            text("ok"),
            // First session: its write is refused until it reads again.
            calls(&[
                ("a-write", "notes_write", json!({"text": "a only"})),
                ("a-read2", "notes_read", json!({})),
                (
                    "a-write2",
                    "notes_write",
                    json!({"text": "- plan\n- found by b\n- a"}),
                ),
            ]),
            text("ok"),
        ],
    );
    h.agent.set_notes("- plan".into()).unwrap();
    let first = h.agent.create_session(Some(MODEL_REF)).unwrap();
    let second = h.agent.create_session(Some(MODEL_REF)).unwrap();
    let mut first_sub = first.subscribe(None);
    let mut second_sub = second.subscribe(None);

    let read = results(&run_turn(&first, &mut first_sub, "read").await);
    assert_eq!(result(&read, "a-read").content, "- plan");
    let edit = results(&run_turn(&second, &mut second_sub, "edit").await);
    assert!(!result(&edit, "b-edit").is_error);
    assert_eq!(h.agent.notes(), "- plan\n- found by b");

    let third = results(&run_turn(&first, &mut first_sub, "write").await);
    let refused = result(&third, "a-write");
    assert!(refused.is_error);
    assert!(
        refused.content.contains("another session"),
        "{}",
        refused.content
    );
    assert_eq!(result(&third, "a-read2").content, "- plan\n- found by b");
    assert!(!result(&third, "a-write2").is_error);
    assert_eq!(h.agent.notes(), "- plan\n- found by b\n- a");
}

#[tokio::test]
async fn each_directory_has_its_own_notes_and_a_session_follows_its_directory() {
    let h = Harness::with_workspace(
        test_config(PolicyAction::Allow),
        vec![
            calls(&[("w", "notes_write", json!({"text": "app notes"}))]),
            text("ok"),
            calls(&[("r", "notes_read", json!({}))]),
            text("ok"),
            calls(&[("s", "shell", json!({"command": "pwd"}))]),
            text("ok"),
        ],
        |ws| std::fs::create_dir_all(ws.join("app")).unwrap(),
        |_| {},
    );
    let root = h.agent.workspace_root().to_path_buf();
    h.agent.set_notes("root notes".into()).unwrap();
    assert!(matches!(
        h.agent
            .create_session_in(Some(MODEL_REF), Some("missing"), None)
            .await,
        Err(CoreError::BadDirectory(_))
    ));
    let session = h
        .agent
        .create_session_in(Some(MODEL_REF), Some("app"), None)
        .await
        .unwrap();
    let app = root.join("app").display().to_string();
    assert_eq!(session.info().directory, app);
    let mut sub = session.subscribe(None);
    run_turn(&session, &mut sub, "write").await;
    assert_eq!(h.agent.notes(), "root notes");
    assert_eq!(h.agent.notes_in(Some("app")).unwrap(), "app notes");
    assert_eq!(h.agent.notes_in(Some(&app)).unwrap(), "app notes");

    assert!(
        h.agent
            .set_session_directory(session.id(), "missing")
            .is_err()
    );
    assert!(h.agent.set_session_directory(session.id(), "..").is_err());
    let info = h
        .agent
        .set_session_directory(session.id(), &root.display().to_string())
        .unwrap();
    assert_eq!(info.directory, root.display().to_string());
    let read = results(&run_turn(&session, &mut sub, "read").await);
    assert_eq!(result(&read, "r").content, "root notes");

    h.agent.set_session_directory(session.id(), "app").unwrap();
    let shell = results(&run_turn(&session, &mut sub, "pwd").await);
    assert!(
        result(&shell, "s").content.contains(&app),
        "{}",
        result(&shell, "s").content
    );
    h.agent.flush().await;
    let (reopened, _) = h.reopen(test_config(PolicyAction::Allow), Vec::new());
    assert_eq!(
        reopened.session(session.id()).unwrap().info().directory,
        app
    );
}
