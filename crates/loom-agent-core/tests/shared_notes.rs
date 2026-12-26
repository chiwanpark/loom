mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use common::{Harness, MODEL_REF, calls, run_turn, test_config, text};
use loom_agent_core::{
    RequestReport, RequestSource, SessionObserver, SharedNotes, SharedText, SyncOutcome,
};
use loom_config::PolicyAction;
use loom_llm::{CompletionRequest, InputContent, Message};
use loom_proto::{SessionEvent, SessionId};
use serde_json::json;

#[derive(Default)]
struct Shared {
    base: SharedText,
    oracle: SharedText,
    refusals: usize,
    saves: Vec<(String, u64)>,
    directories: Vec<String>,
    fails: Option<String>,
}

#[derive(Default)]
struct FakeShared(Mutex<Shared>);

impl FakeShared {
    fn new(base: &str, oracle: SharedText, refusals: usize) -> Arc<Self> {
        Arc::new(Self(Mutex::new(Shared {
            base: SharedText {
                text: base.into(),
                revision: 1,
            },
            oracle,
            refusals,
            saves: Vec::new(),
            directories: Vec::new(),
            fails: None,
        })))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Shared> {
        self.0.lock().unwrap()
    }
}

#[async_trait]
impl SharedNotes for FakeShared {
    fn base(&self, _directory: &str) -> SharedText {
        self.lock().base.clone()
    }

    fn set_base(&self, _directory: &str, base: SharedText) {
        self.lock().base = base;
    }

    async fn latest(&self, directory: &str) -> Result<SharedText, String> {
        let shared = self.lock();
        if shared.fails.as_deref() == Some(directory) {
            return Err("no answer".into());
        }
        Ok(shared.oracle.clone())
    }

    async fn save(&self, directory: &str, text: &str, base: u64) -> Result<Option<u64>, String> {
        let mut shared = self.lock();
        shared.directories.push(directory.to_owned());
        shared.saves.push((text.to_owned(), base));
        if shared.refusals > 0 {
            shared.refusals -= 1;
            let revision = shared.oracle.revision + 1;
            shared.oracle = SharedText {
                text: format!("# Theirs\n- change {revision}\n"),
                revision,
            };
            return Ok(None);
        }
        if base != shared.oracle.revision {
            return Ok(None);
        }
        shared.oracle = SharedText {
            text: text.to_owned(),
            revision: base + 1,
        };
        Ok(Some(base + 1))
    }
}

fn harness(shared: &Arc<FakeShared>, scripts: Vec<common::Script>) -> Harness {
    let shared = shared.clone();
    Harness::with_workspace(
        test_config(PolicyAction::Allow),
        scripts,
        |_| {},
        move |options| options.shared_notes = Some(shared),
    )
}

fn sent(request: &CompletionRequest) -> &str {
    let Message::User { content } = &request.messages[0] else {
        panic!("{:?}", request.messages);
    };
    let InputContent::Text { text } = &content[0] else {
        panic!("{content:?}");
    };
    text
}

async fn wait_for_save(shared: &FakeShared) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while shared.lock().saves.is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the notes were not saved");
}

#[tokio::test]
async fn archiving_a_session_cleans_up_merges_and_saves_the_shared_notes() {
    let shared = FakeShared::new(
        "# A\n- one\n",
        SharedText {
            text: "# A\n- one\n\n# B\n- other\n".into(),
            revision: 2,
        },
        0,
    );
    let h = harness(
        &shared,
        vec![
            calls(&[(
                "e",
                "notes_edit",
                json!({"patch": "@@\n # A\n-- one\n+- two\n"}),
            )]),
            text("Done."),
            text("@@ -1,2 +1,5 @@\n # A\n - two\n+\n+# B\n+- other\n"),
        ],
    );
    h.agent.set_notes("# A\n- one\n".into()).unwrap();
    let session = h.agent.create_session(Some(MODEL_REF)).unwrap();
    run_turn(&session, &mut session.subscribe(None), "change A").await;
    h.agent.set_archived(session.id(), true).await.unwrap();

    let merged = "# A\n- two\n\n# B\n- other\n";
    wait_for_save(&shared).await;
    assert_eq!(h.agent.notes(), merged);
    let state = shared.lock();
    assert_eq!(
        state.directories,
        [h.agent.workspace_root().display().to_string()]
    );
    assert_eq!(state.saves, vec![(merged.to_owned(), 2)]);
    assert_eq!(
        state.base,
        SharedText {
            text: merged.into(),
            revision: 3
        }
    );
    let requests = h.provider.requests();
    assert_eq!(requests.len(), 3);
    let text = sent(&requests[2]);
    for part in [
        "<session_title>\nchange A\n</session_title>",
        "<base_shared_notes>\n# A\n- one\n</base_shared_notes>",
        "<latest_shared_notes>\n# A\n- one\n\n# B\n- other\n</latest_shared_notes>",
        "<notes>\n# A\n- two\n</notes>",
    ] {
        assert!(text.contains(part), "{part:?} in {text}");
    }
}

#[tokio::test]
async fn archiving_a_session_saves_the_notes_that_the_user_set() {
    let shared = FakeShared::new(
        "",
        SharedText {
            text: String::new(),
            revision: 1,
        },
        0,
    );
    let h = harness(&shared, vec![text("Hello.")]);
    let session = h.agent.create_session(Some(MODEL_REF)).unwrap();
    run_turn(&session, &mut session.subscribe(None), "hi").await;
    h.agent.set_notes("# Mine\n".into()).unwrap();
    h.agent.set_archived(session.id(), true).await.unwrap();

    wait_for_save(&shared).await;
    assert_eq!(shared.lock().saves, [("# Mine\n".to_owned(), 1)]);
    assert_eq!(h.agent.notes(), "# Mine\n");
    assert_eq!(h.provider.requests().len(), 1);
}

#[tokio::test]
async fn archiving_an_empty_session_saves_the_notes_that_the_user_set() {
    let shared = FakeShared::new("", SharedText::default(), 0);
    let h = harness(&shared, vec![]);
    let session = h.agent.create_session(Some(MODEL_REF)).unwrap();
    h.agent.set_notes("# Mine\n".into()).unwrap();
    h.agent.set_archived(session.id(), true).await.unwrap();

    wait_for_save(&shared).await;
    assert_eq!(shared.lock().saves[0].0, "# Mine\n");
}

#[tokio::test]
async fn a_directory_that_fails_does_not_stop_the_notes_of_the_others() {
    let shared = FakeShared::new("", SharedText::default(), 0);
    let h = harness(&shared, vec![]);
    let root = h.agent.notes_directory(None).unwrap();
    let app = h.agent.notes_directory(Some("app")).unwrap();
    shared.lock().fails = Some(root.clone());
    h.agent.set_notes("# Root\n".into()).unwrap();
    h.agent.set_notes_in(Some("app"), "# App\n".into()).unwrap();

    let err = h.agent.save_shared_notes().await.unwrap_err();
    assert_eq!(err, format!("{root}: no answer"));
    assert_eq!(shared.lock().directories, [app]);
}

#[tokio::test]
async fn a_refused_save_merges_the_latest_notes_and_tries_again() {
    let shared = FakeShared::new(
        "# A\n",
        SharedText {
            text: "# A\n".into(),
            revision: 1,
        },
        1,
    );
    let h = harness(
        &shared,
        vec![text("@@ -1,2 +1,4 @@\n # A\n - mine\n+\n+# Theirs\n")],
    );
    h.agent.set_notes("# A\n".into()).unwrap();
    assert_eq!(
        h.agent.save_shared_notes().await.unwrap(),
        SyncOutcome::Unchanged
    );
    h.agent.set_notes("# A\n- mine\n".into()).unwrap();
    assert_eq!(
        h.agent.save_shared_notes().await.unwrap(),
        SyncOutcome::Saved
    );
    let state = shared.lock();
    assert_eq!(
        state.saves,
        vec![
            ("# A\n- mine\n".to_owned(), 1),
            ("# A\n- mine\n\n# Theirs\n".to_owned(), 2),
        ]
    );
    assert_eq!(state.oracle.revision, 3);
    assert_eq!(state.base.revision, 3);
    let requests = h.provider.requests();
    assert_eq!(requests.len(), 1);
    let text = sent(&requests[0]);
    assert!(!text.contains("<session_title>"), "{text}");
    assert!(
        text.contains("<latest_shared_notes>\n# Theirs\n- change 2\n</latest_shared_notes>"),
        "{text}"
    );
}

#[tokio::test]
async fn the_oracle_keeps_its_notes_when_each_save_is_refused() {
    let shared = FakeShared::new(
        "",
        SharedText {
            text: String::new(),
            revision: 1,
        },
        3,
    );
    let h = harness(
        &shared,
        vec![text("NO CHANGES"), text("NO CHANGES"), text("NO CHANGES")],
    );
    h.agent.set_notes("# Mine\n".into()).unwrap();
    assert_eq!(
        h.agent.save_shared_notes().await.unwrap(),
        SyncOutcome::Refused
    );
    let state = shared.lock();
    assert_eq!(state.saves.len(), 3);
    assert_eq!(state.oracle.text, "# Theirs\n- change 4\n");
    assert_eq!(state.base.revision, 1);
    assert_eq!(h.agent.notes(), "# Mine\n");
}

#[derive(Default)]
struct Requests(Mutex<Vec<(SessionId, RequestReport)>>);

impl SessionObserver for Requests {
    fn event(&self, _session: &SessionId, _event: &SessionEvent) {}

    fn request(&self, session: &SessionId, report: &RequestReport) {
        self.0
            .lock()
            .unwrap()
            .push((session.clone(), report.clone()));
    }
}

#[tokio::test]
async fn merges_are_reported_with_the_latest_session_or_a_new_id() {
    let shared = FakeShared::new("", SharedText::default(), 1);
    let requests = Arc::new(Requests::default());
    let (notes, observer) = (shared.clone(), requests.clone());
    let h = Harness::with_workspace(
        test_config(PolicyAction::Allow),
        vec![text("NO CHANGES"), text("NO CHANGES")],
        |_| {},
        move |options| {
            options.shared_notes = Some(notes);
            options.observer = Some(observer);
        },
    );
    h.agent.set_notes("# Mine\n".into()).unwrap();
    h.agent.save_shared_notes().await.unwrap();
    let session = h.agent.create_session(Some(MODEL_REF)).unwrap();
    h.agent.set_notes("# Mine\n- more\n".into()).unwrap();
    shared.lock().refusals = 1;
    h.agent.save_shared_notes().await.unwrap();

    let reports = requests.0.lock().unwrap();
    assert_eq!(reports.len(), 2, "{reports:?}");
    assert!(reports.iter().all(|(_, report)| {
        report.source == RequestSource::Notes
            && report.model == MODEL_REF
            && report.usage.output == 3
    }));
    assert!(!reports[0].0.0.is_empty());
    assert_ne!(reports[0].0, *session.id());
    assert_eq!(reports[1].0, *session.id());
}
