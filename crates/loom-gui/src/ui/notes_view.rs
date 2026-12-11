//! The Notes tab of the right panel: the notes of the focused session's
//! working directory, the knowledge that the sessions in it share and keep
//! with their notes tools. The user reads and edits the same text here.

use gpui::{
    App, AppContext, AsyncWindowContext, Context, Entity, FocusHandle, Focusable, FontWeight,
    InteractiveElement, IntoElement, ParentElement, Render, Styled, Subscription, Task, Window,
    div, prelude::FluentBuilder,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Editor, EditorState, InputEvent};
use gpui_component::{ActiveTheme, Disableable, Sizable, h_flex, v_flex};
use loom_client::proto::{ErrorCode, FileVersion, NotesContent};

use crate::state::{AgentConnection, ConnectionEvent};
use crate::ui::file_view::human_size;
use crate::ui::workspace::Save;
use crate::ui::{dialogs, notify};

pub(crate) const CONTEXT: &str = "NotesView";

/// The notes as the agent holds them, as far as this view knows: the text
/// it last read or saved, and that text's version.
struct Saved {
    directory: String,
    text: String,
    version: FileVersion,
}

pub struct NotesView {
    connection: Entity<AgentConnection>,
    directory: Option<String>,
    editor: Entity<EditorState>,
    /// `None` until the notes are first read.
    saved: Option<Saved>,
    max_bytes: u64,
    /// Why the notes could not be read the last time.
    error: Option<String>,
    /// The notes' version on the agent, when they moved on from `saved`
    /// while the editor had changes that are not saved.
    remote: Option<FileVersion>,
    /// Whether the editor's text differs from `saved`.
    dirty: bool,
    loading: bool,
    /// A read to make once the current one is answered, since the notes
    /// may have changed after the agent answered it; `Some(true)` throws
    /// away the editor's changes.
    load_again: Option<bool>,
    saving: bool,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl NotesView {
    pub fn new(
        connection: Entity<AgentConnection>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("text")
                .line_number(false)
                .searchable(true)
                .soft_wrap(true)
                .placeholder("Notes the sessions and you keep for this directory")
        });
        let subscriptions = vec![
            cx.subscribe(&editor, |this: &mut Self, _, event, cx| {
                if let InputEvent::Change = event {
                    this.update_dirty(cx);
                }
            }),
            cx.subscribe_in(&connection, window, |this, _, event, window, cx| {
                match event {
                    ConnectionEvent::NotesChanged { directory, version }
                        if this
                            .saved
                            .as_ref()
                            .is_none_or(|s| s.directory == *directory && s.version != *version) =>
                    {
                        this.load(false, window, cx)
                    }
                    ConnectionEvent::DirectoryChanged => this.follow_directory(window, cx),
                    // Changes made while the link was down sent no notice.
                    ConnectionEvent::SessionsLoaded => this.load(false, window, cx),
                    _ => {}
                }
            }),
        ];
        let directory = connection.read(cx).git_directory.clone();
        let mut this = Self {
            connection,
            directory,
            editor,
            saved: None,
            max_bytes: 0,
            error: None,
            remote: None,
            dirty: false,
            loading: false,
            load_again: None,
            saving: false,
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        };
        this.load(false, window, cx);
        this
    }

    pub fn connection(&self) -> &Entity<AgentConnection> {
        &self.connection
    }

    fn follow_directory(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let directory = self.connection.read(cx).git_directory.clone();
        if directory == self.directory || self.dirty || self.saving {
            return;
        }
        self.directory = directory;
        self.saved = None;
        self.remote = None;
        self.load(true, window, cx);
        cx.notify();
    }

    /// Whether the editor has changes that are not saved.
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// The most bytes the notes may hold; 0 until they are first read.
    pub fn max_bytes(&self) -> u64 {
        self.max_bytes
    }

    pub fn is_saving(&self) -> bool {
        self.saving
    }

    pub fn editor_focus(&self, cx: &App) -> FocusHandle {
        self.editor.read(cx).focus_handle(cx)
    }

    fn text(&self, cx: &App) -> String {
        self.editor.read(cx).value().to_string()
    }

    fn update_dirty(&mut self, cx: &mut Context<Self>) {
        let dirty = self
            .saved
            .as_ref()
            .is_some_and(|saved| *self.editor.read(cx).text() != saved.text.as_str());
        if dirty != self.dirty {
            self.dirty = dirty;
            cx.notify();
        }
    }

    /// Reads the notes. The text replaces the editor's when the editor has
    /// no changes by the time it arrives, or when `discard` says to throw
    /// them away; otherwise the view only learns that the notes moved on.
    fn load(&mut self, discard: bool, window: &mut Window, cx: &mut Context<Self>) {
        if discard {
            self.directory = self.connection.read(cx).git_directory.clone();
        }
        if self.loading {
            self.load_again = Some(discard || self.load_again == Some(true));
            return;
        }
        self.loading = true;
        let task = self.connection.read(cx).read_notes(self.directory.clone());
        cx.spawn_in(window, async move |this, cx: &mut AsyncWindowContext| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.loading = false;
                match result {
                    Some(Ok(content)) => this.loaded(content, discard, window, cx),
                    Some(Err(err)) => this.error = Some(err.to_string()),
                    None => {}
                }
                if let Some(discard) = this.load_again.take() {
                    this.load(discard, window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn loaded(
        &mut self,
        content: NotesContent,
        discard: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.error = None;
        self.max_bytes = content.max_bytes;
        let same = *self.editor.read(cx).text() == content.text.as_str();
        if self.dirty && !discard && !same {
            let moved = self
                .saved
                .as_ref()
                .is_some_and(|saved| saved.version != content.version);
            self.remote = moved.then_some(content.version);
            return;
        }
        if !same {
            self.editor.update(cx, |editor, cx| {
                editor.set_value(content.text.clone(), window, cx)
            });
        }
        self.saved = Some(Saved {
            directory: content.directory,
            text: content.text,
            version: content.version,
        });
        self.remote = None;
        self.dirty = false;
    }

    /// Saves the editor's text over the notes the view last read. The task
    /// says whether the notes hold the text now. Notes that changed on the
    /// agent since are not overwritten; the edits stay in the editor.
    pub fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Task<bool> {
        let Some(saved) = &self.saved else {
            return Task::ready(false);
        };
        if !self.dirty {
            return Task::ready(true);
        }
        let expected = saved.version;
        self.write(expected, window, cx)
    }

    /// Saves the editor's text over the notes' newer text on the agent.
    fn overwrite(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(remote) = self.remote {
            self.write(remote, window, cx).detach();
        }
    }

    fn write(
        &mut self,
        expected: FileVersion,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        if self.saving {
            return Task::ready(false);
        }
        let text = self.text(cx);
        if text.len() as u64 > self.max_bytes {
            notify::error(
                window,
                cx,
                format!(
                    "The notes were not saved: they hold at most {}.",
                    human_size(self.max_bytes)
                ),
            );
            return Task::ready(false);
        }
        let directory = self
            .saved
            .as_ref()
            .map(|saved| saved.directory.clone())
            .or_else(|| self.directory.clone());
        self.saving = true;
        cx.notify();
        let task = self
            .connection
            .read(cx)
            .write_notes(directory.clone(), text.clone(), expected);
        cx.spawn_in(window, async move |this, cx: &mut AsyncWindowContext| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| {
                this.saving = false;
                cx.notify();
                match result {
                    Some(Ok(version)) => {
                        this.saved = Some(Saved {
                            directory: directory.unwrap_or_default(),
                            text,
                            version,
                        });
                        this.remote = None;
                        this.update_dirty(cx);
                        this.follow_directory(window, cx);
                        true
                    }
                    Some(Err(err)) => {
                        let message = match err.api() {
                            Some(api) if api.code == ErrorCode::Conflict => {
                                // Learn the new version, for the notice and
                                // for overwriting.
                                this.load(false, window, cx);
                                "The notes were not saved: they changed since they \
                                 were loaded. Reload them, or overwrite them with \
                                 your text."
                                    .to_string()
                            }
                            _ => format!("Could not save the notes: {err}"),
                        };
                        notify::error(window, cx, message);
                        false
                    }
                    None => false,
                }
            })
            .unwrap_or(false)
        })
    }

    fn save_clicked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save(window, cx).detach();
    }

    /// Throws away the editor's changes and reads the notes again, after
    /// asking.
    fn revert_clicked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.dirty {
            self.load(true, window, cx);
            return;
        }
        let this = cx.entity().downgrade();
        dialogs::confirm(
            "Discard your changes?",
            "Reloading the notes throws away the changes you have not saved.",
            "Discard and reload",
            move |window, cx| {
                let _ = this.update(cx, |this, cx| this.load(true, window, cx));
            },
            window,
            cx,
        );
    }

    /// Empties the notes, for the agent too, after asking.
    fn clear_clicked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut description = "The notes are deleted for all of the sessions in this directory. \
             The conversations stay."
            .to_string();
        if self.dirty {
            description.push_str(" Your changes that are not saved are thrown away too.");
        }
        let this = cx.entity().downgrade();
        dialogs::confirm(
            "Clear the notes?",
            description,
            "Clear notes",
            move |window, cx| {
                let _ = this.update(cx, |this, cx| this.clear(window, cx));
            },
            window,
            cx,
        );
    }

    /// Empties the editor and saves that. When the notes changed on the
    /// agent meanwhile, nothing is lost there: the view offers to reload
    /// or overwrite, as for any save.
    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(saved) = &self.saved else {
            return;
        };
        let expected = saved.version;
        self.editor
            .update(cx, |editor, cx| editor.set_value("", window, cx));
        self.update_dirty(cx);
        if self.dirty {
            self.write(expected, window, cx).detach();
        }
    }
}

impl Focusable for NotesView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for NotesView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let loaded = self.saved.is_some();
        let size = self.editor.read(cx).text().len() as u64;
        let too_large = loaded && size > self.max_bytes;
        let empty = size == 0 && self.saved.as_ref().is_none_or(|s| s.text.is_empty());
        let detail = if let Some(saved) = &self.saved {
            let mut detail = format!(
                "{} · {} of {}",
                saved.directory,
                human_size(size),
                human_size(self.max_bytes)
            );
            if self.saving {
                detail.push_str(" · saving…");
            }
            detail
        } else {
            String::new()
        };
        let stale = self.remote.is_some() && !self.saving;
        v_flex()
            .size_full()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Save, window, cx| this.save_clicked(window, cx)))
            .child(
                h_flex()
                    .w_full()
                    .flex_none()
                    .px_2()
                    .py_1()
                    .gap_1()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .id("notes-size")
                            .debug_selector(|| "notes-size".into())
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_xs()
                            .text_color(if too_large {
                                theme.danger
                            } else {
                                theme.muted_foreground
                            })
                            .when(self.dirty, |el| el.font_weight(FontWeight::SEMIBOLD))
                            .child(if self.dirty {
                                format!("{detail} · not saved")
                            } else {
                                detail
                            }),
                    )
                    .child(
                        Button::new("notes-save")
                            .debug_selector(|| "notes-save".into())
                            .ghost()
                            .xsmall()
                            .label("Save")
                            .disabled(!self.dirty || self.saving || too_large)
                            .tooltip_with_action("Save the notes", &Save, Some(CONTEXT))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.save_clicked(window, cx)),
                            ),
                    )
                    .child(
                        Button::new("notes-revert")
                            .debug_selector(|| "notes-revert".into())
                            .ghost()
                            .xsmall()
                            .label("Revert")
                            .disabled(!self.dirty || self.saving)
                            .tooltip("Throw away your changes and reload the notes")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.revert_clicked(window, cx)),
                            ),
                    )
                    .child(
                        Button::new("notes-clear")
                            .debug_selector(|| "notes-clear".into())
                            .ghost()
                            .xsmall()
                            .label("Clear notes")
                            .disabled(!loaded || empty || self.saving)
                            .tooltip("Empty the notes, for the agent too")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.clear_clicked(window, cx)),
                            ),
                    ),
            )
            .when(stale, |el| {
                el.child(
                    h_flex()
                        .id("notes-stale")
                        .debug_selector(|| "notes-stale".into())
                        .w_full()
                        .flex_none()
                        .px_2()
                        .py_1()
                        .gap_1()
                        .border_b_1()
                        .border_color(theme.border)
                        .bg(theme.warning.opacity(0.15))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .child("The notes changed elsewhere while you were editing them."),
                        )
                        .child(
                            Button::new("notes-reload")
                                .debug_selector(|| "notes-reload".into())
                                .ghost()
                                .xsmall()
                                .label("Reload")
                                .tooltip("Throw away your changes and show the new text")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.revert_clicked(window, cx)
                                })),
                        )
                        .child(
                            Button::new("notes-overwrite")
                                .debug_selector(|| "notes-overwrite".into())
                                .ghost()
                                .xsmall()
                                .label("Overwrite")
                                .disabled(too_large)
                                .tooltip("Replace the new text with yours")
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.overwrite(window, cx)),
                                ),
                        ),
                )
            })
            .map(|el| match (&self.saved, &self.error) {
                (None, Some(error)) => el.child(
                    div()
                        .p_3()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(format!("Could not read the notes: {error}")),
                ),
                (None, None) => el.child(
                    div()
                        .p_3()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child("Loading the notes…"),
                ),
                (Some(_), _) => el.child(
                    div().flex_1().min_h_0().child(
                        Editor::new(&self.editor)
                            .bordered(false)
                            .appearance(false)
                            .h_full()
                            .small(),
                    ),
                ),
            })
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{TestAppContext, VisualTestContext};
    use gpui_component::{Root, WindowExt};

    use super::*;
    use crate::test_agent::{TestAgent, wait_until};

    /// A notes view on an agent, with its editor focused, and a second
    /// connection that stands in for another client changing the notes.
    fn open<'a>(
        agent: &TestAgent,
        cx: &'a mut TestAppContext,
    ) -> (
        Entity<NotesView>,
        Entity<AgentConnection>,
        &'a mut VisualTestContext,
    ) {
        cx.update(|cx| {
            gpui_component::init(cx);
            crate::ui::bind_keys(&Default::default(), cx);
        });
        let conn = agent.connect(cx);
        let other = agent.connect(cx);
        let slot = Rc::new(RefCell::new(None));
        let (_, cx) = cx.add_window_view({
            let slot = slot.clone();
            move |window, cx| {
                let view = cx.new(|cx| NotesView::new(conn, window, cx));
                *slot.borrow_mut() = Some(view.clone());
                Root::new(view, window, cx)
            }
        });
        let view = slot.borrow_mut().take().unwrap();
        wait_until(cx, |cx| view.read(cx).saved.is_some());
        view.update_in(cx, |view, window, cx| {
            view.editor_focus(cx).focus(window, cx)
        });
        cx.run_until_parked();
        (view, other, cx)
    }

    fn text(view: &Entity<NotesView>, cx: &mut VisualTestContext) -> String {
        view.read_with(cx, |view, cx| view.text(cx))
    }

    /// The notes on the agent, read over the other connection.
    fn notes(other: &Entity<AgentConnection>, cx: &mut VisualTestContext) -> NotesContent {
        let task = other.read_with(cx, |conn, _| conn.read_notes(None));
        futures::executor::block_on(task).unwrap().unwrap()
    }

    /// Replaces the notes from the other connection.
    fn write_elsewhere(other: &Entity<AgentConnection>, text: &str, cx: &mut VisualTestContext) {
        let current = notes(other, cx).version;
        let task = other.read_with(cx, |conn, _| conn.write_notes(None, text.into(), current));
        futures::executor::block_on(task).unwrap().unwrap();
    }

    fn save(view: &Entity<NotesView>, cx: &mut VisualTestContext) -> bool {
        let saved = view.update_in(cx, |view, window, cx| view.save(window, cx));
        wait_until(cx, |cx| !view.read(cx).saving);
        futures::executor::block_on(saved)
    }

    fn has_dialog(cx: &mut VisualTestContext) -> bool {
        cx.update(|window, cx| window.has_active_dialog(cx))
    }

    #[gpui::test]
    fn edits_are_saved_with_ctrl_s(cx: &mut TestAppContext) {
        let agent = TestAgent::start();
        let (view, other, cx) = open(&agent, cx);
        assert_eq!(text(&view, cx), "");
        assert!(view.read_with(cx, |view, _| view.max_bytes) > 0);

        cx.simulate_input("plan");
        assert!(view.read_with(cx, |view, _| view.is_dirty()));
        cx.simulate_keystrokes("ctrl-s");
        wait_until(cx, |cx| !view.read(cx).is_dirty());
        assert_eq!(notes(&other, cx).text, "plan");
        // A second save builds on the first.
        cx.simulate_input(" two");
        assert!(save(&view, cx));
        assert_eq!(notes(&other, cx).text, "plan two");
    }

    #[gpui::test]
    fn a_change_elsewhere_shows_up_when_there_are_no_edits(cx: &mut TestAppContext) {
        let agent = TestAgent::start();
        let (view, other, cx) = open(&agent, cx);
        write_elsewhere(&other, "from the agent", cx);
        wait_until(cx, |cx| view.read(cx).text(cx) == "from the agent");
        assert!(!view.read_with(cx, |view, _| view.is_dirty()));
        assert!(cx.debug_bounds("notes-stale").is_none());
        // The view saves over the new text, not the one it first read.
        cx.simulate_input("x");
        assert!(save(&view, cx));
        assert_eq!(notes(&other, cx).text, "xfrom the agent");
    }

    #[gpui::test]
    fn a_change_elsewhere_keeps_unsaved_edits_and_offers_to_overwrite(cx: &mut TestAppContext) {
        let agent = TestAgent::start();
        let (view, other, cx) = open(&agent, cx);
        cx.simulate_input("mine");
        write_elsewhere(&other, "theirs", cx);
        wait_until(cx, |cx| view.read(cx).remote.is_some());
        assert_eq!(text(&view, cx), "mine");
        assert!(cx.debug_bounds("notes-stale").is_some());

        // Saving does not overwrite the other change.
        assert!(!save(&view, cx));
        assert_eq!(notes(&other, cx).text, "theirs");
        assert_eq!(text(&view, cx), "mine");

        // Overwriting does, on purpose.
        view.update_in(cx, |view, window, cx| view.overwrite(window, cx));
        wait_until(cx, |cx| !view.read(cx).saving);
        assert_eq!(notes(&other, cx).text, "mine");
        assert!(!view.read_with(cx, |view, _| view.is_dirty()));
        assert!(cx.debug_bounds("notes-stale").is_none());
    }

    #[gpui::test]
    fn a_failed_save_learns_of_the_change_and_reload_takes_it(cx: &mut TestAppContext) {
        let agent = TestAgent::start();
        let (view, other, cx) = open(&agent, cx);
        cx.simulate_input("mine");
        write_elsewhere(&other, "theirs", cx);
        wait_until(cx, |cx| view.read(cx).remote.is_some());
        // Forget the change, as when the notice of it was missed.
        view.update(cx, |view, _| view.remote = None);

        assert!(!save(&view, cx));
        wait_until(cx, |cx| view.read(cx).remote.is_some());
        assert_eq!(text(&view, cx), "mine");

        // Reloading asks before throwing the edits away.
        view.update_in(cx, |view, window, cx| view.revert_clicked(window, cx));
        assert!(has_dialog(cx));
        assert_eq!(text(&view, cx), "mine");
        cx.update(|window, cx| window.close_dialog(cx));
        view.update_in(cx, |view, window, cx| view.load(true, window, cx));
        wait_until(cx, |cx| view.read(cx).text(cx) == "theirs");
        assert!(!view.read_with(cx, |view, _| view.is_dirty()));
        assert!(view.read_with(cx, |view, _| view.remote.is_none()));
    }

    #[gpui::test]
    fn a_reconnect_reads_the_notes_again(cx: &mut TestAppContext) {
        let agent = TestAgent::start();
        let (view, other, cx) = open(&agent, cx);
        write_elsewhere(&other, "theirs", cx);
        wait_until(cx, |cx| view.read(cx).text(cx) == "theirs");
        // Go back to the text from before, as if the notice never came.
        view.update_in(cx, |view, window, cx| {
            view.editor
                .update(cx, |editor, cx| editor.set_value("", window, cx));
            view.saved = Some(Saved {
                directory: view.saved.as_ref().unwrap().directory.clone(),
                text: String::new(),
                version: FileVersion::default(),
            });
            view.update_dirty(cx);
        });
        assert_eq!(text(&view, cx), "");
        let conn = view.read_with(cx, |view, _| view.connection.clone());
        conn.update(cx, |_, cx| cx.emit(ConnectionEvent::SessionsLoaded));
        wait_until(cx, |cx| view.read(cx).text(cx) == "theirs");
    }

    #[gpui::test]
    fn clearing_empties_the_notes_after_asking(cx: &mut TestAppContext) {
        let agent = TestAgent::start();
        let (view, other, cx) = open(&agent, cx);
        write_elsewhere(&other, "notes", cx);
        wait_until(cx, |cx| view.read(cx).text(cx) == "notes");

        view.update_in(cx, |view, window, cx| view.clear_clicked(window, cx));
        assert!(has_dialog(cx));
        assert_eq!(notes(&other, cx).text, "notes");
        cx.update(|window, cx| window.close_dialog(cx));
        view.update_in(cx, |view, window, cx| view.clear(window, cx));
        wait_until(cx, |cx| !view.read(cx).saving);
        assert_eq!(notes(&other, cx).text, "");
        assert_eq!(text(&view, cx), "");
        assert!(!view.read_with(cx, |view, _| view.is_dirty()));
    }

    #[gpui::test]
    fn notes_over_the_limit_are_not_sent(cx: &mut TestAppContext) {
        let agent = TestAgent::start();
        let (view, other, cx) = open(&agent, cx);
        let max = view.read_with(cx, |view, _| view.max_bytes) as usize;
        let set = |len: usize, cx: &mut VisualTestContext| {
            view.update_in(cx, |view, window, cx| {
                view.editor.update(cx, |editor, cx| {
                    editor.set_value("x".repeat(len), window, cx)
                });
                view.update_dirty(cx);
            });
        };
        set(max + 1, cx);
        assert!(view.read_with(cx, |view, _| view.is_dirty()));
        assert!(!save(&view, cx));
        assert_eq!(notes(&other, cx).text, "");
        // Exactly at the limit is fine.
        set(max, cx);
        assert!(save(&view, cx));
        assert_eq!(notes(&other, cx).text.len(), max);
    }

    #[gpui::test]
    fn the_view_follows_the_directory_of_the_focused_session(cx: &mut TestAppContext) {
        let agent = TestAgent::start();
        std::fs::create_dir(agent.workspace.join("app")).unwrap();
        let (view, other, cx) = open(&agent, cx);
        write_elsewhere(&other, "root notes", cx);
        wait_until(cx, |cx| view.read(cx).text(cx) == "root notes");
        let current = other.read_with(cx, |conn, _| conn.read_notes(Some("app".into())));
        let current = futures::executor::block_on(current).unwrap().unwrap();
        let write = other.read_with(cx, |conn, _| {
            conn.write_notes(Some("app".into()), "app notes".into(), current.version)
        });
        futures::executor::block_on(write).unwrap().unwrap();

        let conn = view.read_with(cx, |view, _| view.connection.clone());
        let create = conn.read_with(cx, |conn, _| {
            conn.create_session(crate::state::SessionStart {
                directory: Some("app".into()),
                ..Default::default()
            })
        });
        let info = futures::executor::block_on(create).unwrap().unwrap();
        assert!(info.directory.ends_with("/app"), "{}", info.directory);
        conn.update(cx, |conn, cx| {
            conn.update_session_info(info.clone(), cx);
            conn.focus_session(Some(info.id.clone()), cx);
        });
        wait_until(cx, |cx| view.read(cx).text(cx) == "app notes");

        cx.simulate_input("more ");
        assert!(save(&view, cx));
        assert_eq!(current.directory, info.directory);
        let app = other.read_with(cx, |conn, _| conn.read_notes(Some("app".into())));
        assert_eq!(
            futures::executor::block_on(app).unwrap().unwrap().text,
            "more app notes"
        );
        assert_eq!(notes(&other, cx).text, "root notes");

        cx.simulate_input("unsaved ");
        conn.update(cx, |conn, cx| conn.focus_session(None, cx));
        cx.run_until_parked();
        assert_eq!(text(&view, cx), "more unsaved app notes");
        view.update_in(cx, |view, window, cx| view.load(true, window, cx));
        wait_until(cx, |cx| view.read(cx).text(cx) == "root notes");
    }
}
