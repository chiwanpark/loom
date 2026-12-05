mod common;

use std::time::Duration;

use common::{Harness, Script, calls, collect_until, run_turn, test_config, text};
use loom_config::PolicyAction;
use loom_llm::{InputContent, Message, StopReason};
use loom_proto::{ContentPart, SessionEvent, SessionState, TurnOutcome};
use serde_json::json;

fn user_texts(messages: &[Message]) -> Vec<String> {
    messages
        .iter()
        .filter_map(|m| match m {
            Message::User { content } => content.iter().find_map(|c| match c {
                InputContent::Text { text } => Some(text.clone()),
                _ => None,
            }),
            _ => None,
        })
        .collect()
}

async fn until_finished(sub: &mut loom_agent_core::Subscription) -> Vec<SessionEvent> {
    collect_until(sub, |e| matches!(e, SessionEvent::TurnFinished { .. })).await
}

#[tokio::test]
async fn continues_an_interrupted_turn_without_a_new_message() {
    let h = Harness::new(
        test_config(PolicyAction::Allow),
        vec![Script::Hang, text("done")],
    );
    let session = h.agent.create_session(None).unwrap();
    let mut sub = session.subscribe(None);
    session.send_prompt(vec![ContentPart::text("go")]).unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    let err = session.continue_turn().unwrap_err();
    assert!(err.to_string().contains("busy"), "{err}");
    assert!(session.interrupt());
    let events = until_finished(&mut sub).await;
    assert_eq!(common::outcome(&events), Some(TurnOutcome::Interrupted));
    session.wait_idle().await;

    session.continue_turn().unwrap();
    let events = until_finished(&mut sub).await;
    assert!(
        events
            .iter()
            .any(|e| matches!(e, SessionEvent::TurnContinued)),
        "{events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, SessionEvent::UserMessage { .. }))
    );
    assert_eq!(common::outcome(&events), Some(TurnOutcome::Completed));
    let requests = h.provider.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(user_texts(&requests[1].messages), ["go"]);
    assert_eq!(session.history().len(), 2);

    let err = session.continue_turn().unwrap_err();
    assert!(err.to_string().contains("nothing to continue"), "{err}");
}

#[tokio::test]
async fn continues_a_failed_turn() {
    let h = Harness::new(
        test_config(PolicyAction::Allow),
        vec![Script::Fail("overloaded".into()), text("done")],
    );
    let session = h.agent.create_session(None).unwrap();
    let mut sub = session.subscribe(None);
    let events = run_turn(&session, &mut sub, "go").await;
    assert_eq!(common::outcome(&events), Some(TurnOutcome::Failed));
    session.wait_idle().await;

    session.continue_turn().unwrap();
    let events = until_finished(&mut sub).await;
    assert_eq!(common::outcome(&events), Some(TurnOutcome::Completed));
    assert_eq!(user_texts(&h.provider.requests()[1].messages), ["go"]);
}

fn cut_off(script: Script) -> Script {
    let Script::Reply(mut message) = script else {
        unreachable!("a reply");
    };
    message.stop_reason = StopReason::Length;
    Script::Reply(message)
}

#[tokio::test]
async fn continues_an_answer_cut_off_by_the_output_limit() {
    let h = Harness::new(
        test_config(PolicyAction::Allow),
        vec![cut_off(text("the first half")), text("the second half")],
    );
    let session = h.agent.create_session(None).unwrap();
    let mut sub = session.subscribe(None);
    let events = run_turn(&session, &mut sub, "go").await;
    assert_eq!(common::outcome(&events), Some(TurnOutcome::Failed));
    assert!(
        events
            .iter()
            .any(|e| matches!(e, SessionEvent::Error { message }
            if message.contains("output token limit"))),
        "{events:?}"
    );
    session.wait_idle().await;

    session.continue_turn().unwrap();
    let events = until_finished(&mut sub).await;
    assert_eq!(common::outcome(&events), Some(TurnOutcome::Completed));
    let requests = h.provider.requests();
    let texts = user_texts(&requests[1].messages);
    assert_eq!(texts.len(), 2);
    assert_eq!(texts[0], "go");
    assert!(matches!(
        &requests[1].messages[1],
        Message::Assistant(message) if message.text() == "the first half"
    ));
}

#[tokio::test]
async fn does_not_run_calls_cut_off_by_the_output_limit() {
    let h = Harness::new(
        test_config(PolicyAction::Allow),
        vec![
            cut_off(calls(&[(
                "c1",
                "write",
                json!({"path": "out.txt", "content": "par"}),
            )])),
            text("done"),
        ],
    );
    let session = h.agent.create_session(None).unwrap();
    let mut sub = session.subscribe(None);
    let events = run_turn(&session, &mut sub, "go").await;
    assert_eq!(common::outcome(&events), Some(TurnOutcome::Failed));
    assert!(!h.workspace.join("out.txt").exists());
    session.wait_idle().await;

    session.continue_turn().unwrap();
    let events = until_finished(&mut sub).await;
    assert_eq!(common::outcome(&events), Some(TurnOutcome::Completed));
    let requests = h.provider.requests();
    assert_eq!(user_texts(&requests[1].messages), ["go"]);
    assert!(matches!(
        requests[1].messages.last(),
        Some(Message::ToolResult { call_id, content, is_error: true, .. })
            if call_id == "c1"
                && matches!(&content[0], InputContent::Text { text } if text.contains("output token limit"))
    ));
}

#[tokio::test]
async fn there_is_nothing_to_continue_after_a_completed_turn() {
    let h = Harness::new(test_config(PolicyAction::Allow), vec![text("done")]);
    let session = h.agent.create_session(None).unwrap();
    let err = session.continue_turn().unwrap_err();
    assert!(err.to_string().contains("nothing to continue"), "{err}");
    let mut sub = session.subscribe(None);
    run_turn(&session, &mut sub, "go").await;
    session.wait_idle().await;
    let err = session.continue_turn().unwrap_err();
    assert!(err.to_string().contains("nothing to continue"), "{err}");
    assert_eq!(h.provider.requests().len(), 1);
}

#[tokio::test]
async fn continues_a_turn_that_a_restart_stopped() {
    let config = test_config(PolicyAction::Allow);
    let h = Harness::new(config.clone(), vec![Script::Hang]);
    let session = h.agent.create_session(None).unwrap();
    session.send_prompt(vec![ContentPart::text("go")]).unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    h.agent.flush().await;
    let id = session.id().clone();

    let (agent, provider) = h.reopen(config, vec![text("done")]);
    let restored = agent.session(&id).unwrap();
    assert_eq!(restored.info().state, SessionState::Idle);
    let mut sub = restored.subscribe(None);
    sub.backlog.clear();
    restored.continue_turn().unwrap();
    let events = until_finished(&mut sub).await;
    assert_eq!(common::outcome(&events), Some(TurnOutcome::Completed));
    assert_eq!(user_texts(&provider.requests()[0].messages), ["go"]);
    agent.shutdown().await;
}

#[tokio::test]
async fn a_rewind_goes_back_across_a_continued_turn() {
    let h = Harness::new(
        test_config(PolicyAction::Allow),
        vec![Script::Hang, text("done"), text("again")],
    );
    let session = h.agent.create_session(None).unwrap();
    let mut sub = session.subscribe(None);
    session.send_prompt(vec![ContentPart::text("go")]).unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    session.interrupt();
    until_finished(&mut sub).await;
    session.wait_idle().await;
    session.continue_turn().unwrap();
    until_finished(&mut sub).await;
    session.wait_idle().await;
    run_turn(&session, &mut sub, "second").await;
    session.wait_idle().await;

    let first = sub_seq_of(&session, "go");
    let content = session.rewind(first).unwrap();
    assert_eq!(content, vec![ContentPart::text("go")]);
    assert!(session.history().is_empty());
}

fn sub_seq_of(session: &loom_agent_core::Session, prompt: &str) -> u64 {
    session
        .subscribe(None)
        .backlog
        .iter()
        .find(|e| {
            matches!(&e.event, SessionEvent::UserMessage { content }
                if *content == vec![ContentPart::text(prompt)])
        })
        .map(|e| e.seq)
        .unwrap()
}
