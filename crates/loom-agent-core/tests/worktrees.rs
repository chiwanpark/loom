mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use common::{Harness, MODEL_REF, run_turn, test_config, text};
use loom_agent_core::Session;
use loom_config::PolicyAction;
use loom_llm::{InputContent, Message};
use loom_proto::{NewWorktree, SessionEvent};

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn repository(workspace: &Path) {
    let app = workspace.join("app");
    std::fs::create_dir_all(&app).unwrap();
    git(&app, &["init", "-q", "-b", "main"]);
    git(&app, &["config", "user.email", "dev@example.com"]);
    git(&app, &["config", "user.name", "Dev"]);
    std::fs::write(app.join("README.md"), "hello\n").unwrap();
    git(&app, &["add", "."]);
    git(&app, &["commit", "-q", "-m", "first"]);
}

fn harness(scripts: Vec<common::Script>) -> Harness {
    Harness::with_workspace(
        test_config(PolicyAction::Allow),
        scripts,
        repository,
        |_| {},
    )
}

async fn worktree_session(h: &Harness, branch: &str) -> Session {
    let session = h
        .agent
        .create_session_in(
            Some(MODEL_REF),
            Some("app"),
            Some(NewWorktree {
                branch: branch.into(),
                base: None,
            }),
        )
        .await
        .unwrap();
    let mut sub = session.subscribe(None);
    run_turn(&session, &mut sub, "hi").await;
    session
}

fn commit_in(path: &Path, file: &str) -> String {
    std::fs::write(path.join(file), "x").unwrap();
    git(path, &["add", "."]);
    git(path, &["commit", "-q", "-m", file]);
    git(path, &["rev-parse", "HEAD"])
}

fn worktree_notices(session: &Session) -> Vec<String> {
    session
        .history()
        .into_iter()
        .flat_map(|message| match message {
            Message::User { content } => content,
            _ => Vec::new(),
        })
        .filter_map(|part| match part {
            InputContent::Text { text } if text.starts_with("[Worktree made again]") => Some(text),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn an_archived_session_gives_back_its_clean_worktree_and_gets_it_again() {
    let h = harness(vec![text("hello")]);
    let session = worktree_session(&h, "feature").await;
    let path = session.directory();
    let app = h.agent.workspace_root().join("app");
    commit_in(&path, "feature.txt");

    h.agent.set_archived(session.id(), true).await.unwrap();
    assert!(!path.exists());
    assert_eq!(git(&app, &["branch", "--list", "feature"]), "feature");
    h.agent.shutdown().await;

    let (agent, _) = h.reopen(test_config(PolicyAction::Allow), vec![]);
    let info = agent.set_archived(session.id(), false).await.unwrap();
    assert!(!info.archived);
    assert_eq!(PathBuf::from(&info.directory), path);
    assert!(path.join("feature.txt").is_file());
    assert_eq!(git(&path, &["symbolic-ref", "--short", "HEAD"]), "feature");
    assert!(worktree_notices(&agent.session(session.id()).unwrap()).is_empty());
}

#[tokio::test]
async fn a_removed_worktree_keeps_the_notes_of_its_repository() {
    let h = harness(vec![text("hello")]);
    let session = worktree_session(&h, "feature").await;
    let path = session.directory();
    let directory = path.to_str().unwrap();
    h.agent
        .set_notes_in(Some(directory), "- mine\n".into())
        .unwrap();
    assert_eq!(
        h.agent.notes_directory(Some(directory)).unwrap(),
        h.agent.notes_directory(Some("app")).unwrap()
    );

    h.agent.set_archived(session.id(), true).await.unwrap();
    assert!(!path.exists());
    assert_eq!(h.agent.notes_in(Some("app")).unwrap(), "- mine\n");
    assert_eq!(h.agent.notes_in(Some(directory)).unwrap(), "- mine\n");
    h.agent.shutdown().await;

    let (agent, _) = h.reopen(test_config(PolicyAction::Allow), vec![]);
    assert_eq!(agent.notes_in(Some(directory)).unwrap(), "- mine\n");
    agent.set_archived(session.id(), false).await.unwrap();
    assert!(path.exists());
    assert_eq!(agent.notes_in(Some(directory)).unwrap(), "- mine\n");
}

#[tokio::test]
async fn a_worktree_with_changes_or_in_use_stays() {
    let h = harness(vec![text("one"), text("two")]);
    let session = worktree_session(&h, "feature").await;
    let path = session.directory();
    std::fs::write(path.join("draft.txt"), "x").unwrap();
    h.agent.set_archived(session.id(), true).await.unwrap();
    assert!(path.join("draft.txt").is_file());
    let info = h.agent.set_archived(session.id(), false).await.unwrap();
    assert_eq!(PathBuf::from(&info.directory), path);
    std::fs::remove_file(path.join("draft.txt")).unwrap();

    let other = h.agent.create_session(Some(MODEL_REF)).unwrap();
    h.agent
        .set_session_directory(other.id(), &path.display().to_string())
        .unwrap();
    let mut sub = other.subscribe(None);
    run_turn(&other, &mut sub, "hi").await;
    h.agent.set_archived(session.id(), true).await.unwrap();
    assert!(path.is_dir());
}

#[tokio::test]
async fn a_deleted_branch_is_made_again_and_the_session_hears_of_it() {
    let h = harness(vec![text("hello")]);
    let session = worktree_session(&h, "feature").await;
    let path = session.directory();
    let app = h.agent.workspace_root().join("app");
    let old = commit_in(&path, "feature.txt");

    h.agent.set_archived(session.id(), true).await.unwrap();
    assert!(!path.exists());
    git(&app, &["branch", "-q", "-D", "feature"]);
    let main = commit_in(&app, "main.txt");

    let mut sub = session.subscribe(None);
    let info = h.agent.set_archived(session.id(), false).await.unwrap();
    assert_eq!(PathBuf::from(&info.directory), path);
    assert_eq!(git(&path, &["symbolic-ref", "--short", "HEAD"]), "feature");
    assert_eq!(git(&path, &["rev-parse", "HEAD"]), main);
    assert!(!path.join("feature.txt").exists());

    let warning = loop {
        if let SessionEvent::Warning { message } = common::next_event(&mut sub).await {
            break message;
        }
    };
    assert!(warning.contains("The branch feature"), "{warning}");
    assert!(warning.contains(&old), "{warning}");
    assert_eq!(
        worktree_notices(&session),
        [format!(
            "[Worktree made again] The user did not write this message. {warning}"
        )]
    );
    assert_eq!(info.title.as_deref(), Some("hi"));
}
