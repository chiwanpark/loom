use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;

use crate::error::{CoreError, Result};
use crate::store::WorktreeOrigin;

pub const WORKTREES_DIR: &str = "worktrees";

const GIT_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_STDERR: usize = 2000;

pub fn worktrees_root(root: &Path) -> PathBuf {
    root.join(WORKTREES_DIR)
}

fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

pub fn resolve(root: &Path, input: &str) -> Result<PathBuf> {
    let input = input.trim();
    let joined = if input.is_empty() {
        root.to_path_buf()
    } else {
        normalize(&root.join(input))
    };
    let resolved = joined.canonicalize().unwrap_or(joined);
    if !resolved.starts_with(root) {
        return Err(CoreError::BadDirectory(format!(
            "{} is not in the workspace {}",
            resolved.display(),
            root.display()
        )));
    }
    Ok(resolved)
}

pub fn notes_directory(root: &Path, dir: &Path) -> PathBuf {
    let worktrees = worktrees_root(root);
    let Ok(rest) = dir.strip_prefix(&worktrees) else {
        return dir.to_path_buf();
    };
    let mut parts = rest.components();
    let Some(Component::Normal(name)) = parts.next() else {
        return dir.to_path_buf();
    };
    match source_repository(&worktrees.join(name)) {
        Some(source) if source.starts_with(root) => {
            source.join(parts.as_path()).components().collect()
        }
        _ => dir.to_path_buf(),
    }
}

pub fn notes_key(root: &Path, dir: &Path) -> String {
    notes_directory(root, dir).display().to_string()
}

fn source_repository(worktree: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(worktree.join(".git")).ok()?;
    let gitdir = text.lines().find_map(|line| line.strip_prefix("gitdir:"))?;
    let gitdir = worktree.join(gitdir.trim()).canonicalize().ok()?;
    let common = gitdir
        .ancestors()
        .find(|dir| dir.file_name().is_some_and(|name| name == ".git"))?;
    common.parent().map(Path::to_path_buf)
}

struct Output {
    ok: bool,
    stdout: String,
    stderr: String,
}

async fn git(dir: &Path, args: &[&str]) -> Result<Output> {
    let child = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|err| CoreError::Worktree(format!("cannot run git: {err}")))?;
    let output = tokio::time::timeout(GIT_TIMEOUT, child.wait_with_output())
        .await
        .map_err(|_| CoreError::Worktree(format!("git {} timed out", args[0])))?
        .map_err(|err| CoreError::Worktree(format!("git failed: {err}")))?;
    let mut stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    if stderr.len() > MAX_STDERR {
        let mut cut = MAX_STDERR;
        while !stderr.is_char_boundary(cut) {
            cut -= 1;
        }
        stderr.truncate(cut);
    }
    Ok(Output {
        ok: output.status.success(),
        stdout: String::from_utf8_lossy(&output.stdout).trim().to_owned(),
        stderr,
    })
}

fn slug(branch: &str) -> String {
    let slug: String = branch
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    slug.trim_matches(['-', '.']).to_owned()
}

fn free_path(path: &Path) -> PathBuf {
    let mut free = path.to_path_buf();
    let mut number = 2;
    while free.exists() {
        free = PathBuf::from(format!("{}-{number}", path.display()));
        number += 1;
    }
    free
}

#[derive(Clone, Copy)]
enum Head<'a> {
    NewBranch { branch: &'a str, base: &'a str },
    Branch(&'a str),
    Detached(&'a str),
}

async fn checked(dir: &Path, args: &[&str]) -> Result<Output> {
    let output = git(dir, args).await?;
    if !output.ok {
        return Err(CoreError::Worktree(format!(
            "git {} failed: {}",
            args[0], output.stderr
        )));
    }
    Ok(output)
}

async fn attach_head(repository: &Path, path: &Path, head: Head<'_>) -> Result<()> {
    checked(path, &["clean", "-ffdq"]).await?;
    match head {
        Head::NewBranch { branch, base } => {
            checked(repository, &["branch", "-q", branch, base]).await?;
            let switched = checked(path, &["switch", "-q", "--no-guess", branch]).await;
            if switched.is_err() {
                let _ = git(path, &["switch", "-q", "--detach"]).await;
                let _ = git(repository, &["branch", "-q", "-D", branch]).await;
            }
            switched?;
        }
        Head::Branch(branch) => {
            checked(path, &["switch", "-q", "--no-guess", branch]).await?;
        }
        Head::Detached(_) => {}
    }
    Ok(())
}

async fn clone_worktree(repository: &Path, path: &Path, head: Head<'_>) -> bool {
    let start = match head {
        Head::NewBranch { base, .. } => format!("{base}^{{commit}}"),
        Head::Branch(branch) => format!("refs/heads/{branch}^{{commit}}"),
        Head::Detached(commit) => format!("{commit}^{{commit}}"),
    };
    let commit = match checked(repository, &["rev-parse", "--verify", "-q", &start]).await {
        Ok(output) => output.stdout,
        Err(err) => {
            tracing::warn!(error = %err, "cannot clone a worktree");
            return false;
        }
    };
    let (source, target) = (repository.to_path_buf(), path.to_path_buf());
    let cloned = tokio::task::spawn_blocking(move || {
        let options = git_cow::Options::from_repo(&source);
        git_cow::add_from_checkout(&source, &target, &commit, &options)
    })
    .await
    .unwrap_or_else(|err| Err(std::io::Error::other(err)));
    if let Err(err) = cloned {
        if git_cow::is_unsupported(&err) {
            tracing::debug!(reason = %err, "made a worktree without a clone");
        } else {
            tracing::warn!(error = %err, "cannot clone a worktree");
        }
        return false;
    }
    if let Err(err) = attach_head(repository, path, head).await {
        tracing::warn!(error = %err, "cannot check out the branch of a cloned worktree");
        let target = path.to_string_lossy().into_owned();
        let removed = checked(repository, &["worktree", "remove", "--force", &target]).await;
        if let Err(err) = removed {
            tracing::warn!(error = %err, "cannot remove a cloned worktree");
        }
        return false;
    }
    true
}

async fn make_worktree(repository: &Path, path: &Path, head: Head<'_>) -> Result<PathBuf> {
    if !clone_worktree(repository, path, head).await {
        let target = path.to_string_lossy().into_owned();
        let mut args = vec!["worktree", "add", "-q"];
        match head {
            Head::NewBranch { branch, base } => args.extend(["-b", branch, &target, base]),
            Head::Branch(branch) => args.extend([target.as_str(), branch]),
            Head::Detached(commit) => args.extend(["--detach", &target, commit]),
        }
        let added = git(repository, &args).await?;
        if !added.ok {
            return Err(CoreError::Worktree(format!(
                "git worktree add failed: {}",
                added.stderr
            )));
        }
    }
    path.canonicalize()
        .map_err(|err| CoreError::Worktree(format!("cannot open {}: {err}", path.display())))
}

pub async fn add_worktree(
    root: &Path,
    source: &Path,
    branch: &str,
    base: Option<&str>,
) -> Result<PathBuf> {
    let bad = |message: String| CoreError::BadDirectory(message);
    let top = git(source, &["rev-parse", "--show-toplevel"]).await?;
    let top = PathBuf::from(&top.stdout)
        .canonicalize()
        .ok()
        .filter(|_| top.ok);
    if top.as_deref() != Some(source) {
        return Err(bad(format!(
            "{} is not the top directory of a Git repository",
            source.display()
        )));
    }
    if source.starts_with(worktrees_root(root)) {
        return Err(bad(format!(
            "{} is a worktree; make the worktree from its repository",
            source.display()
        )));
    }
    let branch = branch.trim();
    if branch.is_empty()
        || !git(source, &["check-ref-format", "--branch", branch])
            .await?
            .ok
    {
        return Err(bad(format!("{branch:?} is not a valid branch name")));
    }
    let reference = format!("refs/heads/{branch}");
    if git(source, &["show-ref", "--verify", "-q", &reference])
        .await?
        .ok
    {
        return Err(CoreError::Worktree(format!(
            "the branch {branch} exists already"
        )));
    }
    let base = base
        .map(str::trim)
        .filter(|b| !b.is_empty())
        .unwrap_or("HEAD");
    let verify = format!("{base}^{{commit}}");
    if !git(source, &["rev-parse", "--verify", "-q", &verify])
        .await?
        .ok
    {
        return Err(bad(format!(
            "{base:?} is not a branch or a commit of the repository"
        )));
    }
    let worktrees = worktrees_root(root);
    std::fs::create_dir_all(&worktrees).map_err(|err| {
        CoreError::Worktree(format!("cannot make {}: {err}", worktrees.display()))
    })?;
    let repository = source
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "repository".to_owned());
    let path = free_path(&worktrees.join(format!("{repository}-{}", slug(branch))));
    make_worktree(source, &path, Head::NewBranch { branch, base }).await
}

pub fn is_worktree(root: &Path, dir: &Path) -> bool {
    dir.parent() == Some(worktrees_root(root).as_path()) && dir.join(".git").is_file()
}

async fn current_branch(dir: &Path) -> Result<Option<String>> {
    let branch = git(dir, &["symbolic-ref", "-q", "--short", "HEAD"]).await?;
    Ok(branch.ok.then_some(branch.stdout))
}

pub async fn remove_worktree(root: &Path, dir: &Path) -> Result<Option<WorktreeOrigin>> {
    if !is_worktree(root, dir) {
        return Ok(None);
    }
    let status = git(dir, &["status", "--porcelain"]).await?;
    if !status.ok || !status.stdout.is_empty() {
        return Ok(None);
    }
    let Some(source) = source_repository(dir) else {
        return Ok(None);
    };
    let commit = git(dir, &["rev-parse", "--verify", "-q", "HEAD"]).await?;
    if !commit.ok {
        return Ok(None);
    }
    let branch = current_branch(dir).await?;
    let target = dir.to_string_lossy().into_owned();
    let removed = git(&source, &["worktree", "remove", &target]).await?;
    if !removed.ok {
        return Err(CoreError::Worktree(format!(
            "git worktree remove failed: {}",
            removed.stderr
        )));
    }
    Ok(Some(WorktreeOrigin {
        repository: source,
        branch,
        commit: commit.stdout,
    }))
}

pub struct RestoredWorktree {
    pub path: PathBuf,
    pub notice: Option<String>,
}

pub async fn restore_worktree(
    root: &Path,
    dir: &Path,
    origin: &WorktreeOrigin,
) -> Result<RestoredWorktree> {
    let worktrees = worktrees_root(root);
    let repository = &origin.repository;
    if dir.parent() != Some(worktrees.as_path())
        || !repository.starts_with(root)
        || repository.starts_with(&worktrees)
        || !repository.join(".git").is_dir()
    {
        return Err(CoreError::Worktree(format!(
            "cannot make the worktree {} again from {}",
            dir.display(),
            repository.display()
        )));
    }
    if is_worktree(root, dir)
        && source_repository(dir).as_ref() == Some(repository)
        && current_branch(dir).await? == origin.branch
    {
        return Ok(RestoredWorktree {
            path: dir.to_path_buf(),
            notice: None,
        });
    }
    let path = free_path(dir);
    git(repository, &["worktree", "prune"]).await?;
    let reference = match &origin.branch {
        Some(branch) => format!("refs/heads/{branch}"),
        None => format!("{}^{{commit}}", origin.commit),
    };
    let found = git(repository, &["rev-parse", "--verify", "-q", &reference])
        .await?
        .ok;
    let base = match current_branch(repository).await? {
        Some(branch) => branch,
        None => "HEAD".to_owned(),
    };
    let (head, notice) = match (origin.branch.as_deref(), found) {
        (Some(branch), true) => (Head::Branch(branch), None),
        (Some(branch), false) => (
            Head::NewBranch {
                branch,
                base: "HEAD",
            },
            Some(format!(
                "The branch {branch} of the worktree {} was deleted, so the agent made the \
                 worktree {} with a new branch {branch} from {base} of {}. Before, the worktree \
                 was at commit {}.",
                dir.display(),
                path.display(),
                repository.display(),
                origin.commit
            )),
        ),
        (None, true) => (Head::Detached(&origin.commit), None),
        (None, false) => (
            Head::Detached("HEAD"),
            Some(format!(
                "The commit {} of the worktree {} is not in {} any more, so the agent made the \
                 worktree {} at {base} of the repository.",
                origin.commit,
                dir.display(),
                repository.display(),
                path.display()
            )),
        ),
    };
    std::fs::create_dir_all(&worktrees).map_err(|err| {
        CoreError::Worktree(format!("cannot make {}: {err}", worktrees.display()))
    })?;
    let path = make_worktree(repository, &path, head).await?;
    Ok(RestoredWorktree { path, notice })
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn run(dir: &Path, args: &[&str]) {
        let output = git(dir, args).await.unwrap();
        assert!(output.ok, "git {args:?}: {}", output.stderr);
    }

    #[test]
    fn resolves_directories_in_the_root() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("app")).unwrap();
        assert_eq!(resolve(&root, "").unwrap(), root);
        assert_eq!(resolve(&root, "app").unwrap(), root.join("app"));
        assert_eq!(resolve(&root, "./app/../app/").unwrap(), root.join("app"));
        assert_eq!(resolve(&root, "missing/x").unwrap(), root.join("missing/x"));
        let absolute = root.join("app").display().to_string();
        assert_eq!(resolve(&root, &absolute).unwrap(), root.join("app"));
        assert!(resolve(&root, "..").is_err());
        assert!(resolve(&root, "/etc").is_err());
    }

    async fn repository(dir: &tempfile::TempDir) -> (PathBuf, PathBuf) {
        let root = dir.path().canonicalize().unwrap();
        let app = root.join("app");
        std::fs::create_dir_all(&app).unwrap();
        run(&app, &["init", "-q", "-b", "main"]).await;
        run(&app, &["config", "user.email", "dev@example.com"]).await;
        run(&app, &["config", "user.name", "Dev"]).await;
        std::fs::write(app.join("README.md"), "hello\n").unwrap();
        run(&app, &["add", "."]).await;
        run(&app, &["commit", "-q", "-m", "first"]).await;
        (root, app)
    }

    #[tokio::test]
    async fn a_worktree_shares_the_notes_of_its_repository_and_goes_when_clean() {
        let dir = tempfile::tempdir().unwrap();
        let (root, app) = repository(&dir).await;

        let path = add_worktree(&root, &app, "fix/login", None).await.unwrap();
        assert_eq!(path, root.join("worktrees/app-fix-login"));
        assert!(path.join("README.md").is_file());
        assert_eq!(notes_directory(&root, &path), app);
        assert_eq!(notes_key(&root, &path), app.display().to_string());
        std::fs::create_dir_all(path.join("src")).unwrap();
        assert_eq!(notes_directory(&root, &path.join("src")), app.join("src"));
        assert_eq!(notes_directory(&root, &app), app);
        assert!(matches!(
            add_worktree(&root, &app, "fix/login", None).await,
            Err(CoreError::Worktree(_))
        ));
        assert!(matches!(
            add_worktree(&root, &path, "other", None).await,
            Err(CoreError::BadDirectory(_))
        ));
        assert!(add_worktree(&root, &root, "x", None).await.is_err());

        std::fs::write(path.join("new.txt"), "x").unwrap();
        assert_eq!(remove_worktree(&root, &path).await.unwrap(), None);
        assert!(path.exists());
        std::fs::remove_file(path.join("new.txt")).unwrap();
        std::fs::remove_dir(path.join("src")).unwrap();
        let origin = remove_worktree(&root, &path).await.unwrap().unwrap();
        assert_eq!(origin.repository, app);
        assert_eq!(origin.branch.as_deref(), Some("fix/login"));
        assert!(!path.exists());
        assert_eq!(remove_worktree(&root, &app).await.unwrap(), None);
    }

    #[tokio::test]
    async fn a_removed_worktree_comes_back_on_its_branch() {
        let dir = tempfile::tempdir().unwrap();
        let (root, app) = repository(&dir).await;
        let path = add_worktree(&root, &app, "feature", None).await.unwrap();
        std::fs::write(path.join("feature.txt"), "x").unwrap();
        run(&path, &["add", "."]).await;
        run(&path, &["commit", "-q", "-m", "feature"]).await;
        let origin = remove_worktree(&root, &path).await.unwrap().unwrap();

        let restored = restore_worktree(&root, &path, &origin).await.unwrap();
        assert_eq!(restored.path, path);
        assert_eq!(restored.notice, None);
        assert!(path.join("feature.txt").is_file());
        assert_eq!(
            current_branch(&path).await.unwrap().as_deref(),
            Some("feature")
        );
        let again = restore_worktree(&root, &path, &origin).await.unwrap();
        assert_eq!((again.path, again.notice), (path.clone(), None));

        let origin = remove_worktree(&root, &path).await.unwrap().unwrap();
        let other = add_worktree(&root, &app, "feature-2", None).await.unwrap();
        std::fs::rename(&other, &path).unwrap();
        run(&app, &["worktree", "repair", path.to_str().unwrap()]).await;
        let moved = restore_worktree(&root, &path, &origin).await.unwrap();
        assert_eq!(moved.path, root.join("worktrees/app-feature-2"));
        assert_eq!(moved.notice, None);
        assert_eq!(
            current_branch(&moved.path).await.unwrap().as_deref(),
            Some("feature")
        );
    }

    #[tokio::test]
    async fn a_deleted_branch_is_made_again_from_the_head_of_the_repository() {
        let dir = tempfile::tempdir().unwrap();
        let (root, app) = repository(&dir).await;
        let path = add_worktree(&root, &app, "feature", None).await.unwrap();
        std::fs::write(path.join("feature.txt"), "x").unwrap();
        run(&path, &["add", "."]).await;
        run(&path, &["commit", "-q", "-m", "feature"]).await;
        let origin = remove_worktree(&root, &path).await.unwrap().unwrap();
        run(&app, &["branch", "-q", "-D", "feature"]).await;

        let restored = restore_worktree(&root, &path, &origin).await.unwrap();
        assert_eq!(restored.path, path);
        let notice = restored.notice.unwrap();
        assert!(notice.contains("The branch feature"), "{notice}");
        assert!(notice.contains("from main"), "{notice}");
        assert!(notice.contains(&origin.commit), "{notice}");
        assert_eq!(
            current_branch(&path).await.unwrap().as_deref(),
            Some("feature")
        );
        assert!(path.join("README.md").is_file());
        assert!(!path.join("feature.txt").exists());
    }

    fn build_volume_tempdir() -> tempfile::TempDir {
        let exe = std::env::current_exe().unwrap();
        tempfile::tempdir_in(exe.parent().unwrap()).unwrap()
    }

    async fn status(dir: &Path) -> String {
        git(dir, &["status", "--porcelain"]).await.unwrap().stdout
    }

    #[tokio::test]
    async fn a_worktree_gets_the_build_output_but_no_edits_when_the_volume_can_clone() {
        let dir = build_volume_tempdir();
        let (root, app) = repository(&dir).await;
        let clones = git_cow::can_clone(&app, &root);
        std::fs::write(app.join(".gitignore"), "/target\n.env\n").unwrap();
        run(&app, &["add", "."]).await;
        run(&app, &["commit", "-q", "-m", "ignore"]).await;
        std::fs::create_dir_all(app.join("target/debug")).unwrap();
        std::fs::write(app.join("target/debug/app"), "binary").unwrap();
        std::fs::write(app.join(".env"), "SECRET=1").unwrap();
        std::fs::write(app.join("README.md"), "edited\n").unwrap();
        std::fs::write(app.join("draft.txt"), "x").unwrap();

        let path = add_worktree(&root, &app, "feature", None).await.unwrap();
        assert_eq!(path.join("target/debug/app").is_file(), clones);
        assert_eq!(
            std::fs::read_to_string(path.join("README.md")).unwrap(),
            "hello\n"
        );
        assert!(!path.join(".env").exists());
        assert!(!path.join("draft.txt").exists());
        assert_eq!(status(&path).await, "");
        assert_eq!(
            current_branch(&path).await.unwrap().as_deref(),
            Some("feature")
        );

        let origin = remove_worktree(&root, &path).await.unwrap().unwrap();
        assert!(!path.exists());
        assert!(app.join("target/debug/app").is_file());
        assert_eq!(
            std::fs::read_to_string(app.join("README.md")).unwrap(),
            "edited\n"
        );
        let restored = restore_worktree(&root, &path, &origin).await.unwrap();
        assert_eq!(restored.path, path);
        assert_eq!(path.join("target/debug/app").is_file(), clones);
        assert_eq!(status(&path).await, "");
    }

    #[tokio::test]
    async fn a_worktree_of_an_older_commit_is_clean_and_keeps_the_upstream_of_its_base() {
        let dir = build_volume_tempdir();
        let (root, app) = repository(&dir).await;
        run(&app, &["remote", "add", "origin", "."]).await;
        run(&app, &["fetch", "-q", "origin"]).await;
        std::fs::write(app.join(".gitignore"), "/target\n").unwrap();
        std::fs::write(app.join("README.md"), "newer\n").unwrap();
        run(&app, &["add", "."]).await;
        run(&app, &["commit", "-q", "-m", "second"]).await;
        std::fs::create_dir_all(app.join("target")).unwrap();
        std::fs::write(app.join("target/out"), "x").unwrap();

        let old = add_worktree(&root, &app, "old", Some("HEAD~1"))
            .await
            .unwrap();
        assert_eq!(status(&old).await, "");
        assert!(!old.join("target").exists());
        assert_eq!(
            std::fs::read_to_string(old.join("README.md")).unwrap(),
            "hello\n"
        );
        let base = git(&app, &["rev-parse", "HEAD~1"]).await.unwrap().stdout;
        let head = git(&old, &["rev-parse", "HEAD"]).await.unwrap().stdout;
        assert_eq!(head, base);

        let tracking = add_worktree(&root, &app, "tracking", Some("origin/main"))
            .await
            .unwrap();
        let upstream = git(&tracking, &["rev-parse", "--abbrev-ref", "@{upstream}"])
            .await
            .unwrap();
        assert_eq!(upstream.stdout, "origin/main");
    }

    #[tokio::test]
    async fn a_worktree_comes_back_only_from_a_repository_in_the_root() {
        let dir = tempfile::tempdir().unwrap();
        let (root, _) = repository(&dir).await;
        let origin = WorktreeOrigin {
            repository: PathBuf::from("/tmp"),
            branch: Some("main".into()),
            commit: "0".repeat(40),
        };
        let path = root.join("worktrees/app-main");
        assert!(restore_worktree(&root, &path, &origin).await.is_err());
        assert!(
            restore_worktree(&root, &root.join("app"), &origin)
                .await
                .is_err()
        );
    }
}
