use std::collections::BTreeMap;
use std::rc::Rc;

use gpui::{
    App, AppContext, AsyncWindowContext, ClickEvent, Context, Entity, FontWeight,
    InteractiveElement, IntoElement, ParentElement, Render, StatefulInteractiveElement, Styled,
    Subscription, Window, div, prelude::FluentBuilder, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::checkbox::Checkbox;
use gpui_component::input::{Input, InputState, Textarea, TextareaState};
use gpui_component::menu::{DropdownMenu, PopupMenuItem};
use gpui_component::{ActiveTheme, Disableable, Sizable, WindowExt, h_flex, v_flex};
use loom_client::OracleClient;
use loom_client::oracle_proto::{
    CodespaceState, FirstMessage, Host, Models, Preset, Repository, Workspace,
};
use loom_view_model::codespaces::{
    NewCodespaceDefaults, directory, format_memory, parse_memory, state_label, title,
};
use loom_view_model::settings::defaults_label;

use crate::backend::Backend;
use crate::oracle::OracleLink;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewCodespaceRequest {
    pub workspace: String,
    pub preset: String,
    pub cpus: u32,
    pub memory_mib: u64,
    pub base_branches: BTreeMap<String, String>,
    pub branches: BTreeMap<String, String>,
    pub skip_repositories: Vec<String>,
    pub first_message: Option<FirstMessage>,
}

pub type OnCreate = Rc<dyn Fn(NewCodespaceRequest, &mut Window, &mut App)>;
pub type OnOpen = Rc<dyn Fn(&mut Window, &mut App)>;

pub struct NewCodespaceForm {
    pub oracle: String,
    pub workspace: Workspace,
    pub presets: Vec<Preset>,
    pub host: Option<Host>,
    pub defaults: NewCodespaceDefaults,
}

struct RepositoryChoice {
    directory: String,
    enabled: bool,
    base_branch: Entity<InputState>,
    branch: Entity<InputState>,
}

pub struct NewCodespaceView {
    form: NewCodespaceForm,
    preset: Option<String>,
    initial_preset: Option<String>,
    cpus: Entity<InputState>,
    memory: Entity<InputState>,
    repositories: Vec<RepositoryChoice>,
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
        let typed = |input: &Entity<InputState>| !input.read(cx).value().trim().is_empty();
        self.preset != self.initial_preset
            || self.model_picked
            || self.cpus.read(cx).value().trim() != self.form.defaults.cpus.to_string()
            || self.memory.read(cx).value().trim() != format_memory(self.form.defaults.memory_mib)
            || self.repositories.iter().any(|choice| {
                !choice.enabled || typed(&choice.base_branch) || typed(&choice.branch)
            })
            || !self.message.read(cx).value().trim().is_empty()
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
        let Some(memory_mib) = parse_memory(&memory) else {
            self.error = Some(format!(
                "{memory:?} is not an amount of memory, such as 4 GiB or 512 MiB."
            ));
            cx.notify();
            return;
        };
        if !self.repositories.iter().any(|choice| choice.enabled) {
            self.error = Some("Select one repository or more to clone.".to_owned());
            cx.notify();
            return;
        }
        let mut base_branches = BTreeMap::new();
        let mut branches = BTreeMap::new();
        let mut skip_repositories = Vec::new();
        for choice in &self.repositories {
            if !choice.enabled {
                skip_repositories.push(choice.directory.clone());
                continue;
            }
            for (input, map) in [
                (&choice.base_branch, &mut base_branches),
                (&choice.branch, &mut branches),
            ] {
                let value = input.read(cx).value().trim().to_owned();
                if !value.is_empty() {
                    map.insert(choice.directory.clone(), value);
                }
            }
        }
        let text = self.message.read(cx).value().trim().to_owned();
        let first_message = (!text.is_empty()).then(|| FirstMessage {
            text,
            model: self.model.clone(),
        });
        let request = NewCodespaceRequest {
            workspace: self.form.workspace.name.clone(),
            preset,
            cpus,
            memory_mib,
            base_branches,
            branches,
            skip_repositories,
            first_message,
        };
        window.close_dialog(cx);
        (self.on_create)(request, window, cx);
    }

    fn preset_info(&self) -> Option<&Preset> {
        let name = self.preset.as_deref()?;
        self.form.presets.iter().find(|p| p.name == name)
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

    fn render_repositories(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let heading = |text: &'static str| {
            div()
                .flex_1()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(text)
        };
        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .gap_2()
                    .child(div().w(px(160.)).text_sm().child("Repositories"))
                    .child(heading("Base branch"))
                    .child(heading("Branch")),
            )
            .children(self.repositories.iter().enumerate().map(|(ix, choice)| {
                h_flex()
                    .gap_2()
                    .child(
                        div().w(px(160.)).overflow_hidden().child(
                            Checkbox::new(("codespace-repository", ix))
                                .label(choice.directory.clone())
                                .checked(choice.enabled)
                                .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                    if let Some(choice) = this.repositories.get_mut(ix) {
                                        choice.enabled = *checked;
                                    }
                                    cx.notify();
                                })),
                        ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&choice.base_branch).disabled(!choice.enabled)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&choice.branch).disabled(!choice.enabled)),
                    )
            }))
            .child(div().text_xs().text_color(theme.muted_foreground).whitespace_normal().child(
                "The codespace clones the selected repositories and makes the branch from the base branch in each repository.",
            ))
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
        let host = match &self.form.host {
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
                    None => format!("The codespace runs on the host {} ({state}).", host.name),
                }
            }
            None => format!(
                "The codespace runs on the host {}.",
                self.form.workspace.host
            ),
        };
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
        let defaults = defaults_label(&self.form.workspace.defaults);
        let no_presets = self.form.presets.is_empty();
        v_flex()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .whitespace_normal()
                    .child(format!(
                        "Start a codespace for the workspace {} of {}. {host}",
                        self.form.workspace.name, self.form.oracle
                    )),
            )
            .when_some(defaults, |el, defaults| {
                el.child(note(format!("Defaults of the workspace: {defaults}.")))
            })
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
                            .child(Input::new(&self.cpus)),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .gap_1()
                            .child(label("Memory"))
                            .child(Input::new(&self.memory)),
                    ),
            )
            .child(self.render_repositories(cx))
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
                            .disabled(self.preset.is_none())
                            .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
                    ),
            )
    }
}

fn branch_placeholder(repository: &Repository) -> String {
    match &repository.base_branch {
        Some(branch) => branch.clone(),
        None => "the default branch".to_owned(),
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
        let cpus = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder("2");
            state.set_value(form.defaults.cpus.to_string(), window, cx);
            state
        });
        let memory = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder("4 GiB");
            state.set_value(format_memory(form.defaults.memory_mib), window, cx);
            state
        });
        let repositories = form
            .workspace
            .repositories
            .iter()
            .map(|repository| RepositoryChoice {
                directory: directory(repository),
                enabled: true,
                base_branch: cx.new(|cx| {
                    InputState::new(window, cx).placeholder(branch_placeholder(repository))
                }),
                branch: cx.new(|cx| InputState::new(window, cx).placeholder("loom/<codespace ID>")),
            })
            .collect();
        let message = cx.new(|cx| {
            TextareaState::new(window, cx).auto_grow(3, 10).placeholder(
                "The agent starts a session with this message when the codespace is ready.",
            )
        });
        let preset = form
            .defaults
            .preset
            .clone()
            .filter(|name| form.presets.iter().any(|p| &p.name == name))
            .or_else(|| form.presets.first().map(|p| p.name.clone()));
        let mut view = NewCodespaceView {
            form,
            preset: None,
            initial_preset: preset.clone(),
            cpus,
            memory,
            repositories,
            message,
            model: None,
            models: None,
            model_picked: false,
            error: None,
            client,
            backend,
            on_create,
            generation: 0,
            _subscriptions: Vec::new(),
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
