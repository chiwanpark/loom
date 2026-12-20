mod common;

use std::time::Duration;

use common::{Harness, Script, calls, collect_until, run_turn, test_config, text};
use loom_config::PolicyAction;
use loom_llm::{InputContent, Message};
use loom_proto::{Delivery, JobState, SessionEvent, SessionState, TurnOutcome};
use loom_tools::jobs::{JOB_NOTICE_PREFIX, JOB_REMINDER_PREFIX};
use serde_json::json;

fn background(id: &str, command: &str) -> Script {
    calls(&[(id, "shell", json!({"command": command, "background": true}))])
}

fn last_user_text(messages: &[Message]) -> String {
    match messages.last() {
        Some(Message::User { content }) => match &content[0] {
            InputContent::Text { text } => text.clone(),
            other => panic!("not text: {other:?}"),
        },
        other => panic!("the last message is not the user's: {other:?}"),
    }
}

fn finished(events: &[SessionEvent]) -> Vec<(u64, JobState)> {
    events
        .iter()
        .filter_map(|e| match e {
            SessionEvent::JobFinished { job, .. } => Some((job.id, job.state)),
            _ => None,
        })
        .collect()
}

async fn until_finished(sub: &mut loom_agent_core::Subscription) -> Vec<SessionEvent> {
    collect_until(sub, |e| matches!(e, SessionEvent::TurnFinished { .. })).await
}

#[tokio::test]
async fn a_job_that_ends_while_the_session_is_idle_starts_a_turn() {
    let h = Harness::new(
        test_config(PolicyAction::Allow),
        vec![
            background("c1", "sleep 3; echo built"),
            text("it runs"),
            text("the build is done"),
        ],
    );
    let session = h.agent.create_session(None).unwrap();
    let mut sub = session.subscribe(None);
    let events = run_turn(&session, &mut sub, "build it").await;
    assert_eq!(common::outcome(&events), Some(TurnOutcome::Completed));
    let result = events
        .iter()
        .find_map(|e| match e {
            SessionEvent::ToolCallFinished { result, .. } => Some(result.content.clone()),
            _ => None,
        })
        .unwrap();
    assert!(result.starts_with("Started job 1"), "{result}");
    assert_eq!(session.running_jobs(), 1);

    let events = until_finished(&mut sub).await;
    assert_eq!(finished(&events), [(1, JobState::Exited { code: 0 })]);
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, SessionEvent::UserMessage { .. }))
    );
    assert_eq!(common::outcome(&events), Some(TurnOutcome::Completed));
    let requests = h.provider.requests();
    assert_eq!(requests.len(), 3);
    let notice = last_user_text(&requests[2].messages);
    assert!(notice.starts_with(JOB_NOTICE_PREFIX), "{notice}");
    assert!(notice.contains("exit code 0"), "{notice}");
    assert!(notice.contains("built"), "{notice}");
    assert_eq!(session.info().title.as_deref(), Some("build it"));
}

#[tokio::test]
async fn a_job_that_ends_during_a_turn_is_told_at_the_next_step() {
    let h = Harness::new(
        test_config(PolicyAction::Allow),
        vec![
            background("c1", "sleep 2.5; echo ready"),
            calls(&[("c2", "shell", json!({"command": "sleep 1.5"}))]),
            text("seen"),
        ],
    );
    let session = h.agent.create_session(None).unwrap();
    let mut sub = session.subscribe(None);
    let events = run_turn(&session, &mut sub, "go").await;
    assert_eq!(common::outcome(&events), Some(TurnOutcome::Completed));
    assert_eq!(finished(&events), [(1, JobState::Exited { code: 0 })]);
    let requests = h.provider.requests();
    assert_eq!(requests.len(), 3);
    let notice = last_user_text(&requests[2].messages);
    assert!(notice.contains("ready"), "{notice}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(h.provider.requests().len(), 3);
    assert!(!session.is_busy());
}

#[tokio::test]
async fn a_wait_returns_the_report_and_no_notice_follows() {
    let h = Harness::new(
        test_config(PolicyAction::Allow),
        vec![
            background("c1", "sleep 2.5; echo built"),
            calls(&[("c2", "job_status", json!({"id": 1, "wait": 60}))]),
            text("built"),
        ],
    );
    let session = h.agent.create_session(None).unwrap();
    let mut sub = session.subscribe(None);
    let events = run_turn(&session, &mut sub, "build it").await;
    assert_eq!(common::outcome(&events), Some(TurnOutcome::Completed));
    assert!(events.iter().any(|e| matches!(
        e,
        SessionEvent::StateChanged {
            state: SessionState::WaitingForJob
        }
    )));
    assert!(finished(&events).is_empty());
    let requests = h.provider.requests();
    assert_eq!(requests.len(), 3);
    let Some(Message::ToolResult { content, .. }) = requests[2].messages.last() else {
        panic!("the last message is not the result of the wait");
    };
    let InputContent::Text { text: report } = &content[0] else {
        panic!("the result is not text");
    };
    assert!(report.contains("exit code 0"), "{report}");
    assert!(report.contains("built"), "{report}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(h.provider.requests().len(), 3);
}

#[tokio::test]
async fn a_steering_message_stops_a_wait_and_a_queued_one_does_not() {
    let h = Harness::new(
        test_config(PolicyAction::Allow),
        vec![
            background("c1", "sleep 30"),
            calls(&[("c2", "job_status", json!({"id": 1, "wait": 60}))]),
            text("an answer"),
            text("the queued answer"),
        ],
    );
    let session = h.agent.create_session(None).unwrap();
    let mut sub = session.subscribe(None);
    session
        .send_prompt(vec![loom_proto::ContentPart::text("generate")])
        .unwrap();
    collect_until(&mut sub, |e| {
        matches!(
            e,
            SessionEvent::StateChanged {
                state: SessionState::WaitingForJob
            }
        )
    })
    .await;
    session
        .send_message(
            vec![loom_proto::ContentPart::text("later")],
            Delivery::Queue,
        )
        .unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(h.provider.requests().len(), 2);
    session
        .send_message(
            vec![loom_proto::ContentPart::text("how far?")],
            Delivery::Steer,
        )
        .unwrap();
    let events = until_finished(&mut sub).await;
    assert_eq!(common::outcome(&events), Some(TurnOutcome::Completed));
    let requests = h.provider.requests();
    let messages = &requests[2].messages;
    let Message::ToolResult { content, .. } = &messages[messages.len() - 2] else {
        panic!("the result of the wait is not before the message");
    };
    let InputContent::Text { text: result } = &content[0] else {
        panic!("the result is not text");
    };
    assert!(
        result.starts_with("Stopped waiting: the user sent a message."),
        "{result}"
    );
    assert!(result.contains("Job 1 still runs"), "{result}");
    assert_eq!(last_user_text(messages), "how far?");
    assert_eq!(session.running_jobs(), 1);
    h.agent.shutdown().await;
}

#[tokio::test]
async fn jobs_go_on_after_an_interrupt_and_start_a_turn_when_they_end() {
    let h = Harness::new(
        test_config(PolicyAction::Allow),
        vec![
            background("c1", "sleep 3"),
            Script::Hang,
            text("the job ended"),
        ],
    );
    let session = h.agent.create_session(None).unwrap();
    let mut sub = session.subscribe(None);
    session
        .send_prompt(vec![loom_proto::ContentPart::text("go")])
        .unwrap();
    collect_until(&mut sub, |e| {
        matches!(e, SessionEvent::ToolCallFinished { .. })
    })
    .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(session.interrupt());
    let events = until_finished(&mut sub).await;
    assert_eq!(common::outcome(&events), Some(TurnOutcome::Interrupted));
    assert_eq!(session.running_jobs(), 1);
    let events = until_finished(&mut sub).await;
    assert_eq!(finished(&events), [(1, JobState::Exited { code: 0 })]);
    assert_eq!(common::outcome(&events), Some(TurnOutcome::Completed));
}

#[tokio::test]
async fn the_model_checks_and_stops_its_jobs() {
    let h = Harness::new(
        test_config(PolicyAction::Ask),
        vec![
            calls(&[(
                "c1",
                "shell",
                json!({"command": "echo serving; sleep 30", "background": true}),
            )]),
            calls(&[("c2", "job_status", json!({"id": 1}))]),
            calls(&[("c3", "job_stop", json!({"id": 1}))]),
            text("stopped"),
        ],
    );
    let session = h.agent.create_session(None).unwrap();
    let mut sub = session.subscribe(None);
    session
        .send_prompt(vec![loom_proto::ContentPart::text("serve")])
        .unwrap();
    let events = collect_until(&mut sub, |e| {
        matches!(e, SessionEvent::ApprovalRequired { .. })
    })
    .await;
    let call_id = events
        .iter()
        .find_map(|e| match e {
            SessionEvent::ApprovalRequired { call_id, .. } => Some(call_id.clone()),
            _ => None,
        })
        .unwrap();
    session
        .resolve_approval(&call_id, loom_proto::Decision::Allow)
        .unwrap();
    let events = until_finished(&mut sub).await;
    assert_eq!(common::outcome(&events), Some(TurnOutcome::Completed));
    let results: Vec<String> = events
        .iter()
        .filter_map(|e| match e {
            SessionEvent::ToolCallFinished { result, .. } => Some(result.content.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(results.len(), 3, "{results:?}");
    assert!(results[1].contains("Job 1: running"), "{}", results[1]);
    assert!(results[1].contains("serving"), "{}", results[1]);
    assert!(results[2].contains("stopped"), "{}", results[2]);
    assert!(finished(&events).is_empty());
    assert_eq!(
        h.agent.jobs().get(1).map(|job| job.state),
        Some(JobState::Stopped)
    );
}

#[tokio::test]
async fn clearing_archiving_and_deleting_stop_the_jobs_of_the_session() {
    let h = Harness::new(
        test_config(PolicyAction::Allow),
        vec![
            background("c1", "sleep 30"),
            text("one"),
            background("c2", "sleep 30"),
            text("two"),
            background("c3", "sleep 30"),
            text("three"),
        ],
    );
    let jobs = h.agent.jobs().clone();
    let session = h.agent.create_session(None).unwrap();
    let mut sub = session.subscribe(None);
    run_turn(&session, &mut sub, "first").await;
    session.clear().unwrap();
    let job = jobs.wait(1, Duration::from_secs(10)).await.unwrap();
    assert_eq!(job.state, JobState::Stopped);

    run_turn(&session, &mut sub, "second").await;
    h.agent.set_archived(session.id(), true).await.unwrap();
    let job = jobs.wait(2, Duration::from_secs(10)).await.unwrap();
    assert_eq!(job.state, JobState::Stopped);
    h.agent.set_archived(session.id(), false).await.unwrap();

    run_turn(&session, &mut sub, "third").await;
    assert_eq!(session.running_jobs(), 1);
    h.agent.delete_session(session.id()).unwrap();
    jobs.wait(3, Duration::from_secs(10)).await;
    assert!(jobs.list(None).is_empty());
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(h.provider.requests().len(), 6);
}

#[tokio::test]
async fn the_agent_stops_its_jobs_when_it_stops() {
    let h = Harness::new(
        test_config(PolicyAction::Allow),
        vec![background("c1", "sleep 30"), text("started")],
    );
    let session = h.agent.create_session(None).unwrap();
    let mut sub = session.subscribe(None);
    run_turn(&session, &mut sub, "serve").await;
    h.agent.shutdown().await;
    let job = h.agent.jobs().get(1).unwrap();
    assert_eq!(job.state, JobState::Stopped);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(h.provider.requests().len(), 2);
}

#[tokio::test]
async fn a_compacted_context_tells_the_model_about_running_jobs() {
    let mut config = test_config(PolicyAction::Allow);
    config.context.window_tokens = Some(1000);
    config.context.compaction_threshold = 0.5;
    let mut started = text("started");
    if let Script::Reply(message) = &mut started {
        message.usage.input = 900;
    }
    let h = Harness::new(
        config,
        vec![
            background("c1", "sleep 30"),
            started,
            text("SUMMARY: a server runs"),
            text("still there"),
        ],
    );
    let session = h.agent.create_session(None).unwrap();
    let mut sub = session.subscribe(None);
    run_turn(&session, &mut sub, "serve").await;
    let events = run_turn(&session, &mut sub, "continue").await;
    assert!(events.iter().any(|e| matches!(
        e,
        SessionEvent::ContextCompacted {
            summarized: true,
            ..
        }
    )));
    let requests = h.provider.requests();
    assert_eq!(requests.len(), 4);
    let Message::User { content } = &requests[3].messages[0] else {
        panic!("the summary is not the user's");
    };
    let InputContent::Text { text: summary } = &content[0] else {
        panic!("the summary is not text");
    };
    assert!(summary.contains("SUMMARY: a server runs"), "{summary}");
    assert!(summary.contains(JOB_REMINDER_PREFIX), "{summary}");
    assert!(summary.contains("Job 1: sleep 30"), "{summary}");
    h.agent.shutdown().await;
}
