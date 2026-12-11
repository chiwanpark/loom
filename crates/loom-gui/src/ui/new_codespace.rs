use std::rc::Rc;

use gpui::{
    App, AppContext, AsyncWindowContext, ClickEvent, Context, Entity, FontWeight,
    InteractiveElement, IntoElement, ParentElement, Render, StatefulInteractiveElement, Styled,
    Subscription, Window, div, prelude::FluentBuilder, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Input, InputState, Textarea, TextareaState};
use gpui_component::menu::{DropdownMenu, PopupMenuItem};
use gpui_component::{ActiveTheme, Disableable, Sizable, WindowExt, h_flex, v_flex};
use loom_client::OracleClient;
use loom_client::oracle_proto::{
    Codespace, CodespaceState, FirstMessage, Host, Models, NamedEnvironment, Preset, valid_name,
};
use loom_view_model::codespaces::{
    NewCodespaceDefaults, format_gib, format_memory, new_codespace_defaults, parse_gib,
    state_label, title, whole_gib,
};
use loom_view_model::settings::defaults_label;

use crate::backend::Backend;
use crate::oracle::OracleLink;
use crate::ui::number::{NumberSpec, number_input, number_state, set_number_max};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewCodespaceRequest {
    pub environment: String,
    pub name: String,
    pub preset: String,
    pub cpus: u32,
    pub memory_mib: u64,
    pub first_message: Option<FirstMessage>,
}

pub type OnCreate = Rc<dyn Fn(NewCodespaceRequest, &mut Window, &mut App)>;
pub type OnOpen = Rc<dyn Fn(&mut Window, &mut App)>;

pub struct NewCodespaceForm {
    pub oracle: String,
    pub environments: Vec<NamedEnvironment>,
    pub environment: Option<String>,
    pub presets: Vec<Preset>,
    pub hosts: Vec<Host>,
    pub codespaces: Vec<Codespace>,
}

impl NewCodespaceForm {
    fn environment(&self, name: &str) -> Option<&NamedEnvironment> {
        self.environments.iter().find(|e| e.name == name)
    }

    fn host_limits(&self, environment: Option<&str>) -> (Option<f64>, Option<f64>) {
        let report = environment
            .and_then(|name| self.environment(name))
            .and_then(|e| self.hosts.iter().find(|h| h.name == e.environment.host))
            .and_then(|h| h.report.as_ref());
        let cpus = report.map(|r| f64::from(r.cpus.max(1)));
        (cpus, report.map(|r| whole_gib(r.memory_mib) as f64))
    }
}

pub struct NewCodespaceView {
    form: NewCodespaceForm,
    environment: Option<String>,
    defaults: NewCodespaceDefaults,
    name: Entity<InputState>,
    preset: Option<String>,
    initial_preset: Option<String>,
    cpus: Entity<InputState>,
    memory: Entity<InputState>,
    message: Entity<TextareaState>,
    model: Option<String>,
    models: Option<Models>,
    model_picked: bool,
    error: Option<String>,
    client: OracleClient,
    backend: Backend,
    on_create: OnCreate,
    generation: u64,
    _subscriptions: Vec<Subscription>,
}

impl NewCodespaceView {
    fn is_changed(&self, cx: &App) -> bool {
        self.preset != self.initial_preset
            || self.model_picked
            || self.environment != self.form.environment
            || !self.name.read(cx).value().trim().is_empty()
            || self.cpus.read(cx).value().trim() != self.defaults.cpus.to_string()
            || self.memory.read(cx).value().trim() != format_gib(self.defaults.memory_mib)
            || !self.message.read(cx).value().trim().is_empty()
    }

    fn defaults_of(form: &NewCodespaceForm, environment: Option<&str>) -> NewCodespaceDefaults {
        match environment.and_then(|name| form.environment(name)) {
            Some(found) => new_codespace_defaults(&form.codespaces, found),
            None => NewCodespaceDefaults {
                preset: None,
                cpus: loom_client::oracle_proto::DEFAULT_CPUS,
                memory_mib: loom_client::oracle_proto::DEFAULT_MEMORY_MIB,
            },
        }
    }

    fn choose_environment(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let defaults = Self::defaults_of(&self.form, Some(&name));
        let (max_cpus, max_memory) = self.form.host_limits(Some(&name));
        set_number_max(&self.cpus, max_cpus, window, cx);
        set_number_max(&self.memory, max_memory, window, cx);
        self.cpus.update(cx, |input, cx| {
            input.set_value(defaults.cpus.to_string(), window, cx)
        });
        self.memory.update(cx, |input, cx| {
            input.set_value(format_gib(defaults.memory_mib), window, cx)
        });
        if let Some(preset) = defaults
            .preset
            .clone()
            .filter(|p| self.form.presets.iter().any(|known| &known.name == p))
            && self.preset.as_ref() != Some(&preset)
        {
            self.choose_preset(preset, window, cx);
        }
        self.defaults = defaults;
        self.environment = Some(name);
        self.error = None;
        cx.notify();
    }

    fn choose_preset(&mut self, preset: String, window: &mut Window, cx: &mut Context<Self>) {
        self.preset = Some(preset.clone());
        self.model = None;
        self.model_picked = false;
        self.models = None;
        self.generation += 1;
        let generation = self.generation;
        let client = self.client.clone();
        let task = self
            .backend
            .run(async move { client.models(&preset).await.ok() });
        cx.spawn_in(window, async move |this, cx: &mut AsyncWindowContext| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                if let Some(Some(models)) = result {
                    this.model = models.default_model.clone();
                    this.models = Some(models);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(environment) = self.environment.clone() else {
            self.error = Some("Select an environment.".to_owned());
            cx.notify();
            return;
        };
        let name = self.name.read(cx).value().trim().to_owned();
        if name.is_empty() {
            self.error = Some("Give the codespace a name.".to_owned());
            cx.notify();
            return;
        }
        if !valid_name(&name) {
            self.error = Some(
                "Use 1 to 40 lowercase letters, digits, and dashes for the name, and start with a letter.".to_owned(),
            );
            cx.notify();
            return;
        }
        let Some(preset) = self.preset.clone() else {
            self.error = Some("Select a preset.".to_owned());
            cx.notify();
            return;
        };
        let cpus = self.cpus.read(cx).value().trim().to_owned();
        let Some(cpus) = cpus.parse::<u32>().ok().filter(|n| *n > 0) else {
            self.error = Some(format!("{cpus:?} is not a number of CPUs."));
            cx.notify();
            return;
        };
        let memory = self.memory.read(cx).value().trim().to_owned();
        let Some(memory_mib) = parse_gib(&memory) else {
            self.error = Some(format!(
                "{memory:?} is not an amount of memory in GiB, such as 4 or 0.5."
            ));
            cx.notify();
            return;
        };
        let text = self.message.read(cx).value().trim().to_owned();
        let first_message = (!text.is_empty()).then(|| FirstMessage {
            text,
            model: self.model.clone(),
        });
        let request = NewCodespaceRequest {
            environment,
            name,
            preset,
            cpus,
            memory_mib,
            first_message,
        };
        window.close_dialog(cx);
        (self.on_create)(request, window, cx);
    }

    fn preset_info(&self) -> Option<&Preset> {
        let name = self.preset.as_deref()?;
        self.form.presets.iter().find(|p| p.name == name)
    }

    fn render_environment_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let items: Vec<(String, String)> = self
            .form
            .environments
            .iter()
            .map(|e| {
                let label = if e.default {
                    format!("{} (default) · {}", e.name, e.environment.host)
                } else {
                    format!("{} · {}", e.name, e.environment.host)
                };
                (e.name.clone(), label)
            })
            .collect();
        let current = self.environment.clone();
        let label = current
            .clone()
            .unwrap_or_else(|| "Select an environment".to_owned());
        let this = cx.entity().downgrade();
        Button::new("codespace-environment")
            .outline()
            .small()
            .label(label)
            .dropdown_menu(move |mut menu, _, _| {
                for (name, label) in &items {
                    let this = this.clone();
                    let picked = name.clone();
                    menu = menu.item(
                        PopupMenuItem::new(label.clone())
                            .checked(current.as_deref() == Some(name))
                            .on_click(move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                                let _ = this.update(cx, |view, cx| {
                                    view.choose_environment(picked.clone(), window, cx)
                                });
                            }),
                    );
                }
                menu
            })
    }

    fn render_preset_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let names: Vec<String> = self.form.presets.iter().map(|p| p.name.clone()).collect();
        let current = self.preset.clone();
        let label = current
            .clone()
            .unwrap_or_else(|| "Select a preset".to_owned());
        let this = cx.entity().downgrade();
        Button::new("codespace-preset")
            .outline()
            .small()
            .label(label)
            .dropdown_menu(move |mut menu, _, _| {
                let pick = |preset: String| {
                    let this = this.clone();
                    move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                        let _ = this.update(cx, |view, cx| {
                            view.choose_preset(preset.clone(), window, cx)
                        });
                    }
                };
                for name in &names {
                    menu = menu.item(
                        PopupMenuItem::new(name.clone())
                            .checked(current.as_deref() == Some(name))
                            .on_click(pick(name.clone())),
                    );
                }
                menu
            })
    }

    fn render_model_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let models: Vec<(String, String)> = self
            .models
            .as_ref()
            .map(|m| {
                m.models
                    .iter()
                    .map(|model| {
                        let id = model.id.clone();
                        let name = model.display_name.clone().unwrap_or_else(|| id.clone());
                        let label = match &model.account {
                            Some(account) => format!("{name} ({}, {account})", model.provider),
                            None => format!("{name} ({})", model.provider),
                        };
                        (id, label)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let current = self.model.clone();
        let label = current
            .as_ref()
            .and_then(|id| models.iter().find(|(m, _)| m == id).map(|(_, l)| l.clone()))
            .or_else(|| current.clone())
            .unwrap_or_else(|| "Default model of the agent".to_owned());
        let this = cx.entity().downgrade();
        Button::new("codespace-model")
            .outline()
            .small()
            .label(label)
            .dropdown_menu(move |mut menu, _, _| {
                let pick = |model: Option<String>| {
                    let this = this.clone();
                    move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                        let _ = this.update(cx, |view, cx| {
                            view.model = model.clone();
                            view.model_picked = true;
                            cx.notify();
                        });
                    }
                };
                for (id, label) in &models {
                    menu = menu.item(
                        PopupMenuItem::new(label.clone())
                            .checked(current.as_deref() == Some(id))
                            .on_click(pick(Some(id.clone()))),
                    );
                }
                menu.separator().item(
                    PopupMenuItem::new("Default model of the agent")
                        .checked(current.is_none())
                        .on_click(pick(None)),
                )
            })
    }
}

impl Render for NewCodespaceView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let label = |text: &'static str| div().text_sm().child(text);
        let note = |text: String| {
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .whitespace_normal()
                .child(text)
        };
        let environment = self
            .environment
            .as_deref()
            .and_then(|name| self.form.environment(name));
        let host_name = environment.map(|e| e.environment.host.clone());
        let host = host_name
            .as_ref()
            .map(
                |name| match self.form.hosts.iter().find(|h| &h.name == name) {
                    Some(host) => {
                        let state = if host.connected {
                            "connected"
                        } else {
                            "not connected"
                        };
                        match &host.report {
                            Some(report) => format!(
                                "The codespace runs on the host {} ({state}, {} CPUs, {}).",
                                host.name,
                                report.cpus,
                                format_memory(report.memory_mib)
                            ),
                            None => {
                                format!("The codespace runs on the host {} ({state}).", host.name)
                            }
                        }
                    }
                    None => format!("The codespace runs on the host {name}."),
                },
            )
            .unwrap_or_default();
        let accounts = self.preset_info().map(|preset| {
            if preset.model_accounts.is_empty() {
                "The preset names no model accounts.".to_owned()
            } else {
                let accounts: Vec<String> = preset
                    .model_accounts
                    .iter()
                    .map(|(provider, account)| format!("{provider}: {account}"))
                    .collect();
                format!("Model accounts: {}.", accounts.join(", "))
            }
        });
        let model_errors = self
            .models
            .as_ref()
            .map(|m| m.errors.clone())
            .unwrap_or_default();
        let defaults = environment.and_then(|e| defaults_label(&e.environment.defaults));
        let startup = environment.is_some_and(|e| e.environment.startup_script.is_some());
        let no_presets = self.form.presets.is_empty();
        let no_environments = self.form.environments.is_empty();
        let typed = self.name.read(cx).value().trim().to_owned();
        let shown = environment
            .map(|e| {
                format!(
                    "{} / {}",
                    e.name,
                    if typed.is_empty() { "…" } else { &typed }
                )
            })
            .unwrap_or_default();
        v_flex()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .whitespace_normal()
                    .child(format!(
                        "Start a codespace on the oracle {}. {host}",
                        self.form.oracle
                    )),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(label("Environment"))
                    .child(h_flex().child(self.render_environment_menu(cx)))
                    .when(no_environments, |el| {
                        el.child(
                            div()
                                .text_xs()
                                .text_color(theme.warning)
                                .whitespace_normal()
                                .child("The oracle has no environments. Make an environment in the oracle settings first."),
                        )
                    }),
            )
            .when_some(defaults, |el, defaults| {
                el.child(note(format!("Defaults of the environment: {defaults}.")))
            })
            .when(startup, |el| {
                el.child(note(
                    "The agent runs the startup script of the environment when the codespace starts."
                        .to_owned(),
                ))
            })
            .child(
                v_flex()
                    .gap_1()
                    .debug_selector(|| "codespace-name".into())
                    .child(label("Name"))
                    .child(Input::new(&self.name))
                    .when(!shown.is_empty(), |el| {
                        el.child(note(format!(
                            "The codespace shows as {shown}. The codespace works in /workspaces."
                        )))
                    }),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(label("Preset"))
                    .child(h_flex().child(self.render_preset_menu(cx)))
                    .when_some(accounts, |el, text| el.child(note(text)))
                    .when(no_presets, |el| {
                        el.child(
                            div()
                                .text_xs()
                                .text_color(theme.warning)
                                .whitespace_normal()
                                .child("The oracle has no presets. Make a preset in the oracle settings first."),
                        )
                    }),
            )
            .child(
                h_flex()
                    .gap_3()
                    .child(
                        v_flex()
                            .flex_1()
                            .gap_1()
                            .child(label("CPUs"))
                            .child(number_input(&self.cpus, None, cx)),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .gap_1()
                            .child(label("Memory"))
                            .child(number_input(&self.memory, Some("GiB"), cx)),
                    ),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(label("First message (optional)"))
                    .child(Textarea::new(&self.message))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().text_sm().child("Model"))
                            .child(self.render_model_menu(cx)),
                    )
                    .children(
                        model_errors
                            .into_iter()
                            .map(|error| note(format!("Models: {error}"))),
                    ),
            )
            .when_some(self.error.clone(), |el, error| {
                el.child(
                    div()
                        .text_sm()
                        .text_color(theme.danger)
                        .whitespace_normal()
                        .child(error),
                )
            })
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .debug_selector(|| "create-codespace".into())
                    .child(
                        Button::new("create-codespace")
                            .primary()
                            .label("Create")
                            .disabled(self.preset.is_none() || self.environment.is_none())
                            .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
                    ),
            )
    }
}

pub fn open(
    form: NewCodespaceForm,
    client: OracleClient,
    backend: Backend,
    on_create: OnCreate,
    window: &mut Window,
    cx: &mut App,
) -> Entity<NewCodespaceView> {
    let view = cx.new(|cx| {
        let environment = form.environment.clone();
        let defaults = NewCodespaceView::defaults_of(&form, environment.as_deref());
        let (max_cpus, max_memory) = form.host_limits(environment.as_deref());
        let cpus = number_state(
            NumberSpec::count(1).max(max_cpus),
            "2",
            defaults.cpus.to_string(),
            window,
            cx,
        );
        let memory = number_state(
            NumberSpec::decimal(1., 1.).max(max_memory),
            "4",
            format_gib(defaults.memory_mib),
            window,
            cx,
        );
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("fix-login"));
        let name_changed = cx
            .subscribe(&name, |_, _, _: &gpui_component::input::InputEvent, cx| {
                cx.notify()
            });
        let message = cx.new(|cx| {
            TextareaState::new(window, cx).auto_grow(3, 10).placeholder(
                "The agent starts a session with this message when the codespace is ready.",
            )
        });
        let preset = defaults
            .preset
            .clone()
            .filter(|name| form.presets.iter().any(|p| &p.name == name))
            .or_else(|| form.presets.first().map(|p| p.name.clone()));
        let mut view = NewCodespaceView {
            form,
            environment,
            defaults,
            name,
            preset: None,
            initial_preset: preset.clone(),
            cpus,
            memory,
            message,
            model: None,
            models: None,
            model_picked: false,
            error: None,
            client,
            backend,
            on_create,
            generation: 0,
            _subscriptions: vec![name_changed],
        };
        if let Some(preset) = preset {
            view.choose_preset(preset, window, cx);
        }
        view
    });
    let dialog_view = view.clone();
    let form = view.clone();
    crate::ui::dialogs::open_guarded(
        window,
        cx,
        move |cx| form.read(cx).is_changed(cx),
        move |dialog, _, _| {
            dialog
                .title("New codespace")
                .w(px(600.))
                .child(dialog_view.clone())
        },
    );
    view
}

pub struct ProgressView {
    link: Entity<OracleLink>,
    codespace: String,
    on_open: OnOpen,
    _subscription: Subscription,
}

impl Render for ProgressView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let link = self.link.read(cx);
        let codespace = link.codespace(&self.codespace).cloned();
        let steps = link
            .progress
            .get(&self.codespace)
            .cloned()
            .unwrap_or_default();
        let Some(codespace) = codespace else {
            return v_flex()
                .gap_2()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child("The oracle no longer lists this codespace.")
                .into_any_element();
        };
        let ready = codespace.state == CodespaceState::Ready;
        let failed = codespace.state == CodespaceState::Failed;
        let color = if failed {
            theme.danger
        } else if ready {
            theme.success
        } else {
            theme.info
        };
        let on_open = self.on_open.clone();
        v_flex()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title(&codespace)),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(color)
                    .whitespace_normal()
                    .child(state_label(&codespace)),
            )
            .child(
                v_flex()
                    .id("codespace-steps")
                    .max_h(px(320.))
                    .overflow_y_scroll()
                    .gap_0p5()
                    .p_2()
                    .rounded_md()
                    .bg(theme.muted)
                    .font_family(theme.mono_font_family.clone())
                    .text_xs()
                    .when(steps.is_empty(), |el| {
                        el.child(div().text_color(theme.muted_foreground).child(
                            "No steps yet. The oracle sends them while the codespace starts.",
                        ))
                    })
                    .children(
                        steps
                            .into_iter()
                            .map(|step| div().whitespace_normal().child(step)),
                    ),
            )
            .child(
                h_flex().justify_end().gap_2().child(
                    Button::new("open-codespace")
                        .primary()
                        .label("Open")
                        .disabled(!ready)
                        .on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            on_open(window, cx);
                        }),
                ),
            )
            .into_any_element()
    }
}

pub fn open_progress(
    link: Entity<OracleLink>,
    codespace: String,
    on_open: OnOpen,
    window: &mut Window,
    cx: &mut App,
) {
    let view = cx.new(|cx| {
        let subscription = cx.observe(&link, |_, _, cx| cx.notify());
        ProgressView {
            link,
            codespace,
            on_open,
            _subscription: subscription,
        }
    });
    window.open_dialog(cx, move |dialog, _, _| {
        dialog
            .title("Codespace start")
            .w(px(600.))
            .child(view.clone())
    });
}
