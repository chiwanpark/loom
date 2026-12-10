use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;

use crate::error::{CoreError, Result};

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
        Some(source) if source.starts_with(root) => source.join(parts.as_path()),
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
    let name = format!("{repository}-{}", slug(branch));
    let mut path = worktrees.join(&name);
    let mut number = 2;
    while path.exists() {
        path = worktrees.join(format!("{name}-{number}"));
        number += 1;
    }
    let target = path.to_string_lossy().into_owned();
    let added = git(
        source,
        &["worktree", "add", "-q", "-b", branch, &target, base],
    )
    .await?;
    if !added.ok {
        return Err(CoreError::Worktree(format!(
            "git worktree add failed: {}",
            added.stderr
        )));
    }
    path.canonicalize()
        .map_err(|err| CoreError::Worktree(format!("cannot open {}: {err}", path.display())))
}

pub fn is_worktree(root: &Path, dir: &Path) -> bool {
    dir.parent() == Some(worktrees_root(root).as_path()) && dir.join(".git").is_file()
}

pub async fn remove_worktree(root: &Path, dir: &Path) -> Result<bool> {
    if !is_worktree(root, dir) {
        return Ok(false);
    }
    let status = git(dir, &["status", "--porcelain"]).await?;
    if !status.ok || !status.stdout.is_empty() {
        return Ok(false);
    }
    let Some(source) = source_repository(dir) else {
        return Ok(false);
    };
    let target = dir.to_string_lossy().into_owned();
    let removed = git(&source, &["worktree", "remove", &target]).await?;
    if !removed.ok {
        return Err(CoreError::Worktree(format!(
            "git worktree remove failed: {}",
            removed.stderr
        )));
    }
    Ok(true)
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

    #[tokio::test]
    async fn a_worktree_shares_the_notes_of_its_repository_and_goes_when_clean() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let app = root.join("app");
        std::fs::create_dir_all(&app).unwrap();
        run(&app, &["init", "-q", "-b", "main"]).await;
        run(&app, &["config", "user.email", "dev@example.com"]).await;
        run(&app, &["config", "user.name", "Dev"]).await;
        std::fs::write(app.join("README.md"), "hello\n").unwrap();
        run(&app, &["add", "."]).await;
        run(&app, &["commit", "-q", "-m", "first"]).await;

        let path = add_worktree(&root, &app, "fix/login", None).await.unwrap();
        assert_eq!(path, root.join("worktrees/app-fix-login"));
        assert!(path.join("README.md").is_file());
        assert_eq!(notes_directory(&root, &path), app);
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
        assert!(!remove_worktree(&root, &path).await.unwrap());
        assert!(path.exists());
        std::fs::remove_file(path.join("new.txt")).unwrap();
        std::fs::remove_dir(path.join("src")).unwrap();
        assert!(remove_worktree(&root, &path).await.unwrap());
        assert!(!path.exists());
        assert!(!remove_worktree(&root, &app).await.unwrap());
    }
}
