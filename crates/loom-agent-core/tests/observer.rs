mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{
    Harness, MODEL_REF, Script, ScriptedProvider, calls, collect_until, run_turn, test_config, text,
};
use loom_agent_core::{
    Agent, AgentNotice, AgentOptions, CompactionReport, CompactionTrigger, RequestReport,
    RequestSource, RequestStatus, SessionObserver,
};
use loom_config::PolicyAction;
use loom_proto::{SessionEvent, SessionId, SessionState};
use serde_json::json;

#[derive(Default)]
struct Recorder {
    created: Mutex<Vec<SessionId>>,
    events: Mutex<Vec<(SessionId, SessionEvent)>>,
    models: Mutex<Vec<(SessionId, String)>>,
    requests: Mutex<Vec<RequestReport>>,
    request_sessions: Mutex<Vec<SessionId>>,
    compactions: Mutex<Vec<CompactionReport>>,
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

    fn model_selected(&self, session: &SessionId, model: &str) {
        self.models
            .lock()
            .unwrap()
            .push((session.clone(), model.to_owned()));
    }

    fn request(&self, session: &SessionId, report: &RequestReport) {
        self.request_sessions.lock().unwrap().push(session.clone());
        self.requests.lock().unwrap().push(report.clone());
    }

    fn compaction(&self, _session: &SessionId, report: &CompactionReport) {
        self.compactions.lock().unwrap().push(report.clone());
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

fn small_window_agent(h: &Harness, recorder: &Arc<Recorder>, scripts: Vec<Script>) -> Agent {
    let mut config = test_config(PolicyAction::Allow);
    config.context.window_tokens = Some(1000);
    config.context.compaction_threshold = 0.5;
    let mut options = AgentOptions::new(&h.workspace, config, h.dirs.clone());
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
async fn observers_hear_which_model_a_session_selects() {
    let h = Harness::new(test_config(PolicyAction::Ask), Vec::new());
    let recorder = Arc::new(Recorder::default());
    let agent = agent_with(&h, &recorder, Vec::new());
    let session = agent.create_session(None).unwrap();
    session.set_model("scripted/other").unwrap();
    let id = session.id().clone();
    let other = (id.clone(), "scripted/other".to_owned());
    assert_eq!(
        *recorder.models.lock().unwrap(),
        [(id, MODEL_REF.to_owned()), other.clone()]
    );

    agent.flush().await;
    drop(session);
    drop(agent);
    let reopened = Arc::new(Recorder::default());
    let _agent = agent_with(&h, &reopened, Vec::new());
    assert_eq!(*reopened.models.lock().unwrap(), [other]);
    assert!(reopened.created.lock().unwrap().is_empty());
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
async fn observers_get_a_report_of_each_compaction() {
    let h = Harness::new(test_config(PolicyAction::Allow), Vec::new());
    let recorder = Arc::new(Recorder::default());
    let mut first = text("first answer");
    if let Script::Reply(message) = &mut first {
        message.usage.input = 900;
    }
    let agent = small_window_agent(
        &h,
        &recorder,
        vec![
            first,
            text("SUMMARY: hello"),
            text("second answer"),
            text("third answer"),
            text(" "),
            Script::Status(529),
            Script::Hang,
            text("SUMMARY: more"),
        ],
    );
    let session = agent.create_session(None).unwrap();
    let mut sub = session.subscribe(None);
    run_turn(&session, &mut sub, &"hello ".repeat(200)).await;
    run_turn(&session, &mut sub, "continue").await;
    run_turn(&session, &mut sub, "more").await;
    for interrupted in [false, false, true, false] {
        session.compact(None).unwrap();
        if interrupted {
            tokio::time::sleep(Duration::from_millis(50)).await;
            assert!(session.interrupt());
        }
        session.wait_idle().await;
    }

    let reports = recorder.compactions.lock().unwrap().clone();
    let failure = |i: usize| reports[i].post_tokens.clone().unwrap_err();
    assert_eq!(reports.len(), 5, "{reports:?}");
    assert!(reports.iter().all(|r| r.model == MODEL_REF));
    assert_eq!(reports[0].trigger, CompactionTrigger::Auto);
    assert!(
        reports[1..]
            .iter()
            .all(|r| r.trigger == CompactionTrigger::Manual)
    );
    assert_eq!(reports[0].pre_tokens, 903);
    let post = reports[0].post_tokens.clone().unwrap();
    assert!(post > 0 && post < 903, "{post}");
    assert_eq!(failure(1), "the summary was empty");
    assert_eq!(failure(2), "scripted API error (529): overloaded");
    assert_eq!(failure(3), "the compaction was interrupted");
    assert_eq!(reports[4].pre_tokens, 13);
    assert!(reports[4].post_tokens.is_ok());
    assert!(reports[3].duration >= Duration::from_millis(50));
}

#[tokio::test]
async fn observers_get_a_report_when_old_tool_output_is_trimmed() {
    let h = Harness::new(test_config(PolicyAction::Allow), Vec::new());
    std::fs::write(h.workspace.join("big.txt"), "line\n".repeat(400)).unwrap();
    let mut scripts: Vec<_> = (0..6)
        .map(|i| calls(&[(&format!("c{i}"), "read", json!({"path": "big.txt"}))]))
        .collect();
    scripts.push(text("done"));
    let recorder = Arc::new(Recorder::default());
    let agent = small_window_agent(&h, &recorder, scripts);
    let session = agent.create_session(None).unwrap();
    let mut sub = session.subscribe(None);
    run_turn(&session, &mut sub, "read it many times").await;

    let reports = recorder.compactions.lock().unwrap().clone();
    assert!(!reports.is_empty());
    assert!(
        reports.iter().all(|r| {
            r.trigger == CompactionTrigger::Auto
                && matches!(r.post_tokens, Ok(post) if post > 0 && post < r.pre_tokens)
        }),
        "{reports:?}"
    );
}

#[tokio::test]
async fn observers_get_a_report_of_each_notes_cleanup() {
    let h = Harness::new(test_config(PolicyAction::Allow), Vec::new());
    let recorder = Arc::new(Recorder::default());
    let edit = |line: &str| {
        calls(&[(
            "e",
            "notes_edit",
            json!({"patch": format!("@@\n # A\n+- {line}\n")}),
        )])
    };
    let mut options = AgentOptions::new(
        &h.workspace,
        test_config(PolicyAction::Allow),
        h.dirs.clone(),
    );
    options.providers.push(ScriptedProvider::new(vec![
        edit("one"),
        text("ok"),
        text("NO CHANGES"),
        edit("two"),
        text("ok"),
        Script::Status(529),
    ]));
    options.observer = Some(recorder.clone());
    let agent = Agent::new(options).unwrap();
    agent.set_notes("# A\n".into()).unwrap();
    for reports in [3, 6] {
        let session = agent.create_session(None).unwrap();
        run_turn(&session, &mut session.subscribe(None), "go").await;
        agent.set_archived(session.id(), true).await.unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            while recorder.requests.lock().unwrap().len() < reports {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the cleanup was not reported");
        assert_eq!(
            recorder.request_sessions.lock().unwrap().last(),
            Some(session.id())
        );
    }

    let reports = recorder.requests.lock().unwrap().clone();
    let (cleaned, failed) = (&reports[2], &reports[5]);
    assert_eq!(cleaned.source, RequestSource::Notes);
    assert_eq!(cleaned.status, RequestStatus::Completed);
    assert_eq!(cleaned.model, MODEL_REF);
    assert_eq!((cleaned.usage.input, cleaned.usage.output), (10, 3));
    assert_eq!(failed.source, RequestSource::Notes);
    assert!(matches!(
        failed.status,
        RequestStatus::Failed {
            status_code: Some(529),
            ..
        }
    ));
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
