use std::path::PathBuf;
use std::sync::Arc;

use gpui::{
    Anchor, AnyElement, App, AppContext, AsyncWindowContext, ClipboardEntry, Context, Entity,
    ExternalPaths, FocusHandle, Focusable, Image, InteractiveElement, IntoElement, ObjectFit,
    ParentElement, PathPromptOptions, Render, SharedString, StatefulInteractiveElement, Styled,
    StyledImage, Subscription, Window, div, img, prelude::FluentBuilder, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{
    Enter, Escape, IndentInline, InputEvent, MoveDown, MoveUp, Paste, Textarea, TextareaState,
};
use gpui_component::menu::{DropdownMenu, PopupMenuItem};
use gpui_component::tooltip::Tooltip;
use gpui_component::{ActiveTheme, Disableable, Icon, IconName, Sizable, h_flex, v_flex};
use loom_client::proto::{
    ContentPart, Decision, Delivery, PolicyAction, ReasoningEffort, SessionId, UsageLimit,
};
use loom_view_model::jobs::JobsStop;
use loom_view_model::slash::{self, Invocation, Suggestion};

use crate::attachments::{self, AttachError};
use crate::conversation::{Conversation, delivery_label, pending_text};
use crate::state::{AgentConnection, ConnectionEvent, UsageState};
use crate::ui::dialogs;
use crate::ui::messages::{self, MessageList, MessagesEvent};
use crate::ui::notify;
use crate::ui::picker::{PickerItem, open_picker};

pub(crate) const CONTEXT: &str = "Composer";
const PLACEHOLDER: &str =
    "Ask the agent… (Enter to send, Shift+Enter for a new line, / for commands)";
const BUSY_PLACEHOLDER: &str =
    "Ask the agent… (Enter to queue for the next turn, Ctrl+Enter to steer this one)";

/// The key that steers the running turn, as a tooltip shows it.
fn steer_key() -> &'static str {
    if cfg!(target_os = "macos") {
        "cmd-enter"
    } else {
        "ctrl-enter"
    }
}

pub struct SessionView {
    pub connection: Entity<AgentConnection>,
    pub conversation: Entity<Conversation>,
    messages: Entity<MessageList>,
    input: Entity<TextareaState>,
    attachments: Vec<Arc<Image>>,
    focus: FocusHandle,
    /// Whether the prompt's placeholder is the one for a running turn.
    busy_placeholder: bool,
    slash_selected: usize,
    slash_dismissed: bool,
    _subscriptions: Vec<Subscription>,
}

impl SessionView {
    pub fn new(
        connection: Entity<AgentConnection>,
        conversation: Entity<Conversation>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx)
                .placeholder(PLACEHOLDER)
                .submit_on_enter(true);
            state.set_auto_grow(2, 12, cx);
            state
        });
        let messages = cx.new(|cx| MessageList::new(conversation.clone(), cx));
        let jobs = connection.read(cx).jobs.clone();
        messages.update(cx, |messages, cx| messages.set_jobs(&jobs, cx));
        let subscriptions =
            vec![
                cx.observe_in(&conversation, window, |this, _, window, cx| {
                    this.update_placeholder(window, cx);
                    cx.notify();
                }),
                cx.observe(&connection, |_, _, cx| cx.notify()),
                cx.subscribe(&connection, |this, conn, event, cx| {
                    if let ConnectionEvent::JobsChanged = event {
                        let jobs = conn.read(cx).jobs.clone();
                        this.messages
                            .update(cx, |messages, cx| messages.set_jobs(&jobs, cx));
                    }
                }),
                cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
                    match event {
                        InputEvent::PressEnter {
                            shift: false,
                            secondary,
                        } => {
                            let delivery = if *secondary {
                                Delivery::Steer
                            } else {
                                Delivery::Queue
                            };
                            this.submit(delivery, window, cx);
                        }
                        InputEvent::Change => this.reset_slash(cx),
                        _ => {}
                    }
                }),
                cx.subscribe_in(
                    &messages,
                    window,
                    |this, _, event: &MessagesEvent, window, cx| match event {
                        MessagesEvent::Resolve { call_id, decision } => {
                            this.resolve(call_id.clone(), *decision, window, cx)
                        }
                        MessagesEvent::LoadEarlier => {
                            let id = this.session_id(cx);
                            this.connection.update(cx, |conn, cx| {
                                conn.load_earlier(&id, crate::conversation::PAGE_ITEMS, cx)
                            });
                        }
                        MessagesEvent::Rewind { seq } => this.confirm_rewind(*seq, window, cx),
                    },
                ),
            ];
        Self {
            connection,
            conversation,
            messages,
            input,
            attachments: Vec::new(),
            focus: cx.focus_handle(),
            busy_placeholder: false,
            slash_selected: 0,
            slash_dismissed: false,
            _subscriptions: subscriptions,
        }
    }

    /// Says in the prompt what Enter does: while a turn runs it queues the
    /// message, and Ctrl+Enter steers the turn.
    fn update_placeholder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let busy = self.conversation.read(cx).is_busy();
        if busy == self.busy_placeholder {
            return;
        }
        self.busy_placeholder = busy;
        let text = if busy { BUSY_PLACEHOLDER } else { PLACEHOLDER };
        self.input
            .update(cx, |input, cx| input.set_placeholder(text, window, cx));
    }

    pub fn session_id(&self, cx: &App) -> SessionId {
        self.conversation.read(cx).info.id.clone()
    }

    pub fn title(&self, cx: &App) -> String {
        self.conversation.read(cx).title()
    }

    pub fn prompt(&self) -> Entity<TextareaState> {
        self.input.clone()
    }

    fn add_images(
        &mut self,
        images: Vec<Result<Arc<Image>, AttachError>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for image in images {
            let checked = image.and_then(|image| {
                attachments::check_total(&self.attachments, &image).map(|()| image)
            });
            match checked {
                Ok(image) => self.attachments.push(image),
                Err(err) => notify::error(window, cx, err.to_string()),
            }
        }
        cx.notify();
    }

    fn add_paths(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let task = cx.background_spawn(async move {
            paths
                .iter()
                .map(|path| attachments::from_path(path))
                .collect::<Vec<_>>()
        });
        cx.spawn_in(window, async move |this, cx: &mut AsyncWindowContext| {
            let images = task.await;
            let _ = this.update_in(cx, |this, window, cx| this.add_images(images, window, cx));
        })
        .detach();
    }

    fn pick_images(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Attach".into()),
        });
        cx.spawn_in(
            window,
            async move |this, cx: &mut AsyncWindowContext| match paths.await {
                Ok(Ok(Some(paths))) => {
                    let _ =
                        this.update_in(cx, |this, window, cx| this.add_paths(paths, window, cx));
                }
                Ok(Err(err)) => {
                    let _ = cx.update(|window, cx| notify::error(window, cx, err.to_string()));
                }
                _ => {}
            },
        )
        .detach();
    }

    fn on_paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        let images: Vec<_> = item
            .entries()
            .iter()
            .filter_map(|entry| match entry {
                ClipboardEntry::Image(image) => Some(attachments::from_image(image)),
                _ => None,
            })
            .collect();
        if images.is_empty() || item.text().is_some_and(|t| !t.is_empty()) {
            return;
        }
        cx.stop_propagation();
        self.add_images(images, window, cx);
    }

    fn set_prompt(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.insert(text.to_owned(), window, cx);
            input.focus(window, cx);
        });
        self.reset_slash(cx);
    }

    fn reset_slash(&mut self, cx: &mut Context<Self>) {
        self.slash_selected = 0;
        self.slash_dismissed = false;
        cx.notify();
    }

    fn slash_suggestions(&self, cx: &App) -> Vec<Suggestion> {
        if self.slash_dismissed {
            return Vec::new();
        }
        let text = self.input.read(cx).value();
        slash::suggestions(&text, &self.conversation.read(cx).slash_status())
    }

    fn selected_slash(&self, cx: &App) -> Option<Suggestion> {
        let suggestions = self.slash_suggestions(cx);
        let last = suggestions.len().checked_sub(1)?;
        suggestions.get(self.slash_selected.min(last)).copied()
    }

    fn move_slash(&mut self, up: bool, cx: &mut Context<Self>) {
        let count = self.slash_suggestions(cx).len();
        if count == 0 {
            return;
        }
        cx.stop_propagation();
        let current = self.slash_selected.min(count - 1);
        self.slash_selected = if up {
            (current + count - 1) % count
        } else {
            (current + 1) % count
        };
        cx.notify();
    }

    fn on_slash_up(&mut self, _: &MoveUp, _: &mut Window, cx: &mut Context<Self>) {
        self.move_slash(true, cx);
    }

    fn on_slash_down(&mut self, _: &MoveDown, _: &mut Window, cx: &mut Context<Self>) {
        self.move_slash(false, cx);
    }

    fn on_slash_escape(&mut self, _: &Escape, _: &mut Window, cx: &mut Context<Self>) {
        if self.slash_suggestions(cx).is_empty() {
            return;
        }
        cx.stop_propagation();
        self.slash_dismissed = true;
        cx.notify();
    }

    fn on_slash_tab(&mut self, _: &IndentInline, window: &mut Window, cx: &mut Context<Self>) {
        let Some(suggestion) = self.selected_slash(cx) else {
            return;
        };
        cx.stop_propagation();
        self.set_prompt(&suggestion.command.completion(), window, cx);
    }

    fn on_slash_enter(&mut self, action: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        if action.shift || self.selected_slash(cx).is_none() {
            return;
        }
        cx.stop_propagation();
        self.accept_slash(window, cx);
    }

    fn accept_slash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(suggestion) = self.selected_slash(cx) else {
            return;
        };
        if let Some(reason) = suggestion.unavailable {
            notify::error(window, cx, reason);
            return;
        }
        let Ok(Some(invocation)) = slash::parse(&format!("/{}", suggestion.command.name())) else {
            return;
        };
        self.set_prompt("", window, cx);
        self.run_command(invocation, window, cx);
    }

    fn click_slash(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.slash_selected = index;
        self.accept_slash(window, cx);
    }

    fn run_command(&mut self, invocation: Invocation, window: &mut Window, cx: &mut Context<Self>) {
        let connection = self.connection.clone();
        let session = self.session_id(cx);
        match invocation {
            Invocation::Compact { focus } => self.compact(focus, window, cx),
            Invocation::Clear => self.confirm_clear(window, cx),
            Invocation::Continue => self.continue_turn(window, cx),
            Invocation::Model => dialogs::open_model_picker(connection, Some(session), window, cx),
            Invocation::Effort(Some(effort)) => {
                connection.update(cx, |conn, cx| conn.set_reasoning(session, effort, cx));
            }
            Invocation::Effort(None) => {
                let current = self.conversation.read(cx).info.reasoning;
                pick_setting(
                    "Reasoning effort",
                    &REASONING_CHOICES,
                    current,
                    (connection, session),
                    |conn, session, effort: ReasoningEffort, cx| {
                        conn.set_reasoning(session, effort, cx)
                    },
                    window,
                    cx,
                );
            }
            Invocation::Policy(Some(policy)) => {
                connection.update(cx, |conn, cx| conn.set_policy(session, policy, cx));
            }
            Invocation::Policy(None) => {
                let current = self.conversation.read(cx).info.policy_default;
                pick_setting(
                    "Default action for tool calls",
                    &POLICY_CHOICES,
                    current,
                    (connection, session),
                    |conn, session, policy: PolicyAction, cx| conn.set_policy(session, policy, cx),
                    window,
                    cx,
                );
            }
            Invocation::CommentGuard(Some(enabled)) => {
                connection.update(cx, |conn, cx| conn.set_comment_guard(session, enabled, cx));
            }
            Invocation::CommentGuard(None) => {
                let current = self.conversation.read(cx).info.comment_guard;
                pick_setting(
                    "Comment guard",
                    &COMMENT_GUARD_CHOICES,
                    current,
                    (connection, session),
                    |conn, session, enabled: bool, cx| conn.set_comment_guard(session, enabled, cx),
                    window,
                    cx,
                );
            }
            Invocation::Rename(Some(title)) => {
                connection.update(cx, |conn, cx| conn.rename(session, Some(title), cx));
            }
            Invocation::Rename(None) => {
                let title = self.title(cx);
                open_rename(connection, session, title, window, cx);
            }
            Invocation::New(None) => {
                window.dispatch_action(Box::new(crate::ui::workspace::NewSession), cx)
            }
            Invocation::New(Some(directory)) => window.dispatch_action(
                Box::new(crate::ui::workspace::NewSessionIn { directory }),
                cx,
            ),
            Invocation::Cd(Some(directory)) => {
                change_directory(connection, session, directory, window, cx)
            }
            Invocation::Cd(None) => {
                let current = self.conversation.read(cx).info.directory.clone();
                open_change_directory(connection, session, current, window, cx);
            }
            Invocation::Resume => {
                window.dispatch_action(Box::new(crate::ui::workspace::ResumeSession), cx)
            }
            Invocation::Archive => {
                window.dispatch_action(Box::new(crate::ui::workspace::ArchiveSession), cx)
            }
            Invocation::Unarchive => {
                connection.update(cx, |conn, cx| conn.set_archived(session, false, cx));
            }
            Invocation::SystemPrompt => {
                window.dispatch_action(Box::new(crate::ui::workspace::ShowSystemPrompt), cx)
            }
            Invocation::Help => self.set_prompt("/", window, cx),
        }
    }

    fn continue_turn(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let conn = self.connection.read(cx);
        let client = conn.client.clone();
        let session = self.session_id(cx);
        let task = conn
            .backend
            .run(async move { client.continue_session(&session).await });
        self.messages.update(cx, |messages, cx| messages.follow(cx));
        cx.spawn_in(window, async move |_, cx: &mut AsyncWindowContext| {
            if let Some(Err(err)) = task.await {
                let _ = cx.update(|window, cx| {
                    notify::error(window, cx, format!("Could not continue the turn: {err}"))
                });
            }
        })
        .detach();
    }

    fn render_slash(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let suggestions = self.slash_suggestions(cx);
        let last = suggestions.len().checked_sub(1)?;
        let selected = self.slash_selected.min(last);
        let theme = cx.theme().clone();
        let rows = suggestions.into_iter().enumerate().map(|(ix, suggestion)| {
            let command = suggestion.command;
            let muted = suggestion.unavailable.is_some();
            h_flex()
                .id(("slash", ix))
                .debug_selector(move || format!("slash-{}", command.name()))
                .w_full()
                .px_2()
                .py_1()
                .gap_3()
                .rounded_sm()
                .cursor_pointer()
                .when(ix == selected, |el| el.bg(theme.list_active))
                .hover(|style| style.bg(theme.list_hover))
                .on_click(cx.listener(move |this, _, window, cx| this.click_slash(ix, window, cx)))
                .child(
                    div()
                        .flex_none()
                        .text_sm()
                        .font_family(theme.mono_font_family.clone())
                        .when(muted, |el| el.text_color(theme.muted_foreground))
                        .child(command.usage()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(match suggestion.unavailable {
                            Some(reason) => format!("{} ({reason})", command.description()),
                            None => command.description().to_owned(),
                        }),
                )
        });
        Some(
            v_flex()
                .id("slash-menu")
                .w_full()
                .max_h(px(280.))
                .overflow_y_scroll()
                .p_1()
                .rounded_md()
                .border_1()
                .border_color(theme.border)
                .bg(theme.popover)
                .children(rows),
        )
    }

    /// Sends the prompt: it starts a turn when none runs, and otherwise waits
    /// as `delivery` says.
    fn submit(&mut self, delivery: Delivery, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().trim().to_owned();
        match slash::parse(&text) {
            Ok(None) => {}
            Ok(Some(invocation)) => {
                let status = self.conversation.read(cx).slash_status();
                if let Some(reason) = invocation.command().unavailable(&status) {
                    self.set_prompt(&text, window, cx);
                    notify::error(window, cx, reason);
                    return;
                }
                self.set_prompt("", window, cx);
                self.run_command(invocation, window, cx);
                return;
            }
            Err(message) => {
                self.set_prompt(&text, window, cx);
                notify::error(window, cx, message);
                return;
            }
        }
        if text.is_empty() && self.attachments.is_empty() {
            return;
        }
        let mut content = Vec::new();
        if !text.is_empty() {
            content.push(ContentPart::text(text));
        }
        content.extend(
            std::mem::take(&mut self.attachments)
                .into_iter()
                .map(|image| ContentPart::Image {
                    mime_type: image.format.mime_type().to_owned(),
                    data: image.bytes.clone(),
                }),
        );
        self.input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.messages.update(cx, |messages, cx| messages.follow(cx));
        let conn = self.connection.read(cx);
        let client = conn.client.clone();
        let session = self.session_id(cx);
        let task = conn
            .backend
            .run(async move { client.send_message(&session, content, delivery).await });
        cx.spawn_in(window, async move |_, cx: &mut AsyncWindowContext| {
            if let Some(Err(err)) = task.await {
                let _ = cx.update(|window, cx| notify::error(window, cx, err.to_string()));
            }
        })
        .detach();
    }

    /// Takes back a waiting message and puts it into the composer, after
    /// what is there, to be edited and sent again.
    fn take_back(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let conn = self.connection.read(cx);
        let client = conn.client.clone();
        let session = self.session_id(cx);
        let task = conn
            .backend
            .run(async move { client.cancel_pending(&session, id).await });
        cx.spawn_in(
            window,
            async move |this, cx: &mut AsyncWindowContext| match task.await {
                Some(Ok(message)) => {
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.restore(message.content, window, cx)
                    });
                }
                Some(Err(err)) => {
                    let _ = cx.update(|window, cx| notify::error(window, cx, err.to_string()));
                }
                None => {}
            },
        )
        .detach();
    }

    fn restore(&mut self, content: Vec<ContentPart>, window: &mut Window, cx: &mut Context<Self>) {
        let mut text = self.input.read(cx).value().trim_end().to_owned();
        for part in content {
            match part {
                ContentPart::Text { text: part } => {
                    if !text.is_empty() {
                        text.push_str("\n\n");
                    }
                    text.push_str(&part);
                }
                ContentPart::Image { mime_type, data } => {
                    if let Some(image) = attachments::decode(&mime_type, &data) {
                        self.attachments.push(image);
                    }
                }
            }
        }
        self.input.update(cx, |input, cx| {
            input.set_value(text, window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    fn render_pending(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let pending = &self.conversation.read(cx).pending;
        if pending.is_empty() {
            return None;
        }
        let theme = cx.theme().clone();
        let rows: Vec<_> = pending
            .iter()
            .map(|message| (message.id, message.delivery, pending_text(message)))
            .collect();
        let rows = rows.into_iter().map(|(id, delivery, text)| {
            let tooltip = match delivery {
                Delivery::Steer => "Goes into this turn at its next step",
                _ => "Starts the next turn when this one completes",
            };
            h_flex()
                .id(("pending", id))
                .debug_selector(move || format!("pending-{id}"))
                .w_full()
                .gap_2()
                .px_2()
                .py_1()
                .rounded_md()
                .border_1()
                .border_color(theme.border)
                .child(
                    div()
                        .id(("pending-label", id))
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(delivery_label(delivery))
                        .tooltip(move |window, cx| Tooltip::new(tooltip).build(window, cx)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .child(text.replace('\n', " ")),
                )
                .child(
                    Button::new(("take-back", id))
                        .ghost()
                        .xsmall()
                        .icon(IconName::Close)
                        .tooltip("Take back to edit")
                        .on_click(
                            cx.listener(move |this, _, window, cx| this.take_back(id, window, cx)),
                        ),
                )
        });
        Some(v_flex().w_full().gap_1().children(rows))
    }

    fn compact(&mut self, focus: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let conn = self.connection.read(cx);
        let client = conn.client.clone();
        let session = self.session_id(cx);
        let task = conn
            .backend
            .run(async move { client.compact_session(&session, focus).await });
        cx.spawn_in(window, async move |_, cx: &mut AsyncWindowContext| {
            if let Some(Err(err)) = task.await {
                let _ = cx.update(|window, cx| notify::error(window, cx, err.to_string()));
            }
        })
        .detach();
    }

    /// Starts the conversation over; the agent keeps the session's settings.
    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let conn = self.connection.read(cx);
        let client = conn.client.clone();
        let session = self.session_id(cx);
        let task = conn
            .backend
            .run(async move { client.clear_session(&session).await });
        cx.spawn_in(window, async move |_, cx: &mut AsyncWindowContext| {
            if let Some(Err(err)) = task.await {
                let _ = cx.update(|window, cx| {
                    notify::error(window, cx, format!("Could not clear the session: {err}"))
                });
            }
        })
        .detach();
    }

    fn confirm_clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let session = self.session_id(cx);
        let running = self.connection.read(cx).running_jobs(Some(&session));
        let Some(warning) = loom_view_model::jobs::stop_warning(running, JobsStop::ClearSession)
        else {
            self.clear(window, cx);
            return;
        };
        let this = cx.entity().downgrade();
        let description = format!(
            "{warning} The agent forgets everything in this session so far and starts over. \
             The session keeps its name, model, reasoning effort, and approvals. \
             This cannot be undone."
        );
        dialogs::confirm(
            "Clear this conversation?",
            description,
            "Clear",
            move |window, cx| {
                let _ = this.update(cx, |this, cx| this.clear(window, cx));
            },
            window,
            cx,
        );
    }

    /// Takes the conversation back to before the message of event `seq`,
    /// and puts that message into the composer to be edited and sent again.
    fn rewind(&mut self, seq: u64, window: &mut Window, cx: &mut Context<Self>) {
        let conn = self.connection.read(cx);
        let client = conn.client.clone();
        let session = self.session_id(cx);
        let task = conn
            .backend
            .run(async move { client.rewind_session(&session, seq).await });
        cx.spawn_in(
            window,
            async move |this, cx: &mut AsyncWindowContext| match task.await {
                Some(Ok(content)) => {
                    let _ =
                        this.update_in(cx, |this, window, cx| this.restore(content, window, cx));
                }
                Some(Err(err)) => {
                    let _ = cx.update(|window, cx| {
                        notify::error(window, cx, format!("Could not rewind the session: {err}"))
                    });
                }
                None => {}
            },
        )
        .detach();
    }

    fn confirm_rewind(&mut self, seq: u64, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        dialogs::confirm(
            "Rewind to before this message?",
            "The agent forgets this message and everything after it. \
             The message goes back into the prompt box, so you can edit it and send it again. \
             Files in the workspace stay as they are now: the agent does not undo its changes. \
             This cannot be undone.",
            "Rewind",
            move |window, cx| {
                let _ = this.update(cx, |this, cx| this.rewind(seq, window, cx));
            },
            window,
            cx,
        );
    }

    fn interrupt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let conn = self.connection.read(cx);
        let client = conn.client.clone();
        let session = self.session_id(cx);
        let task = conn
            .backend
            .run(async move { client.interrupt(&session).await });
        cx.spawn_in(window, async move |_, cx: &mut AsyncWindowContext| {
            if let Some(Err(err)) = task.await {
                let _ = cx.update(|window, cx| notify::error(window, cx, err.to_string()));
            }
        })
        .detach();
    }

    fn resolve(
        &mut self,
        call_id: String,
        decision: Decision,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let conn = self.connection.read(cx);
        let client = conn.client.clone();
        let session = self.session_id(cx);
        let task = conn
            .backend
            .run(async move { client.resolve_approval(&session, &call_id, decision).await });
        cx.spawn_in(window, async move |_, cx: &mut AsyncWindowContext| {
            if let Some(Err(err)) = task.await {
                let _ = cx.update(|window, cx| notify::error(window, cx, err.to_string()));
            }
        })
        .detach();
    }
}

pub fn open_rename(
    connection: Entity<AgentConnection>,
    session: SessionId,
    current: String,
    window: &mut Window,
    cx: &mut App,
) {
    dialogs::open_form(
        "Rename session",
        Some("Leave the title empty to name the session after its first prompt.".into()),
        vec![dialogs::FormField::new("Title", "Session title").value(current)],
        "Rename",
        move |values, _, cx| {
            let title = values.into_iter().next().unwrap_or_default();
            let title = (!title.trim().is_empty()).then_some(title);
            let session = session.clone();
            connection.update(cx, |conn, cx| conn.rename(session, title, cx));
        },
        window,
        cx,
    );
}

fn open_change_directory(
    connection: Entity<AgentConnection>,
    session: SessionId,
    current: String,
    window: &mut Window,
    cx: &mut App,
) {
    let conn = connection.clone();
    crate::ui::directory_picker::open(
        conn,
        crate::ui::directory_picker::DirectoryRequest {
            title: "Change the working directory",
            description: "The session works in this directory from its next turn.",
            start: Some(current),
            name: false,
            branch: false,
            submit_label: "Change",
        },
        move |picked, window, cx| {
            change_directory(
                connection.clone(),
                session.clone(),
                picked.directory,
                window,
                cx,
            );
        },
        window,
        cx,
    );
}

fn change_directory(
    connection: Entity<AgentConnection>,
    session: SessionId,
    directory: String,
    window: &mut Window,
    cx: &mut App,
) {
    let task = connection
        .read(cx)
        .set_session_directory(session, directory);
    window
        .spawn(cx, async move |cx: &mut AsyncWindowContext| {
            let result = task.await;
            let _ = cx.update(|window, cx| match result {
                Some(Ok(info)) => {
                    let directory = info.directory.clone();
                    connection.update(cx, |conn, cx| conn.update_session_info(info, cx));
                    notify::info(window, cx, format!("The session works in {directory} now."));
                }
                Some(Err(err)) => notify::error(
                    window,
                    cx,
                    format!("Could not change the working directory: {err}"),
                ),
                None => {}
            });
        })
        .detach();
}

type ApplySetting<T> = fn(&mut AgentConnection, SessionId, T, &mut Context<AgentConnection>);

fn pick_setting<T: Copy + PartialEq + 'static>(
    title: &str,
    choices: &[(T, &'static str)],
    current: T,
    target: (Entity<AgentConnection>, SessionId),
    apply: ApplySetting<T>,
    window: &mut Window,
    cx: &mut App,
) {
    let (connection, session) = target;
    let items = choices
        .iter()
        .map(|&(value, label)| {
            let (connection, session) = (connection.clone(), session.clone());
            PickerItem::new(label, move |_, cx| {
                let session = session.clone();
                connection.update(cx, |conn, cx| apply(conn, session, value, cx));
            })
            .hint((value == current).then(|| "Current".to_owned()))
        })
        .collect();
    open_picker(title, "Filter…", items, window, cx);
}

pub use loom_view_model::labels::{
    COMMENT_GUARD_CHOICES, POLICY_CHOICES, REASONING_CHOICES, comment_guard_label, policy_label,
    reasoning_label,
};

/// How close a plan limit is to running out, as in pi-enhanced's status bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LimitLevel {
    Low,
    High,
    Critical,
}

fn limit_level(used_percent: u8) -> LimitLevel {
    match used_percent {
        90.. => LimitLevel::Critical,
        70.. => LimitLevel::High,
        _ => LimitLevel::Low,
    }
}

/// Time left until a reset, in its two largest units: 3d 4h, 2h 13m, 45m.
fn format_until(seconds: u64) -> String {
    let (d, h, m) = (
        seconds / 86_400,
        seconds % 86_400 / 3600,
        seconds % 3600 / 60,
    );
    match (d, h, m) {
        (0, 0, 0) => "under a minute".into(),
        (0, 0, m) => format!("{m}m"),
        (0, h, 0) => format!("{h}h"),
        (0, h, m) => format!("{h}h {m}m"),
        (d, 0, _) => format!("{d}d"),
        (d, h, _) => format!("{d}d {h}h"),
    }
}

/// The value shown for a limit: its percentage, or the detail of an uncapped
/// credit balance.
fn limit_value(limit: &UsageLimit) -> String {
    match (limit.used_percent, &limit.detail) {
        (Some(used), _) => format!("{used}%"),
        (None, Some(detail)) => detail.clone(),
        (None, None) => "?".into(),
    }
}

fn limits_tooltip(provider: &str, state: &UsageState, now: u64) -> String {
    let mut lines = vec![format!("Plan usage limits for {provider}")];
    for limit in state.limits.iter().flat_map(|l| &l.limits) {
        let mut line = format!("{}: ", limit.label);
        match (limit.used_percent, &limit.detail) {
            (Some(used), Some(detail)) => line.push_str(&format!("{used}% used ({detail})")),
            (Some(used), None) => line.push_str(&format!("{used}% used")),
            (None, Some(detail)) => line.push_str(detail),
            (None, None) => line.push_str("unknown"),
        }
        if let Some(at) = limit.resets_at {
            line.push_str(&format!(
                ", resets in {}",
                format_until(at.saturating_sub(now))
            ));
        }
        lines.push(line);
    }
    if let Some(error) = &state.error {
        lines.push(format!("Could not refresh: {error}"));
    }
    lines.join("\n")
}

/// Shortens a token count for the status bar: 862, 7.5K, 75.9K, 176K, 1.2M.
pub fn compact_count(n: u64) -> String {
    fn scaled(n: u64, unit: f64, suffix: &str) -> String {
        let value = n as f64 / unit;
        if value < 99.95 {
            let text = format!("{value:.1}");
            format!("{}{suffix}", text.strip_suffix(".0").unwrap_or(&text))
        } else {
            format!("{value:.0}{suffix}")
        }
    }
    if n < 1_000 {
        n.to_string()
    } else if n < 999_500 {
        scaled(n, 1e3, "K")
    } else {
        scaled(n, 1e6, "M")
    }
}

fn context_label(context: u64, window: Option<u64>) -> String {
    match window {
        Some(window) => format!("{} / {}", compact_count(context), compact_count(window)),
        None => compact_count(context),
    }
}

fn context_tooltip(context: u64, window: Option<u64>) -> String {
    let used = format!(
        "Context: {} tokens after the last response",
        grouped(context)
    );
    match window {
        Some(window) => format!("{used}, of a context window of {} tokens", grouped(window)),
        None => used,
    }
}

/// Groups digits for tooltips: 75862 -> "75,862".
fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (ix, ch) in digits.chars().enumerate() {
        if ix > 0 && (digits.len() - ix).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// A status bar entry: an icon, a short label, and a tooltip that says what
/// it means.
fn status_item(
    id: &'static str,
    icon: impl Into<Icon>,
    label: impl Into<SharedString>,
    tooltip: impl Into<SharedString>,
) -> gpui::Stateful<gpui::Div> {
    let tooltip: SharedString = tooltip.into();
    h_flex()
        .id(id)
        .gap_1()
        .child(icon.into().xsmall())
        .child(label.into())
        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
}

fn status_button(
    id: &'static str,
    icon: impl Into<Icon>,
    label: impl Into<SharedString>,
    tooltip: impl Into<SharedString>,
) -> Button {
    Button::new(id)
        .debug_selector(move || id.into())
        .ghost()
        .xsmall()
        .icon(icon.into())
        .label(label)
        .tooltip(tooltip)
}

fn status_menu<T: Copy + PartialEq + 'static>(
    button: Button,
    choices: &'static [(T, &'static str)],
    current: T,
    target: (Entity<AgentConnection>, SessionId),
    apply: ApplySetting<T>,
) -> AnyElement {
    let (connection, session) = target;
    button
        .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, _, _| {
            choices.iter().fold(menu, |menu, &(value, label)| {
                let (connection, session) = (connection.clone(), session.clone());
                menu.item(
                    PopupMenuItem::new(label)
                        .checked(value == current)
                        .on_click(move |_, _, cx| {
                            let session = session.clone();
                            connection.update(cx, |conn, cx| apply(conn, session, value, cx));
                        }),
                )
            })
        })
        .into_any_element()
}

fn limits_item(
    provider: &str,
    state: &UsageState,
    theme: &gpui_component::Theme,
) -> Option<AnyElement> {
    let headline: Vec<&UsageLimit> = match &state.limits {
        Some(limits) => limits.limits.iter().filter(|l| l.headline).collect(),
        None => Vec::new(),
    };
    if headline.is_empty() && state.error.is_none() {
        // Not fetched yet, or the provider has no plan limits.
        return None;
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let tooltip: SharedString = limits_tooltip(provider, state, now).into();
    let mut item = h_flex()
        .id("status-limits")
        .gap_1()
        .child(Icon::new(gpui_kit_assets::IconName::Hourglass).xsmall())
        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx));
    if headline.is_empty() {
        return Some(
            item.text_color(theme.warning)
                .child("limits unavailable")
                .into_any_element(),
        );
    }
    for (ix, limit) in headline.into_iter().enumerate() {
        if ix > 0 {
            item = item.child(div().text_color(theme.muted_foreground).child("·"));
        }
        let color = match limit.used_percent.map(limit_level) {
            Some(LimitLevel::Critical) => theme.danger,
            Some(LimitLevel::High) => theme.warning,
            Some(LimitLevel::Low) => theme.success,
            None => theme.muted_foreground,
        };
        item = item
            .child(
                div()
                    .text_color(theme.muted_foreground)
                    .child(limit.label.clone()),
            )
            .child(div().text_color(color).child(limit_value(limit)));
    }
    Some(item.into_any_element())
}

impl SessionView {
    /// The provider whose plan limits belong in the status bar, and a marker
    /// that changes when a turn settles (`None` while one runs).
    pub fn usage_source(&self, cx: &App) -> Option<(String, Option<u64>)> {
        let conv = self.conversation.read(cx);
        let model = conv.info.model.clone()?;
        let (provider, _) = model.split_once('/')?;
        let total = conv.total_usage;
        let marker = (!conv.is_busy()).then(|| total.prompt_tokens() + total.output);
        Some((provider.to_owned(), marker))
    }

    /// The session's entries in the workspace status bar: model, effort, policy, token usage, plan limits, and pending approvals.
    pub fn status_items(view: &Entity<Self>, cx: &App) -> Vec<AnyElement> {
        let theme = cx.theme();
        let this = view.read(cx);
        let conv = this.conversation.read(cx);
        let target = (this.connection.clone(), this.session_id(cx));
        let mut items = Vec::new();

        let model = conv.info.model.clone().unwrap_or_else(|| "no model".into());
        let (connection, session) = target.clone();
        items.push(
            status_button(
                "status-model",
                IconName::Bot,
                model,
                "Model of this session (/model)",
            )
            .on_click(move |_, window, cx| {
                dialogs::open_model_picker(connection.clone(), Some(session.clone()), window, cx)
            })
            .into_any_element(),
        );

        items.push(status_menu(
            status_button(
                "status-effort",
                Icon::new(gpui_kit_assets::IconName::Brain),
                reasoning_label(conv.info.reasoning),
                "Reasoning effort of this session (/effort)",
            ),
            &REASONING_CHOICES,
            conv.info.reasoning,
            target.clone(),
            AgentConnection::set_reasoning,
        ));

        items.push(status_menu(
            status_button(
                "status-policy",
                Icon::new(gpui_kit_assets::IconName::ShieldCheck),
                policy_label(conv.info.policy_default),
                "Default action for tool calls without a matching policy rule (/policy)",
            ),
            &POLICY_CHOICES,
            conv.info.policy_default,
            target.clone(),
            AgentConnection::set_policy,
        ));

        items.push(status_menu(
            status_button(
                "status-comment-guard",
                Icon::new(gpui_kit_assets::IconName::MessageSquareCode),
                format!(
                    "Comment guard: {}",
                    comment_guard_label(conv.info.comment_guard)
                ),
                "Whether the edit and write tools of this session check changes for new comments \
                 (/comment-guard)",
            ),
            &COMMENT_GUARD_CHOICES,
            conv.info.comment_guard,
            target.clone(),
            AgentConnection::set_comment_guard,
        ));

        if let Some(usage) = conv.last_usage {
            let context = usage.context_tokens();
            let window = conv.context_window_tokens();
            items.push(
                status_item(
                    "status-context",
                    Icon::new(gpui_kit_assets::IconName::Gauge),
                    context_label(context, window),
                    context_tooltip(context, window),
                )
                .into_any_element(),
            );
            let (input, output) = (conv.total_usage.prompt_tokens(), conv.total_usage.output);
            items.push(
                status_item(
                    "status-usage",
                    Icon::new(gpui_kit_assets::IconName::Coins),
                    format!(
                        "{} in · {} out",
                        compact_count(input),
                        compact_count(output)
                    ),
                    format!(
                        "Tokens used by this session: {} input (cached included), {} output",
                        grouped(input),
                        grouped(output)
                    ),
                )
                .into_any_element(),
            );
        }

        if let Some((provider, _)) = this.usage_source(cx)
            && let Some(state) = this.connection.read(cx).usage.get(&provider)
            && let Some(item) = limits_item(&provider, state, theme)
        {
            items.push(item);
        }

        let pending = conv.pending_approvals().count();
        if pending > 0 {
            items.push(
                status_item(
                    "status-approvals",
                    IconName::TriangleAlert,
                    pending.to_string(),
                    format!("{pending} tool call(s) waiting for approval"),
                )
                .text_color(theme.warning)
                .into_any_element(),
            );
        }

        if conv.info.archived {
            let (connection, session) = target;
            items.push(
                status_button(
                    "status-archived",
                    Icon::new(gpui_kit_assets::IconName::ArchiveRestore),
                    "Archived",
                    "Restore this session to the list (/unarchive)",
                )
                .on_click(move |_, _, cx| {
                    connection.update(cx, |conn, cx| conn.set_archived(session.clone(), false, cx));
                })
                .into_any_element(),
            );
        }
        items
    }
}

impl SessionView {
    fn render_attachments(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        h_flex()
            .flex_wrap()
            .gap_2()
            .children(self.attachments.iter().enumerate().map(|(ix, image)| {
                let preview = image.clone();
                div()
                    .id(("attachment", ix))
                    .relative()
                    .size(px(96.))
                    .rounded_md()
                    .overflow_hidden()
                    .border_1()
                    .border_color(theme.border)
                    .cursor_pointer()
                    .hover(|el| el.border_color(theme.ring))
                    .on_click(move |_, window, cx| {
                        crate::ui::image_preview::open_image_preview(preview.clone(), window, cx)
                    })
                    .child(img(image.clone()).size_full().object_fit(ObjectFit::Cover))
                    .child(
                        div().absolute().top_0().right_0().child(
                            Button::new(("remove-attachment", ix))
                                .ghost()
                                .xsmall()
                                .icon(IconName::Close)
                                .tooltip("Remove")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    if ix < this.attachments.len() {
                                        this.attachments.remove(ix);
                                    }
                                    cx.notify();
                                })),
                        ),
                    )
            }))
    }
}

impl Focusable for SessionView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SessionView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let conversation = self.conversation.read(cx);
        let busy = conversation.is_busy();
        v_flex()
            .id("session")
            .size_full()
            .track_focus(&self.focus)
            .drag_over::<ExternalPaths>(|style, _, _, cx| style.bg(cx.theme().drop_target))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.add_paths(paths.paths().to_vec(), window, cx);
            }))
            .child(messages::pane(&self.messages, cx))
            .child(
                v_flex()
                    .key_context(CONTEXT)
                    .w_full()
                    .p_3()
                    .gap_2()
                    .border_t_1()
                    .border_color(theme.border)
                    .capture_action(cx.listener(Self::on_paste))
                    .capture_action(cx.listener(Self::on_slash_enter))
                    .capture_action(cx.listener(Self::on_slash_up))
                    .capture_action(cx.listener(Self::on_slash_down))
                    .capture_action(cx.listener(Self::on_slash_escape))
                    .capture_action(cx.listener(Self::on_slash_tab))
                    .children(self.render_pending(cx))
                    .when(!self.attachments.is_empty(), |el| {
                        el.child(self.render_attachments(cx))
                    })
                    .children(self.render_slash(cx))
                    // Large is the size whose text matches the chat text (1 rem);
                    // the default size uses the smaller `text_sm`.
                    .child(Textarea::new(&self.input).large())
                    .child(
                        h_flex()
                            .gap_2()
                            .justify_end()
                            .child(
                                Button::new("attach")
                                    .ghost()
                                    .small()
                                    .icon(Icon::new(gpui_kit_assets::IconName::ImagePlus))
                                    .label("Attach")
                                    .tooltip("Attach images (or paste or drop them here)")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.pick_images(window, cx)
                                    })),
                            )
                            .child(
                                div().debug_selector(|| "resume-button".into()).child(
                                    Button::new("resume")
                                        .ghost()
                                        .small()
                                        .icon(Icon::new(gpui_kit_assets::IconName::ArchiveRestore))
                                        .label("Resume")
                                        .tooltip("Open an archived session of this environment")
                                        .on_click(|_, window, cx| {
                                            window.dispatch_action(
                                                Box::new(crate::ui::workspace::ResumeSession),
                                                cx,
                                            )
                                        }),
                                ),
                            )
                            .child(div().flex_1())
                            .child(
                                Button::new("interrupt")
                                    .small()
                                    .icon(Icon::new(gpui_kit_assets::IconName::CircleStop))
                                    .label("Interrupt")
                                    .tooltip("Stop the current turn")
                                    .disabled(!busy)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.interrupt(window, cx)
                                    })),
                            )
                            .when(busy, |el| {
                                el.child(
                                    Button::new("steer")
                                        .small()
                                        .icon(Icon::new(gpui_kit_assets::IconName::CornerDownRight))
                                        .label("Steer")
                                        .tooltip(format!(
                                            "Send into this turn at its next step ({})",
                                            steer_key()
                                        ))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.submit(Delivery::Steer, window, cx)
                                        })),
                                )
                            })
                            .child(
                                Button::new("send")
                                    .primary()
                                    .small()
                                    .icon(Icon::new(gpui_kit_assets::IconName::SendHorizontal))
                                    .label(if busy { "Queue" } else { "Send" })
                                    .tooltip(if busy {
                                        "Send when this turn completes (enter)"
                                    } else {
                                        "Send the prompt (enter)"
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.submit(Delivery::Queue, window, cx)
                                    })),
                            ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use super::{
        LimitLevel, UsageState, compact_count, context_label, context_tooltip, format_until,
        grouped, limit_level, limit_value, limits_tooltip,
    };
    use loom_client::proto::UsageLimit;

    mod clear {
        use std::cell::RefCell;
        use std::rc::Rc;

        use gpui::{
            AppContext, Context, Entity, IntoElement, ParentElement, Render, Styled,
            TestAppContext, VisualTestContext, Window,
        };
        use gpui_component::{Root, WindowExt, h_flex, v_flex};
        use loom_client::proto::{PolicyAction, ReasoningEffort, SequencedEvent, SessionEvent};

        use super::super::SessionView;
        use crate::conversation::Conversation;
        use crate::test_agent::{TestAgent, wait_until};

        fn open<'a>(
            agent: &TestAgent,
            cx: &'a mut TestAppContext,
        ) -> (
            Entity<SessionView>,
            Entity<Conversation>,
            &'a mut VisualTestContext,
        ) {
            cx.update(|cx| {
                gpui_component::init(cx);
                crate::ui::bind_keys(&Default::default(), cx);
            });
            let conn = agent.connect(cx);
            let client = conn.read_with(cx, |conn, _| conn.client.clone());
            let info = futures::executor::block_on(
                agent
                    .backend
                    .run(async move { client.create_session(None).await }),
            )
            .unwrap()
            .unwrap();
            let conversation = conn.update(cx, |conn, cx| conn.conversation(&info, cx));
            let slot = Rc::new(RefCell::new(None));
            let (_, cx) = cx.add_window_view({
                let (slot, conversation) = (slot.clone(), conversation.clone());
                move |window, cx| {
                    let view = cx.new(|cx| SessionView::new(conn, conversation, window, cx));
                    *slot.borrow_mut() = Some(view.clone());
                    Root::new(view, window, cx)
                }
            });
            let view = slot.borrow_mut().take().unwrap();
            cx.run_until_parked();
            (view, conversation, cx)
        }

        /// Puts something in the conversation, as a turn would.
        fn say(conversation: &Entity<Conversation>, cx: &mut VisualTestContext) {
            conversation.update(cx, |conversation, cx| {
                conversation.apply(&SequencedEvent {
                    seq: 0,
                    event: SessionEvent::Warning {
                        message: "something".into(),
                    },
                });
                cx.notify();
            });
            cx.run_until_parked();
        }

        fn generation(conversation: &Entity<Conversation>, cx: &mut VisualTestContext) -> u64 {
            conversation.read_with(cx, |conversation, _| conversation.generation)
        }

        fn type_in(view: &Entity<SessionView>, text: &str, cx: &mut VisualTestContext) {
            let input = view.read_with(cx, |view, _| view.input.clone());
            input.update_in(cx, |input, window, cx| input.focus(window, cx));
            cx.run_until_parked();
            cx.simulate_input(text);
            cx.run_until_parked();
        }

        fn prompt(view: &Entity<SessionView>, cx: &mut VisualTestContext) -> String {
            let input = view.read_with(cx, |view, _| view.input.clone());
            input.read_with(cx, |input, _| input.value().to_string())
        }

        #[gpui::test]
        fn slash_clear_clears_at_once_when_no_job_runs(cx: &mut TestAppContext) {
            let agent = TestAgent::start();
            let (view, conversation, cx) = open(&agent, cx);
            say(&conversation, cx);
            // Opening the session started its window: one generation already.
            let before = generation(&conversation, cx);
            type_in(&view, "/cl", cx);
            assert!(cx.debug_bounds("slash-clear").is_some());
            assert!(cx.debug_bounds("slash-compact").is_none());
            cx.simulate_keystrokes("enter");
            wait_until(cx, |cx| conversation.read(cx).generation == before + 1);
            assert!(!cx.update(|window, cx| window.has_active_dialog(cx)));
            assert!(conversation.read_with(cx, |c, _| c.items.is_empty()));
            assert_eq!(prompt(&view, cx), "");
        }

        #[gpui::test]
        fn slash_clear_asks_first_while_a_job_runs(cx: &mut TestAppContext) {
            let agent = TestAgent::start();
            let (view, conversation, cx) = open(&agent, cx);
            say(&conversation, cx);
            let before = generation(&conversation, cx);
            let (conn, session) = view.read_with(cx, |view, cx| {
                (view.connection.clone(), view.session_id(cx))
            });
            agent.start_job(&session, "sleep 30");
            wait_until(cx, |cx| conn.read(cx).running_jobs(Some(&session)) == 1);
            type_in(&view, "/clear", cx);
            cx.simulate_keystrokes("enter");
            cx.run_until_parked();
            assert!(cx.update(|window, cx| window.has_active_dialog(cx)));
            assert_eq!(generation(&conversation, cx), before);
            cx.simulate_keystrokes("enter");
            wait_until(cx, |cx| conversation.read(cx).generation == before + 1);
            assert!(!cx.update(|window, cx| window.has_active_dialog(cx)));
        }

        #[gpui::test]
        fn the_slash_menu_completes_and_runs_commands(cx: &mut TestAppContext) {
            let agent = TestAgent::start();
            let (view, conversation, cx) = open(&agent, cx);
            type_in(&view, "/com", cx);
            assert!(cx.debug_bounds("slash-compact").is_some());
            assert!(cx.debug_bounds("slash-comment-guard").is_some());
            cx.simulate_keystrokes("down tab");
            cx.run_until_parked();
            assert_eq!(prompt(&view, cx), "/comment-guard ");
            assert!(cx.debug_bounds("slash-comment-guard").is_none());
            cx.simulate_input("off");
            cx.simulate_keystrokes("enter");
            wait_until(cx, |cx| !conversation.read(cx).info.comment_guard);
            assert_eq!(prompt(&view, cx), "");

            type_in(&view, "/co", cx);
            cx.simulate_keystrokes("escape");
            cx.run_until_parked();
            assert!(cx.debug_bounds("slash-compact").is_none());
            assert_eq!(prompt(&view, cx), "/co");
        }

        struct StatusBar(Entity<SessionView>);

        impl Render for StatusBar {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                v_flex().size_full().justify_end().child(
                    h_flex()
                        .gap_3()
                        .children(SessionView::status_items(&self.0, cx)),
                )
            }
        }

        fn click(selector: &'static str, cx: &mut VisualTestContext) {
            let bounds = cx
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("no {selector}"));
            cx.simulate_click(bounds.center(), gpui::Modifiers::default());
            cx.run_until_parked();
        }

        #[gpui::test]
        fn the_status_bar_changes_the_settings(cx: &mut TestAppContext) {
            let agent = TestAgent::start();
            let (view, conversation, cx) = open(&agent, cx);
            let (_, cx) =
                cx.add_window_view(|window, cx| Root::new(cx.new(|_| StatusBar(view)), window, cx));
            cx.run_until_parked();

            click("status-effort", cx);
            cx.simulate_keystrokes("down enter");
            wait_until(cx, |cx| {
                conversation.read(cx).info.reasoning == ReasoningEffort::None
            });
            click("status-policy", cx);
            cx.simulate_keystrokes("down down down down enter");
            wait_until(cx, |cx| {
                conversation.read(cx).info.policy_default == PolicyAction::Deny
            });
            click("status-comment-guard", cx);
            cx.simulate_keystrokes("down down enter");
            wait_until(cx, |cx| !conversation.read(cx).info.comment_guard);

            conversation.update(cx, |conversation, cx| {
                conversation.info.archived = true;
                cx.notify();
            });
            cx.run_until_parked();
            click("status-archived", cx);
            wait_until(cx, |cx| !conversation.read(cx).info.archived);

            click("status-model", cx);
            assert!(cx.update(|window, cx| window.has_active_dialog(cx)));
        }

        #[gpui::test]
        fn the_arrow_keys_select_a_model(cx: &mut TestAppContext) {
            let mut config = loom_config::AgentConfig::default();
            let providers = &mut config.llm.providers.0;
            for provider in loom_llm::known_providers() {
                providers.insert(provider.to_string(), None);
            }
            providers.insert(
                "local".into(),
                Some(serde_json::json!({
                    "type": "openai-compatible",
                    "base_url": "http://127.0.0.1:1/v1",
                    "api": "chat",
                    "models": ["alpha", "beta", "gamma"],
                })),
            );
            let agent = TestAgent::start_with(config);
            let (view, conversation, cx) = open(&agent, cx);
            let (_, cx) =
                cx.add_window_view(|window, cx| Root::new(cx.new(|_| StatusBar(view)), window, cx));
            cx.run_until_parked();

            for (keys, model) in [
                ("down enter", "local/beta"),
                ("down down enter", "local/gamma"),
                ("down down up up enter", "local/alpha"),
                ("g a m enter", "local/gamma"),
            ] {
                click("status-model", cx);
                for _ in 0..1000 {
                    if cx.debug_bounds("picker-item-2").is_some() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                    cx.run_until_parked();
                }
                assert!(cx.debug_bounds("picker-item-2").is_some());
                cx.simulate_keystrokes(keys);
                wait_until(cx, |cx| {
                    conversation.read(cx).info.model.as_deref() == Some(model)
                });
                cx.run_until_parked();
                assert!(!cx.update(|window, cx| window.has_active_dialog(cx)));
            }
        }

        #[gpui::test]
        fn unavailable_and_wrong_commands_stay_in_the_prompt(cx: &mut TestAppContext) {
            let agent = TestAgent::start();
            let (view, conversation, cx) = open(&agent, cx);
            type_in(&view, "/compact", cx);
            cx.simulate_keystrokes("enter");
            cx.run_until_parked();
            assert_eq!(prompt(&view, cx), "/compact");
            type_in(&view, " now", cx);
            cx.simulate_keystrokes("enter");
            cx.run_until_parked();
            assert_eq!(prompt(&view, cx), "/compact now");

            let input = view.read_with(cx, |view, _| view.input.clone());
            input.update_in(cx, |input, window, cx| input.set_value("", window, cx));
            type_in(&view, "/effort extreme", cx);
            cx.simulate_keystrokes("enter");
            cx.run_until_parked();
            assert_eq!(prompt(&view, cx), "/effort extreme");
            assert!(conversation.read_with(cx, |c, _| c.items.is_empty()));
        }

        /// While a turn runs, the composer queues and steers, and lists the
        /// waiting messages, which can be taken back into it.
        #[gpui::test]
        fn a_busy_session_lists_waiting_messages(cx: &mut TestAppContext) {
            use loom_client::proto::{ContentPart, Delivery, PendingMessage, SessionState};

            let agent = TestAgent::start();
            let (view, conversation, cx) = open(&agent, cx);
            assert!(cx.debug_bounds("pending-4").is_none());
            let message = PendingMessage {
                id: 4,
                content: vec![ContentPart::text("then this")],
                delivery: Delivery::Steer,
            };
            conversation.update(cx, |conversation, cx| {
                for event in [
                    SessionEvent::StateChanged {
                        state: SessionState::Thinking,
                    },
                    SessionEvent::PendingAdded {
                        message: message.clone(),
                    },
                ] {
                    conversation.apply(&SequencedEvent { seq: 0, event });
                }
                cx.notify();
            });
            cx.run_until_parked();
            assert!(cx.debug_bounds("pending-4").is_some());
            assert!(view.read_with(cx, |view, _| view.busy_placeholder));

            let input = view.read_with(cx, |view, _| view.input.clone());
            input.update_in(cx, |input, window, cx| input.set_value("first", window, cx));
            view.update_in(cx, |view, window, cx| {
                view.restore(message.content, window, cx)
            });
            assert_eq!(
                input.read_with(cx, |input, _| input.value().to_string()),
                "first\n\nthen this"
            );
        }

        #[gpui::test]
        fn alt_arrows_move_the_cursor_by_word(cx: &mut TestAppContext) {
            let agent = TestAgent::start();
            let (view, _, cx) = open(&agent, cx);
            let input = view.read_with(cx, |view, _| view.input.clone());
            input.update_in(cx, |input, window, cx| {
                input.set_value("one two three", window, cx);
                input.focus(window, cx);
            });
            cx.run_until_parked();
            cx.simulate_keystrokes("ctrl-end alt-left alt-left");
            cx.simulate_input("X");
            cx.simulate_keystrokes("alt-right");
            cx.simulate_input("Y");
            assert_eq!(
                input.read_with(cx, |input, _| input.value().to_string()),
                "one XtwoY three"
            );
        }
    }

    #[test]
    fn limit_levels_follow_the_reference_thresholds() {
        assert_eq!(limit_level(0), LimitLevel::Low);
        assert_eq!(limit_level(69), LimitLevel::Low);
        assert_eq!(limit_level(70), LimitLevel::High);
        assert_eq!(limit_level(89), LimitLevel::High);
        assert_eq!(limit_level(90), LimitLevel::Critical);
        assert_eq!(limit_level(100), LimitLevel::Critical);
    }

    #[test]
    fn reset_countdowns_use_two_units() {
        assert_eq!(format_until(30), "under a minute");
        assert_eq!(format_until(45 * 60), "45m");
        assert_eq!(format_until(2 * 3600), "2h");
        assert_eq!(format_until(2 * 3600 + 13 * 60 + 5), "2h 13m");
        assert_eq!(format_until(86_400 + 30 * 60), "1d");
        assert_eq!(format_until(3 * 86_400 + 4 * 3600 + 59 * 60), "3d 4h");
    }

    #[test]
    fn limits_tooltip_lists_every_limit_and_the_error() {
        let limit = |label: &str, used, detail: Option<&str>, resets_at| UsageLimit {
            label: label.into(),
            used_percent: used,
            detail: detail.map(str::to_owned),
            resets_at,
            headline: true,
        };
        let mut state = UsageState::default();
        state.limits = Some(Rc::new(loom_client::proto::UsageLimits {
            limits: vec![
                limit("5h", Some(23), None, Some(1000 + 2 * 3600 + 13 * 60)),
                limit("weekly", Some(41), None, None),
                limit("extra usage", Some(12), Some("$12.34 / $100.00"), None),
                limit("credits", None, Some("1,234 left"), None),
            ],
        }));
        state.error = Some("HTTP 429".into());
        assert_eq!(
            limits_tooltip("anthropic", &state, 1000),
            "Plan usage limits for anthropic\n\
             5h: 23% used, resets in 2h 13m\n\
             weekly: 41% used\n\
             extra usage: 12% used ($12.34 / $100.00)\n\
             credits: 1,234 left\n\
             Could not refresh: HTTP 429"
        );
        assert_eq!(
            limit_value(&state.limits.as_ref().unwrap().limits[3]),
            "1,234 left"
        );
    }

    #[test]
    fn compact_counts() {
        let cases = [
            (0, "0"),
            (862, "862"),
            (999, "999"),
            (1_000, "1K"),
            (7_500, "7.5K"),
            (75_862, "75.9K"),
            (99_949, "99.9K"),
            (99_950, "100K"),
            (175_862, "176K"),
            (999_499, "999K"),
            (999_500, "1M"),
            (1_234_567, "1.2M"),
            (250_000_000, "250M"),
        ];
        for (n, text) in cases {
            assert_eq!(compact_count(n), text, "{n}");
        }
    }

    #[test]
    fn the_context_shows_the_context_window_when_it_is_known() {
        assert_eq!(context_label(48_000, Some(1_000_000)), "48K / 1M");
        assert_eq!(context_label(75_862, Some(200_000)), "75.9K / 200K");
        assert_eq!(context_label(75_862, None), "75.9K");
        assert_eq!(
            context_tooltip(75_862, Some(200_000)),
            "Context: 75,862 tokens after the last response, of a context window of 200,000 tokens"
        );
        assert_eq!(
            context_tooltip(75_862, None),
            "Context: 75,862 tokens after the last response"
        );
    }

    #[test]
    fn grouped_digits() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(75_862), "75,862");
        assert_eq!(grouped(1_234_567), "1,234,567");
    }
}
