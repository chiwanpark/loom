use std::time::{Duration, Instant};

use gpui::{
    App, AppContext, AsyncWindowContext, ClipboardItem, Context, Entity, FocusHandle, Focusable,
    FontWeight, InteractiveElement, IntoElement, ParentElement, Render, Styled, Subscription, Task,
    Window, div, point, prelude::FluentBuilder, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Editor, EditorState};
use gpui_component::{ActiveTheme, Disableable, Icon, IconName, RopeExt, Sizable, h_flex, v_flex};
use loom_client::proto::{JobId, JobInfo, JobOutput};
use loom_view_model::jobs;

use crate::state::{AgentConnection, ConnectionEvent};
use crate::ui::file_view::{human_size, wrap_button};
use crate::ui::notify;
use crate::ui::workspace::ToggleLineWrap;

pub(crate) const CONTEXT: &str = "JobOutputView";

const POLL: Duration = Duration::from_secs(1);
const READ_BYTES: u32 = 512 * 1024;
const KEEP_BYTES: usize = 2 * 1024 * 1024;

pub struct JobOutputView {
    connection: Entity<AgentConnection>,
    job: JobId,
    editor: Entity<EditorState>,
    data: Vec<u8>,
    start: u64,
    loaded: bool,
    error: Option<String>,
    loading: bool,
    stopping: bool,
    wrap: bool,
    shown: Option<Instant>,
    focus: FocusHandle,
    _poll: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl JobOutputView {
    pub fn new(
        connection: Entity<AgentConnection>,
        job: JobId,
        wrap: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("text")
                .line_number(false)
                .searchable(true)
                .soft_wrap(wrap)
                .scroll_beyond_last_line(Some(0))
        });
        let subscriptions = vec![
            cx.observe(&connection, |_, _, cx| cx.notify()),
            cx.subscribe_in(&connection, window, |this, _, event, window, cx| {
                if let ConnectionEvent::JobsChanged = event {
                    if !this.info(cx).is_some_and(|job| job.is_running()) {
                        this.stopping = false;
                    }
                    this.read(window, cx);
                }
            }),
        ];
        let poll = cx.spawn_in(window, async move |this, cx: &mut AsyncWindowContext| {
            loop {
                cx.background_executor().timer(POLL).await;
                let alive = this.update_in(cx, |this, window, cx| {
                    if this.shown.is_some_and(|shown| shown.elapsed() < POLL * 2) {
                        if this.info(cx).is_some_and(|job| job.is_running()) {
                            this.read(window, cx);
                        }
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    return;
                }
            }
        });
        let mut this = Self {
            connection,
            job,
            editor,
            data: Vec::new(),
            start: 0,
            loaded: false,
            error: None,
            loading: false,
            stopping: false,
            wrap,
            shown: None,
            focus: cx.focus_handle(),
            _poll: poll,
            _subscriptions: subscriptions,
        };
        this.read(window, cx);
        this
    }

    pub fn job(&self) -> JobId {
        self.job
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded && !self.loading
    }

    pub fn text(&self, cx: &App) -> String {
        self.editor.read(cx).text().to_string()
    }

    pub fn editor_focus(&self, cx: &App) -> FocusHandle {
        self.editor.read(cx).focus_handle(cx)
    }

    fn info(&self, cx: &App) -> Option<JobInfo> {
        self.connection
            .read(cx)
            .jobs
            .iter()
            .find(|job| job.id == self.job)
            .cloned()
    }

    pub fn title(&self, cx: &App) -> String {
        match self.info(cx) {
            Some(job) => format!("Job {} · {}", self.job, jobs::title(&job)),
            None => format!("Job {}", self.job),
        }
    }

    pub fn toggle_wrap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.wrap = !self.wrap;
        let wrap = self.wrap;
        self.editor
            .update(cx, |editor, cx| editor.set_soft_wrap(wrap, window, cx));
        cx.notify();
    }

    pub fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.read(window, cx);
    }

    fn read(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        self.loading = true;
        let offset = self.loaded.then(|| self.start + self.data.len() as u64);
        let task = self
            .connection
            .read(cx)
            .read_job_output(self.job, offset, READ_BYTES);
        cx.spawn_in(window, async move |this, cx: &mut AsyncWindowContext| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.loading = false;
                match result {
                    Some(Ok(output)) => this.received(output, window, cx),
                    Some(Err(err)) => this.error = Some(err.to_string()),
                    None => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn received(&mut self, output: JobOutput, window: &mut Window, cx: &mut Context<Self>) {
        let first = !self.loaded;
        if first || output.offset != self.start + self.data.len() as u64 {
            self.data.clear();
            self.start = output.offset;
        }
        self.loaded = true;
        self.error = None;
        let changed = first || !output.data.is_empty();
        self.data.extend_from_slice(&output.data);
        if self.data.len() > KEEP_BYTES {
            let cut = self.data.len() - KEEP_BYTES;
            self.data.drain(..cut);
            self.start += cut as u64;
        }
        if changed {
            self.show_text(window, cx);
        }
        if self.start + (self.data.len() as u64) < output.size {
            self.read(window, cx);
        }
    }

    fn show_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = jobs::plain_output(&self.data, self.start == 0);
        self.editor.update(cx, |editor, cx| {
            if *editor.text() == text.as_str() {
                return;
            }
            let lines = editor.text().lines_len();
            let follow = editor
                .visible_row_range()
                .is_none_or(|rows| rows.end >= lines);
            let offset = editor.scroll_offset();
            editor.set_value(text, window, cx);
            let y = if follow {
                px(-1_000_000_000.)
            } else {
                offset.y
            };
            editor.set_scroll_offset(point(offset.x, y), cx);
        });
    }

    fn stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.stopping {
            return;
        }
        self.stopping = true;
        let job = self.job;
        let task = self.connection.read(cx).stop_job(job);
        cx.spawn_in(window, async move |this, cx: &mut AsyncWindowContext| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(Err(err)) = result {
                    this.stopping = false;
                    notify::error(window, cx, format!("Could not stop job {job}: {err}"));
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Focusable for JobOutputView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for JobOutputView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.shown = Some(Instant::now());
        let theme = cx.theme().clone();
        let now = crate::ui::settings::now_unix();
        let info = self.info(cx);
        let running = info.as_ref().is_some_and(|job| job.is_running());
        let command = info
            .as_ref()
            .map(jobs::title)
            .unwrap_or_else(|| format!("Job {}", self.job));
        let mut detail = match &info {
            Some(job) => jobs::detail(job, now),
            None => format!("Job {} · not found", self.job),
        };
        if self.start > 0 {
            detail.push_str(&format!(
                " · showing the last {}",
                human_size(self.data.len() as u64)
            ));
        }
        let log = info.as_ref().map(|job| job.log.display().to_string());
        let message = match (&self.error, self.loaded) {
            (Some(error), false) => Some(format!("Could not read the output: {error}")),
            (None, false) => Some("Reading the output…".to_string()),
            (_, true) if self.data.is_empty() => Some("No output yet.".to_string()),
            _ => None,
        };
        let again = self
            .error
            .clone()
            .filter(|_| self.loaded)
            .map(|error| format!("Could not read the output again: {error}"));
        let editor = self.editor.clone();
        v_flex()
            .size_full()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(
                cx.listener(|this, _: &ToggleLineWrap, window, cx| this.toggle_wrap(window, cx)),
            )
            .child(
                h_flex()
                    .w_full()
                    .px_3()
                    .py_1()
                    .gap_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .id("job-output-title")
                            .debug_selector(|| "job-output-title".into())
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .font_family(theme.mono_font_family.clone())
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(command),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(detail),
                    )
                    .child(
                        wrap_button("job-output-wrap", self.wrap).on_click(
                            cx.listener(|this, _, window, cx| this.toggle_wrap(window, cx)),
                        ),
                    )
                    .child(
                        Button::new("copy-job-output")
                            .ghost()
                            .xsmall()
                            .icon(Icon::new(IconName::Copy))
                            .tooltip("Copy the output")
                            .on_click(move |_, _, cx| {
                                let text = editor.read(cx).text().to_string();
                                cx.write_to_clipboard(ClipboardItem::new_string(text))
                            }),
                    )
                    .when(running, |el| {
                        el.child(
                            Button::new("stop-job-output")
                                .debug_selector(|| "stop-job-output".into())
                                .ghost()
                                .xsmall()
                                .icon(Icon::new(gpui_kit_assets::IconName::CircleStop))
                                .tooltip("Stop the job")
                                .disabled(self.stopping)
                                .on_click(cx.listener(|this, _, window, cx| this.stop(window, cx))),
                        )
                    })
                    .child(
                        Button::new("refresh-job-output")
                            .ghost()
                            .xsmall()
                            .icon(Icon::new(IconName::RefreshCw))
                            .tooltip("Read the output again")
                            .disabled(self.loading)
                            .on_click(cx.listener(|this, _, window, cx| this.reload(window, cx))),
                    ),
            )
            .when_some(log, |el, log| {
                el.child(
                    div()
                        .w_full()
                        .px_3()
                        .py_1()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .border_b_1()
                        .border_color(theme.border)
                        .child(format!("Full output: {log}")),
                )
            })
            .when_some(again, |el, again| {
                el.child(
                    div()
                        .w_full()
                        .px_3()
                        .py_1()
                        .text_xs()
                        .text_color(theme.danger)
                        .child(again),
                )
            })
            .when_some(message.clone(), |el, message| {
                el.child(
                    div()
                        .p_4()
                        .text_color(theme.muted_foreground)
                        .child(message),
                )
            })
            .when(message.is_none(), |el| {
                el.child(
                    div()
                        .debug_selector(|| "job-output".into())
                        .flex_1()
                        .min_h_0()
                        .child(
                            Editor::new(&self.editor)
                                .readonly(true)
                                .bordered(false)
                                .appearance(false)
                                .h_full()
                                .small(),
                        ),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{TestAppContext, VisualTestContext};
    use gpui_component::Root;
    use loom_client::proto::JobState;

    use super::*;
    use crate::test_agent::{TestAgent, wait_until};

    fn open<'a>(
        agent: &TestAgent,
        command: &str,
        cx: &'a mut TestAppContext,
    ) -> (
        Entity<AgentConnection>,
        Entity<JobOutputView>,
        &'a mut VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let conn = agent.connect(cx);
        let client = conn.read_with(cx, |conn, _| conn.client.clone());
        let session = agent
            .block_on(async move { client.create_session(None).await })
            .unwrap();
        let job = agent.start_job(&session.id, command);
        let slot = Rc::new(RefCell::new(None));
        let (_, cx) = cx.add_window_view({
            let (slot, conn) = (slot.clone(), conn.clone());
            move |window, cx| {
                let view = cx.new(|cx| JobOutputView::new(conn, job, true, window, cx));
                *slot.borrow_mut() = Some(view.clone());
                Root::new(view, window, cx)
            }
        });
        let view = slot.borrow_mut().take().unwrap();
        (conn, view, cx)
    }

    fn read_until(
        view: &Entity<JobOutputView>,
        cx: &mut VisualTestContext,
        done: impl Fn(&str) -> bool,
    ) {
        for _ in 0..200 {
            view.update_in(cx, |view, window, cx| view.reload(window, cx));
            wait_until(cx, |cx| view.read(cx).is_loaded());
            if done(&view.read_with(cx, |view, cx| view.text(cx))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("the output never matched");
    }

    #[gpui::test]
    fn follows_the_output_of_a_running_job_and_stops_it(cx: &mut TestAppContext) {
        let agent = TestAgent::start();
        let (conn, view, cx) = open(
            &agent,
            "printf '\\033[1mready\\033[0m\\n'; sleep 1; echo more; sleep 30",
            cx,
        );
        read_until(&view, cx, |text| text == "ready");
        read_until(&view, cx, |text| text == "ready\nmore");
        assert!(cx.debug_bounds("job-output").is_some());
        assert!(
            view.read_with(cx, |view, cx| view.title(cx))
                .starts_with("Job 1 · printf")
        );

        let stop = cx.debug_bounds("stop-job-output").unwrap();
        cx.simulate_click(stop.center(), gpui::Modifiers::default());
        wait_until(cx, |cx| {
            conn.read(cx)
                .jobs
                .iter()
                .any(|job| job.id == 1 && job.state == JobState::Stopped)
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("stop-job-output").is_none());
    }

    #[gpui::test]
    fn keeps_only_the_end_of_a_long_output(cx: &mut TestAppContext) {
        let agent = TestAgent::start();
        let (_, view, cx) = open(&agent, "seq 1 400000", cx);
        read_until(&view, cx, |text| text.ends_with("\n400000"));
        let (start, text) = view.read_with(cx, |view, cx| (view.start, view.text(cx)));
        assert!(start > 0);
        assert!(!text.starts_with("1\n"));
    }
}
