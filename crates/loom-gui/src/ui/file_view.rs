use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use gpui::{
    App, AppContext, AsyncWindowContext, Context, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, Image, ImageCacheError, ImageSource, InteractiveElement, IntoElement,
    ParentElement, Render, RenderImage, Resource, SharedUri, Styled, Subscription, Task,
    WeakEntity, Window, div, prelude::FluentBuilder,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Editor, EditorState, InputEvent};
use gpui_component::text::TextViewState;
use gpui_component::{
    ActiveTheme, Disableable, Icon, IconName, Selectable, Sizable, h_flex, v_flex,
};
use loom_client::proto::{ErrorCode, FileContent, FileVersion};
use loom_view_model::tool_details::language;

use crate::state::AgentConnection;
use crate::ui::markdown::{self, Target};
use crate::ui::media_view::{MAX_MEDIA_BYTES, MediaKind, MediaView, media_kind};
use crate::ui::mermaid::Diagrams;
use crate::ui::messages::markdown_view;
use crate::ui::workspace::{Save, ToggleLineWrap, ToggleMarkdownPreview};
use crate::ui::{dialogs, download, notify};

pub(crate) const CONTEXT: &str = "FileView";

pub enum FileViewEvent {
    OpenFile(String),
}

type ImageResult = Result<Arc<RenderImage>, ImageCacheError>;

enum Status {
    Loading,
    Loaded {
        size: u64,
        truncated: bool,
        /// Why the file cannot be edited, if it cannot.
        readonly: Option<&'static str>,
    },
    Binary {
        size: u64,
    },
    /// An image or a PDF file, shown by `FileView::media`.
    Media {
        size: u64,
    },
    Failed(String),
}

/// What the file holds on the agent, as far as this view knows: the text
/// it last read or saved, and the version that text has.
struct Saved {
    text: String,
    version: FileVersion,
}

pub struct FileView {
    connection: Entity<AgentConnection>,
    relative: String,
    path: PathBuf,
    editor: Entity<EditorState>,
    status: Status,
    /// What the file holds when it is an image or a PDF file, which are
    /// shown instead of text.
    kind: Option<MediaKind>,
    media: Option<Entity<MediaView>>,
    markdown: Option<Entity<TextViewState>>,
    rendered: bool,
    images: HashMap<String, Option<ImageResult>>,
    /// Set only while the file can be edited.
    saved: Option<Saved>,
    /// Whether the editor's text differs from `saved`.
    dirty: bool,
    loading: bool,
    saving: bool,
    wrap: bool,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

/// Why a file that was read cannot be edited and saved back, if it cannot.
fn readonly_reason(content: &FileContent) -> Option<&'static str> {
    if content.truncated {
        Some("read-only, too large to edit")
    } else if !content.valid_utf8 {
        Some("read-only, not UTF-8")
    } else {
        None
    }
}

pub(crate) fn human_size(size: u64) -> String {
    match size {
        0..1024 => format!("{size} B"),
        1024..1_048_576 => format!("{:.1} KB", size as f64 / 1024.),
        1_048_576..1_073_741_824 => format!("{:.1} MB", size as f64 / 1_048_576.),
        _ => format!("{:.1} GB", size as f64 / 1_073_741_824.),
    }
}

/// The header button that turns line wrapping on and off, shared with the
/// diff view.
pub(crate) fn wrap_button(id: &'static str, wrap: bool) -> Button {
    Button::new(id)
        .ghost()
        .xsmall()
        .icon(Icon::new(gpui_kit_assets::IconName::TextWrap))
        .selected(wrap)
        .toggled(wrap)
        .tooltip_with_action(
            if wrap {
                "Stop wrapping lines"
            } else {
                "Wrap lines"
            },
            &ToggleLineWrap,
            None,
        )
}

fn image_source(view: &WeakEntity<FileView>, file: &str, uri: &SharedUri) -> ImageSource {
    if let Some(image) = markdown::data_image(uri) {
        return image;
    }
    match markdown::target(file, uri) {
        Some(Target::Url(url)) => ImageSource::Resource(Resource::Uri(url.into())),
        Some(Target::File(path)) => {
            let view = view.clone();
            ImageSource::Custom(Arc::new(move |_, cx| {
                view.upgrade()?
                    .update(cx, |view, cx| view.markdown_image(&path, cx))
            }))
        }
        None => {
            let error = ImageCacheError::Asset(format!("cannot show the image {uri}").into());
            ImageSource::Custom(Arc::new(move |_, _| Some(Err(error.clone()))))
        }
    }
}

impl FileView {
    pub fn new(
        connection: Entity<AgentConnection>,
        relative: String,
        wrap: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let path = connection.read(cx).info.workspace.join(&relative);
        let language = language(&relative);
        let relative_for_kind = relative.clone();
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language(language)
                .line_number(true)
                .searchable(true)
                .soft_wrap(wrap)
        });
        let diagrams = Diagrams::shared(cx);
        let subscriptions = vec![
            cx.subscribe(&editor, |this: &mut Self, _, event, cx| {
                if let InputEvent::Change = event {
                    this.update_dirty(cx);
                }
            }),
            cx.observe(&diagrams, |this, _, cx| {
                if let Some(state) = &this.markdown {
                    state.update(cx, |state, cx| state.invalidate_inline_layout(cx));
                }
                cx.notify();
            }),
        ];
        let markdown = markdown::is_markdown(&relative)
            .then(|| cx.new(|cx| TextViewState::markdown("", cx).selectable(true)));
        let rendered = markdown.is_some();
        let mut this = Self {
            connection,
            relative,
            path,
            editor,
            status: Status::Loading,
            kind: media_kind(&relative_for_kind),
            media: None,
            markdown,
            rendered,
            images: HashMap::new(),
            saved: None,
            dirty: false,
            loading: false,
            saving: false,
            wrap,
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        };
        this.load(false, window, cx);
        this
    }

    /// Whether the editor has changes that are not saved.
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Whether the file was read whole, as text that can be saved back.
    pub fn is_editable(&self) -> bool {
        self.saved.is_some()
    }

    pub fn is_saving(&self) -> bool {
        self.saving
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

    pub fn path(&self) -> &PathBuf {
        &self.path
    }

    pub fn relative(&self) -> &str {
        &self.relative
    }

    pub fn title(&self) -> String {
        self.relative
            .rsplit('/')
            .next()
            .unwrap_or(&self.relative)
            .to_string()
    }

    pub fn content_focus(&self, cx: &App) -> FocusHandle {
        match &self.markdown {
            Some(state) if self.rendered => state.read(cx).focus_handle().clone(),
            _ => self.editor.read(cx).focus_handle(cx),
        }
    }

    pub fn is_rendered(&self) -> bool {
        self.rendered && self.markdown.is_some()
    }

    pub fn toggle_wrap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.wrap = !self.wrap;
        let wrap = self.wrap;
        self.editor
            .update(cx, |editor, cx| editor.set_soft_wrap(wrap, window, cx));
        cx.notify();
    }

    pub fn toggle_rendered(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.markdown.is_none() {
            return;
        }
        let focused = self.focus.contains_focused(window, cx);
        self.rendered = !self.rendered;
        self.sync_markdown(cx);
        if focused {
            self.content_focus(cx).focus(window, cx);
        }
        cx.notify();
    }

    fn sync_markdown(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.markdown.clone().filter(|_| self.rendered) else {
            return;
        };
        let text = self.editor.read(cx).value();
        state.update(cx, |state, cx| state.set_text(&text, cx));
    }

    fn link_clicked(&mut self, url: &str, cx: &mut Context<Self>) {
        match markdown::target(&self.relative, url) {
            Some(Target::Url(url)) => cx.open_url(&url),
            Some(Target::File(path)) => cx.emit(FileViewEvent::OpenFile(path)),
            None => {}
        }
    }

    fn markdown_image(&mut self, path: &str, cx: &mut Context<Self>) -> Option<ImageResult> {
        if let Some(image) = self.images.get(path) {
            return image.clone();
        }
        let Some(format) = markdown::image_format(path) else {
            let error: ImageResult = Err(ImageCacheError::Asset(
                format!("{path} is not an image").into(),
            ));
            self.images.insert(path.to_string(), Some(error.clone()));
            return Some(error);
        };
        self.images.insert(path.to_string(), None);
        let task = self
            .connection
            .read(cx)
            .read_file_bytes(path.to_string(), MAX_MEDIA_BYTES);
        let svg = cx.svg_renderer();
        let path = path.to_string();
        cx.spawn(async move |this, cx| {
            let Some(result) = task.await else { return };
            let image = cx
                .background_spawn(async move {
                    let bytes = result.map_err(|err| anyhow::anyhow!("{err}"))?;
                    Ok(Image::from_bytes(format, bytes).to_image_data(svg)?)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.images.insert(path, Some(image));
                if let Some(state) = &this.markdown {
                    state.update(cx, |state, cx| state.invalidate_inline_layout(cx));
                }
                cx.notify();
            });
        })
        .detach();
        None
    }

    /// Reads the file again. Unsaved changes in the editor stay.
    pub fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.load(false, window, cx);
    }

    /// The reload button: asks before throwing away unsaved changes.
    fn reload_clicked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.images.clear();
        if !self.dirty {
            self.load(false, window, cx);
            return;
        }
        let this = cx.entity().downgrade();
        dialogs::confirm(
            "Discard your changes?",
            format!(
                "Reloading {} from disk throws away the changes you have not saved.",
                self.relative
            ),
            "Discard and reload",
            move |window, cx| {
                let _ = this.update(cx, |this, cx| this.load(true, window, cx));
            },
            window,
            cx,
        );
    }

    /// Reads the file. The text replaces the editor's only when the editor
    /// has no unsaved changes by the time it arrives, or when `discard` says
    /// to throw them away.
    fn load(&mut self, discard: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        self.loading = true;
        if let Some(kind) = self.kind {
            self.load_media(kind, window, cx);
            return;
        }
        let task = self.connection.read(cx).read_file(self.relative.clone());
        cx.spawn_in(window, async move |this, cx: &mut AsyncWindowContext| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.loading = false;
                match result {
                    Some(Ok(_)) if this.dirty && !discard => {}
                    Some(Ok(content)) => this.loaded(content, window, cx),
                    Some(Err(err)) => {
                        this.status = Status::Failed(err.to_string());
                        this.saved = None;
                        this.dirty = false;
                    }
                    None => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Reads an image or a PDF file whole and shows it.
    fn load_media(&mut self, kind: MediaKind, window: &mut Window, cx: &mut Context<Self>) {
        let task = self
            .connection
            .read(cx)
            .read_file_bytes(self.relative.clone(), MAX_MEDIA_BYTES);
        cx.spawn_in(window, async move |this, cx: &mut AsyncWindowContext| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.loading = false;
                match result {
                    Some(Ok(bytes)) => {
                        this.status = Status::Media {
                            size: bytes.len() as u64,
                        };
                        this.media = Some(cx.new(|cx| MediaView::new(kind, bytes, window, cx)));
                    }
                    Some(Err(err)) => {
                        this.status = Status::Failed(err.to_string());
                        this.media = None;
                    }
                    None => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The image or PDF file shown, once it was read.
    pub fn media(&self) -> Option<&Entity<MediaView>> {
        self.media.as_ref()
    }

    fn loaded(&mut self, content: FileContent, window: &mut Window, cx: &mut Context<Self>) {
        if content.binary {
            self.status = Status::Binary { size: content.size };
            self.saved = None;
            self.dirty = false;
            return;
        }
        let readonly = readonly_reason(&content);
        if *self.editor.read(cx).text() != content.text.as_str() {
            // Keeps the undo history when the file did not change.
            self.editor.update(cx, |editor, cx| {
                editor.set_value(content.text.clone(), window, cx)
            });
        }
        self.status = Status::Loaded {
            size: content.size,
            truncated: content.truncated,
            readonly,
        };
        self.saved = readonly.is_none().then_some(Saved {
            text: content.text,
            version: content.version,
        });
        self.dirty = false;
        self.sync_markdown(cx);
    }

    /// Saves the editor's text to the file. The task says whether the file
    /// holds the text now. A file that changed on disk since it was read is
    /// not overwritten; the edits stay in the editor.
    pub fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Task<bool> {
        let Some(saved) = &self.saved else {
            return Task::ready(false);
        };
        if !self.dirty {
            return Task::ready(true);
        }
        if self.saving {
            return Task::ready(false);
        }
        self.saving = true;
        cx.notify();
        let text = self.editor.read(cx).value().to_string();
        let task =
            self.connection
                .read(cx)
                .write_file(self.relative.clone(), text.clone(), saved.version);
        cx.spawn_in(window, async move |this, cx: &mut AsyncWindowContext| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| {
                this.saving = false;
                cx.notify();
                match result {
                    Some(Ok(version)) => {
                        if let Status::Loaded { size, .. } = &mut this.status {
                            *size = text.len() as u64;
                        }
                        this.saved = Some(Saved { text, version });
                        this.update_dirty(cx);
                        this.connection
                            .update(cx, |conn, cx| conn.refresh_changes(cx));
                        true
                    }
                    Some(Err(err)) => {
                        let message = match err.api() {
                            Some(api) if api.code == ErrorCode::Conflict => format!(
                                "{} was not saved: it changed on disk after it was opened. \
                                 Copy your changes somewhere, then reload the file.",
                                this.relative
                            ),
                            _ => format!("Could not save {}: {err}", this.relative),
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
}

impl EventEmitter<FileViewEvent> for FileView {}

impl Focusable for FileView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for FileView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let detail = match &self.status {
            Status::Loading => "loading…".to_string(),
            Status::Loaded {
                size,
                truncated,
                readonly,
            } => {
                let mut detail = human_size(*size);
                if *truncated {
                    detail.push_str(" · showing the first 2 MB");
                }
                if let Some(reason) = readonly {
                    detail.push_str(" · ");
                    detail.push_str(reason);
                }
                if self.saving {
                    detail.push_str(" · saving…");
                }
                detail
            }
            Status::Binary { size } => format!("{} · binary", human_size(*size)),
            Status::Media { size } => match self.kind {
                Some(kind) => format!("{} · {}", human_size(*size), kind.name()),
                None => human_size(*size),
            },
            Status::Failed(_) => "error".to_string(),
        };
        let message = match &self.status {
            Status::Binary { .. } => Some("This is a binary file and cannot be shown.".to_string()),
            Status::Failed(err) => Some(format!("Could not read the file: {err}")),
            _ => None,
        };
        let editable = self.saved.is_some();
        let rendered = self.is_rendered();
        v_flex()
            .size_full()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(
                cx.listener(|this, _: &ToggleLineWrap, window, cx| this.toggle_wrap(window, cx)),
            )
            .on_action(cx.listener(|this, _: &Save, window, cx| this.save_clicked(window, cx)))
            .on_action(cx.listener(|this, _: &ToggleMarkdownPreview, window, cx| {
                this.toggle_rendered(window, cx)
            }))
            .child(
                h_flex()
                    .w_full()
                    .px_3()
                    .py_1()
                    .gap_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(
                                div()
                                    .id("file-title")
                                    .debug_selector(|| "file-title".into())
                                    .min_w_0()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(self.relative.clone()),
                            )
                            .when(self.dirty, |el| {
                                el.child(
                                    div()
                                        .id("file-unsaved")
                                        .debug_selector(|| "file-unsaved".into())
                                        .flex_none()
                                        .text_color(theme.muted_foreground)
                                        .child("●"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(detail),
                    )
                    .when(self.markdown.is_some(), |el| {
                        el.child(
                            Button::new("file-rendered")
                                .debug_selector(|| "file-rendered".into())
                                .ghost()
                                .xsmall()
                                .icon(Icon::new(gpui_kit_assets::IconName::BookOpen))
                                .selected(rendered)
                                .toggled(rendered)
                                .tooltip_with_action(
                                    if rendered {
                                        "Show the Markdown source"
                                    } else {
                                        "Show rendered Markdown"
                                    },
                                    &ToggleMarkdownPreview,
                                    Some(CONTEXT),
                                )
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.toggle_rendered(window, cx)
                                })),
                        )
                    })
                    .when(self.kind.is_none() && !rendered, |el| {
                        el.child(
                            wrap_button("file-wrap", self.wrap)
                                .debug_selector(|| "file-wrap".into())
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.toggle_wrap(window, cx)),
                                ),
                        )
                    })
                    .when(editable, |el| {
                        el.child(
                            Button::new("save-file")
                                .ghost()
                                .xsmall()
                                .icon(Icon::new(gpui_kit_assets::IconName::Save))
                                .disabled(!self.dirty || self.saving)
                                .tooltip_with_action("Save", &Save, Some(CONTEXT))
                                .on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.save_clicked(window, cx)
                                    }),
                                ),
                        )
                    })
                    .child(
                        Button::new("download-file")
                            .ghost()
                            .xsmall()
                            .icon(Icon::new(gpui_kit_assets::IconName::Download))
                            .tooltip("Download…")
                            .on_click(cx.listener(|this, _, window, cx| {
                                download::prompt(
                                    this.connection.clone(),
                                    this.relative.clone(),
                                    window,
                                    cx,
                                )
                            })),
                    )
                    .child(
                        Button::new("reload-file")
                            .ghost()
                            .xsmall()
                            .icon(Icon::new(IconName::RefreshCw))
                            .tooltip("Reload from disk")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.reload_clicked(window, cx)),
                            ),
                    ),
            )
            .when_some(message, |el, message| {
                el.child(
                    div()
                        .p_4()
                        .text_color(theme.muted_foreground)
                        .child(message),
                )
            })
            .when_some(
                self.media
                    .clone()
                    .filter(|_| matches!(self.status, Status::Media { .. })),
                |el, media| el.child(div().flex_1().min_h_0().child(media)),
            )
            .when(
                matches!(self.status, Status::Loaded { .. }) && !rendered,
                |el| {
                    el.child(
                        div().flex_1().min_h_0().child(
                            Editor::new(&self.editor)
                                .readonly(!editable)
                                .bordered(false)
                                .appearance(false)
                                .h_full()
                                .small(),
                        ),
                    )
                },
            )
            .when_some(
                self.markdown
                    .clone()
                    .filter(|_| rendered && matches!(self.status, Status::Loaded { .. })),
                |el, state| {
                    let view = cx.entity().downgrade();
                    let file = self.relative.clone();
                    el.child(
                        div()
                            .id("file-markdown")
                            .debug_selector(|| "file-markdown".into())
                            .flex_1()
                            .min_h_0()
                            .child(
                                markdown_view(&state)
                                    .scrollable(true)
                                    .px_6()
                                    .py_3()
                                    .on_link_click({
                                        let view = view.clone();
                                        move |url, _, _, cx| {
                                            let _ = view
                                                .update(cx, |view, cx| view.link_clicked(url, cx));
                                        }
                                    })
                                    .image_source(move |uri| image_source(&view, &file, uri)),
                            ),
                    )
                },
            )
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::os::unix::fs::PermissionsExt;
    use std::rc::Rc;

    use gpui::{TestAppContext, VisualTestContext};
    use gpui_component::{Root, WindowExt};

    use super::*;
    use crate::test_agent::{TestAgent, wait_until};

    fn open<'a>(
        agent: &TestAgent,
        path: &str,
        cx: &'a mut TestAppContext,
    ) -> (Entity<FileView>, &'a mut VisualTestContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            crate::ui::bind_keys(&Default::default(), cx);
        });
        let conn = agent.connect(cx);
        let slot = Rc::new(RefCell::new(None));
        let (_, cx) = cx.add_window_view({
            let (slot, path) = (slot.clone(), path.to_string());
            move |window, cx| {
                let view = cx.new(|cx| FileView::new(conn, path, false, window, cx));
                *slot.borrow_mut() = Some(view.clone());
                Root::new(view, window, cx)
            }
        });
        let view = slot.borrow_mut().take().unwrap();
        wait_until(cx, |cx| !matches!(view.read(cx).status, Status::Loading));
        view.update_in(cx, |view, window, cx| {
            view.content_focus(cx).focus(window, cx)
        });
        cx.run_until_parked();
        (view, cx)
    }

    fn text(view: &Entity<FileView>, cx: &mut VisualTestContext) -> String {
        view.read_with(cx, |view, cx| view.editor.read(cx).value().to_string())
    }

    fn dirty(view: &Entity<FileView>, cx: &mut VisualTestContext) -> bool {
        view.read_with(cx, |view, _| view.is_dirty())
    }

    #[gpui::test]
    fn edits_are_saved_with_ctrl_s_and_undo_tracks_the_saved_text(cx: &mut TestAppContext) {
        let agent = TestAgent::start();
        agent.write("run.sh", "one\r\ntwo\r\n");
        let file = agent.workspace.join("run.sh");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o750)).unwrap();
        let (view, cx) = open(&agent, "run.sh", cx);
        assert_eq!(text(&view, cx), "one\r\ntwo\r\n");
        assert!(!dirty(&view, cx));
        assert!(cx.debug_bounds("file-unsaved").is_none());

        cx.simulate_input("x");
        assert!(dirty(&view, cx));
        assert!(cx.debug_bounds("file-unsaved").is_some());
        // Undoing back to the saved text is not a change.
        cx.simulate_keystrokes("ctrl-z");
        assert_eq!(text(&view, cx), "one\r\ntwo\r\n");
        assert!(!dirty(&view, cx));
        assert!(cx.debug_bounds("file-unsaved").is_none());
        cx.simulate_keystrokes("ctrl-y");
        assert!(dirty(&view, cx));

        cx.simulate_keystrokes("ctrl-s");
        wait_until(cx, |cx| !view.read(cx).is_dirty());
        assert_eq!(agent.read("run.sh"), b"xone\r\ntwo\r\n");
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o750);
        assert!(cx.debug_bounds("file-unsaved").is_none());

        // Saving keeps the undo history, and so does reloading a file that
        // did not change. The next save builds on this one.
        view.update_in(cx, |view, window, cx| view.reload(window, cx));
        wait_until(cx, |cx| !view.read(cx).loading);
        cx.simulate_keystrokes("ctrl-z");
        assert_eq!(text(&view, cx), "one\r\ntwo\r\n");
        assert!(dirty(&view, cx));
        cx.simulate_keystrokes("ctrl-s");
        wait_until(cx, |cx| !view.read(cx).is_dirty());
        assert_eq!(agent.read("run.sh"), b"one\r\ntwo\r\n");
    }

    #[gpui::test]
    fn the_unsaved_marker_sits_after_the_name_without_growing_the_header(cx: &mut TestAppContext) {
        let agent = TestAgent::start();
        agent.write("a.txt", "one\n");
        let (_view, cx) = open(&agent, "a.txt", cx);
        let before = cx.debug_bounds("file-title").unwrap();
        cx.simulate_input("x");
        let title = cx.debug_bounds("file-title").unwrap();
        let dot = cx.debug_bounds("file-unsaved").unwrap();
        assert_eq!(title, before, "the name stays where it was");
        assert!(dot.left() >= title.right(), "{dot:?} after {title:?}");
        assert!(
            dot.top() < title.bottom() && dot.bottom() > title.top(),
            "{dot:?} on the same line as {title:?}"
        );
    }

    #[gpui::test]
    fn a_file_changed_on_disk_is_not_overwritten(cx: &mut TestAppContext) {
        let agent = TestAgent::start();
        agent.write("a.txt", "mine\n");
        let (view, cx) = open(&agent, "a.txt", cx);
        cx.simulate_input("edit ");
        agent.write("a.txt", "theirs\n");

        let saved = view.update_in(cx, |view, window, cx| view.save(window, cx));
        wait_until(cx, |cx| !view.read(cx).saving);
        assert!(!futures::executor::block_on(saved));
        assert_eq!(agent.read("a.txt"), b"theirs\n");
        assert_eq!(text(&view, cx), "edit mine\n");
        assert!(dirty(&view, cx));
    }

    #[gpui::test]
    fn reloading_keeps_unsaved_changes_unless_told_to_discard_them(cx: &mut TestAppContext) {
        let agent = TestAgent::start();
        agent.write("a.txt", "one\n");
        let (view, cx) = open(&agent, "a.txt", cx);
        cx.simulate_input("x");
        agent.write("a.txt", "two\n");

        // Opening the file again reloads it, which must not wipe the edits.
        view.update_in(cx, |view, window, cx| view.reload(window, cx));
        wait_until(cx, |cx| !view.read(cx).loading);
        assert_eq!(text(&view, cx), "xone\n");
        assert!(dirty(&view, cx));
        // Nor does a read that was under way when the editing started.
        view.update_in(cx, |view, window, cx| view.load(false, window, cx));
        wait_until(cx, |cx| !view.read(cx).loading);
        assert_eq!(text(&view, cx), "xone\n");

        // The reload button asks first.
        view.update_in(cx, |view, window, cx| view.reload_clicked(window, cx));
        assert!(cx.update(|window, cx| window.has_active_dialog(cx)));
        assert_eq!(text(&view, cx), "xone\n");
        view.update_in(cx, |view, window, cx| view.load(true, window, cx));
        wait_until(cx, |cx| !view.read(cx).loading);
        assert_eq!(text(&view, cx), "two\n");
        assert!(!dirty(&view, cx));
    }

    #[gpui::test]
    fn text_that_cannot_be_saved_back_is_read_only(cx: &mut TestAppContext) {
        let agent = TestAgent::start();
        agent.write("latin1.txt", b"caf\xe9\n");
        let (view, cx) = open(&agent, "latin1.txt", cx);
        let before = text(&view, cx);
        cx.simulate_input("x");
        cx.simulate_keystrokes("ctrl-s");
        cx.run_until_parked();
        assert_eq!(text(&view, cx), before);
        assert!(!dirty(&view, cx));
        assert_eq!(agent.read("latin1.txt"), b"caf\xe9\n");
        view.read_with(cx, |view, _| {
            assert!(matches!(
                view.status,
                Status::Loaded {
                    readonly: Some("read-only, not UTF-8"),
                    ..
                }
            ));
        });
    }

    /// A PDF file of `pages` pages of 200 by 100 points.
    fn pdf(pages: usize) -> Vec<u8> {
        let kids: Vec<String> = (0..pages).map(|i| format!("{} 0 R", i + 3)).collect();
        let mut objects = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            format!(
                "<< /Type /Pages /Kids [{}] /Count {pages} >>",
                kids.join(" ")
            ),
        ];
        objects.extend(
            (0..pages).map(|_| "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] >>".into()),
        );
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (i, object) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.extend(format!("{} 0 obj\n{object}\nendobj\n", i + 1).bytes());
        }
        let xref = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
        for offset in offsets {
            out.extend(format!("{offset:010} 00000 n \n").bytes());
        }
        out.extend(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                objects.len() + 1
            )
            .bytes(),
        );
        out
    }

    fn media(view: &Entity<FileView>, cx: &mut VisualTestContext) -> Entity<MediaView> {
        wait_until(cx, |cx| {
            view.read(cx)
                .media()
                .is_some_and(|media| media.read(cx).is_ready())
        });
        view.read_with(cx, |view, _| view.media().unwrap().clone())
    }

    #[gpui::test]
    fn images_are_shown_instead_of_text(cx: &mut TestAppContext) {
        let agent = TestAgent::start();
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(30, 20)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        agent.write("shot.png", png.into_inner());
        let (view, cx) = open(&agent, "shot.png", cx);
        let media = media(&view, cx);
        assert!(media.read_with(cx, |media, _| media.error().is_none()));
        assert!(!view.read_with(cx, |view, _| view.is_editable()));
        assert!(cx.debug_bounds("media-body").is_some());
        assert!(cx.debug_bounds("media-zoom").is_some());
    }

    #[gpui::test]
    fn fitted_images_fill_the_view_whatever_their_shape(cx: &mut TestAppContext) {
        use gpui::px;

        let agent = TestAgent::start();
        for (name, width, height) in [
            ("tall.png", 1000, 3000),
            ("wide.png", 3000, 300),
            ("small.png", 30, 20),
        ] {
            let mut png = std::io::Cursor::new(Vec::new());
            image::RgbaImage::new(width, height)
                .write_to(&mut png, image::ImageFormat::Png)
                .unwrap();
            agent.write(name, png.into_inner());
            let (view, cx) = open(&agent, name, cx);
            media(&view, cx);
            cx.run_until_parked();
            for (width, height) in [(1200., 700.), (500., 900.)] {
                cx.simulate_resize(gpui::size(px(width), px(height)));
                cx.run_until_parked();
                let body = cx.debug_bounds("media-body").unwrap();
                let image = cx.debug_bounds("media-image").unwrap();
                assert_eq!(image, body.inset(px(8.)), "{name} in {width} × {height}");
            }
        }
    }

    #[gpui::test]
    fn files_that_only_look_like_images_say_so(cx: &mut TestAppContext) {
        let agent = TestAgent::start();
        agent.write("broken.png", "not an image");
        let (view, cx) = open(&agent, "broken.png", cx);
        let media = media(&view, cx);
        assert!(media.read_with(cx, |media, _| media.error().is_some()));
    }

    #[gpui::test]
    fn pdf_pages_are_rendered_as_they_are_shown(cx: &mut TestAppContext) {
        let agent = TestAgent::start();
        agent.write("doc.pdf", pdf(3));
        let (view, cx) = open(&agent, "doc.pdf", cx);
        let media = media(&view, cx);
        assert_eq!(media.read_with(cx, |media, _| media.page_count()), Some(3));
        wait_until(cx, |cx| media.read(cx).rendered_pages().contains(&0));
        assert!(media.read_with(cx, |media, _| media.error().is_none()));
    }

    #[gpui::test]
    fn broken_pdf_files_say_why_they_are_not_shown(cx: &mut TestAppContext) {
        let agent = TestAgent::start();
        agent.write("doc.pdf", "%PDF-1.4 garbage");
        let (view, cx) = open(&agent, "doc.pdf", cx);
        let media = media(&view, cx);
        let error = media.read_with(cx, |media, _| media.error().map(str::to_string));
        assert!(error.is_some_and(|error| error.contains("PDF")));
    }

    fn rendered_text(view: &Entity<FileView>, cx: &App) -> String {
        let state = view.read(cx).markdown.as_ref().unwrap().read(cx);
        state.rendered_text().as_str().to_string()
    }

    fn editor_focused(view: &Entity<FileView>, cx: &mut VisualTestContext) -> bool {
        cx.update(|window, cx| {
            let editor = view.read(cx).editor.read(cx).focus_handle(cx);
            editor.is_focused(window)
        })
    }

    #[gpui::test]
    fn markdown_files_show_rendered_and_switch_to_the_source(cx: &mut TestAppContext) {
        let agent = TestAgent::start();
        agent.write("doc/README.md", "# Title\n\nSome *text*.\n");
        let (view, cx) = open(&agent, "doc/README.md", cx);
        assert!(view.read_with(cx, |view, _| view.is_rendered()));
        wait_until(cx, |cx| rendered_text(&view, cx).contains("Some text."));
        assert!(cx.debug_bounds("file-markdown").is_some());
        assert!(cx.debug_bounds("file-rendered").is_some());
        assert!(cx.debug_bounds("file-wrap").is_none());
        assert!(!editor_focused(&view, cx));
        assert!(cx.update(|window, cx| view.read(cx).content_focus(cx).is_focused(window)));

        cx.simulate_keystrokes("ctrl-shift-v");
        assert!(!view.read_with(cx, |view, _| view.is_rendered()));
        assert!(cx.debug_bounds("file-markdown").is_none());
        assert!(cx.debug_bounds("file-wrap").is_some());
        assert!(editor_focused(&view, cx));
        cx.simulate_input("More ");
        assert!(dirty(&view, cx));

        cx.simulate_keystrokes("ctrl-shift-v");
        assert!(view.read_with(cx, |view, _| view.is_rendered()));
        wait_until(cx, |cx| {
            rendered_text(&view, cx).starts_with("More # Title")
        });
        cx.simulate_keystrokes("ctrl-s");
        wait_until(cx, |cx| !view.read(cx).is_dirty());
        assert_eq!(
            agent.read("doc/README.md"),
            b"More # Title\n\nSome *text*.\n"
        );
    }

    #[gpui::test]
    fn other_files_have_no_rendered_view(cx: &mut TestAppContext) {
        let agent = TestAgent::start();
        agent.write("a.txt", "# not a title\n");
        let (view, cx) = open(&agent, "a.txt", cx);
        assert!(!view.read_with(cx, |view, _| view.is_rendered()));
        assert!(cx.debug_bounds("file-rendered").is_none());
        cx.simulate_keystrokes("ctrl-shift-v");
        assert!(!view.read_with(cx, |view, _| view.is_rendered()));
        assert!(editor_focused(&view, cx));
    }

    #[gpui::test]
    fn links_to_workspace_files_ask_to_open_them(cx: &mut TestAppContext) {
        let agent = TestAgent::start();
        agent.write("doc/a.md", "[b](../b.md)\n");
        let (view, cx) = open(&agent, "doc/a.md", cx);
        let opened = Rc::new(RefCell::new(Vec::new()));
        let _subscription = cx.update({
            let opened = opened.clone();
            |_, cx| {
                cx.subscribe(&view, move |_, event: &FileViewEvent, _| match event {
                    FileViewEvent::OpenFile(path) => opened.borrow_mut().push(path.clone()),
                })
            }
        });
        view.update(cx, |view, cx| {
            view.link_clicked("../b.md#top", cx);
            view.link_clicked("#top", cx);
            view.link_clicked("../../outside.md", cx);
        });
        assert_eq!(*opened.borrow(), ["b.md"]);
    }

    #[gpui::test]
    fn images_of_the_workspace_are_read_for_the_rendered_view(cx: &mut TestAppContext) {
        let agent = TestAgent::start();
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(30, 20)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        agent.write("img/shot.png", png.into_inner());
        agent.write("doc/a.md", "![shot](../img/shot.png)\n");
        let (view, cx) = open(&agent, "doc/a.md", cx);
        let image = |path: &'static str, cx: &mut VisualTestContext| {
            view.update(cx, |view, cx| view.markdown_image(path, cx))
        };
        let read = |path: &'static str, cx: &mut VisualTestContext| {
            image(path, cx);
            wait_until(cx, |cx| {
                view.read(cx)
                    .images
                    .get(path)
                    .is_some_and(|image| image.is_some())
            });
            image(path, cx).unwrap()
        };
        let shot = read("img/shot.png", cx).unwrap();
        assert_eq!(shot.size(0).width.0, 30);
        assert!(read("doc/a.md", cx).is_err());
        assert!(read("img/missing.png", cx).is_err());
    }

    #[gpui::test]
    fn mermaid_blocks_are_drawn_as_diagrams(cx: &mut TestAppContext) {
        let agent = TestAgent::start();
        agent.write(
            "a.md",
            "```mermaid\nflowchart LR\n  A --> B\n```\n\n```rust\nfn main() {}\n```\n",
        );
        let (_view, cx) = open(&agent, "a.md", cx);
        wait_until(cx, |cx| !crate::ui::mermaid::is_drawing(cx));
        cx.run_until_parked();
        let diagram = cx.debug_bounds("mermaid-diagram").expect("no diagram");
        assert!(diagram.size.width > diagram.size.height, "{diagram:?}");
        assert!(cx.debug_bounds("copy-mermaid").is_some());
        assert!(cx.debug_bounds("copy-code").is_some());
        assert!(cx.debug_bounds("mermaid-error").is_none());
    }

    #[gpui::test]
    fn mermaid_blocks_that_cannot_be_drawn_show_their_source(cx: &mut TestAppContext) {
        let agent = TestAgent::start();
        agent.write("a.md", "```mermaid\nflowchart LR\n  A[Start --> B\n```\n");
        let (_view, cx) = open(&agent, "a.md", cx);
        wait_until(cx, |cx| !crate::ui::mermaid::is_drawing(cx));
        cx.run_until_parked();
        assert!(cx.debug_bounds("mermaid-error").is_some());
        assert!(cx.debug_bounds("copy-code").is_some());
        assert!(cx.debug_bounds("mermaid-diagram").is_none());
    }

    #[test]
    fn picks_languages_from_names_and_extensions() {
        assert_eq!(language("src/main.rs"), "rs");
        assert_eq!(language("include/a.h"), "c");
        assert_eq!(language("Makefile"), "make");
        assert_eq!(language("README"), "text");
        assert_eq!(language("app/view.JSX"), "javascript");
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(2048), "2.0 KB");
        assert_eq!(human_size(3 << 20), "3.0 MB");
        assert_eq!(human_size(5 << 30), "5.0 GB");
    }

    #[test]
    fn only_whole_utf8_text_can_be_edited() {
        let text = FileContent {
            valid_utf8: true,
            ..FileContent::default()
        };
        assert_eq!(readonly_reason(&text), None);
        let truncated = FileContent {
            truncated: true,
            ..text.clone()
        };
        assert_eq!(
            readonly_reason(&truncated),
            Some("read-only, too large to edit")
        );
        let latin1 = FileContent {
            valid_utf8: false,
            ..text
        };
        assert_eq!(readonly_reason(&latin1), Some("read-only, not UTF-8"));
    }
}
