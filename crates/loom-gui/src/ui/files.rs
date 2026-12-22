use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::{
    AnyElement, App, AsyncApp, AsyncWindowContext, Context, Entity, EventEmitter, ExternalPaths,
    FocusHandle, Focusable, Hsla, InteractiveElement, IntoElement, ParentElement, Render,
    SharedString, StatefulInteractiveElement, Styled, Subscription, UniformListScrollHandle,
    WeakEntity, Window, div, prelude::FluentBuilder, px, uniform_list,
};
use gpui_component::menu::{ContextMenuExt, PopupMenu, PopupMenuItem};
use gpui_component::{ActiveTheme, Icon, IconName, Sizable, h_flex, v_flex};
use loom_client::proto::{ChangeStatus, DirEntry, EntryKind, TEMP_DIR};

use crate::state::AgentConnection;
use crate::ui::settings::{Field, open_form};
use crate::ui::upload::folder_name;
use crate::ui::{dialogs, download, notify, upload};

const ROW_HEIGHT: f32 = 24.;
const INDENT: f32 = 14.;

#[derive(Default)]
struct DirState {
    entries: Option<Rc<Vec<DirEntry>>>,
    error: Option<String>,
    truncated: bool,
    loading: bool,
    outdated: bool,
}

#[derive(Clone)]
struct Row {
    path: String,
    name: String,
    depth: usize,
    kind: EntryKind,
    symlink: bool,
    ignored: bool,
    expanded: bool,
    loading: bool,
    note: Option<String>,
}

pub enum FileTreeEvent {
    Open(String),
}

#[derive(Default)]
struct GitMarks {
    revision: Option<u64>,
    files: HashMap<String, ChangeStatus>,
    dirs: HashSet<String>,
}

pub struct FileTreeView {
    connection: Entity<AgentConnection>,
    dirs: HashMap<String, DirState>,
    expanded: HashSet<String>,
    selected: Option<String>,
    marks: GitMarks,
    scroll: UniformListScrollHandle,
    focus: FocusHandle,
    _subscription: Subscription,
}

impl EventEmitter<FileTreeEvent> for FileTreeView {}

pub fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else {
        format!("{dir}/{name}")
    }
}

fn status_color(status: ChangeStatus, theme: &gpui_component::Theme) -> Hsla {
    match status {
        ChangeStatus::Added | ChangeStatus::Untracked => theme.green,
        ChangeStatus::Conflicted | ChangeStatus::Deleted => theme.red,
        ChangeStatus::Renamed | ChangeStatus::Copied => theme.blue,
        ChangeStatus::Modified | ChangeStatus::TypeChanged => theme.yellow,
    }
}

fn is_in(path: &str, dir: &str) -> bool {
    path.strip_prefix(dir)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

fn check_name(name: &str) -> Result<(), &'static str> {
    match name {
        "" => Err("Type a name for the folder."),
        "." | ".." => Err("This name is reserved. Type a different name."),
        _ if name.contains('/') => Err("A name cannot have a slash."),
        _ => Ok(()),
    }
}

fn new_folder_item(tree: WeakEntity<FileTreeView>, dir: String) -> PopupMenuItem {
    PopupMenuItem::new("New folder…")
        .icon(Icon::new(gpui_kit_assets::IconName::FolderPlus))
        .on_click(move |_, window, cx| {
            let _ = tree.update(cx, |tree, cx| {
                tree.prompt_new_folder(dir.clone(), window, cx)
            });
        })
}

fn folder_menu(menu: PopupMenu, tree: WeakEntity<FileTreeView>, dir: String) -> PopupMenu {
    menu.item(new_folder_item(tree.clone(), dir.clone())).item(
        PopupMenuItem::new("Upload files…")
            .icon(Icon::new(gpui_kit_assets::IconName::Upload))
            .on_click(move |_, window, cx| {
                let _ = tree.update(cx, |tree, cx| tree.prompt_upload(dir.clone(), window, cx));
            }),
    )
}

fn delete_item(tree: WeakEntity<FileTreeView>, row: Row) -> PopupMenuItem {
    PopupMenuItem::new("Delete…")
        .icon(Icon::new(gpui_kit_assets::IconName::Trash))
        .on_click(move |_, window, cx| {
            let _ = tree.update(cx, |tree, cx| tree.confirm_delete(&row, window, cx));
        })
}

impl FileTreeView {
    pub fn new(connection: Entity<AgentConnection>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&connection, |this, conn, cx| {
            let revision = conn.read(cx).git.revision;
            if this.marks.revision != Some(revision) {
                this.refresh(cx);
                cx.notify();
            }
        });
        let mut this = Self {
            connection,
            dirs: HashMap::new(),
            expanded: HashSet::new(),
            selected: None,
            marks: GitMarks::default(),
            scroll: UniformListScrollHandle::new(),
            focus: cx.focus_handle(),
            _subscription: subscription,
        };
        this.load(String::new(), cx);
        this
    }

    pub fn connection(&self) -> &Entity<AgentConnection> {
        &self.connection
    }

    pub fn select(&mut self, path: Option<String>, cx: &mut Context<Self>) {
        if self.selected != path {
            self.selected = path;
            cx.notify();
        }
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let mut paths: Vec<String> = vec![String::new()];
        paths.extend(self.expanded.iter().cloned());
        for path in paths {
            self.load(path, cx);
        }
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        for state in self.dirs.values_mut() {
            state.outdated = state.loading;
        }
        self.refresh(cx);
    }

    pub fn collapse_all(&mut self, cx: &mut Context<Self>) {
        self.expanded.clear();
        cx.notify();
    }

    /// The folder that uploads go to: the selected folder, the folder of the
    /// selected file, or the workspace's top folder.
    pub fn upload_folder(&self) -> String {
        let Some(selected) = self.selected.as_deref() else {
            return String::new();
        };
        if selected == TEMP_DIR {
            return selected.to_owned();
        }
        let (parent, name) = selected.rsplit_once('/').unwrap_or(("", selected));
        let is_dir = self
            .dirs
            .get(parent)
            .and_then(|state| state.entries.as_ref())
            .and_then(|entries| entries.iter().find(|e| e.name == name))
            .is_some_and(|entry| entry.kind == EntryKind::Directory);
        if is_dir {
            selected.to_owned()
        } else {
            parent.to_owned()
        }
    }

    /// Asks for files of this machine and uploads them to `dir`.
    pub fn prompt_upload(&self, dir: String, window: &mut Window, cx: &mut Context<Self>) {
        let tree = cx.entity().downgrade();
        upload::prompt(self.connection.clone(), dir, Some(tree), window, cx);
    }

    pub fn prompt_new_folder(&self, dir: String, window: &mut Window, cx: &mut Context<Self>) {
        let tree = cx.entity().downgrade();
        let connection = self.connection.clone();
        open_form(
            "New folder",
            Some(format!("The folder goes into {}.", folder_name(&dir))),
            vec![Field::text("Name")],
            "Create",
            move |values, done, window, cx| {
                let name = values.text(0);
                if let Err(message) = check_name(&name) {
                    done.fail(message, window, cx);
                    return;
                }
                let path = join(&dir, &name);
                let task = connection.read(cx).create_directory(path.clone());
                let tree = tree.clone();
                done.wait(
                    async move {
                        match task.await {
                            Some(result) => result.map_err(|err| err.to_string()),
                            None => Err("the request stopped unexpectedly".into()),
                        }
                    },
                    move |(), _, cx| {
                        let _ = tree.update(cx, |tree, cx| tree.reveal(path, cx));
                    },
                    window,
                    cx,
                );
            },
            window,
            cx,
        );
    }

    fn reveal(&mut self, path: String, cx: &mut Context<Self>) {
        let mut dir = path.as_str();
        while let Some((parent, _)) = dir.rsplit_once('/')
            && !parent.is_empty()
        {
            self.expanded.insert(parent.to_owned());
            dir = parent;
        }
        self.selected = Some(path);
        self.reload(cx);
        cx.notify();
    }

    fn confirm_delete(&self, row: &Row, window: &mut Window, cx: &mut Context<Self>) {
        let path = row.path.clone();
        let (title, description) = if row.symlink {
            (
                "Delete the link?",
                format!("This deletes {path}, but not what it links to. You cannot undo this."),
            )
        } else if row.kind == EntryKind::Directory {
            (
                "Delete the folder?",
                format!("This deletes {path} and everything in it. You cannot undo this."),
            )
        } else {
            (
                "Delete the file?",
                format!("This deletes {path}. You cannot undo this."),
            )
        };
        let tree = cx.entity().downgrade();
        dialogs::confirm(
            title,
            description,
            "Delete",
            move |window, cx| {
                let _ = tree.update(cx, |tree, cx| tree.delete(path.clone(), window, cx));
            },
            window,
            cx,
        );
    }

    fn delete(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        let task = self.connection.read(cx).delete_path(path.clone());
        cx.spawn_in(window, async move |this, cx: &mut AsyncWindowContext| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Some(Ok(())) => this.forget(&path),
                    Some(Err(err)) => {
                        notify::error(window, cx, format!("Could not delete {path}: {err}"))
                    }
                    None => {}
                }
                this.reload(cx);
                this.connection
                    .update(cx, |conn, cx| conn.refresh_changes(cx));
                cx.notify();
            });
        })
        .detach();
    }

    fn forget(&mut self, path: &str) {
        self.expanded.retain(|dir| !is_in(dir, path));
        self.dirs.retain(|dir, _| !is_in(dir, path));
        self.selected.take_if(|selected| is_in(selected, path));
        let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
        if let Some(entries) = self
            .dirs
            .get_mut(parent)
            .and_then(|state| state.entries.as_mut())
        {
            Rc::make_mut(entries).retain(|entry| entry.name != name);
        }
    }

    fn upload_dropped(
        &self,
        dir: String,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tree = cx.entity().downgrade();
        upload::upload_paths(self.connection.clone(), dir, paths, Some(tree), window, cx);
    }

    fn load(&mut self, path: String, cx: &mut Context<Self>) {
        let state = self.dirs.entry(path.clone()).or_default();
        if state.loading {
            return;
        }
        state.loading = true;
        let task = self.connection.read(cx).list_directory(path.clone());
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                let Some(state) = this.dirs.get_mut(&path) else {
                    return;
                };
                state.loading = false;
                if std::mem::take(&mut state.outdated) {
                    this.load(path, cx);
                    return;
                }
                match result {
                    Some(Ok(listing)) => {
                        let changed = state.entries.as_deref() != Some(&listing.entries)
                            || state.error.is_some()
                            || state.truncated != listing.truncated;
                        if changed {
                            state.entries = Some(Rc::new(listing.entries));
                            state.truncated = listing.truncated;
                            state.error = None;
                        }
                    }
                    Some(Err(err)) => state.error = Some(err.to_string()),
                    None => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle(&mut self, path: String, cx: &mut Context<Self>) {
        if self.expanded.remove(&path) {
            let prefix = format!("{path}/");
            self.expanded.retain(|p| !p.starts_with(&prefix));
        } else {
            self.expanded.insert(path.clone());
            self.load(path, cx);
        }
        cx.notify();
    }

    fn update_marks(&mut self, cx: &App) {
        let connection = self.connection.read(cx);
        let git = &connection.git;
        if self.marks.revision == Some(git.revision) {
            return;
        }
        let mut marks = GitMarks {
            revision: Some(git.revision),
            ..GitMarks::default()
        };
        let root = connection.git_root();
        let prefix = root
            .strip_prefix(&connection.info.workspace)
            .ok()
            .map(|dir| {
                dir.components()
                    .map(|part| part.as_os_str().to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/")
            });
        if let (Some(changes), Some(prefix)) =
            (git.changes.as_ref().filter(|c| c.repository), prefix)
        {
            for file in &changes.files {
                let path = join(&prefix, &file.path);
                let mut dir = path.as_str();
                while let Some((parent, _)) = dir.rsplit_once('/') {
                    if !marks.dirs.insert(parent.to_string()) {
                        break;
                    }
                    dir = parent;
                }
                marks.files.insert(path, file.status);
            }
        }
        self.marks = marks;
    }

    fn root_loading(&self) -> bool {
        self.dirs
            .get("")
            .is_none_or(|d| d.entries.is_none() && d.error.is_none())
    }

    fn rows(&self, cx: &App) -> Vec<Row> {
        let mut rows = Vec::new();
        self.push_rows("", 0, &mut rows);
        let workspace = &self.connection.read(cx).info.workspace;
        if !self.root_loading() && !Path::new(TEMP_DIR).starts_with(workspace) {
            let expanded = self.expanded.contains(TEMP_DIR);
            rows.push(Row {
                path: TEMP_DIR.into(),
                name: TEMP_DIR.into(),
                depth: 0,
                kind: EntryKind::Directory,
                symlink: false,
                ignored: false,
                expanded,
                loading: self.is_loading(TEMP_DIR),
                note: None,
            });
            if expanded {
                self.push_rows(TEMP_DIR, 1, &mut rows);
            }
        }
        rows
    }

    fn is_loading(&self, dir: &str) -> bool {
        self.dirs.get(dir).is_some_and(|d| d.loading)
    }

    fn push_rows(&self, dir: &str, depth: usize, rows: &mut Vec<Row>) {
        let Some(state) = self.dirs.get(dir) else {
            return;
        };
        let note = |text: String| Row {
            path: format!("{dir}\u{0}note"),
            name: String::new(),
            depth,
            kind: EntryKind::Other,
            symlink: false,
            ignored: true,
            expanded: false,
            loading: false,
            note: Some(text),
        };
        if let Some(error) = &state.error {
            rows.push(note(error.clone()));
        }
        let Some(entries) = &state.entries else {
            return;
        };
        for entry in entries.iter() {
            let path = join(dir, &entry.name);
            let expanded = entry.kind == EntryKind::Directory && self.expanded.contains(&path);
            let loading = self.is_loading(&path);
            rows.push(Row {
                path: path.clone(),
                name: entry.name.clone(),
                depth,
                kind: entry.kind,
                symlink: entry.symlink,
                ignored: entry.ignored,
                expanded,
                loading,
                note: None,
            });
            if expanded {
                self.push_rows(&path, depth + 1, rows);
            }
        }
        if state.truncated {
            rows.push(note("Too many entries; the list is truncated.".into()));
        }
    }

    fn render_row(&self, row: Row, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let indent = px(8. + INDENT * row.depth as f32);
        if let Some(note) = row.note {
            return div()
                .id(SharedString::from(row.path))
                .h(px(ROW_HEIGHT))
                .pl(indent + px(16.))
                .text_xs()
                .text_color(theme.muted_foreground)
                .overflow_hidden()
                .whitespace_nowrap()
                .child(note)
                .into_any_element();
        }
        let is_dir = row.kind == EntryKind::Directory;
        let status = self.marks.files.get(&row.path).copied();
        let color = match status {
            Some(status) => status_color(status, &theme),
            None if is_dir && self.marks.dirs.contains(&row.path) => theme.yellow,
            None if row.ignored => theme.muted_foreground,
            None => theme.foreground,
        };
        let selected = self.selected.as_deref() == Some(row.path.as_str());
        let icon = if is_dir {
            if row.expanded {
                IconName::FolderOpen
            } else {
                IconName::Folder
            }
        } else {
            IconName::File
        };
        let path = row.path.clone();
        let menu_row = row.clone();
        let connection = self.connection.clone();
        // Files dropped on a folder go into it; on a file, next to it.
        let drop_dir = if is_dir {
            row.path.clone()
        } else {
            row.path
                .rsplit_once('/')
                .map(|(dir, _)| dir.to_owned())
                .unwrap_or_default()
        };
        let menu_dir = drop_dir.clone();
        let row_element = h_flex()
            .id(SharedString::from(row.path.clone()))
            .debug_selector(|| format!("file-{}", row.path))
            .h(px(ROW_HEIGHT))
            .w_full()
            .pl(indent)
            .pr_2()
            .gap_1()
            .cursor_pointer()
            .when(selected, |el| el.bg(theme.list_active))
            .hover(|el| el.bg(theme.list_hover))
            .drag_over::<ExternalPaths>(|style, _, _, cx| style.bg(cx.theme().drop_target))
            .on_drop(cx.listener(move |this, paths: &ExternalPaths, window, cx| {
                this.upload_dropped(drop_dir.clone(), paths.paths().to_vec(), window, cx);
            }))
            .child(div().w(px(12.)).flex_none().when(is_dir, |el| {
                el.child(
                    Icon::new(if row.loading {
                        IconName::LoaderCircle
                    } else if row.expanded {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .xsmall()
                    .text_color(theme.muted_foreground),
                )
            }))
            .child(Icon::new(icon).xsmall().text_color(if is_dir {
                theme.blue
            } else {
                theme.muted_foreground
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_sm()
                    .text_color(color)
                    .child(row.name),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.focus.focus(window, cx);
                if is_dir {
                    this.selected = Some(path.clone());
                    this.toggle(path.clone(), cx);
                } else {
                    this.selected = Some(path.clone());
                    cx.emit(FileTreeEvent::Open(path.clone()));
                    cx.notify();
                }
            }));
        let tree = cx.entity().downgrade();
        if is_dir {
            return row_element
                .context_menu(move |menu, _, _| {
                    folder_menu(menu, tree.clone(), menu_dir.clone())
                        .when(menu_row.path != TEMP_DIR, |menu| {
                            menu.item(delete_item(tree.clone(), menu_row.clone()))
                        })
                })
                .into_any_element();
        }
        row_element
            .context_menu(move |menu, _, _| {
                let (connection, path) = (connection.clone(), menu_row.path.clone());
                menu.item(
                    PopupMenuItem::new("Download…")
                        .icon(Icon::new(gpui_kit_assets::IconName::Download))
                        .on_click(move |_, window, cx| {
                            download::prompt(connection.clone(), path.clone(), window, cx)
                        }),
                )
                .item(new_folder_item(tree.clone(), menu_dir.clone()))
                .item(delete_item(tree.clone(), menu_row.clone()))
            })
            .into_any_element()
    }
}

impl Focusable for FileTreeView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for FileTreeView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.update_marks(cx);
        let theme = cx.theme().clone();
        let rows = Rc::new(self.rows(cx));
        let count = rows.len();
        let root_loading = self.root_loading();
        let empty = self
            .dirs
            .get("")
            .and_then(|d| d.entries.as_ref())
            .is_some_and(|entries| entries.is_empty());
        let tree = cx.entity().downgrade();
        v_flex()
            .id("files-panel")
            .size_full()
            .track_focus(&self.focus)
            .drag_over::<ExternalPaths>(|style, _, _, cx| style.bg(cx.theme().drop_target))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.upload_dropped(String::new(), paths.paths().to_vec(), window, cx);
            }))
            .when(root_loading, |el| {
                el.child(
                    div()
                        .p_3()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child("Loading files…"),
                )
            })
            .when(empty, |el| {
                el.child(
                    div()
                        .p_3()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child("The workspace is empty."),
                )
            })
            .child(
                uniform_list(
                    "file-tree",
                    count,
                    cx.processor(move |this, range: Range<usize>, _, cx| {
                        range
                            .filter_map(|ix| rows.get(ix).cloned())
                            .map(|row| this.render_row(row, cx))
                            .collect::<Vec<_>>()
                    }),
                )
                .flex_1()
                .w_full()
                .py_1()
                .track_scroll(&self.scroll),
            )
            .context_menu(move |menu, _, _| folder_menu(menu, tree.clone(), String::new()))
    }
}

#[cfg(test)]
mod tests {
    use gpui::{AppContext, MouseButton, MouseDownEvent, TestAppContext, VisualTestContext};
    use gpui_component::{Root, WindowExt};

    use super::*;
    use crate::state::SessionStart;
    use crate::test_agent::{TestAgent, wait_until};

    #[gpui::test]
    fn changes_in_the_sessions_directory_are_marked_from_the_workspace(cx: &mut TestAppContext) {
        let agent = TestAgent::start();
        let repo = agent.workspace.join("repo");
        agent.write("repo/src/a.txt", "one\n");
        let git = |args: &[&str]| {
            let output = std::process::Command::new("git")
                .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
                .args(["-c", "commit.gpgsign=false"])
                .args(args)
                .current_dir(&repo)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
        };
        git(&["init", "-q"]);
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "init"]);
        agent.write("repo/src/a.txt", "one\ntwo\n");

        cx.update(gpui_component::init);
        let conn = agent.connect(cx);
        let (tree, cx) = cx.add_window_view(|_, cx| FileTreeView::new(conn.clone(), cx));
        wait_until(cx, |cx| conn.read(cx).sessions_loaded);
        let create = conn.read_with(cx, |conn, _| {
            conn.create_session(SessionStart {
                directory: Some("repo".into()),
                ..Default::default()
            })
        });
        let info = futures::executor::block_on(create).unwrap().unwrap();
        conn.update(cx, |conn, cx| {
            conn.update_session_info(info.clone(), cx);
            conn.focus_session(Some(info.id.clone()), cx);
        });
        wait_until(cx, |cx| conn.read(cx).git.changes.is_some());
        tree.update(cx, |tree, cx| tree.update_marks(cx));
        tree.read_with(cx, |tree, _| {
            let files: Vec<_> = tree.marks.files.keys().collect();
            assert_eq!(files, ["repo/src/a.txt"]);
            assert!(tree.marks.dirs.contains("repo"));
            assert!(tree.marks.dirs.contains("repo/src"));
        });
    }

    fn open<'a>(
        agent: &TestAgent,
        cx: &'a mut TestAppContext,
    ) -> (Entity<FileTreeView>, &'a mut VisualTestContext) {
        cx.update(gpui_component::init);
        let conn = agent.connect(cx);
        let mut tree = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| FileTreeView::new(conn, cx));
            tree = Some(view.clone());
            Root::new(view, window, cx)
        });
        let tree = tree.unwrap();
        wait_until(cx, |cx| !tree.read(cx).root_loading());
        (tree, cx)
    }

    fn paths(tree: &Entity<FileTreeView>, cx: &App) -> Vec<String> {
        let rows = tree.read(cx).rows(cx);
        rows.into_iter().map(|row| row.path).collect()
    }

    fn row(tree: &Entity<FileTreeView>, path: &str, cx: &App) -> Row {
        let rows = tree.read(cx).rows(cx);
        rows.into_iter().find(|row| row.path == path).unwrap()
    }

    fn has_dialog(cx: &mut VisualTestContext) -> bool {
        cx.update(|window, cx| window.has_active_dialog(cx))
    }

    fn press(keys: &str, cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
    }

    fn delete(tree: &Entity<FileTreeView>, path: &str, cx: &mut VisualTestContext) {
        let row = cx.update(|_, cx| row(tree, path, cx));
        tree.update_in(cx, |tree, window, cx| tree.confirm_delete(&row, window, cx));
        cx.run_until_parked();
        assert!(has_dialog(cx));
    }

    #[gpui::test]
    fn a_new_folder_shows_in_its_folder(cx: &mut TestAppContext) {
        let agent = TestAgent::start();
        agent.write("src/a.txt", "a");
        let (tree, cx) = open(&agent, cx);

        tree.update_in(cx, |tree, window, cx| {
            tree.prompt_new_folder("src".into(), window, cx)
        });
        press("a / b enter", cx);
        assert!(has_dialog(cx), "a name with a slash is refused");
        press("backspace backspace backspace n e w enter", cx);
        wait_until(cx, |cx| paths(&tree, cx).contains(&"src/new".to_owned()));
        assert!(!has_dialog(cx));
        assert!(agent.workspace.join("src/new").is_dir());
        assert_eq!(
            tree.read_with(cx, |tree, _| tree.upload_folder()),
            "src/new"
        );

        tree.update_in(cx, |tree, window, cx| {
            tree.prompt_new_folder("src".into(), window, cx)
        });
        press("n e w enter", cx);
        std::thread::sleep(std::time::Duration::from_millis(200));
        cx.run_until_parked();
        assert!(has_dialog(cx), "the dialog stays when the folder exists");
    }

    #[gpui::test]
    fn files_and_folders_are_deleted_after_a_question(cx: &mut TestAppContext) {
        let agent = TestAgent::start();
        agent.write("src/nested/a.txt", "a");
        agent.write("src-old/b.txt", "b");
        agent.write("c.txt", "c");
        let (tree, cx) = open(&agent, cx);
        for dir in ["src", "src/nested", "src-old"] {
            tree.update(cx, |tree, cx| tree.toggle(dir.into(), cx));
        }
        wait_until(cx, |cx| {
            let paths = paths(&tree, cx);
            paths.contains(&"src/nested/a.txt".into()) && paths.contains(&"src-old/b.txt".into())
        });
        tree.update(cx, |tree, cx| {
            tree.select(Some("src/nested/a.txt".into()), cx)
        });

        delete(&tree, "src", cx);
        press("escape", cx);
        assert!(!has_dialog(cx));
        assert!(agent.workspace.join("src/nested/a.txt").exists());

        delete(&tree, "src", cx);
        press("enter", cx);
        let kept = ["src-old", "src-old/b.txt", "c.txt", TEMP_DIR];
        wait_until(cx, |cx| paths(&tree, cx) == kept);
        assert!(!agent.workspace.join("src").exists());
        tree.read_with(cx, |tree, _| {
            assert_eq!(tree.selected, None);
            assert_eq!(tree.expanded.len(), 1);
        });

        delete(&tree, "c.txt", cx);
        press("enter", cx);
        wait_until(cx, |cx| paths(&tree, cx) == [kept[0], kept[1], kept[3]]);
        assert!(!agent.workspace.join("c.txt").exists());
    }

    #[gpui::test]
    fn a_failed_delete_shows_the_error_and_reloads(cx: &mut TestAppContext) {
        let agent = TestAgent::start();
        agent.write("a.txt", "a");
        let (tree, cx) = open(&agent, cx);
        delete(&tree, "a.txt", cx);
        std::fs::remove_file(agent.workspace.join("a.txt")).unwrap();
        press("enter", cx);
        wait_until(cx, |cx| paths(&tree, cx) == [TEMP_DIR]);
        assert_eq!(cx.update(|window, cx| window.notifications(cx).len()), 1);
    }

    #[gpui::test]
    fn a_change_replaces_a_listing_that_started_before_it(cx: &mut TestAppContext) {
        let agent = TestAgent::start();
        agent.write("a.txt", "a");
        let (tree, cx) = open(&agent, cx);
        tree.update(cx, |tree, cx| tree.refresh(cx));
        std::thread::sleep(std::time::Duration::from_millis(200));
        agent.write("b.txt", "b");
        tree.update(cx, |tree, cx| {
            assert!(tree.dirs[""].loading);
            tree.reveal("b.txt".into(), cx);
        });
        wait_until(cx, |cx| paths(&tree, cx) == ["a.txt", "b.txt", TEMP_DIR]);
    }

    #[gpui::test]
    fn the_temporary_folder_opens_below_the_workspace(cx: &mut TestAppContext) {
        let agent = TestAgent::start();
        agent.write("a.txt", "a");
        let temp = tempfile::tempdir_in(TEMP_DIR).unwrap();
        let dir = temp.path().to_str().unwrap().to_owned();
        std::fs::write(temp.path().join("log.txt"), "log").unwrap();
        let (tree, cx) = open(&agent, cx);
        assert_eq!(cx.update(|_, cx| paths(&tree, cx)), ["a.txt", TEMP_DIR]);

        tree.update(cx, |tree, cx| {
            tree.select(Some(TEMP_DIR.into()), cx);
            assert_eq!(tree.upload_folder(), TEMP_DIR);
            tree.toggle(TEMP_DIR.into(), cx);
            tree.toggle(dir.clone(), cx);
        });
        let log = format!("{dir}/log.txt");
        wait_until(cx, |cx| paths(&tree, cx).contains(&log));

        tree.update_in(cx, |tree, window, cx| {
            tree.prompt_new_folder(dir.clone(), window, cx)
        });
        press("s u b enter", cx);
        let sub = format!("{dir}/sub");
        wait_until(cx, |cx| paths(&tree, cx).contains(&sub));
        assert!(temp.path().join("sub").is_dir());

        delete(&tree, &log, cx);
        press("enter", cx);
        wait_until(cx, |cx| !paths(&tree, cx).contains(&log));
        assert!(!temp.path().join("log.txt").exists());
    }

    #[gpui::test]
    fn the_menu_of_a_folder_makes_a_folder_in_it(cx: &mut TestAppContext) {
        let agent = TestAgent::start();
        agent.write("src/a.txt", "a");
        let (_tree, cx) = open(&agent, cx);
        cx.run_until_parked();
        let right_click = |position, cx: &mut VisualTestContext| {
            cx.simulate_event(MouseDownEvent {
                button: MouseButton::Right,
                position,
                modifiers: Default::default(),
                click_count: 1,
                first_mouse: false,
            });
            cx.run_until_parked();
        };

        let bounds = cx.debug_bounds("file-src").unwrap();
        right_click(bounds.center(), cx);
        press("down enter i n enter", cx);
        wait_until(cx, |_| agent.workspace.join("src/in").is_dir());

        let below = cx.debug_bounds("file-/tmp").unwrap().center() + gpui::point(px(0.), px(200.));
        right_click(below, cx);
        press("down enter t o p enter", cx);
        wait_until(cx, |_| agent.workspace.join("top").is_dir());
    }
}
