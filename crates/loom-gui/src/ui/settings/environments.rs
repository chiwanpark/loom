use std::collections::BTreeMap;

use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, SharedString, Styled,
    Window, div,
};
use gpui_component::button::ButtonVariants;
use gpui_component::{Disableable, h_flex, v_flex};
use loom_client::oracle_proto::{Feature, Image, NamedFeature, valid_name};
use loom_view_model::settings::{
    age, defaults_label, mount_label, parse_variables, variables_text,
};

use super::form::{self, Field};
use super::{SettingsView, card, danger, detail, empty, header, now_unix, small_button, subheader};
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

pub(super) fn image_summary(image: &Image) -> String {
    let mut parts = vec![match &image.base_image {
        Some(image) => format!("base image {image}"),
        None => "default base image".to_owned(),
    }];
    if !image.features.is_empty() {
        parts.push(format!("features {}", image.features.join(", ")));
    }
    variables_summary(&mut parts, &image.variables);
    parts.push(script_summary(image.setup_script.as_ref()));
    parts.join(" · ")
}

pub(super) fn startup_summary(script: Option<&String>) -> String {
    match script {
        Some(script) => count(
            script.lines().count().max(1),
            "line of startup script",
            "lines of startup script",
        ),
        None => "no startup script".to_owned(),
    }
}

fn feature_summary(feature: &Feature) -> String {
    let mut parts = Vec::new();
    variables_summary(&mut parts, &feature.variables);
    parts.push(script_summary(feature.setup_script.as_ref()));
    parts.join(" · ")
}

pub(super) fn parse_features(lines: &[String], known: &[String]) -> Result<Vec<String>, String> {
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
            "The oracle refuses this while the environment has open codespaces. The notes of the environment go with it.".to_owned(),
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
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = format!("prebuild-environment-{name}");
        let task = self.call(cx, move |client| async move {
            client.prebuild_environment(&name).await
        });
        self.act(
            Some(key),
            task,
            |_, result, window, cx| {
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
            "A feature is a setup script and environment variables that the images of environments can share, such as the installation of a tool. The features of an image install in their sequence before its own setup script.",
            cx,
        ));
        if features.is_empty() {
            page = page.child(empty("No features.", cx));
        }
        for (ix, feature) in features.iter().enumerate() {
            let used: Vec<String> = environments
                .iter()
                .filter(|e| e.environment.image.features.contains(&feature.name))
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
        let hosts = link.hosts.clone();
        let codespaces = link.codespaces.clone();
        let features_supported = link.config.features_supported;
        let add = small_button("new-environment", "New environment…")
            .on_click(cx.listener(|this, _, window, cx| this.new_environment(window, cx)))
            .into_any_element();
        let mut page = v_flex().gap_2().child(header(
            "Environments",
            "Each environment has a host, the image of its codespaces, a startup script, volumes, access, and defaults. A codespace is a launched environment. The hosts add their CA certificates and Docker mirrors to the images. The default environment is the first choice in the new codespace dialog.",
            vec![add],
            cx,
        ));
        if let Some(draft) = self.render_environment_draft(cx) {
            page = page.child(draft);
        }
        if environments.is_empty() {
            page = page.child(empty("No environments.", cx));
        }
        let busy = self.is_busy("default-environment");
        for (ix, env) in environments.iter().enumerate() {
            let open = codespaces
                .iter()
                .filter(|c| c.environment == env.name && loom_view_model::codespaces::is_listed(c))
                .count();
            let host = &env.environment.host;
            let online = hosts.iter().any(|h| &h.name == host && h.connected);
            let summary = format!(
                "host {host} · {open} open codespaces · updated {}",
                age(now, env.updated_at)
            );
            let edit_env = env.clone();
            let prebuild_name = env.name.clone();
            let prebuilding = self.is_busy(&format!("prebuild-environment-{}", env.name));
            let delete_name = env.name.clone();
            let default_name = (!env.default).then(|| env.name.clone());
            let title = if env.default {
                format!("{} (default)", env.name)
            } else {
                env.name.clone()
            };
            let mut el = card(cx)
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
                                "Edit",
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.edit_environment(edit_env.clone(), window, cx)
                                },
                            )),
                        )
                        .child(
                            small_button(
                                SharedString::from(format!("prebuild-environment-{ix}")),
                                "Prebuild",
                            )
                            .loading(prebuilding)
                            .disabled(prebuilding || !online)
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.prebuild_environment(prebuild_name.clone(), window, cx)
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
                .child(detail(summary, cx))
                .child(detail(image_summary(&env.environment.image), cx))
                .child(detail(
                    startup_summary(env.environment.startup_script.as_ref()),
                    cx,
                ));
            if !online {
                el = el.child(danger(format!("The host {host} is offline."), cx));
            }
            for mount in &env.environment.volumes {
                el = el.child(detail(format!("volume {}", mount_label(mount)), cx));
            }
            if let Some(defaults) = defaults_label(&env.environment.defaults) {
                el = el.child(detail(format!("defaults: {defaults}"), cx));
            }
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
        let image = Image {
            features: vec!["rust".into(), "zsh".into()],
            ..Image::default()
        };
        assert_eq!(
            image_summary(&image),
            "default base image · features rust, zsh · no setup script"
        );
        assert_eq!(startup_summary(None), "no startup script");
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
