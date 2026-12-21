mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{
    Harness, MODEL_REF, Script, ScriptedProvider, calls, collect_until, run_turn, test_config, text,
};
use loom_agent_core::{
    Agent, AgentNotice, AgentOptions, RequestReport, RequestSource, RequestStatus, SessionObserver,
};
use loom_config::PolicyAction;
use loom_proto::{SessionEvent, SessionId, SessionState};
use serde_json::json;

#[derive(Default)]
struct Recorder {
    created: Mutex<Vec<SessionId>>,
    events: Mutex<Vec<(SessionId, SessionEvent)>>,
    requests: Mutex<Vec<RequestReport>>,
    seen: Mutex<Vec<SessionId>>,
}

impl SessionObserver for Recorder {
    fn session_created(&self, session: &SessionId) {
        self.created.lock().unwrap().push(session.clone());
    }

    fn event(&self, session: &SessionId, event: &SessionEvent) {
        self.events
            .lock()
            .unwrap()
            .push((session.clone(), event.clone()));
    }

    fn request(&self, _session: &SessionId, report: &RequestReport) {
        self.requests.lock().unwrap().push(report.clone());
    }

    fn seen(&self, session: &SessionId) {
        self.seen.lock().unwrap().push(session.clone());
    }
}

fn agent_with(h: &Harness, recorder: &Arc<Recorder>, scripts: Vec<common::Script>) -> Agent {
    let mut options =
        AgentOptions::new(&h.workspace, test_config(PolicyAction::Ask), h.dirs.clone());
    options.providers.push(ScriptedProvider::new(scripts));
    options.observer = Some(recorder.clone());
    Agent::new(options).unwrap()
}

// Observers run without the session lock; if a turn held it while changing
// state, `info()` would deadlock and this test would hang. A completed
// session becomes idle once a client marks it seen.
#[tokio::test]
async fn state_changes_are_announced_to_every_client() {
    let h = Harness::new(test_config(PolicyAction::Ask), vec![text("hi")]);
    let mut notices = h.agent.notices();
    let session = h.agent.create_session(None).unwrap();
    let mut sub = session.subscribe(None);
    run_turn(&session, &mut sub, "hello").await;

    let mut states = Vec::new();
    let mut marked = false;
    while !states.ends_with(&[SessionState::Idle]) || states.len() < 2 {
        if !marked && states.ends_with(&[SessionState::Completed]) {
            session.mark_seen();
            marked = true;
        }
        let notice = tokio::time::timeout(Duration::from_secs(10), notices.recv())
            .await
            .expect("timed out waiting for a notice")
            .unwrap();
        if let AgentNotice::SessionUpdated(info) = notice {
            assert_eq!(info.id, *session.id());
            states.push(info.state);
        }
    }
    // The first notice announces the new session; the rest follow its state.
    assert_eq!(
        states,
        [
            SessionState::Idle,
            SessionState::Thinking,
            SessionState::Responding,
            SessionState::Completed,
            SessionState::Idle
        ]
    );
    // Marking an idle session seen changes nothing.
    session.mark_seen();
    assert_eq!(session.info().state, SessionState::Idle);
}

#[tokio::test]
async fn observers_hear_that_a_session_was_seen_in_any_state() {
    let h = Harness::new(test_config(PolicyAction::Ask), Vec::new());
    let recorder = Arc::new(Recorder::default());
    let agent = agent_with(&h, &recorder, Vec::new());
    let session = agent.create_session(None).unwrap();
    session.mark_seen();
    assert_eq!(*recorder.seen.lock().unwrap(), [session.id().clone()]);

    let id = session.id().clone();
    drop(agent);
    let reopened = Arc::new(Recorder::default());
    let agent = agent_with(&h, &reopened, Vec::new());
    agent.session(&id).unwrap().mark_seen();
    assert_eq!(*reopened.seen.lock().unwrap(), [id]);
}

#[tokio::test]
async fn observers_get_a_report_of_each_model_request() {
    let h = Harness::new(test_config(PolicyAction::Allow), Vec::new());
    let recorder = Arc::new(Recorder::default());
    let agent = agent_with(
        &h,
        &recorder,
        vec![
            text("hi"),
            text("again"),
            text("SUMMARY: hello"),
            Script::Break("connection reset".into()),
            Script::Status(529),
            Script::Hang,
        ],
    );
    let session = agent.create_session(None).unwrap();
    let mut sub = session.subscribe(None);
    run_turn(&session, &mut sub, "hello").await;
    run_turn(&session, &mut sub, "continue").await;
    session.compact(None).unwrap();
    collect_until(&mut sub, |e| {
        matches!(e, SessionEvent::ContextCompacted { .. })
    })
    .await;
    session.wait_idle().await;
    run_turn(&session, &mut sub, "break").await;
    run_turn(&session, &mut sub, "fail").await;
    session
        .send_prompt(vec![loom_proto::ContentPart::text("hang")])
        .unwrap();
    collect_until(&mut sub, |e| {
        matches!(
            e,
            SessionEvent::StateChanged {
                state: SessionState::Thinking
            }
        )
    })
    .await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(session.interrupt());
    collect_until(&mut sub, |e| matches!(e, SessionEvent::TurnFinished { .. })).await;

    let reports = recorder.requests.lock().unwrap().clone();
    let summary: Vec<_> = reports
        .iter()
        .map(|r| (r.source, r.status.clone(), r.responded()))
        .collect();
    assert_eq!(
        summary,
        [
            (RequestSource::Main, RequestStatus::Completed, true),
            (RequestSource::Main, RequestStatus::Completed, true),
            (RequestSource::Compact, RequestStatus::Completed, true),
            (
                RequestSource::Main,
                RequestStatus::Failed {
                    error: "scripted stream error: connection reset".into(),
                    status_code: None,
                },
                true
            ),
            (
                RequestSource::Main,
                RequestStatus::Failed {
                    error: "scripted API error (529): overloaded".into(),
                    status_code: Some(529),
                },
                false
            ),
            (RequestSource::Main, RequestStatus::Cancelled, false),
        ]
    );
    assert!(reports.iter().all(|r| r.model == MODEL_REF));
    assert_eq!((reports[0].usage.input, reports[0].usage.output), (10, 3));
    let broken = reports[3].usage;
    assert_eq!((broken.input, broken.output), (7, 2));
    assert_eq!(reports[5].usage, loom_proto::Usage::default());
    assert!(
        reports
            .iter()
            .all(|r| r.duration >= r.first_chunk.unwrap_or_default())
    );
    let ids: Vec<_> = reports
        .iter()
        .map(|r| (r.trace.request_id.clone().unwrap(), r.trace.attempts))
        .collect();
    let expected: Vec<_> = (1..=6).map(|n| (format!("req_{n}"), 1)).collect();
    assert_eq!(ids, expected);
}

#[tokio::test]
async fn observers_see_live_events_but_not_restored_ones() {
    let h = Harness::new(test_config(PolicyAction::Ask), Vec::new());
    let recorder = Arc::new(Recorder::default());
    let agent = agent_with(
        &h,
        &recorder,
        vec![calls(&[(
            "c1",
            "write",
            json!({"path": "a.txt", "content": "x"}),
        )])],
    );
    let session = agent.create_session(None).unwrap();
    assert_eq!(*recorder.created.lock().unwrap(), [session.id().clone()]);
    let mut sub = session.subscribe(None);
    session
        .send_prompt(vec![loom_proto::ContentPart::text("go")])
        .unwrap();
    collect_until(&mut sub, |e| {
        matches!(e, SessionEvent::ApprovalRequired { .. })
    })
    .await;
    agent.flush().await;

    let seen: Vec<_> = recorder
        .events
        .lock()
        .unwrap()
        .iter()
        .map(|(id, event)| {
            assert_eq!(id, session.id());
            event.clone()
        })
        .filter(|event| !event.is_ephemeral())
        .collect();
    let recorded: Vec<_> = session
        .subscribe(None)
        .backlog
        .into_iter()
        .map(|e| e.event)
        .collect();
    assert_eq!(seen, recorded);

    // Reopening repairs the unfinished turn, which must not be reported again.
    let id = session.id().clone();
    drop(agent);
    let reopened = Arc::new(Recorder::default());
    let agent = agent_with(&h, &reopened, vec![text("ok")]);
    assert!(reopened.events.lock().unwrap().is_empty());
    assert!(reopened.created.lock().unwrap().is_empty());

    let restored = agent.session(&id).unwrap();
    let mut sub = restored.subscribe(Some(restored.info().last_seq));
    run_turn(&restored, &mut sub, "again").await;
    let events = reopened.events.lock().unwrap();
    assert!(matches!(
        events.first(),
        Some((_, SessionEvent::UserMessage { .. }))
    ));
    assert!(reopened.created.lock().unwrap().is_empty());
}
