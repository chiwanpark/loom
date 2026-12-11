use std::collections::BTreeMap;

use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, Styled, Window, div,
    prelude::FluentBuilder, px,
};
use gpui_component::{Disableable, h_flex, v_flex};
use gpui_kit_assets::IconName;
use loom_client::oracle_proto::{
    Feature, HostCheckStatus, Image, NamedEnvironment, NamedFeature, valid_name,
};
use loom_view_model::settings::{defaults_label, mount_label, parse_variables, variables_text};

use super::form::{self, Field};
use super::parts::{
    INDENT, MenuEntry, age_stat, badge, icon_button, list, list_row, menu_button, stat, stats,
    status_line, title,
};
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

    fn rename_environment(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let link = self.link.clone();
        let this = cx.entity().downgrade();
        form::open(
            format!("Rename the environment {name}"),
            Some(
                "The environment keeps its codespaces, notes, and settings. Open codespaces take the new name."
                    .to_owned(),
            ),
            vec![
                Field::text("Name")
                    .value(name.clone())
                    .help("1 to 40 lowercase letters, digits, and dashes."),
            ],
            "Rename",
            move |values, done, window, cx| {
                let new_name = values.text(0);
                if !valid_name(&new_name) {
                    return done.fail(
                        "Use 1 to 40 lowercase letters, digits, and dashes, and start with a letter.",
                        window,
                        cx,
                    );
                }
                let old = name.clone();
                let task = super::call(&link, cx, move |client| async move {
                    client.rename_environment(&old, &new_name).await
                });
                let (this, old) = (this.clone(), name.clone());
                done.wait(
                    task,
                    move |renamed, window, cx| {
                        let message = format!("Renamed the environment {old} to {}.", renamed.name);
                        let _ = this.update(cx, |view, cx| {
                            view.environment_renamed(&old, &renamed.name);
                            cx.notify();
                        });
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

    fn environment_renamed(&mut self, old: &str, new: &str) {
        if let Some(draft) = &mut self.environment
            && let Some(original) = &mut draft.original
            && original.name == old
        {
            original.name = new.to_owned();
            draft.name = new.to_owned();
        }
    }

    fn duplicate_environment(
        &mut self,
        source: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let link = self.link.clone();
        let this = cx.entity().downgrade();
        form::open(
            format!("Duplicate the environment {source}"),
            Some(format!(
                "The new environment gets the host, image, startup script, volumes, access, and defaults of {source}. Then you can change them."
            )),
            vec![
                Field::text("Name")
                    .value(format!("{source}-copy"))
                    .help("1 to 40 lowercase letters, digits, and dashes."),
                Field::check("Copy the notes", true),
            ],
            "Duplicate",
            move |values, done, window, cx| {
                let name = values.text(0);
                if !valid_name(&name) {
                    return done.fail(
                        "Use 1 to 40 lowercase letters, digits, and dashes, and start with a letter.",
                        window,
                        cx,
                    );
                }
                let notes = values.checked(1);
                let from = source.clone();
                let task = super::call(&link, cx, move |client| async move {
                    client.copy_environment(&from, &name, notes).await
                });
                let (this, source) = (this.clone(), source.clone());
                done.wait(
                    task,
                    move |copied, window, cx| {
                        for warning in copied.warnings {
                            notify::info(window, cx, format!("Warning: {warning}."));
                        }
                        let name = copied.environment.name.clone();
                        notify::success(
                            window,
                            cx,
                            format!("Made the environment {name} from {source}."),
                        );
                        let _ = this.update(cx, |view, cx| {
                            view.edit_environment(copied.environment, window, cx)
                        });
                    },
                    window,
                    cx,
                );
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
        let page = page.child(subheader("Features", vec![add])).child(detail(
            "Setup scripts and variables that images can share. An image installs its features in sequence, before its own setup script.",
            cx,
        ));
        if features.is_empty() {
            return page.child(empty("No features.", cx));
        }
        let mut rows = list(cx);
        for (ix, feature) in features.iter().enumerate() {
            let used: Vec<String> = environments
                .iter()
                .filter(|e| e.environment.image.features.contains(&feature.name))
                .map(|e| e.name.clone())
                .collect();
            let script = feature.feature.setup_script.as_ref();
            let variables = feature.feature.variables.len();
            let edit_feature = feature.clone();
            let delete_name = feature.name.clone();
            rows = rows.child(
                list_row(ix == 0, cx)
                    .debug_selector(move || format!("settings-feature-{ix}"))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(title(IconName::Puzzle, feature.name.clone(), cx))
                            .child(div().flex_1())
                            .child(
                                stats()
                                    .when(variables > 0, |el| {
                                        el.child(stat(
                                            format!("feature-variables-{ix}"),
                                            IconName::Variable,
                                            count(variables, "variable", "variables"),
                                            None,
                                            cx,
                                        ))
                                    })
                                    .when_some(script, |el, script| {
                                        el.child(stat(
                                            format!("feature-script-{ix}"),
                                            IconName::ScrollText,
                                            "Setup script",
                                            Some(script_summary(Some(script))),
                                            cx,
                                        ))
                                    })
                                    .child(stat(
                                        format!("feature-used-{ix}"),
                                        IconName::Container,
                                        if used.is_empty() {
                                            "Not used".to_owned()
                                        } else {
                                            used.join(", ")
                                        },
                                        Some("Environments that use this feature".to_owned()),
                                        cx,
                                    ))
                                    .child(age_stat(
                                        format!("feature-updated-{ix}"),
                                        "Updated",
                                        now,
                                        feature.updated_at,
                                        cx,
                                    )),
                            )
                            .child(
                                icon_button(format!("edit-feature-{ix}"), IconName::Pencil, "Edit")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.edit_feature(Some(&edit_feature), window, cx)
                                    })),
                            )
                            .child(menu_button(
                                format!("feature-menu-{ix}"),
                                "Feature actions",
                                vec![MenuEntry::new("Delete…", move |this, window, cx| {
                                    this.delete_feature(delete_name.clone(), window, cx)
                                })],
                                cx,
                            )),
                    ),
            );
        }
        page.child(rows)
    }

    fn render_environment(
        &self,
        ix: usize,
        env: &NamedEnvironment,
        open: usize,
        online: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let now = now_unix();
        let environment = &env.environment;
        let host = environment.host.clone();
        let prebuilding = self.is_busy(&format!("prebuild-environment-{}", env.name));
        let busy = self.is_busy("default-environment");
        let (edit_env, prebuild_name, delete_name, rename_name, duplicate_name) = (
            env.clone(),
            env.name.clone(),
            env.name.clone(),
            env.name.clone(),
            env.name.clone(),
        );
        let default_name = (!env.default).then(|| env.name.clone());
        let header = h_flex()
            .gap_2()
            .child(title(IconName::Container, env.name.clone(), cx))
            .when(env.default, |el| {
                el.child(badge(Some(IconName::Star), "Default", cx))
            })
            .child(div().flex_1())
            .child(
                icon_button(
                    format!("prebuild-environment-{ix}"),
                    IconName::Hammer,
                    "Prebuild the image",
                )
                .loading(prebuilding)
                .disabled(prebuilding || !online)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.prebuild_environment(prebuild_name.clone(), window, cx)
                })),
            )
            .child(
                icon_button(format!("edit-environment-{ix}"), IconName::Pencil, "Edit").on_click(
                    cx.listener(move |this, _, window, cx| {
                        this.edit_environment(edit_env.clone(), window, cx)
                    }),
                ),
            )
            .child(menu_button(
                format!("environment-menu-{ix}"),
                "Environment actions",
                vec![
                    MenuEntry::new(
                        if env.default {
                            "Clear default"
                        } else {
                            "Make default"
                        },
                        move |this, window, cx| {
                            this.set_default_environment(default_name.clone(), window, cx)
                        },
                    )
                    .disabled(busy),
                    MenuEntry::Separator,
                    MenuEntry::new("Rename…", move |this, window, cx| {
                        this.rename_environment(rename_name.clone(), window, cx)
                    }),
                    MenuEntry::new("Duplicate…", move |this, window, cx| {
                        this.duplicate_environment(duplicate_name.clone(), window, cx)
                    }),
                    MenuEntry::Separator,
                    MenuEntry::new("Delete…", move |this, window, cx| {
                        this.delete_environment(delete_name.clone(), window, cx)
                    }),
                ],
                cx,
            ));
        let image = &environment.image;
        let access = &environment.access;
        let secrets = access.secrets.len() + access.secret_files.len();
        let mut access_notes: Vec<String> = access
            .git_credentials
            .iter()
            .map(|c| format!("Git credential {c}"))
            .collect();
        access_notes.extend(
            access
                .secrets
                .iter()
                .map(|(variable, secret)| format!("{variable} from {secret}")),
        );
        access_notes.extend(
            access
                .secret_files
                .iter()
                .map(|(path, secret)| format!("{path} from {secret}")),
        );
        let row = stats()
            .child(stat(
                format!("environment-host-{ix}"),
                IconName::Server,
                host.clone(),
                Some("Host".to_owned()),
                cx,
            ))
            .child(stat(
                format!("environment-open-{ix}"),
                IconName::Box,
                count(open, "codespace", "codespaces"),
                Some("Open codespaces".to_owned()),
                cx,
            ))
            .child(stat(
                format!("environment-image-{ix}"),
                IconName::Layers,
                image
                    .base_image
                    .clone()
                    .unwrap_or_else(|| "Default image".to_owned()),
                Some(image_summary(image)),
                cx,
            ))
            .when(!image.features.is_empty(), |el| {
                el.child(stat(
                    format!("environment-features-{ix}"),
                    IconName::Puzzle,
                    image.features.join(", "),
                    Some("Features".to_owned()),
                    cx,
                ))
            })
            .when_some(environment.startup_script.as_ref(), |el, script| {
                el.child(stat(
                    format!("environment-startup-{ix}"),
                    IconName::SquareTerminal,
                    "Startup script",
                    Some(startup_summary(Some(script))),
                    cx,
                ))
            })
            .when(!environment.volumes.is_empty(), |el| {
                el.child(stat(
                    format!("environment-volumes-{ix}"),
                    IconName::HardDrive,
                    count(environment.volumes.len(), "volume", "volumes"),
                    Some(
                        environment
                            .volumes
                            .iter()
                            .map(mount_label)
                            .collect::<Vec<_>>()
                            .join("\n"),
                    ),
                    cx,
                ))
            })
            .when(!access.git_credentials.is_empty(), |el| {
                el.child(stat(
                    format!("environment-git-{ix}"),
                    IconName::GitBranch,
                    access.git_credentials.join(", "),
                    Some("Git credentials".to_owned()),
                    cx,
                ))
            })
            .when(secrets > 0, |el| {
                el.child(stat(
                    format!("environment-secrets-{ix}"),
                    IconName::KeyRound,
                    count(secrets, "secret", "secrets"),
                    Some(access_notes.join("\n")),
                    cx,
                ))
            })
            .when_some(defaults_label(&environment.defaults), |el, defaults| {
                el.child(stat(
                    format!("environment-defaults-{ix}"),
                    IconName::SlidersHorizontal,
                    defaults,
                    Some("Defaults for new codespaces".to_owned()),
                    cx,
                ))
            })
            .child(age_stat(
                format!("environment-updated-{ix}"),
                "Updated",
                now,
                env.updated_at,
                cx,
            ));
        card(cx)
            .debug_selector(move || format!("settings-environment-{ix}"))
            .child(header)
            .child(div().pl(px(INDENT)).child(row))
            .when(!online, |el| {
                el.child(div().pl(px(INDENT)).child(status_line(
                    format!("environment-offline-{ix}"),
                    HostCheckStatus::Warning,
                    format!("The host {host} is offline"),
                    None,
                    cx,
                )))
            })
            .into_any_element()
    }

    pub(super) fn render_environments(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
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
            "Templates for codespaces: a host, an image, a startup script, volumes, access, and defaults. The default environment is the first choice for a new codespace.",
            vec![add],
            cx,
        ));
        if let Some(draft) = self.render_environment_draft(cx) {
            page = page.child(draft);
        }
        if environments.is_empty() {
            page = page.child(empty("No environments.", cx));
        }
        for (ix, env) in environments.iter().enumerate() {
            let open = codespaces
                .iter()
                .filter(|c| c.environment == env.name && loom_view_model::codespaces::is_listed(c))
                .count();
            let online = hosts
                .iter()
                .any(|h| h.name == env.environment.host && h.connected);
            page = page.child(self.render_environment(ix, env, open, online, cx));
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
    }
}
