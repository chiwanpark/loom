use std::rc::Rc;

use gpui::{
    App, AppContext, AsyncWindowContext, Context, Entity, InteractiveElement, IntoElement,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Subscription, Window,
    div, prelude::FluentBuilder, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::{ActiveTheme, Disableable, Icon, Sizable, WindowExt, h_flex, v_flex};
use gpui_kit_assets::IconName;
use loom_client::proto::EntryKind;

use crate::state::AgentConnection;

pub struct DirectoryPicker {
    connection: Entity<AgentConnection>,
    root: String,
    current: String,
    entries: Option<Vec<String>>,
    error: Option<String>,
    generation: u64,
}

pub fn relative_to(root: &str, path: &str) -> Option<String> {
    if !path.starts_with('/') {
        return Some(path.trim_matches('/').to_owned());
    }
    let root = root.trim_end_matches('/');
    let rest = path.trim_end_matches('/').strip_prefix(root)?;
    if rest.is_empty() {
        return Some(String::new());
    }
    rest.strip_prefix('/').map(str::to_owned)
}

fn parent(path: &str) -> String {
    path.rsplit_once('/')
        .map(|(parent, _)| parent.to_owned())
        .unwrap_or_default()
}

impl DirectoryPicker {
    pub fn new(
        connection: Entity<AgentConnection>,
        start: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let root = connection.read(cx).info.workspace.display().to_string();
        let current = start
            .and_then(|start| relative_to(&root, start))
            .unwrap_or_default();
        let mut picker = Self {
            connection,
            root,
            current,
            entries: None,
            error: None,
            generation: 0,
        };
        picker.load(window, cx);
        picker
    }

    pub fn path(&self) -> String {
        if self.current.is_empty() {
            self.root.clone()
        } else {
            format!("{}/{}", self.root.trim_end_matches('/'), self.current)
        }
    }

    pub fn is_root(&self) -> bool {
        self.current.is_empty()
    }

    fn open(&mut self, current: String, window: &mut Window, cx: &mut Context<Self>) {
        self.current = current;
        self.load(window, cx);
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.entries = None;
        self.error = None;
        self.generation += 1;
        let generation = self.generation;
        let task = self
            .connection
            .read(cx)
            .list_directory(self.current.clone());
        cx.spawn_in(window, async move |this, cx: &mut AsyncWindowContext| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                match result {
                    Some(Ok(listing)) => {
                        this.entries = Some(
                            listing
                                .entries
                                .into_iter()
                                .filter(|e| e.kind == EntryKind::Directory)
                                .filter(|e| !e.name.starts_with('.'))
                                .map(|e| e.name)
                                .collect(),
                        );
                    }
                    Some(Err(err)) => this.error = Some(err.to_string()),
                    None => this.error = Some("The codespace is not connected.".to_owned()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for DirectoryPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let note = |text: String| {
            div()
                .px_2()
                .py_1()
                .text_sm()
                .text_color(theme.muted_foreground)
                .whitespace_normal()
                .child(text)
        };
        let mut list = v_flex()
            .id("directory-list")
            .debug_selector(|| "directory-list".into())
            .h(px(200.))
            .overflow_y_scroll()
            .p_1();
        list = match (&self.entries, &self.error) {
            (_, Some(error)) => list.child(note(error.clone())),
            (None, None) => list.child(note("Loading…".to_owned())),
            (Some(entries), None) if entries.is_empty() => {
                list.child(note("No directories in this directory.".to_owned()))
            }
            (Some(entries), None) => list.children(entries.iter().enumerate().map(|(ix, name)| {
                let next = if self.current.is_empty() {
                    name.clone()
                } else {
                    format!("{}/{name}", self.current)
                };
                h_flex()
                    .id(SharedString::from(format!("directory-{ix}")))
                    .debug_selector(move || format!("directory-{ix}"))
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .text_sm()
                    .cursor_pointer()
                    .hover(|el| el.bg(theme.list_hover))
                    .child(Icon::new(IconName::Folder).small())
                    .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                    .child(
                        Icon::new(IconName::ChevronRight)
                            .small()
                            .text_color(theme.muted_foreground),
                    )
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.open(next.clone(), window, cx)),
                    )
            })),
        };
        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Button::new("directory-up")
                            .debug_selector(|| "directory-up".into())
                            .outline()
                            .small()
                            .icon(IconName::ArrowUp)
                            .tooltip("Parent directory")
                            .disabled(self.is_root())
                            .on_click(cx.listener(|this, _, window, cx| {
                                let up = parent(&this.current);
                                this.open(up, window, cx)
                            })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .debug_selector(|| "directory-path".into())
                            .text_sm()
                            .font_family(theme.mono_font_family.clone())
                            .truncate()
                            .child(self.path()),
                    ),
            )
            .child(
                div()
                    .rounded_md()
                    .border_1()
                    .border_color(theme.border)
                    .child(list),
            )
    }
}

pub struct Picked {
    pub directory: String,
    pub name: Option<String>,
    pub branch: Option<String>,
}

pub type Submit = Rc<dyn Fn(Picked, &mut Window, &mut App)>;

pub struct DirectoryDialog {
    description: SharedString,
    picker: Entity<DirectoryPicker>,
    start: String,
    name: Option<Entity<InputState>>,
    branch: Option<Entity<InputState>>,
    submit_label: SharedString,
    submit: Submit,
    _subscriptions: Vec<Subscription>,
}

fn typed(input: Option<&Entity<InputState>>, cx: &App) -> Option<String> {
    input
        .map(|input| input.read(cx).value().trim().to_owned())
        .filter(|value| !value.is_empty())
}

impl DirectoryDialog {
    fn is_changed(&self, cx: &App) -> bool {
        self.picker.read(cx).path() != self.start
            || typed(self.name.as_ref(), cx).is_some()
            || typed(self.branch.as_ref(), cx).is_some()
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = Picked {
            directory: self.picker.read(cx).path(),
            name: typed(self.name.as_ref(), cx),
            branch: typed(self.branch.as_ref(), cx),
        };
        window.close_dialog(cx);
        (self.submit)(picked, window, cx);
    }
}

impl Render for DirectoryDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        v_flex()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .whitespace_normal()
                    .child(self.description.clone()),
            )
            .when_some(self.name.clone(), |el, name| {
                el.child(
                    v_flex()
                        .gap_1()
                        .child(div().text_sm().child("Name"))
                        .child(Input::new(&name)),
                )
            })
            .child(
                v_flex()
                    .gap_1()
                    .child(div().text_sm().child("Directory"))
                    .child(self.picker.clone()),
            )
            .when_some(self.branch.clone(), |el, branch| {
                el.child(
                    v_flex()
                        .gap_1()
                        .child(div().text_sm().child("Worktree branch"))
                        .child(Input::new(&branch)),
                )
            })
            .child(
                h_flex().justify_end().gap_2().child(
                    Button::new("directory-submit")
                        .debug_selector(|| "directory-submit".into())
                        .primary()
                        .label(self.submit_label.clone())
                        .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
                ),
            )
    }
}

pub struct DirectoryRequest {
    pub title: &'static str,
    pub description: &'static str,
    pub start: Option<String>,
    pub name: bool,
    pub branch: bool,
    pub submit_label: &'static str,
}

pub fn open(
    connection: Entity<AgentConnection>,
    request: DirectoryRequest,
    submit: impl Fn(Picked, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> Entity<DirectoryDialog> {
    let view = cx.new(|cx| {
        let picker =
            cx.new(|cx| DirectoryPicker::new(connection, request.start.as_deref(), window, cx));
        let start = picker.read(cx).path();
        let mut subscriptions = vec![cx.observe(&picker, |_, _, cx| cx.notify())];
        let mut field = |placeholder: &'static str, cx: &mut Context<DirectoryDialog>| {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
            subscriptions.push(cx.subscribe_in(
                &input,
                window,
                |this: &mut DirectoryDialog, _, event: &InputEvent, window, cx| {
                    if let InputEvent::PressEnter { .. } = event {
                        this.submit(window, cx);
                    }
                },
            ));
            input
        };
        let name = request.name.then(|| field("From the first message", cx));
        let branch = request.branch.then(|| field("None", cx));
        if let Some(name) = name.clone() {
            window.defer(cx, move |window, cx| {
                name.update(cx, |input, cx| input.focus(window, cx));
            });
        }
        DirectoryDialog {
            description: request.description.into(),
            picker,
            start,
            name,
            branch,
            submit_label: request.submit_label.into(),
            submit: Rc::new(submit),
            _subscriptions: subscriptions,
        }
    });
    let form = view.clone();
    let dialog_view = view.clone();
    let title = request.title;
    crate::ui::dialogs::open_guarded(
        window,
        cx,
        move |cx| form.read(cx).is_changed(cx),
        move |dialog, _, _| dialog.title(title).w(px(520.)).child(dialog_view.clone()),
    );
    view
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_in_the_root_is_relative() {
        assert_eq!(
            relative_to("/workspaces", "/workspaces"),
            Some(String::new())
        );
        assert_eq!(
            relative_to("/workspaces/", "/workspaces/loom/"),
            Some("loom".to_owned())
        );
        assert_eq!(
            relative_to("/workspaces", "/workspaces/loom/crates"),
            Some("loom/crates".to_owned())
        );
        assert_eq!(relative_to("/workspaces", "/workspaces2"), None);
        assert_eq!(relative_to("/workspaces", "/home/dev"), None);
        assert_eq!(relative_to("/workspaces", "loom/"), Some("loom".to_owned()));
        assert_eq!(parent("loom/crates"), "loom");
        assert_eq!(parent("loom"), "");
    }
}
