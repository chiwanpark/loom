use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, SharedString, Styled,
    Window, div,
};
use gpui_component::Disableable;
use gpui_component::button::ButtonVariants;
use gpui_component::{h_flex, v_flex};
use loom_client::oracle_proto::{Environment, NamedEnvironment, valid_name};
use loom_view_model::settings::{age, parse_variables, variables_text};

use super::editor::TextFile;
use super::form::{self, Field};
use super::{SettingsView, card, detail, empty, header, now_unix, small_button};
use crate::ui::notify;

fn environment_summary(environment: &Environment) -> String {
    let mut parts = vec![match &environment.base_image {
        Some(image) => format!("base image {image}"),
        None => "default base image".to_owned(),
    }];
    let count = |n: usize, one: &str, many: &str| {
        if n == 1 {
            format!("1 {one}")
        } else {
            format!("{n} {many}")
        }
    };
    if !environment.variables.is_empty() {
        parts.push(count(environment.variables.len(), "variable", "variables"));
    }
    parts.push(match &environment.setup_script {
        Some(script) => count(
            script.lines().count().max(1),
            "line of setup script",
            "lines of setup script",
        ),
        None => "no setup script".to_owned(),
    });
    parts.join(" · ")
}

impl SettingsView {
    fn edit_named_environment(
        &mut self,
        existing: Option<&NamedEnvironment>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let link = self.link.clone();
        let current = existing.map(|e| e.environment.clone()).unwrap_or_default();
        let title = match existing {
            Some(env) => format!("Environment {}", env.name),
            None => "New environment".to_owned(),
        };
        let fixed_name = existing.map(|e| e.name.clone());
        let mut fields = Vec::new();
        if existing.is_none() {
            fields.push(
                Field::text("Name")
                    .placeholder("rust")
                    .help("1 to 40 lowercase letters, digits, and dashes."),
            );
        }
        fields.push(
            Field::text("Base image")
                .placeholder("images:debian/13")
                .value(current.base_image.clone().unwrap_or_default())
                .help("Empty for the default image of loom-host."),
        );
        fields.push(
            Field::lines("Environment variables", 4)
                .placeholder("HTTP_PROXY=http://proxy.example.com:3128")
                .value(variables_text(&current))
                .help("One NAME=VALUE on each line."),
        );
        form::open(
            title,
            Some(
                "Workspaces can select this environment. A change applies to new image builds."
                    .to_owned(),
            ),
            fields,
            "Save",
            move |values, done, window, cx| {
                let (name, offset) = match &fixed_name {
                    Some(name) => (name.clone(), 0),
                    None => {
                        let name = values.text(0);
                        if !valid_name(&name) {
                            return done.fail(
                                "Use 1 to 40 lowercase letters, digits, and dashes.",
                                window,
                                cx,
                            );
                        }
                        (name, 1)
                    }
                };
                let variables = match parse_variables(&values.lines(offset + 1)) {
                    Ok(variables) => variables,
                    Err(err) => return done.fail(err, window, cx),
                };
                let environment = Environment {
                    base_image: values.optional(offset),
                    setup_script: current.setup_script.clone(),
                    variables,
                };
                let task = super::call(&link, cx, move |client| async move {
                    client.set_environment(&name, environment).await
                });
                done.wait(task, |_, _, _| {}, window, cx);
            },
            window,
            cx,
        );
    }

    fn open_environment_script(
        &mut self,
        env: &NamedEnvironment,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.scripts.contains_key(&env.name) {
            return;
        }
        let script = env.environment.setup_script.clone().unwrap_or_default();
        let file = TextFile::new("setup.sh", &script, window, cx);
        self.scripts.insert(env.name.clone(), file);
        cx.notify();
    }

    fn close_environment_script(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dirty = self.scripts.get(name).is_some_and(|f| f.is_dirty(cx));
        if !dirty {
            self.scripts.remove(name);
            cx.notify();
            return;
        }
        let name = name.to_owned();
        self.confirm_then(
            "Discard your changes?".to_owned(),
            "The changes to the setup script are not saved.".to_owned(),
            "Discard",
            move |this, _, cx| {
                this.scripts.remove(&name);
                cx.notify();
            },
            window,
            cx,
        );
    }

    fn save_environment_script(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(file) = self.scripts.get(&name) else {
            return;
        };
        let text = file.text(cx);
        let Some(existing) = self
            .link
            .read(cx)
            .config
            .environments
            .iter()
            .find(|e| e.name == name)
        else {
            return;
        };
        let mut environment = existing.environment.clone();
        environment.setup_script = Some(text.clone()).filter(|t| !t.trim().is_empty());
        let env_name = name.clone();
        let task = self.call(cx, move |client| async move {
            client.set_environment(&env_name, environment).await
        });
        self.act(
            Some(format!("script:{name}")),
            task,
            move |this, _, window, cx| {
                if let Some(file) = this.scripts.get_mut(&name) {
                    file.saved = text;
                }
                notify::success(
                    window,
                    cx,
                    "Saved the setup script. Prebuild or launch a codespace to use the new image.",
                );
            },
            window,
            cx,
        );
    }

    fn delete_environment(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_then(
            format!("Delete the environment {name}?"),
            "The oracle refuses this while any workspace uses the environment.".to_owned(),
            "Delete",
            move |this, window, cx| {
                let env_name = name.clone();
                let task = this.call(cx, move |client| async move {
                    client.delete_environment(&env_name).await
                });
                this.act(None, task, |_, _, _, _| {}, window, cx);
            },
            window,
            cx,
        );
    }

    pub(super) fn prebuild_environment(
        &mut self,
        environment: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hosts: Vec<String> = self
            .link
            .read(cx)
            .hosts
            .iter()
            .filter(|h| h.connected)
            .map(|h| h.name.clone())
            .collect();
        if hosts.is_empty() {
            return notify::error(window, cx, "No connected host.");
        }
        let title = match &environment {
            Some(name) => format!("Prebuild environment {name}"),
            None => "Prebuild default environment".to_owned(),
        };
        let link = self.link.clone();
        form::open(
            title,
            Some("Build the codespace image on the selected host now so the next codespace launch can reuse it.".to_owned()),
            vec![Field::choice("Host", hosts)],
            "Prebuild",
            move |values, done, window, cx| {
                let host = values.text(0);
                let env_name = environment.clone();
                let task = super::call(&link, cx, move |client| async move {
                    client.prebuild_environment(&host, env_name.as_deref()).await
                });
                done.wait(
                    task,
                    |result, window, cx| {
                        let message = if result.built {
                            format!("Built image {}.", result.hash)
                        } else {
                            format!("Image {} is already up to date.", result.hash)
                        };
                        notify::success(window, cx, message);
                    },
                    window,
                    cx,
                );
            },
            window,
            cx,
        );
    }

    fn render_environment_script(
        &self,
        ix: usize,
        name: &str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let file = self.scripts.get(name)?;
        let dirty = file.is_dirty(cx);
        let saving = self.is_busy(&format!("script:{name}"));
        let (save, close) = (name.to_owned(), name.to_owned());
        Some(
            v_flex()
                .pt_2()
                .gap_1()
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .text_xs()
                                .child(if dirty { "setup.sh (changed)" } else { "setup.sh" }),
                        )
                        .child(
                            small_button(SharedString::from(format!("save-script-{ix}")), "Save")
                                .primary()
                                .loading(saving)
                                .disabled(!dirty || saving)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.save_environment_script(save.clone(), window, cx)
                                })),
                        )
                        .child(
                            small_button(SharedString::from(format!("close-script-{ix}")), "Close")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.close_environment_script(&close, window, cx)
                                })),
                        ),
                )
                .child(file.render(320.))
                .child(detail(
                    "The host runs this script as root in a new instance when it builds the codespace image.",
                    cx,
                ))
                .into_any_element(),
        )
    }

    pub(super) fn render_environments(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let now = now_unix();
        let link = self.link.read(cx);
        let environments = link.config.environments.clone();
        let workspaces = link.workspaces.clone();
        let add = small_button("new-environment", "New environment…")
            .on_click(
                cx.listener(|this, _, window, cx| this.edit_named_environment(None, window, cx)),
            )
            .into_any_element();
        let mut page = v_flex().gap_2().child(header(
            "Environments",
            "Base image, setup script, and environment variables for codespace images. Hosts add their CA certificates and Docker mirrors.",
            vec![add],
            cx,
        ));
        if environments.is_empty() {
            page = page.child(empty(
                "No environments. Workspaces without one use the default image.",
                cx,
            ));
        }
        for (ix, env) in environments.iter().enumerate() {
            let used: Vec<String> = workspaces
                .iter()
                .filter(|w| w.environment.as_deref() == Some(env.name.as_str()))
                .map(|w| w.name.clone())
                .collect();
            let mut summary = environment_summary(&env.environment);
            summary.push_str(&format!(" · updated {}", age(now, env.updated_at)));
            if !used.is_empty() {
                summary.push_str(&format!(" · workspaces {}", used.join(", ")));
            }
            let edit_env = env.clone();
            let script_env = env.clone();
            let prebuild_name = env.name.clone();
            let delete_name = env.name.clone();
            let mut el = card(cx)
                .debug_selector(move || format!("settings-environment-{ix}"))
                .child(
                    h_flex()
                        .gap_2()
                        .child(div().flex_1().text_sm().child(env.name.clone()))
                        .child(
                            small_button(
                                SharedString::from(format!("edit-environment-{ix}")),
                                "Edit…",
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.edit_named_environment(Some(&edit_env), window, cx)
                                },
                            )),
                        )
                        .child(
                            small_button(
                                SharedString::from(format!("script-environment-{ix}")),
                                "Setup script",
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.open_environment_script(&script_env, window, cx)
                                },
                            )),
                        )
                        .child(
                            small_button(
                                SharedString::from(format!("prebuild-environment-{ix}")),
                                "Prebuild…",
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.prebuild_environment(
                                        Some(prebuild_name.clone()),
                                        window,
                                        cx,
                                    )
                                },
                            )),
                        )
                        .child(
                            small_button(
                                SharedString::from(format!("delete-environment-{ix}")),
                                "Delete…",
                            )
                            .danger()
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.delete_environment(delete_name.clone(), window, cx)
                                },
                            )),
                        ),
                )
                .child(detail(summary, cx));
            if let Some(script) = self.render_environment_script(ix, &env.name, cx) {
                el = el.child(script);
            }
            page = page.child(el);
        }
        page.into_any_element()
    }
}
