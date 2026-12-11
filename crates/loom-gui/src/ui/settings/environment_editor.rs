use gpui::{
    AnyElement, App, AppContext, ClickEvent, Context, Entity, InteractiveElement, IntoElement,
    ParentElement, SharedString, Styled, Subscription, WeakEntity, Window, div,
    prelude::FluentBuilder, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::checkbox::Checkbox;
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::menu::{DropdownMenu, PopupMenuItem};
use gpui_component::{Disableable, Sizable, h_flex, v_flex};
use loom_client::oracle_proto::{
    DEFAULT_CPUS, DEFAULT_MEMORY_MIB, Environment, EnvironmentAccess, EnvironmentDefaults,
    EnvironmentVolume, Image, NamedEnvironment, valid_name,
};
use loom_view_model::codespaces::{format_gib, format_memory, parse_gib, whole_gib};
use loom_view_model::settings::{mount_label, parse_variables, variables_text, volumes_on_host};

use super::environments::{image_summary, parse_features, startup_summary};
use super::form::{self, Field};
use super::{SettingsView, card, danger, detail, small_button, subheader};
use crate::ui::notify;
use crate::ui::number::{NumberSpec, number_input, number_state, set_number_max};

pub struct EnvironmentDraft {
    pub name: String,
    pub name_input: Option<Entity<InputState>>,
    pub host: String,
    pub image: Image,
    pub volumes: Vec<EnvironmentVolume>,
    pub access: EnvironmentAccess,
    pub preset: Option<String>,
    pub startup_script: Option<String>,
    pub cpus: Entity<InputState>,
    pub memory: Entity<InputState>,
    pub original: Option<NamedEnvironment>,
    _subscriptions: Vec<Subscription>,
}

impl EnvironmentDraft {
    pub fn is_new(&self) -> bool {
        self.original.is_none()
    }

    pub(super) fn typed_name(&self, cx: &App) -> String {
        match &self.name_input {
            Some(input) => input.read(cx).value().trim().to_owned(),
            None => self.name.clone(),
        }
    }

    fn typed_defaults(&self, cx: &App) -> Result<EnvironmentDefaults, String> {
        let cpus = self.cpus.read(cx).value().trim().to_owned();
        let cpus = match cpus.as_str() {
            "" => None,
            text => Some(
                text.parse::<u32>()
                    .ok()
                    .filter(|n| *n > 0)
                    .ok_or_else(|| format!("{text:?} is not a number of CPUs."))?,
            ),
        };
        let memory = self.memory.read(cx).value().trim().to_owned();
        let memory_mib = match memory.as_str() {
            "" => None,
            text => Some(parse_gib(text).ok_or_else(|| {
                format!("{text:?} is not an amount of memory in GiB, such as 4 or 0.5.")
            })?),
        };
        Ok(EnvironmentDefaults {
            preset: self.preset.clone(),
            cpus,
            memory_mib,
        })
    }

    fn original(&self) -> Environment {
        self.original
            .as_ref()
            .map(|e| e.environment.clone())
            .unwrap_or_default()
    }

    fn defaults_changed(&self, cx: &App) -> bool {
        let original = self.original().defaults;
        let cpus = original.cpus.map(|n| n.to_string()).unwrap_or_default();
        let memory = original.memory_mib.map(format_gib).unwrap_or_default();
        self.preset != original.preset
            || self.cpus.read(cx).value().trim() != cpus
            || self.memory.read(cx).value().trim() != memory
    }

    pub fn is_dirty(&self, cx: &App) -> bool {
        let original = self.original();
        (self.original.is_some() && original.host != self.host)
            || original.image != self.image
            || original.volumes != self.volumes
            || original.access != self.access
            || original.startup_script != self.startup_script
            || self.defaults_changed(cx)
            || (self.is_new() && !self.typed_name(cx).is_empty())
    }
}

fn draft_update(
    this: &WeakEntity<SettingsView>,
    cx: &mut App,
    f: impl FnOnce(&mut EnvironmentDraft),
) {
    let _ = this.update(cx, |view, cx| {
        if let Some(draft) = &mut view.environment {
            f(draft);
        }
        cx.notify();
    });
}

fn host_limits(view: &SettingsView, host: &str, cx: &App) -> (Option<f64>, Option<f64>) {
    let report = view
        .link
        .read(cx)
        .hosts
        .iter()
        .find(|h| h.name == host)
        .and_then(|h| h.report.as_ref());
    (
        report.map(|r| f64::from(r.cpus.max(1))),
        report.map(|r| whole_gib(r.memory_mib) as f64),
    )
}

fn pick_host(this: &WeakEntity<SettingsView>, host: String, window: &mut Window, cx: &mut App) {
    let _ = this.update(cx, |view, cx| {
        let (cpus, memory) = host_limits(view, &host, cx);
        if let Some(draft) = &mut view.environment {
            draft.host = host;
            set_number_max(&draft.cpus, cpus, window, cx);
            set_number_max(&draft.memory, memory, window, cx);
        }
        cx.notify();
    });
}

impl SettingsView {
    fn environment_draft(
        &mut self,
        original: Option<NamedEnvironment>,
        host: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> EnvironmentDraft {
        let environment = original
            .as_ref()
            .map(|e| e.environment.clone())
            .unwrap_or_default();
        let defaults = environment.defaults.clone();
        let (max_cpus, max_memory) = host_limits(self, &host, cx);
        let cpus = number_state(
            NumberSpec::count(1).max(max_cpus),
            DEFAULT_CPUS.to_string(),
            defaults.cpus.map(|n| n.to_string()).unwrap_or_default(),
            window,
            cx,
        );
        let memory = number_state(
            NumberSpec::decimal(1., 1.).max(max_memory),
            format_gib(DEFAULT_MEMORY_MIB),
            defaults.memory_mib.map(format_gib).unwrap_or_default(),
            window,
            cx,
        );
        let name_input = original
            .is_none()
            .then(|| cx.new(|cx| InputState::new(window, cx).placeholder("acme")));
        let mut _subscriptions = vec![
            cx.subscribe(&cpus, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe(&memory, |_, _, _: &InputEvent, cx| cx.notify()),
        ];
        if let Some(input) = &name_input {
            _subscriptions.push(cx.subscribe(input, |_, _, _: &InputEvent, cx| cx.notify()));
        }
        EnvironmentDraft {
            name: original
                .as_ref()
                .map(|e| e.name.clone())
                .unwrap_or_default(),
            name_input,
            host,
            image: environment.image,
            volumes: environment.volumes,
            access: environment.access,
            preset: defaults.preset,
            startup_script: environment.startup_script,
            cpus,
            memory,
            original,
            _subscriptions,
        }
    }

    fn with_environment_closed(
        &mut self,
        run: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.environment.as_ref().is_some_and(|e| e.is_dirty(cx)) {
            self.confirm_then(
                "Discard your changes?".to_owned(),
                "The changes to the open environment are not saved.".to_owned(),
                "Discard",
                move |this, window, cx| {
                    this.environment = None;
                    run(this, window, cx);
                },
                window,
                cx,
            );
        } else {
            self.environment = None;
            run(self, window, cx);
        }
    }

    pub(super) fn new_environment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.with_environment_closed(
            |this, window, cx| {
                let link = this.link.read(cx);
                let host = link
                    .hosts
                    .iter()
                    .find(|h| h.connected)
                    .or(link.hosts.first())
                    .map(|h| h.name.clone());
                let Some(host) = host else {
                    return notify::error(window, cx, "Add a host first.");
                };
                this.environment = Some(this.environment_draft(None, host, window, cx));
                cx.notify();
            },
            window,
            cx,
        );
    }

    pub(super) fn edit_environment(
        &mut self,
        environment: NamedEnvironment,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.with_environment_closed(
            move |this, window, cx| {
                let host = environment.environment.host.clone();
                this.environment =
                    Some(this.environment_draft(Some(environment.clone()), host, window, cx));
                cx.notify();
            },
            window,
            cx,
        );
    }

    pub(super) fn save_environment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = &self.environment else {
            return;
        };
        let new = draft.is_new();
        let name = draft.typed_name(cx);
        if new {
            if !valid_name(&name) {
                return notify::error(
                    window,
                    cx,
                    "Give the environment a name of lowercase letters, digits, and dashes that starts with a letter.",
                );
            }
            if self
                .link
                .read(cx)
                .environments()
                .iter()
                .any(|e| e.name == name)
            {
                return notify::error(
                    window,
                    cx,
                    format!("An environment {name} is there already."),
                );
            }
        }
        let defaults = match draft.typed_defaults(cx) {
            Ok(defaults) => defaults,
            Err(error) => return notify::error(window, cx, error),
        };
        let environment = Environment {
            host: draft.host.clone(),
            image: draft.image.clone(),
            volumes: draft.volumes.clone(),
            defaults,
            access: draft.access.clone(),
            startup_script: draft.startup_script.clone(),
        };
        let saved_name = name.clone();
        let task = self.call(cx, move |client| async move {
            client
                .set_environment_with_warnings(&saved_name, environment)
                .await
        });
        self.act(
            Some("save-environment".to_owned()),
            task,
            move |this, saved, window, cx| {
                this.environment = None;
                for warning in saved.warnings {
                    notify::info(window, cx, format!("Warning: {warning}."));
                }
                notify::success(
                    window,
                    cx,
                    if new {
                        format!("Made the environment {name}.")
                    } else {
                        format!("Saved the environment {name}.")
                    },
                );
            },
            window,
            cx,
        );
    }

    pub(super) fn edit_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(image) = self.environment.as_ref().map(|d| d.image.clone()) else {
            return;
        };
        let config = &self.link.read(cx).config;
        let features_supported = config.features_supported;
        let known: Vec<String> = config.features.iter().map(|f| f.name.clone()).collect();
        let mut fields = vec![
            Field::text("Base image")
                .placeholder("images:debian/13")
                .value(image.base_image.clone().unwrap_or_default())
                .help("Empty for the default image of loom-host."),
            Field::lines("Environment variables", 4)
                .placeholder("HTTP_PROXY=http://proxy.example.com:3128")
                .value(variables_text(&image.variables))
                .help("One NAME=VALUE on each line."),
        ];
        if features_supported {
            let help = if known.is_empty() {
                "There are no features yet. Make features on the Environments page.".to_owned()
            } else {
                "The host installs the features from top to bottom.".to_owned()
            };
            fields.push(
                Field::ordered("Features", known.clone())
                    .value(
                        image
                            .features
                            .iter()
                            .map(|f| format!("{f}\n"))
                            .collect::<String>(),
                    )
                    .help(help),
            );
        }
        let script_ix = fields.len();
        fields.push(
            Field::code("Setup script", "setup.sh", 240.)
                .value(image.setup_script.clone().unwrap_or_default())
                .help("The host runs this script as root in a new instance when it builds the codespace image. The setup scripts of the features run before it."),
        );
        let this = cx.entity().downgrade();
        form::open(
            "Image",
            Some("A change applies to new image builds.".to_owned()),
            fields,
            "Apply",
            move |values, done, window, cx| {
                let variables = match parse_variables(&values.lines(1)) {
                    Ok(variables) => variables,
                    Err(err) => return done.fail(err, window, cx),
                };
                let features = if features_supported {
                    match parse_features(&values.lines(2), &known) {
                        Ok(features) => features,
                        Err(err) => return done.fail(err, window, cx),
                    }
                } else {
                    image.features.clone()
                };
                let script = values.raw(script_ix);
                let image = Image {
                    base_image: values.optional(0),
                    setup_script: Some(script).filter(|s| !s.trim().is_empty()),
                    variables,
                    features,
                };
                draft_update(&this, cx, |draft| draft.image = image);
                done.finish(Ok(()), window, cx);
            },
            window,
            cx,
        );
    }

    pub(super) fn edit_startup_script(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(script) = self.environment.as_ref().map(|d| d.startup_script.clone()) else {
            return;
        };
        let this = cx.entity().downgrade();
        form::open(
            "Startup script",
            Some("The agent runs this script once, when it starts a new codespace.".to_owned()),
            vec![
                Field::code("Startup script", "startup.sh", 280.)
                    .value(script.unwrap_or_default())
                    .help("The agent runs it with bash as the user dev in /workspaces, after the secrets and Git are ready. For example, clone repositories here. When it fails, the codespace starts with a warning."),
            ],
            "Apply",
            move |values, done, window, cx| {
                let script = Some(values.raw(0)).filter(|s| !s.trim().is_empty());
                draft_update(&this, cx, |draft| draft.startup_script = script);
                done.finish(Ok(()), window, cx);
            },
            window,
            cx,
        );
    }

    pub(super) fn add_mount(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(host) = self.environment.as_ref().map(|d| d.host.clone()) else {
            return;
        };
        let volumes: Vec<String> = volumes_on_host(&self.link.read(cx).config.volumes, &host)
            .into_iter()
            .map(|v| v.name.clone())
            .collect();
        if volumes.is_empty() {
            return notify::error(
                window,
                cx,
                format!("Make a volume on {host} on the Hosts page first."),
            );
        }
        let this = cx.entity().downgrade();
        form::open(
            "Add volume",
            None,
            vec![
                Field::choice("Volume", volumes),
                Field::text("Path")
                    .placeholder("/home/dev/.cache")
                    .help("An absolute path in the codespace. It cannot be /workspaces or in /workspaces/worktrees."),
                Field::check("Read-only", false),
            ],
            "Add",
            move |values, done, window, cx| {
                let path = values.text(1);
                if !path.starts_with('/') {
                    return done.fail("Give an absolute path.", window, cx);
                }
                let mount = EnvironmentVolume {
                    volume: values.text(0),
                    path,
                    read_only: values.checked(2),
                };
                draft_update(&this, cx, |draft| draft.volumes.push(mount));
                done.finish(Ok(()), window, cx);
            },
            window,
            cx,
        );
    }

    pub(super) fn render_environment_draft(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let draft = self.environment.as_ref()?;
        let hosts: Vec<(String, bool)> = self
            .link
            .read(cx)
            .hosts
            .iter()
            .map(|h| (h.name.clone(), h.connected))
            .collect();
        let saving = self.is_busy("save-environment");
        let new = draft.is_new();
        let current = draft.host.clone();
        let this = cx.entity().downgrade();
        let mut el = card(cx)
            .debug_selector(|| "settings-environment-editor".into())
            .child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().text_sm().child(if new {
                        "New environment".to_owned()
                    } else {
                        format!("Environment {}", draft.name)
                    }))
                    .child(
                        small_button("environment-save", if new { "Create" } else { "Save" })
                            .primary()
                            .loading(saving)
                            .disabled(saving || (!new && !draft.is_dirty(cx)))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.save_environment(window, cx)
                            })),
                    )
                    .child(
                        small_button("environment-close", "Close").on_click(cx.listener(
                            |this, _, window, cx| {
                                this.with_environment_closed(|_, _, cx| cx.notify(), window, cx)
                            },
                        )),
                    ),
            )
            .when_some(draft.name_input.clone(), |el, input| {
                el.child(
                    h_flex()
                        .gap_2()
                        .child(div().w_12().text_sm().child("Name"))
                        .child(div().flex_1().child(Input::new(&input).small())),
                )
            })
            .child(
                h_flex()
                    .gap_2()
                    .child(div().w_12().text_sm().child("Host"))
                    .child(
                        Button::new("environment-host")
                            .outline()
                            .xsmall()
                            .label(current.clone())
                            .dropdown_menu(move |mut menu, _, _| {
                                for (host, connected) in &hosts {
                                    let this = this.clone();
                                    let picked = host.clone();
                                    let label = if *connected {
                                        host.clone()
                                    } else {
                                        format!("{host} (offline)")
                                    };
                                    menu = menu.item(
                                        PopupMenuItem::new(label)
                                            .checked(*host == current)
                                            .on_click(
                                            move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                                                pick_host(&this, picked.clone(), window, cx)
                                            },
                                        ),
                                    );
                                }
                                menu
                            }),
                    ),
            )
            .when(!new, |el| {
                el.child(detail(
                    "The oracle refuses a change of the host while the environment has open codespaces.",
                    cx,
                ))
            })
            .child(subheader(
                "Image",
                vec![
                    small_button("environment-edit-image", "Edit…")
                        .on_click(cx.listener(|this, _, window, cx| this.edit_image(window, cx)))
                        .into_any_element(),
                ],
            ))
            .child(detail(image_summary(&draft.image), cx))
            .child(subheader(
                "Startup script",
                vec![
                    small_button("environment-edit-startup", "Edit…")
                        .on_click(
                            cx.listener(|this, _, window, cx| this.edit_startup_script(window, cx)),
                        )
                        .into_any_element(),
                ],
            ))
            .child(detail(startup_summary(draft.startup_script.as_ref()), cx))
            .child(subheader(
                "Volumes",
                vec![
                    small_button("environment-add-volume", "Add volume…")
                        .on_click(cx.listener(|this, _, window, cx| this.add_mount(window, cx)))
                        .into_any_element(),
                ],
            ));
        if draft.volumes.is_empty() {
            el = el.child(detail("No volumes.", cx));
        }
        let host_volumes = volumes_on_host(&self.link.read(cx).config.volumes, &draft.host);
        for (ix, mount) in draft.volumes.iter().enumerate() {
            let missing = !host_volumes.iter().any(|v| v.name == mount.volume);
            el = el.child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .text_sm()
                            .child(mount_label(mount))
                            .when(missing, |el| {
                                el.child(danger(
                                    format!(
                                        "The host {} has no volume {}.",
                                        draft.host, mount.volume
                                    ),
                                    cx,
                                ))
                            }),
                    )
                    .child(
                        small_button(
                            SharedString::from(format!("environment-remove-volume-{ix}")),
                            "Remove",
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(draft) = &mut this.environment
                                && ix < draft.volumes.len()
                            {
                                draft.volumes.remove(ix);
                            }
                            cx.notify();
                        })),
                    ),
            );
        }
        el = el.child(self.render_environment_defaults(draft, cx));
        el = el.child(self.render_environment_access(draft, cx));
        el = el.child(detail(
            "A change applies to new codespaces. Open codespaces keep their image and volumes.",
            cx,
        ));
        Some(el.into_any_element())
    }

    fn render_environment_access(
        &self,
        draft: &EnvironmentDraft,
        cx: &Context<Self>,
    ) -> AnyElement {
        let config = &self.link.read(cx).config;
        let selected = &draft.access.git_credentials;
        let mut panel = v_flex().gap_2().child(subheader("Access", Vec::new()));
        panel = panel.child(detail(
            "Each codespace of this environment uses this access. Select one Git credential for each Git provider: the codespace signs in to gh and sets the Git identity with it.",
            cx,
        ));
        for credential in selected.iter().chain(
            config
                .credentials
                .iter()
                .map(|c| &c.name)
                .filter(|name| !selected.contains(name)),
        ) {
            let found = config.credentials.iter().find(|c| &c.name == credential);
            let label = found
                .map(|c| format!("{} ({}: {})", c.name, c.provider, c.scope()))
                .unwrap_or_else(|| credential.clone());
            let provider = found.map(|c| c.provider.clone());
            let same_provider: Vec<String> = config
                .credentials
                .iter()
                .filter(|c| Some(&c.provider) == provider.as_ref() && &c.name != credential)
                .map(|c| c.name.clone())
                .collect();
            let checked = selected.contains(credential);
            let name = credential.clone();
            panel = panel.child(
                Checkbox::new(SharedString::from(format!("environment-credential-{name}")))
                    .label(label)
                    .checked(checked)
                    .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                        if let Some(draft) = &mut this.environment {
                            draft
                                .access
                                .git_credentials
                                .retain(|c| c != &name && !(*checked && same_provider.contains(c)));
                            if *checked {
                                draft.access.git_credentials.push(name.clone());
                            }
                        }
                        cx.notify();
                    })),
            );
        }
        for file in [false, true] {
            let (label, bindings) = if file {
                ("Secret files", &draft.access.secret_files)
            } else {
                ("Secret variables", &draft.access.secrets)
            };
            panel = panel.child(subheader(
                label,
                vec![
                    small_button(
                        if file {
                            "environment-add-secret-file"
                        } else {
                            "environment-add-secret"
                        },
                        "Add…",
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.add_secret_binding(file, window, cx)
                    }))
                    .into_any_element(),
                ],
            ));
            for (target, secret) in bindings {
                let target = target.clone();
                panel = panel.child(
                    h_flex()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .text_sm()
                                .child(format!("{target} ← {secret}")),
                        )
                        .child(
                            small_button(
                                SharedString::from(format!(
                                    "environment-remove-secret-{file}-{target}"
                                )),
                                "Remove",
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if let Some(draft) = &mut this.environment {
                                        let bindings = if file {
                                            &mut draft.access.secret_files
                                        } else {
                                            &mut draft.access.secrets
                                        };
                                        bindings.remove(&target);
                                    }
                                    cx.notify();
                                },
                            )),
                        ),
                );
            }
        }
        panel.into_any_element()
    }

    fn add_secret_binding(&mut self, file: bool, window: &mut Window, cx: &mut Context<Self>) {
        let secrets: Vec<String> = self
            .link
            .read(cx)
            .config
            .secrets
            .iter()
            .map(|s| s.name.clone())
            .collect();
        if secrets.is_empty() {
            return notify::error(window, cx, "Add a secret on the Secrets page first.");
        }
        let this = cx.entity().downgrade();
        form::open(
            if file {
                "Set secret file"
            } else {
                "Set secret variable"
            },
            None,
            vec![
                if file {
                    Field::text("Path").placeholder("~/.kube/config")
                } else {
                    Field::text("Variable").placeholder("NPM_TOKEN")
                },
                Field::choice("Secret", secrets),
            ],
            "Set",
            move |values, done, window, cx| {
                let target = values.text(0);
                if file && !loom_config::valid_secret_file_path(&target) {
                    return done.fail(
                        "Give an absolute path or a path that starts with ~/.",
                        window,
                        cx,
                    );
                }
                if !file && !loom_config::valid_variable_name(&target) {
                    return done.fail("Give a variable name without spaces or =.", window, cx);
                }
                let secret = values.text(1);
                draft_update(&this, cx, |draft| {
                    let bindings = if file {
                        &mut draft.access.secret_files
                    } else {
                        &mut draft.access.secrets
                    };
                    bindings.insert(target, secret);
                });
                done.finish(Ok(()), window, cx);
            },
            window,
            cx,
        );
    }

    fn render_environment_defaults(
        &self,
        draft: &EnvironmentDraft,
        cx: &Context<Self>,
    ) -> AnyElement {
        let mut el = v_flex().gap_2().child(subheader("Defaults", Vec::new()));
        let presets: Vec<String> = self
            .link
            .read(cx)
            .presets
            .iter()
            .map(|p| p.name.clone())
            .collect();
        let current = draft.preset.clone();
        let this = cx.entity().downgrade();
        let preset_menu = Button::new("environment-preset")
            .outline()
            .xsmall()
            .label(current.clone().unwrap_or_else(|| "No default".to_owned()))
            .dropdown_menu(move |mut menu, _, _| {
                let pick = |preset: Option<String>| {
                    let this = this.clone();
                    move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                        let preset = preset.clone();
                        draft_update(&this, cx, |draft| draft.preset = preset)
                    }
                };
                for name in &presets {
                    menu = menu.item(
                        PopupMenuItem::new(name.clone())
                            .checked(current.as_deref() == Some(name))
                            .on_click(pick(Some(name.clone()))),
                    );
                }
                menu.separator().item(
                    PopupMenuItem::new("No default")
                        .checked(current.is_none())
                        .on_click(pick(None)),
                )
            });
        el = el
            .child(
                h_flex()
                    .gap_2()
                    .child(div().w_12().text_sm().child("Preset"))
                    .child(preset_menu),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(div().w_12().text_sm().child("CPUs"))
                    .child(
                        div()
                            .w(px(120.))
                            .child(number_input(&draft.cpus, None, cx).small()),
                    )
                    .child(div().w_16().text_sm().child("Memory"))
                    .child(
                        div()
                            .w(px(140.))
                            .child(number_input(&draft.memory, Some("GiB"), cx).small()),
                    ),
            )
            .child(detail(
                format!(
                    "A new codespace starts with these values. Without a default preset, each new codespace must select a preset. For an empty value, the new codespace dialog uses the value of the last codespace of the environment, or the oracle default ({DEFAULT_CPUS} CPUs, {}).",
                    format_memory(DEFAULT_MEMORY_MIB)
                ),
                cx,
            ));
        el.into_any_element()
    }
}
