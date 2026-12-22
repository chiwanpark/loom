use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

use loom_agent_core::files::{
    create_directory, delete_path, list_directory, read_chunk, read_file, write_file,
};
use loom_proto::{EntryKind, ErrorCode, FileVersion, MAX_FILE_CHUNK};
use loom_tools::{FileAccess, Workspace};

fn names(listing: &loom_proto::DirectoryListing) -> Vec<(&str, EntryKind, bool)> {
    listing
        .entries
        .iter()
        .map(|e| (e.name.as_str(), e.kind, e.ignored))
        .collect()
}

#[tokio::test]
async fn lists_directories_first_and_hides_the_git_directory() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    std::fs::create_dir_all(root.join("src/nested")).unwrap();
    std::fs::create_dir_all(root.join(".git")).unwrap();
    std::fs::write(root.join("b.txt"), "b").unwrap();
    std::fs::write(root.join("A.md"), "a").unwrap();
    std::fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();

    let top = list_directory(&root, "").await.unwrap();
    assert_eq!(
        names(&top),
        vec![
            ("src", EntryKind::Directory, false),
            ("A.md", EntryKind::File, false),
            ("b.txt", EntryKind::File, false),
        ]
    );
    let src = list_directory(&root, "src").await.unwrap();
    assert_eq!(src.path, "src");
    assert_eq!(
        names(&src),
        vec![
            ("nested", EntryKind::Directory, false),
            ("main.rs", EntryKind::File, false),
        ]
    );
    assert_eq!(src.entries[1].size, 13);
}

#[tokio::test]
async fn marks_gitignored_entries() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let status = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(&root)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .status()
        .unwrap();
    assert!(status.success());
    std::fs::write(root.join(".gitignore"), "target/\n*.log\n").unwrap();
    std::fs::create_dir_all(root.join("target")).unwrap();
    std::fs::create_dir_all(root.join("logs")).unwrap();
    std::fs::write(root.join("logs/run.log"), "x").unwrap();
    std::fs::write(root.join("logs/keep.txt"), "x").unwrap();

    let top = list_directory(&root, "").await.unwrap();
    assert_eq!(
        names(&top),
        vec![
            ("logs", EntryKind::Directory, false),
            ("target", EntryKind::Directory, true),
            (".gitignore", EntryKind::File, false),
        ]
    );
    let logs = list_directory(&root, "logs").await.unwrap();
    assert_eq!(
        names(&logs),
        vec![
            ("keep.txt", EntryKind::File, false),
            ("run.log", EntryKind::File, true),
        ]
    );
}

#[tokio::test]
async fn reads_text_and_refuses_paths_outside_the_workspace() {
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret.txt"), "secret").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    std::fs::write(root.join("notes.md"), "# Notes\n").unwrap();
    std::fs::write(root.join("blob.bin"), b"a\0b").unwrap();
    std::os::unix::fs::symlink(outside.path(), root.join("escape")).unwrap();

    let notes = read_file(&root, "notes.md").await.unwrap();
    assert_eq!(notes.text, "# Notes\n");
    assert_eq!(notes.size, 8);
    assert!(!notes.binary && !notes.truncated);
    let blob = read_file(&root, "blob.bin").await.unwrap();
    assert!(blob.binary);
    assert!(blob.text.is_empty());

    for path in ["../x", "/etc/passwd", "escape/secret.txt"] {
        let err = read_file(&root, path).await.unwrap_err();
        assert_eq!(err.code, ErrorCode::BadRequest, "{path}");
    }
    let err = list_directory(&root, "escape").await.unwrap_err();
    assert_eq!(err.code, ErrorCode::BadRequest);
    let err = read_file(&root, "missing.txt").await.unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
}

#[tokio::test]
async fn truncates_large_files_at_a_line_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let line = "0123456789abcdef\n";
    std::fs::write(root.join("big.txt"), line.repeat(200_000)).unwrap();
    let big = read_file(&root, "big.txt").await.unwrap();
    assert!(big.truncated);
    assert_eq!(big.size, (line.len() * 200_000) as u64);
    assert!(big.text.ends_with('\n'));
    assert!(big.text.len() <= 2 * 1024 * 1024);
}

fn workspace() -> (tempfile::TempDir, Workspace) {
    let dir = tempfile::tempdir().unwrap();
    let workspace = Workspace::new(dir.path().canonicalize().unwrap()).unwrap();
    (dir, workspace)
}

#[tokio::test]
async fn writes_a_file_it_read_and_keeps_its_permissions() {
    let (_dir, workspace) = workspace();
    let path = workspace.root().join("run.sh");
    std::fs::write(&path, "echo old\r\n").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o750)).unwrap();

    let read = read_file(workspace.root(), "run.sh").await.unwrap();
    assert!(read.valid_utf8);
    let version = write_file(&workspace, "run.sh", "echo new\r\n".into(), read.version)
        .await
        .unwrap();

    assert_eq!(std::fs::read_to_string(&path).unwrap(), "echo new\r\n");
    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o750);
    let reread = read_file(workspace.root(), "run.sh").await.unwrap();
    assert_eq!(reread.version, version);
    assert_ne!(version, read.version);
    // The returned version is good for the next save.
    write_file(&workspace, "run.sh", "echo newer\n".into(), version)
        .await
        .unwrap();
}

#[tokio::test]
async fn refuses_a_write_when_the_file_changed_since_it_was_read() {
    let (_dir, workspace) = workspace();
    let path = workspace.root().join("a.txt");
    std::fs::write(&path, "one").unwrap();
    let read = read_file(workspace.root(), "a.txt").await.unwrap();
    std::fs::write(&path, "two").unwrap();

    let err = write_file(&workspace, "a.txt", "mine".into(), read.version)
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Conflict);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "two");
}

#[tokio::test]
async fn a_truncated_read_cannot_be_written_back() {
    let (_dir, workspace) = workspace();
    let line = "0123456789abcdef\n";
    let path = workspace.root().join("big.txt");
    std::fs::write(&path, line.repeat(200_000)).unwrap();
    let read = read_file(workspace.root(), "big.txt").await.unwrap();
    assert!(read.truncated);

    let err = write_file(&workspace, "big.txt", read.text, read.version)
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Conflict);
    assert_eq!(
        std::fs::metadata(&path).unwrap().len(),
        (line.len() * 200_000) as u64
    );
}

#[tokio::test]
async fn refuses_writes_that_are_not_edits_of_a_workspace_file() {
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret.txt"), "secret").unwrap();
    let (_dir, workspace) = workspace();
    let root = workspace.root().to_path_buf();
    std::fs::create_dir(root.join("src")).unwrap();
    std::fs::write(root.join("small.txt"), "x").unwrap();
    std::os::unix::fs::symlink(outside.path(), root.join("escape")).unwrap();
    let any = FileVersion::default();

    for (path, code) in [
        ("../x", ErrorCode::BadRequest),
        ("/etc/passwd", ErrorCode::BadRequest),
        ("escape/secret.txt", ErrorCode::BadRequest),
        ("src", ErrorCode::BadRequest),
        ("missing.txt", ErrorCode::NotFound),
    ] {
        let err = write_file(&workspace, path, "x".into(), any)
            .await
            .unwrap_err();
        assert_eq!(err.code, code, "{path}");
    }
    let huge = "x".repeat(2 * 1024 * 1024 + 1);
    let err = write_file(&workspace, "small.txt", huge, any)
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::BadRequest);
    assert_eq!(
        std::fs::read_to_string(outside.path().join("secret.txt")).unwrap(),
        "secret"
    );
    assert!(!root.join("missing.txt").exists());
}

#[tokio::test]
async fn reports_text_that_is_not_utf8() {
    let (_dir, workspace) = workspace();
    std::fs::write(workspace.root().join("latin1.txt"), b"caf\xe9\n").unwrap();
    let read = read_file(workspace.root(), "latin1.txt").await.unwrap();
    assert!(!read.binary);
    assert!(!read.valid_utf8);
}

#[tokio::test]
async fn a_write_waits_for_a_tool_call_on_the_same_file() {
    let (_dir, workspace) = workspace();
    let workspace = std::sync::Arc::new(workspace);
    let path = workspace.root().join("a.txt");
    std::fs::write(&path, "one").unwrap();
    let read = read_file(workspace.root(), "a.txt").await.unwrap();

    let guard = workspace.locks().lock_file(&path, FileAccess::Write).await;
    let write = tokio::spawn({
        let workspace = workspace.clone();
        async move { write_file(&workspace, "a.txt", "two".into(), read.version).await }
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!write.is_finished());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "one");
    drop(guard);
    write.await.unwrap().unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "two");
}

#[tokio::test]
async fn reads_raw_chunks_of_any_file_for_downloads() {
    let (_dir, workspace) = workspace();
    let root = workspace.root();
    let len = MAX_FILE_CHUNK as usize + 10;
    let bytes: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
    std::fs::write(root.join("data.bin"), &bytes).unwrap();

    let first = read_chunk(root, "data.bin", 0, 100).await.unwrap();
    assert_eq!(first.data, bytes[..100]);
    assert_eq!(first.size, len as u64);
    assert!(first.modified.is_some());
    // Asking for more than the limit gets the limit.
    let big = read_chunk(root, "data.bin", 5, u32::MAX).await.unwrap();
    assert_eq!(big.data.len(), MAX_FILE_CHUNK as usize);
    assert_eq!(big.data, bytes[5..5 + MAX_FILE_CHUNK as usize]);
    let tail = read_chunk(root, "data.bin", len as u64 - 3, 100)
        .await
        .unwrap();
    assert_eq!(tail.data, bytes[len - 3..]);
    let past = read_chunk(root, "data.bin", len as u64 + 1, 100)
        .await
        .unwrap();
    assert!(past.data.is_empty());
    assert_eq!((past.size, past.modified), (first.size, first.modified));

    std::fs::create_dir(root.join("dir")).unwrap();
    let err = read_chunk(root, "dir", 0, 10).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::BadRequest);
    let err = read_chunk(root, "../outside", 0, 10).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::BadRequest);
    let err = read_chunk(root, "missing", 0, 10).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
}

#[tokio::test]
async fn creates_directories_in_directories_that_exist() {
    let (_dir, workspace) = workspace();
    let root = workspace.root();
    create_directory(root, "src").await.unwrap();
    create_directory(root, "src/nested").await.unwrap();
    assert!(root.join("src/nested").is_dir());

    std::fs::write(root.join("a.txt"), "a").unwrap();
    for (path, code) in [
        ("src", ErrorCode::Conflict),
        ("a.txt", ErrorCode::Conflict),
        ("a.txt/x", ErrorCode::BadRequest),
        ("missing/x", ErrorCode::NotFound),
        ("", ErrorCode::BadRequest),
        ("../x", ErrorCode::BadRequest),
        ("/etc/x", ErrorCode::BadRequest),
    ] {
        let err = create_directory(root, path).await.unwrap_err();
        assert_eq!(err.code, code, "{path}");
    }
}

#[tokio::test]
async fn deletes_files_and_directories_but_not_what_links_lead_to() {
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("keep.txt"), "keep").unwrap();
    let (_dir, workspace) = workspace();
    let root = workspace.root();
    std::fs::create_dir_all(root.join("src/nested")).unwrap();
    std::fs::write(root.join("src/nested/a.txt"), "a").unwrap();
    std::fs::write(root.join("b.txt"), "b").unwrap();
    std::os::unix::fs::symlink(outside.path(), root.join("link")).unwrap();
    std::os::unix::fs::symlink(outside.path(), root.join("src/link")).unwrap();
    std::os::unix::fs::symlink("nowhere", root.join("broken")).unwrap();

    for (path, code) in [
        ("", ErrorCode::BadRequest),
        (".", ErrorCode::BadRequest),
        ("..", ErrorCode::BadRequest),
        ("src/..", ErrorCode::BadRequest),
        ("/etc/passwd", ErrorCode::BadRequest),
        ("link/keep.txt", ErrorCode::BadRequest),
        ("missing.txt", ErrorCode::NotFound),
    ] {
        let err = delete_path(&workspace, path).await.unwrap_err();
        assert_eq!(err.code, code, "{path}");
    }
    for path in ["b.txt", "src", "link", "broken"] {
        delete_path(&workspace, path).await.unwrap();
    }
    assert_eq!(std::fs::read_dir(root).unwrap().count(), 0);
    assert!(outside.path().join("keep.txt").exists());
}

#[tokio::test]
async fn a_delete_waits_for_a_tool_call_on_the_same_file() {
    let (_dir, workspace) = workspace();
    let path = workspace.root().join("a.txt");
    std::fs::write(&path, "one").unwrap();

    let guard = workspace.locks().lock_file(&path, FileAccess::Write).await;
    let delete = tokio::spawn({
        let workspace = workspace.clone();
        async move { delete_path(&workspace, "a.txt").await }
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!delete.is_finished());
    assert!(path.exists());
    drop(guard);
    delete.await.unwrap().unwrap();
    assert!(!path.exists());
}

#[tokio::test]
async fn reaches_the_temporary_directory_with_absolute_paths() {
    let (_dir, workspace) = workspace();
    let root = workspace.root();
    let temp = tempfile::tempdir_in("/tmp").unwrap();
    let base = temp.path().to_str().unwrap().to_owned();
    let name = temp.path().file_name().unwrap().to_str().unwrap();
    std::os::unix::fs::symlink("/etc", temp.path().join("escape")).unwrap();

    let top = list_directory(root, "/tmp").await.unwrap();
    assert_eq!(top.path, "/tmp");
    assert!(top.truncated || top.entries.iter().any(|e| e.name == name));

    let dir = format!("{base}/new");
    create_directory(root, &dir).await.unwrap();
    let file = format!("{dir}/a.txt");
    std::fs::write(&file, "one").unwrap();
    let listing = list_directory(root, &dir).await.unwrap();
    assert_eq!(names(&listing), vec![("a.txt", EntryKind::File, false)]);
    let read = read_file(root, &file).await.unwrap();
    assert_eq!((read.path.as_str(), read.text.as_str()), (&*file, "one"));
    write_file(&workspace, &file, "two".into(), read.version)
        .await
        .unwrap();
    let chunk = read_chunk(root, &file, 0, 10).await.unwrap();
    assert_eq!(chunk.data, b"two");

    for path in [
        "/tmp/../etc/passwd".to_owned(),
        "/tmpfile".to_owned(),
        format!("{base}/escape/passwd"),
    ] {
        let err = read_file(root, &path).await.unwrap_err();
        assert_eq!(err.code, ErrorCode::BadRequest, "{path}");
    }
    let err = delete_path(&workspace, "/tmp").await.unwrap_err();
    assert_eq!(err.code, ErrorCode::BadRequest);
    delete_path(&workspace, &dir).await.unwrap();
    assert!(!temp.path().join("new").exists());
}

#[tokio::test]
async fn refuses_to_delete_a_directory_that_has_the_workspace() {
    let temp = tempfile::tempdir_in("/tmp").unwrap();
    let base = temp.path().to_str().unwrap();
    std::fs::create_dir_all(temp.path().join("a/ws/src")).unwrap();
    let workspace = Workspace::new(temp.path().join("a/ws")).unwrap();

    for path in [format!("{base}/a"), format!("{base}/a/ws")] {
        let err = delete_path(&workspace, &path).await.unwrap_err();
        assert_eq!(err.code, ErrorCode::BadRequest, "{path}");
    }
    assert!(workspace.root().join("src").is_dir());
    delete_path(&workspace, &format!("{base}/a/ws/src"))
        .await
        .unwrap();
}
