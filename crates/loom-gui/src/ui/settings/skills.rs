use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

use gpui::{
    AnyElement, App, AsyncWindowContext, Context, InteractiveElement, IntoElement, ParentElement,
    PathPromptOptions, SharedString, StatefulInteractiveElement, Styled, Window, div,
    prelude::FluentBuilder, px,
};
use gpui_component::button::ButtonVariants;
use gpui_component::menu::{ContextMenuExt, PopupMenuItem};
use gpui_component::{ActiveTheme, Disableable, Icon, IconName, Sizable, h_flex, v_flex};
use loom_client::oracle_proto::{
    MAX_PRESET_FILES, MAX_PRESET_FILES_BYTES, SKILL_FILE, SkillDetail, SkillFile,
    skill_description, skill_name_from, valid_skill_name, valid_skill_path,
};
use loom_client::read_skill;
use loom_view_model::settings::copy_name;

use super::editor::TextFile;
use super::form::{self, Field};
use super::parts::{
    MenuEntry, age_stat, icon_button, list, list_row, menu_button, plural, stat, stats, title,
    with_tooltip,
};
use super::{SettingsView, card, danger, detail, empty, header, now_unix, small_button, warning};
use crate::ui::notify;

const ROW_HEIGHT: f32 = 24.;
const INDENT: f32 = 14.;
const EDITOR_HEIGHT: f32 = 460.;

pub struct SkillDraft {
    pub name: String,
    pub new: bool,
    pub files: Vec<TextFile>,
    pub saved_paths: Vec<String>,
    pub selected: Option<String>,
    pub collapsed: HashSet<String>,
}

impl SkillDraft {
    pub fn paths(&self) -> Vec<String> {
        let mut paths: Vec<String> = self.files.iter().map(|f| f.path.clone()).collect();
        paths.sort();
        paths
    }

    pub fn is_dirty(&self, cx: &App) -> bool {
        self.new || self.paths() != self.saved_paths || self.files.iter().any(|f| f.is_dirty(cx))
    }

    pub fn file(&self, path: &str) -> Option<&TextFile> {
        self.files.iter().find(|f| f.path == path)
    }

    pub fn contents(&self, cx: &App) -> Vec<SkillFile> {
        let mut files: Vec<SkillFile> = self
            .files
            .iter()
            .map(|f| SkillFile {
                path: f.path.clone(),
                content: f.text(cx),
            })
            .collect();
        files.sort_by(|a, b| a.path.cmp(&b.path));
        files
    }

    fn selected_dir(&self) -> String {
        let Some(selected) = &self.selected else {
            return String::new();
        };
        if self.file(selected).is_some() {
            parent(selected).to_owned()
        } else {
            selected.clone()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeRow {
    pub path: String,
    pub name: String,
    pub depth: usize,
    pub dir: bool,
}

#[derive(Default)]
struct Node {
    dirs: BTreeMap<String, Node>,
    files: Vec<String>,
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/')
        .map(|(dir, _)| dir)
        .unwrap_or_default()
}

fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_owned()
    } else {
        format!("{dir}/{name}")
    }
}

pub fn tree_rows(paths: &[String], collapsed: &HashSet<String>) -> Vec<TreeRow> {
    fn walk(
        node: &Node,
        dir: &str,
        depth: usize,
        collapsed: &HashSet<String>,
        rows: &mut Vec<TreeRow>,
    ) {
        for (name, child) in &node.dirs {
            let path = join(dir, name);
            rows.push(TreeRow {
                path: path.clone(),
                name: name.clone(),
                depth,
                dir: true,
            });
            if !collapsed.contains(&path) {
                walk(child, &path, depth + 1, collapsed, rows);
            }
        }
        let mut files = node.files.clone();
        files.sort_by_key(|name| (name != SKILL_FILE, name.clone()));
        for name in files {
            rows.push(TreeRow {
                path: join(dir, &name),
                name,
                depth,
                dir: false,
            });
        }
    }
    let mut root = Node::default();
    for path in paths {
        let mut node = &mut root;
        let mut parts: Vec<&str> = path.split('/').collect();
        let Some(name) = parts.pop() else {
            continue;
        };
        for part in parts {
            node = node.dirs.entry(part.to_owned()).or_default();
        }
        node.files.push(name.to_owned());
    }
    let mut rows = Vec::new();
    walk(&root, "", 0, collapsed, &mut rows);
    rows
}

pub fn path_problem(paths: &[String], path: &str) -> Option<String> {
    if !valid_skill_path(path) {
        return Some(
            "Use letters, digits, '-', '_', and '.' in names, and '/' between directories, such as scripts/run.sh."
                .to_owned(),
        );
    }
    if paths.iter().any(|p| p == path) {
        return Some(format!("The skill has {path} already."));
    }
    let dir = format!("{path}/");
    if paths.iter().any(|p| p.starts_with(&dir)) {
        return Some(format!("{path} is a directory of the skill."));
    }
    if let Some(file) = paths.iter().find(|p| path.starts_with(&format!("{p}/"))) {
        return Some(format!("{file} is a file, not a directory."));
    }
    None
}

pub fn renamed_paths(
    paths: &[String],
    from: &str,
    to: &str,
) -> Result<Vec<(String, String)>, String> {
    if from == to {
        return Ok(Vec::new());
    }
    let prefix = format!("{from}/");
    let moved: Vec<(String, String)> = paths
        .iter()
        .filter_map(|path| {
            if path == from {
                Some((path.clone(), to.to_owned()))
            } else {
                path.strip_prefix(&prefix)
                    .map(|rest| (path.clone(), format!("{to}/{rest}")))
            }
        })
        .collect();
    let others: Vec<String> = paths
        .iter()
        .filter(|path| !moved.iter().any(|(old, _)| old == *path))
        .cloned()
        .collect();
    for (_, new) in &moved {
        if let Some(problem) = path_problem(&others, new) {
            return Err(problem);
        }
    }
    Ok(moved)
}

fn skill_template(name: &str) -> String {
    format!(
        "---\nname: {name}\ndescription: Say what the skill does and when to use it.\n---\n\n# {name}\n\n"
    )
}

impl SettingsView {
    fn open_skill(
        &mut self,
        name: String,
        new: bool,
        files: Vec<SkillFile>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut texts = Vec::new();
        for file in files {
            let mut text = TextFile::new(file.path, &file.content, window, cx);
            if new {
                text.saved = String::new();
            }
            texts.push(text);
        }
        texts.sort_by(|a, b| a.path.cmp(&b.path));
        let selected = texts
            .iter()
            .find(|f| f.path == SKILL_FILE)
            .or(texts.first())
            .map(|f| f.path.clone());
        let saved_paths = if new {
            Vec::new()
        } else {
            texts.iter().map(|f| f.path.clone()).collect()
        };
        self.skill = Some(SkillDraft {
            name,
            new,
            files: texts,
            saved_paths,
            selected,
            collapsed: HashSet::new(),
        });
        cx.notify();
    }

    fn with_skill_closed(
        &mut self,
        run: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.skill.as_ref().is_some_and(|s| s.is_dirty(cx)) {
            self.confirm_then(
                "Discard your changes?".to_owned(),
                "The changes to the open skill are not saved.".to_owned(),
                "Discard",
                move |this, window, cx| {
                    this.skill = None;
                    run(this, window, cx);
                },
                window,
                cx,
            );
        } else {
            self.skill = None;
            run(self, window, cx);
        }
    }

    fn skill_names(&self, cx: &App) -> Vec<String> {
        self.link
            .read(cx)
            .config
            .skills
            .iter()
            .map(|s| s.name.clone())
            .collect()
    }

    fn ask_skill_name(
        &mut self,
        title: &str,
        description: Option<String>,
        suggested: String,
        then: impl Fn(&mut Self, String, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let this = cx.entity().downgrade();
        let taken = self.skill_names(cx);
        let then = std::rc::Rc::new(then);
        form::open(
            title.to_owned(),
            description,
            vec![
                Field::text("Name")
                    .value(suggested)
                    .placeholder("code-review"),
            ],
            "Continue",
            move |values, done, window, cx| {
                let name = values.text(0);
                if !valid_skill_name(&name) {
                    return done.fail(
                        "Use up to 64 lowercase letters, digits, and single dashes between them.",
                        window,
                        cx,
                    );
                }
                if taken.contains(&name) {
                    return done.fail(format!("A skill {name} is there already."), window, cx);
                }
                done.finish(Ok(()), window, cx);
                let then = then.clone();
                let _ = this.update(cx, |view, cx| then(view, name, window, cx));
            },
            window,
            cx,
        );
    }

    pub(super) fn new_skill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.with_skill_closed(
            |this, window, cx| {
                this.ask_skill_name(
                    "New skill",
                    Some("A skill is a directory with a SKILL.md file and other files that it uses, such as scripts.".to_owned()),
                    String::new(),
                    |this, name, window, cx| {
                        let files = vec![SkillFile {
                            path: SKILL_FILE.to_owned(),
                            content: skill_template(&name),
                        }];
                        this.open_skill(name, true, files, window, cx);
                    },
                    window,
                    cx,
                )
            },
            window,
            cx,
        );
    }

    pub(super) fn import_skill_folder(
        &mut self,
        dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let files = match read_skill(&dir) {
            Ok(files) => files,
            Err(error) => return notify::error(window, cx, error),
        };
        let suggested = dir
            .file_name()
            .map(|name| skill_name_from(&name.to_string_lossy()))
            .unwrap_or_default();
        let files = std::rc::Rc::new(files);
        let source = dir.display().to_string();
        self.with_skill_closed(
            move |this, window, cx| {
                let files = files.clone();
                this.ask_skill_name(
                    "Import skill",
                    Some(format!(
                        "Loom read {} files from {source}. You can look at the skill before you save it.",
                        files.len()
                    )),
                    suggested.clone(),
                    move |this, name, window, cx| {
                        this.open_skill(name, true, files.as_ref().clone(), window, cx)
                    },
                    window,
                    cx,
                )
            },
            window,
            cx,
        );
    }

    fn prompt_skill_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Import".into()),
        });
        cx.spawn_in(window, async move |this, cx: &mut AsyncWindowContext| {
            let dir = match paths.await {
                Ok(Ok(Some(paths))) => match paths.into_iter().next() {
                    Some(dir) => dir,
                    None => return,
                },
                Ok(Err(err)) => {
                    let _ = cx.update(|window, cx| notify::error(window, cx, err.to_string()));
                    return;
                }
                _ => return,
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.import_skill_folder(dir, window, cx)
            });
        })
        .detach();
    }

    pub(super) fn edit_skill(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.with_skill_closed(
            move |this, window, cx| {
                let skill = name.clone();
                let task = this.call(cx, move |client| async move { client.skill(&skill).await });
                this.act(
                    Some(format!("skill:{name}")),
                    task,
                    |this, detail: SkillDetail, window, cx| {
                        this.open_skill(detail.skill.name, false, detail.files, window, cx);
                    },
                    window,
                    cx,
                );
            },
            window,
            cx,
        );
    }

    fn duplicate_skill(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let suggested = copy_name(&name, &self.skill_names(cx));
        self.ask_skill_name(
            &format!("Duplicate {name}"),
            None,
            suggested,
            move |this, copy, window, cx| {
                let source = name.clone();
                let task = this.call(cx, move |client| async move {
                    let detail = client.skill(&source).await?;
                    client.set_skill(&copy, detail.files).await
                });
                this.act(
                    None,
                    task,
                    |_, skill, window, cx| {
                        notify::success(window, cx, format!("Made the skill {}.", skill.name))
                    },
                    window,
                    cx,
                );
            },
            window,
            cx,
        );
    }

    fn delete_skill(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_then(
            format!("Delete the skill {name}?"),
            "The oracle refuses this while a preset uses the skill.".to_owned(),
            "Delete",
            move |this, window, cx| {
                let skill = name.clone();
                let task = this.call(cx, move |client| async move {
                    client.delete_skill(&skill).await
                });
                let name = name.clone();
                this.act(
                    None,
                    task,
                    move |this, _, _, cx| {
                        if this.skill.as_ref().is_some_and(|s| s.name == name) {
                            this.skill = None;
                            cx.notify();
                        }
                    },
                    window,
                    cx,
                );
            },
            window,
            cx,
        );
    }

    pub(super) fn save_skill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = &self.skill else {
            return;
        };
        let name = draft.name.clone();
        let files = draft.contents(cx);
        let skill = name.clone();
        let task = self.call(cx, move |client| async move {
            client.set_skill(&skill, files).await
        });
        self.act(
            Some(format!("save-skill:{name}")),
            task,
            |this, skill, window, cx| {
                if let Some(draft) = &mut this.skill
                    && draft.name == skill.name
                {
                    draft.new = false;
                    draft.saved_paths = draft.paths();
                    for file in &mut draft.files {
                        file.mark_saved(cx);
                    }
                }
                notify::success(window, cx, format!("Saved the skill {}.", skill.name));
            },
            window,
            cx,
        );
    }

    fn close_skill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.with_skill_closed(|_, _, cx| cx.notify(), window, cx);
    }

    pub(super) fn select_skill_path(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(draft) = &mut self.skill else {
            return;
        };
        if draft.file(&path).is_none()
            && draft.selected.as_deref() == Some(path.as_str())
            && !draft.collapsed.remove(&path)
        {
            draft.collapsed.insert(path.clone());
        }
        draft.selected = Some(path);
        cx.notify();
    }

    pub(super) fn add_skill_file(
        &mut self,
        dir: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(draft) = &self.skill else {
            return;
        };
        let dir = dir.unwrap_or_else(|| draft.selected_dir());
        let value = if dir.is_empty() {
            String::new()
        } else {
            format!("{dir}/")
        };
        let this = cx.entity().downgrade();
        form::open(
            "New file",
            Some("Give the path of the file in the skill. Write a/b.txt to make the file b.txt in a new directory a.".to_owned()),
            vec![Field::text("Path").value(value).placeholder("scripts/run.sh")],
            "Add",
            move |values, done, window, cx| {
                let path = values.text(0);
                let mut fail = None;
                let _ = this.update(cx, |view, cx| {
                    let Some(draft) = &view.skill else {
                        return;
                    };
                    if let Some(problem) = path_problem(&draft.paths(), &path) {
                        fail = Some(problem);
                        return;
                    }
                    let mut file = TextFile::new(path.clone(), "", window, cx);
                    file.saved = String::new();
                    let Some(draft) = &mut view.skill else {
                        return;
                    };
                    let mut dir = parent(&path);
                    while !dir.is_empty() {
                        draft.collapsed.remove(dir);
                        dir = parent(dir);
                    }
                    draft.files.push(file);
                    draft.files.sort_by(|a, b| a.path.cmp(&b.path));
                    draft.selected = Some(path.clone());
                    cx.notify();
                });
                done.finish(fail.map_or(Ok(()), Err), window, cx);
            },
            window,
            cx,
        );
    }

    pub(super) fn rename_skill_path(
        &mut self,
        path: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(draft) = &self.skill else {
            return;
        };
        let Some(from) = path.or_else(|| draft.selected.clone()) else {
            return;
        };
        let dir = draft.file(&from).is_none();
        let this = cx.entity().downgrade();
        form::open(
            if dir {
                "Rename directory"
            } else {
                "Rename file"
            },
            None,
            vec![Field::text("Path").value(from.clone())],
            "Rename",
            move |values, done, window, cx| {
                let to = values.text(0);
                let mut fail = None;
                let _ = this.update(cx, |view, cx| {
                    let Some(draft) = &mut view.skill else {
                        return;
                    };
                    match renamed_paths(&draft.paths(), &from, &to) {
                        Ok(moved) => {
                            for file in &mut draft.files {
                                if let Some((_, new)) =
                                    moved.iter().find(|(old, _)| *old == file.path)
                                {
                                    file.path = new.clone();
                                }
                            }
                            draft.files.sort_by(|a, b| a.path.cmp(&b.path));
                            draft.selected = Some(to.clone());
                            cx.notify();
                        }
                        Err(problem) => fail = Some(problem),
                    }
                });
                done.finish(fail.map_or(Ok(()), Err), window, cx);
            },
            window,
            cx,
        );
    }

    pub(super) fn delete_skill_path(
        &mut self,
        path: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(draft) = &self.skill else {
            return;
        };
        let Some(path) = path.or_else(|| draft.selected.clone()) else {
            return;
        };
        let is_file = draft.file(&path).is_some();
        let count = draft
            .files
            .iter()
            .filter(|f| f.path.starts_with(&format!("{path}/")))
            .count();
        let title = format!("Delete the directory {path}?");
        let remove = move |this: &mut Self, cx: &mut Context<Self>| {
            let Some(draft) = &mut this.skill else {
                return;
            };
            let prefix = format!("{path}/");
            draft
                .files
                .retain(|f| f.path != path && !f.path.starts_with(&prefix));
            draft.selected = None;
            cx.notify();
        };
        if is_file {
            remove(self, cx);
            return;
        }
        self.confirm_then(
            title,
            format!(
                "The {count} files in it go too. The oracle keeps them until you save the skill."
            ),
            "Delete",
            move |this, _, cx| remove(this, cx),
            window,
            cx,
        );
    }

    fn render_tree(&self, draft: &SkillDraft, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let rows = tree_rows(&draft.paths(), &draft.collapsed);
        let mut list = v_flex().w_full();
        for (ix, row) in rows.into_iter().enumerate() {
            let selected = draft.selected.as_deref() == Some(row.path.as_str());
            let dirty = !row.dir
                && (draft.new
                    || !draft.saved_paths.contains(&row.path)
                    || draft.file(&row.path).is_some_and(|f| f.is_dirty(cx)));
            let expanded = row.dir && !draft.collapsed.contains(&row.path);
            let indent = px(6. + INDENT * row.depth as f32);
            let path = row.path.clone();
            let label = if dirty {
                format!("{} •", row.name)
            } else {
                row.name.clone()
            };
            let view = cx.entity().downgrade();
            let menu_path = row.path.clone();
            let is_dir = row.dir;
            list = list.child(
                h_flex()
                    .id(SharedString::from(format!("skill-tree-{ix}")))
                    .debug_selector(move || format!("skill-tree-{ix}"))
                    .h(px(ROW_HEIGHT))
                    .w_full()
                    .pl(indent)
                    .pr_2()
                    .gap_1()
                    .cursor_pointer()
                    .when(selected, |el| el.bg(theme.list_active))
                    .hover(|el| el.bg(theme.list_hover))
                    .child(div().w(px(12.)).flex_none().when(row.dir, |el| {
                        el.child(
                            Icon::new(if expanded {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            })
                            .xsmall()
                            .text_color(theme.muted_foreground),
                        )
                    }))
                    .child(
                        Icon::new(if !row.dir {
                            IconName::File
                        } else if expanded {
                            IconName::FolderOpen
                        } else {
                            IconName::Folder
                        })
                        .xsmall()
                        .text_color(if row.dir {
                            theme.blue
                        } else {
                            theme.muted_foreground
                        }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_sm()
                            .child(label),
                    )
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.select_skill_path(path.clone(), cx)),
                    )
                    .context_menu(move |menu, _, _| {
                        let (add_view, rename_view, delete_view) =
                            (view.clone(), view.clone(), view.clone());
                        let dir = if is_dir {
                            menu_path.clone()
                        } else {
                            parent(&menu_path).to_owned()
                        };
                        let (rename, delete) = (menu_path.clone(), menu_path.clone());
                        menu.item(
                            PopupMenuItem::new("New file…").on_click(move |_, window, cx| {
                                let dir = dir.clone();
                                let _ = add_view.update(cx, |view, cx| {
                                    view.add_skill_file(Some(dir), window, cx)
                                });
                            }),
                        )
                        .item(
                            PopupMenuItem::new("Rename…").on_click(move |_, window, cx| {
                                let path = rename.clone();
                                let _ = rename_view.update(cx, |view, cx| {
                                    view.rename_skill_path(Some(path), window, cx)
                                });
                            }),
                        )
                        .item(PopupMenuItem::new("Delete").on_click(move |_, window, cx| {
                            let path = delete.clone();
                            let _ = delete_view.update(cx, |view, cx| {
                                view.delete_skill_path(Some(path), window, cx)
                            });
                        }))
                    }),
            );
        }
        v_flex()
            .w(px(240.))
            .flex_none()
            .h(px(EDITOR_HEIGHT))
            .border_1()
            .border_color(theme.border)
            .rounded_md()
            .child(
                h_flex()
                    .gap_1()
                    .p_1()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(small_button("skill-add-file", "New file…").on_click(
                        cx.listener(|this, _, window, cx| this.add_skill_file(None, window, cx)),
                    ))
                    .child(
                        small_button("skill-rename-file", "Rename…")
                            .disabled(draft.selected.is_none())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.rename_skill_path(None, window, cx)
                            })),
                    )
                    .child(
                        small_button("skill-delete-file", "Delete")
                            .danger()
                            .disabled(draft.selected.is_none())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.delete_skill_path(None, window, cx)
                            })),
                    ),
            )
            .child(
                div()
                    .id("skill-tree")
                    .debug_selector(|| "settings-skill-tree".into())
                    .flex_1()
                    .min_h_0()
                    .py_1()
                    .overflow_y_scroll()
                    .child(list),
            )
            .into_any_element()
    }

    fn render_skill_draft(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let draft = self.skill.as_ref()?;
        let saving = self.is_busy(&format!("save-skill:{}", draft.name));
        let dirty = draft.is_dirty(cx);
        let file = draft.selected.as_deref().and_then(|path| draft.file(path));
        let editor = match file {
            Some(file) => v_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(div().text_xs().child(file.path.clone()))
                .child(file.render(EDITOR_HEIGHT - 20.))
                .into_any_element(),
            None => div()
                .flex_1()
                .min_w_0()
                .h(px(EDITOR_HEIGHT))
                .child(empty("Select a file in the tree to edit it.", cx))
                .into_any_element(),
        };
        let contents = draft.contents(cx);
        let bytes: usize = contents.iter().map(|f| f.content.len()).sum();
        let mut problems = Vec::new();
        match contents.iter().find(|f| f.path == SKILL_FILE) {
            None => problems.push(danger(
                format!("A skill needs a {SKILL_FILE} file at the top of its tree."),
                cx,
            )),
            Some(main) if skill_description(&main.content).is_empty() => problems.push(warning(
                format!("{SKILL_FILE} has no description in its frontmatter. Agents do not use a skill without a description."),
                cx,
            )),
            Some(_) => {}
        }
        if contents.len() > MAX_PRESET_FILES || bytes > MAX_PRESET_FILES_BYTES {
            problems.push(danger(
                format!(
                    "A skill has up to {MAX_PRESET_FILES} files and {} KB.",
                    MAX_PRESET_FILES_BYTES / 1024
                ),
                cx,
            ));
        }
        Some(
            card(cx)
                .debug_selector(|| "settings-skill-editor".into())
                .child(
                    h_flex()
                        .gap_2()
                        .child(div().flex_1().text_sm().child(if draft.new {
                            format!("New skill {}", draft.name)
                        } else {
                            format!("Skill {}", draft.name)
                        }))
                        .child(
                            small_button("skill-save", "Save")
                                .primary()
                                .loading(saving)
                                .disabled(!dirty || saving)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.save_skill(window, cx)
                                })),
                        )
                        .child(small_button("skill-close", "Close").on_click(cx.listener(
                            |this, _, window, cx| this.close_skill(window, cx),
                        ))),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .items_start()
                        .child(self.render_tree(draft, cx))
                        .child(editor),
                )
                .children(problems)
                .child(detail(
                    format!(
                        "{} files, {} KB. Right-click a file or a directory in the tree for more actions. The oracle gives the skill to the codespaces of the presets that select it.",
                        contents.len(),
                        bytes.div_ceil(1024)
                    ),
                    cx,
                ))
                .into_any_element(),
        )
    }

    pub(super) fn render_skills(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let now = now_unix();
        let link = self.link.read(cx);
        let skills = link.config.skills.clone();
        let supported = link.config.skills_supported;
        let presets = link.presets.clone();
        let import = small_button("import-skill", "Import folder…")
            .disabled(!supported)
            .on_click(cx.listener(|this, _, window, cx| this.prompt_skill_folder(window, cx)))
            .into_any_element();
        let add = small_button("new-skill", "New skill…")
            .disabled(!supported)
            .on_click(cx.listener(|this, _, window, cx| this.new_skill(window, cx)))
            .into_any_element();
        let mut page = v_flex().gap_2().child(header(
            "Skills",
            "Agent Skills: a SKILL.md file and the files that it uses. A preset gives its skills to its codespaces.",
            vec![import, add],
            cx,
        ));
        if !supported {
            return page
                .child(warning(
                    "This oracle keeps skills in each preset. Update the oracle to register skills.",
                    cx,
                ))
                .into_any_element();
        }
        if let Some(draft) = self.render_skill_draft(cx) {
            page = page.child(draft);
        }
        if skills.is_empty() {
            return page.child(empty("No skills.", cx)).into_any_element();
        }
        let mut rows = list(cx);
        for (ix, skill) in skills.iter().enumerate() {
            let uses: Vec<String> = presets
                .iter()
                .filter(|p| p.skills.contains(&skill.name))
                .map(|p| p.name.clone())
                .collect();
            let loading = self.is_busy(&format!("skill:{}", skill.name));
            let (edit, duplicate, delete) =
                (skill.name.clone(), skill.name.clone(), skill.name.clone());
            let description = skill.description.clone();
            rows = rows.child(
                list_row(ix == 0, cx)
                    .debug_selector(move || format!("settings-skill-{ix}"))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(title(
                                gpui_kit_assets::IconName::WandSparkles,
                                skill.name.clone(),
                                cx,
                            ))
                            .child(div().flex_1())
                            .child(
                                stats()
                                    .child(stat(
                                        format!("skill-files-{ix}"),
                                        gpui_kit_assets::IconName::File,
                                        plural(skill.files.len(), "file", "files"),
                                        Some(format!("{} KB", skill.bytes.div_ceil(1024))),
                                        cx,
                                    ))
                                    .child(stat(
                                        format!("skill-presets-{ix}"),
                                        gpui_kit_assets::IconName::SlidersHorizontal,
                                        if uses.is_empty() {
                                            "Not used".to_owned()
                                        } else {
                                            uses.join(", ")
                                        },
                                        Some("Presets that use this skill".to_owned()),
                                        cx,
                                    ))
                                    .child(age_stat(
                                        format!("skill-changed-{ix}"),
                                        "Changed",
                                        now,
                                        skill.updated_at,
                                        cx,
                                    )),
                            )
                            .child(
                                icon_button(
                                    format!("edit-skill-{ix}"),
                                    gpui_kit_assets::IconName::Pencil,
                                    "Edit",
                                )
                                .loading(loading)
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        this.edit_skill(edit.clone(), window, cx)
                                    },
                                )),
                            )
                            .child(menu_button(
                                format!("skill-menu-{ix}"),
                                "Skill actions",
                                vec![
                                    MenuEntry::new("Duplicate…", move |this, window, cx| {
                                        this.duplicate_skill(duplicate.clone(), window, cx)
                                    }),
                                    MenuEntry::Separator,
                                    MenuEntry::new("Delete…", move |this, window, cx| {
                                        this.delete_skill(delete.clone(), window, cx)
                                    }),
                                ],
                                cx,
                            )),
                    )
                    .when(!description.is_empty(), |el| {
                        el.child(
                            div().pl(px(super::parts::INDENT)).child(with_tooltip(
                                div()
                                    .id(SharedString::from(format!("skill-description-{ix}")))
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .truncate()
                                    .child(description.clone()),
                                Some(description),
                            )),
                        )
                    }),
            );
        }
        page.child(rows).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(list: &[&str]) -> Vec<String> {
        list.iter().map(|p| (*p).to_owned()).collect()
    }

    #[test]
    fn the_tree_shows_directories_first_and_hides_collapsed_ones() {
        let files = paths(&[
            "README.md",
            "SKILL.md",
            "scripts/run.sh",
            "scripts/lib/a.py",
            "docs/x.md",
        ]);
        let rows: Vec<(String, usize, bool)> = tree_rows(&files, &HashSet::new())
            .into_iter()
            .map(|r| (r.path, r.depth, r.dir))
            .collect();
        assert_eq!(
            rows,
            [
                ("docs".to_owned(), 0, true),
                ("docs/x.md".to_owned(), 1, false),
                ("scripts".to_owned(), 0, true),
                ("scripts/lib".to_owned(), 1, true),
                ("scripts/lib/a.py".to_owned(), 2, false),
                ("scripts/run.sh".to_owned(), 1, false),
                ("SKILL.md".to_owned(), 0, false),
                ("README.md".to_owned(), 0, false),
            ]
        );
        let collapsed: HashSet<String> = ["scripts".to_owned()].into_iter().collect();
        let names: Vec<String> = tree_rows(&files, &collapsed)
            .into_iter()
            .map(|r| r.path)
            .collect();
        assert_eq!(
            names,
            ["docs", "docs/x.md", "scripts", "SKILL.md", "README.md"]
        );
    }

    #[test]
    fn new_paths_do_not_clash_with_files_or_directories() {
        let files = paths(&["SKILL.md", "scripts/run.sh"]);
        assert_eq!(path_problem(&files, "scripts/new.sh"), None);
        assert!(path_problem(&files, "SKILL.md").is_some());
        assert!(path_problem(&files, "scripts").is_some());
        assert!(path_problem(&files, "SKILL.md/x").is_some());
        assert!(path_problem(&files, "../x").is_some());
        assert!(path_problem(&files, "").is_some());
    }

    #[test]
    fn renaming_a_directory_moves_its_files() {
        let files = paths(&["SKILL.md", "scripts/run.sh", "scripts/lib/a.py"]);
        let moved = renamed_paths(&files, "scripts", "bin").unwrap();
        assert_eq!(
            moved,
            [
                ("scripts/run.sh".to_owned(), "bin/run.sh".to_owned()),
                ("scripts/lib/a.py".to_owned(), "bin/lib/a.py".to_owned()),
            ]
        );
        assert_eq!(
            renamed_paths(&files, "SKILL.md", "docs/SKILL.md").unwrap(),
            [("SKILL.md".to_owned(), "docs/SKILL.md".to_owned())]
        );
        assert!(renamed_paths(&files, "scripts/run.sh", "SKILL.md").is_err());
        assert!(renamed_paths(&files, "scripts/run.sh", "scripts/lib").is_err());
        assert!(
            renamed_paths(&files, "SKILL.md", "SKILL.md")
                .unwrap()
                .is_empty()
        );
    }
}
