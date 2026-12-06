use std::collections::BTreeMap;

use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, SharedString, Styled,
    Window, div,
};
use gpui_component::button::ButtonVariants;
use gpui_component::{Disableable, h_flex, v_flex};
use loom_client::oracle_proto::{Environment, Feature, NamedEnvironment, NamedFeature, valid_name};
use loom_view_model::settings::{age, parse_variables, variables_text};

use super::form::{self, Field};
use super::{SettingsView, card, detail, empty, header, now_unix, small_button, subheader};
use crate::ui::notify;

fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

fn script_summary(script: Option<&String>) -> String {
    match script {
        Some(script) => count(
            script.lines().count().max(1),
            "line of setup script",
            "lines of setup script",
        ),
        None => "no setup script".to_owned(),
    }
}

fn variables_summary(parts: &mut Vec<String>, variables: &BTreeMap<String, String>) {
    if !variables.is_empty() {
        parts.push(count(variables.len(), "variable", "variables"));
    }
}

fn environment_summary(environment: &Environment) -> String {
    let mut parts = vec![match &environment.base_image {
        Some(image) => format!("base image {image}"),
        None => "default base image".to_owned(),
    }];
    if !environment.features.is_empty() {
        parts.push(format!("features {}", environment.features.join(", ")));
    }
    variables_summary(&mut parts, &environment.variables);
    parts.push(script_summary(environment.setup_script.as_ref()));
    parts.join(" · ")
}

fn feature_summary(feature: &Feature) -> String {
    let mut parts = Vec::new();
    variables_summary(&mut parts, &feature.variables);
    parts.push(script_summary(feature.setup_script.as_ref()));
    parts.join(" · ")
}

fn parse_features(lines: &[String], known: &[String]) -> Result<Vec<String>, String> {
    let mut features: Vec<String> = Vec::new();
    for name in lines {
        if !known.contains(name) {
            return Err(format!("No feature has the name {name}."));
        }
        if features.contains(name) {
            return Err(format!("The feature {name} is there twice."));
        }
        features.push(name.clone());
    }
    Ok(features)
}

impl SettingsView {
    fn edit_named_environment(
        &mut self,
        existing: Option<&NamedEnvironment>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let link = self.link.clone();
        let config = &link.read(cx).config;
        let features_supported = config.features_supported;
        let known: Vec<String> = config.features.iter().map(|f| f.name.clone()).collect();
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
                .value(variables_text(&current.variables))
                .help("One NAME=VALUE on each line."),
        );
        if features_supported {
            let help = if known.is_empty() {
                "One feature on each line, in the sequence of installation. There are no features yet.".to_owned()
            } else {
                format!(
                    "One feature on each line, in the sequence of installation. Features: {}.",
                    known.join(", ")
                )
            };
            fields.push(
                Field::lines("Features", 3)
                    .placeholder("rust\nzsh")
                    .value(
                        current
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
                .value(current.setup_script.clone().unwrap_or_default())
                .help("The host runs this script as root in a new instance when it builds the codespace image. The setup scripts of the features run before it."),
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
                let features = if features_supported {
                    match parse_features(&values.lines(offset + 2), &known) {
                        Ok(features) => features,
                        Err(err) => return done.fail(err, window, cx),
                    }
                } else {
                    current.features.clone()
                };
                let script = values.raw(script_ix);
                let environment = Environment {
                    base_image: values.optional(offset),
                    setup_script: Some(script).filter(|s| !s.trim().is_empty()),
                    variables,
                    features,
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

    fn edit_feature(
        &mut self,
        existing: Option<&NamedFeature>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let link = self.link.clone();
        let current = existing.map(|f| f.feature.clone()).unwrap_or_default();
        let title = match existing {
            Some(feature) => format!("Feature {}", feature.name),
            None => "New feature".to_owned(),
        };
        let fixed_name = existing.map(|f| f.name.clone());
        let mut fields = Vec::new();
        if existing.is_none() {
            fields.push(
                Field::text("Name")
                    .placeholder("rust")
                    .help("1 to 40 lowercase letters, digits, and dashes."),
            );
        }
        fields.push(
            Field::lines("Environment variables", 4)
                .placeholder("CARGO_HOME=/usr/local/cargo")
                .value(variables_text(&current.variables))
                .help("One NAME=VALUE on each line. The variables of the environment replace the variables of its features."),
        );
        fields.push(
            Field::code("Setup script", "setup.sh", 320.)
                .value(current.setup_script.clone().unwrap_or_default())
                .help("The host runs this script as root when it builds the image of an environment that includes this feature."),
        );
        form::open(
            title,
            Some(
                "Environments can include this feature. A change applies to new image builds."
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
                let variables = match parse_variables(&values.lines(offset)) {
                    Ok(variables) => variables,
                    Err(err) => return done.fail(err, window, cx),
                };
                let script = values.raw(offset + 1);
                let feature = Feature {
                    setup_script: Some(script).filter(|s| !s.trim().is_empty()),
                    variables,
                };
                let task = super::call(&link, cx, move |client| async move {
                    client.set_feature(&name, feature).await
                });
                done.wait(task, |_, _, _| {}, window, cx);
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

    fn set_default_environment(
        &mut self,
        name: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let task = self.call(cx, move |client| async move {
            client.set_default_environment(name.as_deref()).await
        });
        let key = "default-environment".to_owned();
        self.act(Some(key), task, |_, _, _, _| {}, window, cx);
    }

    fn delete_feature(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_then(
            format!("Delete the feature {name}?"),
            "The oracle refuses this while any environment uses the feature.".to_owned(),
            "Delete",
            move |this, window, cx| {
                let feature_name = name.clone();
                let task = this.call(cx, move |client| async move {
                    client.delete_feature(&feature_name).await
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

    fn render_features(&self, page: gpui::Div, cx: &mut Context<Self>) -> gpui::Div {
        let now = now_unix();
        let link = self.link.read(cx);
        let features = link.config.features.clone();
        let environments = link.config.environments.clone();
        let add = small_button("new-feature", "New feature…")
            .on_click(cx.listener(|this, _, window, cx| this.edit_feature(None, window, cx)))
            .into_any_element();
        let mut page = page.child(subheader("Features", vec![add])).child(detail(
            "A feature is a setup script and environment variables that environments can share, such as the installation of a tool. The features of an environment install in their sequence before its own setup script.",
            cx,
        ));
        if features.is_empty() {
            page = page.child(empty("No features.", cx));
        }
        for (ix, feature) in features.iter().enumerate() {
            let used: Vec<String> = environments
                .iter()
                .filter(|e| e.environment.features.contains(&feature.name))
                .map(|e| e.name.clone())
                .collect();
            let mut summary = feature_summary(&feature.feature);
            summary.push_str(&format!(" · updated {}", age(now, feature.updated_at)));
            if !used.is_empty() {
                summary.push_str(&format!(" · environments {}", used.join(", ")));
            }
            let edit_feature = feature.clone();
            let delete_name = feature.name.clone();
            let el = card(cx)
                .debug_selector(move || format!("settings-feature-{ix}"))
                .child(
                    h_flex()
                        .gap_2()
                        .child(div().flex_1().text_sm().child(feature.name.clone()))
                        .child(
                            small_button(SharedString::from(format!("edit-feature-{ix}")), "Edit…")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.edit_feature(Some(&edit_feature), window, cx)
                                })),
                        )
                        .child(
                            small_button(
                                SharedString::from(format!("delete-feature-{ix}")),
                                "Delete…",
                            )
                            .danger()
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.delete_feature(delete_name.clone(), window, cx)
                                },
                            )),
                        ),
                )
                .child(detail(summary, cx));
            page = page.child(el);
        }
        page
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
        let features_supported = link.config.features_supported;
        let add = small_button("new-environment", "New environment…")
            .on_click(
                cx.listener(|this, _, window, cx| this.edit_named_environment(None, window, cx)),
            )
            .into_any_element();
        let mut page = v_flex().gap_2().child(header(
            "Environments",
            "Base image, features, setup script, and environment variables for codespace images. Hosts add their CA certificates and Docker mirrors. Workspaces without an environment use the default environment, or the default image if there is no default environment.",
            vec![add],
            cx,
        ));
        if environments.is_empty() {
            page = page.child(empty(
                "No environments. Workspaces without one use the default image.",
                cx,
            ));
        }
        let busy = self.is_busy("default-environment");
        for (ix, env) in environments.iter().enumerate() {
            let used: Vec<String> = workspaces
                .iter()
                .filter(|w| {
                    w.environment
                        .as_deref()
                        .map_or(env.default, |e| e == env.name)
                })
                .map(|w| w.name.clone())
                .collect();
            let mut summary = environment_summary(&env.environment);
            summary.push_str(&format!(" · updated {}", age(now, env.updated_at)));
            if !used.is_empty() {
                summary.push_str(&format!(" · workspaces {}", used.join(", ")));
            }
            let edit_env = env.clone();
            let prebuild_name = env.name.clone();
            let delete_name = env.name.clone();
            let default_name = (!env.default).then(|| env.name.clone());
            let title = if env.default {
                format!("{} (default)", env.name)
            } else {
                env.name.clone()
            };
            let el = card(cx)
                .debug_selector(move || format!("settings-environment-{ix}"))
                .child(
                    h_flex()
                        .gap_2()
                        .child(div().flex_1().text_sm().child(title))
                        .child(
                            small_button(
                                SharedString::from(format!("default-environment-{ix}")),
                                if env.default {
                                    "Clear default"
                                } else {
                                    "Make default"
                                },
                            )
                            .disabled(busy)
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.set_default_environment(default_name.clone(), window, cx)
                                },
                            )),
                        )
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
            page = page.child(el);
        }
        if features_supported {
            page = self.render_features(page, cx);
        }
        page.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn features_come_from_lines_in_their_sequence() {
        let known = vec!["rust".to_owned(), "zsh".to_owned(), "btop".to_owned()];
        let lines = vec!["zsh".to_owned(), "rust".to_owned()];
        assert_eq!(parse_features(&lines, &known).unwrap(), ["zsh", "rust"]);
        assert!(parse_features(&["java".to_owned()], &known).is_err());
        assert!(parse_features(&["zsh".to_owned(), "zsh".to_owned()], &known).is_err());
    }

    #[test]
    fn summaries_show_features() {
        let environment = Environment {
            features: vec!["rust".into(), "zsh".into()],
            ..Environment::default()
        };
        assert_eq!(
            environment_summary(&environment),
            "default base image · features rust, zsh · no setup script"
        );
        let feature = Feature {
            setup_script: Some("a\nb".into()),
            variables: BTreeMap::from([("A".into(), "1".into())]),
        };
        assert_eq!(
            feature_summary(&feature),
            "1 variable · 2 lines of setup script"
        );
    }
}
