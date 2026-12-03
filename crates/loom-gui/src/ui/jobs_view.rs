use std::collections::HashSet;
use std::time::{Duration, Instant};

use gpui::{
    Action, AsyncWindowContext, Context, Entity, InteractiveElement, IntoElement, ParentElement,
    Render, StatefulInteractiveElement, Styled, Subscription, Task, Window, div,
    prelude::FluentBuilder,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::{ActiveTheme, Disableable, Icon, IconName, Sizable, h_flex, v_flex};
use loom_client::proto::{JobId, JobInfo};
use loom_view_model::codespaces::short_id;
use loom_view_model::jobs;

use crate::state::{AgentConnection, ConnectionEvent};
use crate::ui::notify;

const POLL: Duration = Duration::from_secs(2);

#[derive(Clone, PartialEq, Action)]
#[action(namespace = loom, no_json)]
pub struct ShowJob {
    pub id: JobId,
}

pub struct JobsView {
    connection: Entity<AgentConnection>,
    selected: Option<JobId>,
    stopping: HashSet<JobId>,
    shown: Option<Instant>,
    _poll: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl JobsView {
    pub fn new(connection: Entity<AgentConnection>, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![
            cx.observe(&connection, |_, _, cx| cx.notify()),
            cx.subscribe(&connection, |this, _, event, cx| {
                if let ConnectionEvent::JobsChanged = event {
                    this.stopping.retain(|id| {
                        this.connection
                            .read(cx)
                            .jobs
                            .iter()
                            .any(|job| job.id == *id && job.is_running())
                    });
                    cx.notify();
                }
            }),
        ];
        let poll = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                let alive = this.update(cx, |this, cx| {
                    if this.shown.is_some_and(|shown| shown.elapsed() < POLL * 2) {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    return;
                }
            }
        });
        Self {
            connection,
            selected: None,
            stopping: HashSet::new(),
            shown: None,
            _poll: poll,
            _subscriptions: subscriptions,
        }
    }

    pub fn selected(&self) -> Option<JobId> {
        self.selected
    }

    pub fn select(&mut self, job: Option<JobId>, cx: &mut Context<Self>) {
        if self.selected != job {
            self.selected = job;
            cx.notify();
        }
    }

    pub fn stop(&mut self, job: JobId, window: &mut Window, cx: &mut Context<Self>) {
        if !self.stopping.insert(job) {
            return;
        }
        let task = self.connection.read(cx).stop_job(job);
        cx.spawn_in(window, async move |this, cx: &mut AsyncWindowContext| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(Err(err)) = result {
                    this.stopping.remove(&job);
                    notify::error(window, cx, format!("Could not stop job {job}: {err}"));
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn session_title(&self, job: &JobInfo, cx: &Context<Self>) -> String {
        self.connection
            .read(cx)
            .sessions
            .iter()
            .find(|s| s.id == job.session)
            .and_then(|s| s.title.clone())
            .unwrap_or_else(|| format!("Session {}", short_id(&job.session.0)))
    }

    fn render_job(&self, job: &JobInfo, now: u64, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let id = job.id;
        let selected = self.selected == Some(id);
        let (icon, color) = match job {
            job if job.is_running() => (IconName::LoaderCircle, theme.info),
            job if jobs::succeeded(job) => (IconName::CircleCheck, theme.success),
            _ => (IconName::CircleX, theme.danger),
        };
        let stopping = self.stopping.contains(&id);
        h_flex()
            .id(("job", id as usize))
            .debug_selector(move || format!("job-{id}"))
            .w_full()
            .px_3()
            .py_1()
            .gap_2()
            .text_sm()
            .cursor_pointer()
            .when(selected, |el| el.bg(theme.list_active))
            .hover(|el| el.bg(theme.list_hover))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.select(Some(id), cx);
                window.dispatch_action(Box::new(ShowJob { id }), cx);
            }))
            .child(Icon::new(icon).small().text_color(color))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .font_family(theme.mono_font_family.clone())
                            .text_size(theme.mono_font_size)
                            .child(jobs::title(job)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(format!(
                                "{} · {}",
                                jobs::detail(job, now),
                                self.session_title(job, cx)
                            )),
                    ),
            )
            .when(job.is_running(), |el| {
                el.child(
                    Button::new(("stop-job", id as usize))
                        .debug_selector(move || format!("stop-job-{id}"))
                        .ghost()
                        .xsmall()
                        .icon(Icon::new(gpui_kit_assets::IconName::CircleStop))
                        .tooltip("Stop the job")
                        .disabled(stopping)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.stop(id, window, cx)
                        })),
                )
            })
    }
}

impl Render for JobsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.shown = Some(Instant::now());
        let theme = cx.theme().clone();
        let now = crate::ui::settings::now_unix();
        let list = jobs::sorted(&self.connection.read(cx).jobs);
        v_flex()
            .id("jobs")
            .size_full()
            .overflow_y_scroll()
            .when(list.is_empty(), |el| {
                el.child(
                    div()
                        .p_3()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(
                            "No background jobs. A session starts one when it runs a long \
                             command, such as a server or a build, in the background.",
                        ),
                )
            })
            .child(
                v_flex().w_full().py_1().children(
                    list.iter()
                        .map(|job| self.render_job(job, now, cx).into_any_element())
                        .collect::<Vec<_>>(),
                ),
            )
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{AppContext, TestAppContext, VisualTestContext};
    use gpui_component::Root;
    use loom_client::proto::JobState;

    use super::*;
    use crate::test_agent::{TestAgent, wait_until};

    fn open<'a>(
        agent: &TestAgent,
        cx: &'a mut TestAppContext,
    ) -> (
        Entity<AgentConnection>,
        Entity<JobsView>,
        &'a mut VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let conn = agent.connect(cx);
        let slot = Rc::new(RefCell::new(None));
        let (_, cx) = cx.add_window_view({
            let (slot, conn) = (slot.clone(), conn.clone());
            move |window, cx| {
                let view = cx.new(|cx| JobsView::new(conn, cx));
                *slot.borrow_mut() = Some(view.clone());
                Root::new(view, window, cx)
            }
        });
        let view = slot.borrow_mut().take().unwrap();
        (conn, view, cx)
    }

    #[gpui::test]
    fn jobs_are_listed_selected_and_stopped(cx: &mut TestAppContext) {
        let agent = TestAgent::start();
        let (conn, view, cx) = open(&agent, cx);
        let client = conn.read_with(cx, |conn, _| conn.client.clone());
        let session = agent
            .block_on(async move { client.create_session(None).await })
            .unwrap();
        let id = agent.start_job(&session.id, "sleep 30");
        wait_until(cx, |cx| conn.read(cx).running_jobs(None) == 1);
        cx.run_until_parked();
        assert!(cx.debug_bounds("job-1").is_some());

        let row = cx.debug_bounds("job-1").unwrap();
        cx.simulate_click(row.center(), gpui::Modifiers::default());
        assert_eq!(view.read_with(cx, |view, _| view.selected()), Some(id));

        view.update_in(cx, |view, window, cx| view.stop(id, window, cx));
        wait_until(cx, |cx| {
            conn.read(cx)
                .jobs
                .iter()
                .any(|job| job.id == id && job.state == JobState::Stopped)
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("stop-job-1").is_none());
    }
}
