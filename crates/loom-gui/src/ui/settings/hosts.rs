use gpui::{
    AnyElement, App, ClickEvent, Context, InteractiveElement, IntoElement, ParentElement,
    SharedString, Styled, Window, div, prelude::FluentBuilder,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::menu::{DropdownMenu, PopupMenuItem};
use gpui_component::{ActiveTheme, Disableable, IconName, Sizable, h_flex, v_flex};
use loom_client::oracle_proto::{
    DockerSettings, Environment, Host, HostCheckStatus, HostLimits, Role, VolumeInput, VolumeKind,
    valid_name,
};
use loom_view_model::codespaces::{format_memory, parse_memory};
use loom_view_model::settings::{
    age, check_problems, limit_duration_field, limits_line, parse_limit_count,
    parse_limit_duration, parse_variables, split_certificates, usage_label, variables_text,
    volume_label, volumes_on_host,
};

use super::editor::TextFile;
use super::form::{self, Field};
use super::{SettingsView, card, danger, detail, empty, header, now_unix, small_button, warning};
use crate::ui::component_update;
use crate::ui::notify;

fn summary_line(host: &Host) -> String {
    let mut parts = vec![format!(
        "{} codespace{}, {} running",
        host.codespaces,
        if host.codespaces == 1 { "" } else { "s" },
        host.running
    )];
    match &host.report {
        Some(report) => {
            parts.push(format!("{} driver", report.driver));
            parts.push(format!("{} CPUs", report.cpus));
            parts.push(format_memory(report.memory_mib));
            parts.push(format!("loom-host {}", report.version));
        }
        None => parts.push("no report yet".to_owned()),
    }
    parts.join(" · ")
}

fn report_details(host: &Host) -> Option<String> {
    let report = host.report.as_ref()?;
    let mut parts = Vec::new();
    parts.extend(
        report
            .storage_driver
            .as_ref()
            .map(|s| format!("storage {s}")),
    );
    parts.extend(report.incus_version.as_ref().map(|v| format!("Incus {v}")));
    parts.extend(report.architecture.clone());
    parts.extend(
        report
            .max_codespaces
            .map(|n| format!("at most {n} codespaces")),
    );
    (!parts.is_empty()).then(|| parts.join(" · "))
}

fn environment_line(environment: &Environment) -> String {
    let mut parts = vec![match &environment.base_image {
        Some(image) => format!("base image {image}"),
        None => "the default base image".to_owned(),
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
    if !environment.ca_certificates.is_empty() {
        parts.push(count(
            environment.ca_certificates.len(),
            "CA certificate",
            "CA certificates",
        ));
    }
    if !environment.docker.registry_mirrors.is_empty() {
        parts.push(count(
            environment.docker.registry_mirrors.len(),
            "registry mirror",
            "registry mirrors",
        ));
    }
    parts.push(match &environment.setup_script {
        Some(script) => count(
            script.lines().count(),
            "line of setup script",
            "lines of setup script",
        ),
        None => "no setup script".to_owned(),
    });
    parts.join(" · ")
}

impl SettingsView {
    pub(super) fn load_host_sizes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let link = self.link.read(cx);
        let names: Vec<String> = link
            .hosts
            .iter()
            .filter(|h| h.connected && !volumes_on_host(&link.config.volumes, &h.name).is_empty())
            .map(|h| h.name.clone())
            .collect();
        for name in names {
            let host = name.clone();
            let task = self.call(
                cx,
                move |client| async move { client.host_volumes(&host).await },
            );
            let key = format!("sizes:{name}");
            if self.is_busy(&key) {
                continue;
            }
            self.busy.insert(key.clone());
            cx.spawn_in(
                window,
                async move |this, cx: &mut gpui::AsyncWindowContext| {
                    let result = task.await;
                    let _ = this.update(cx, |this, cx| {
                        this.busy.remove(&key);
                        this.host_sizes.insert(name, result);
                        cx.notify();
                    });
                },
            )
            .detach();
        }
    }

    pub(super) fn new_volume(&mut self, host: String, window: &mut Window, cx: &mut Context<Self>) {
        let link = self.link.clone();
        form::open(
            format!("New volume on {host}"),
            Some("A volume keeps its files when codespaces close. An Incus volume is a custom storage volume on this host. A host directory is a directory allowed by this host.".to_owned()),
            vec![
                Field::text("Name").placeholder("cache"),
                Field::choice("Kind", vec!["incus".to_owned(), "directory".to_owned()]),
                Field::text("Size limit")
                    .placeholder("20GiB")
                    .help("Only for an Incus volume. Empty for no limit."),
                Field::text("Host path")
                    .placeholder("/srv/data")
                    .help("Only for a host directory: an absolute path on the host."),
            ],
            "Create",
            move |values, done, window, cx| {
                let name = values.text(0);
                if !valid_name(&name) {
                    return done.fail("Use lowercase letters, digits, and dashes.", window, cx);
                }
                let kind = VolumeKind::parse(&values.text(1));
                let size_mib = match values.optional(2) {
                    None => None,
                    Some(text) => match parse_memory(&text) {
                        Some(mib) => Some(mib),
                        None => {
                            return done.fail(format!("{text:?} is not a size such as 20GiB."), window, cx);
                        }
                    },
                };
                let input = VolumeInput {
                    host: host.clone(),
                    name,
                    kind,
                    size_mib: size_mib.filter(|_| kind == VolumeKind::Incus),
                    path: values.optional(3).filter(|_| kind == VolumeKind::Directory),
                };
                let task = super::call(&link, cx, move |client| async move {
                    client.create_volume(input).await
                });
                done.wait(task, |_, _, _| {}, window, cx);
            },
            window,
            cx,
        );
    }

    fn delete_volume(
        &mut self,
        host: String,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.confirm_then(
            format!("Delete the volume {name} on {host}?"),
            "The host deletes the files of the volume. The oracle refuses this while a workspace or open codespace uses the volume.".to_owned(),
            "Delete",
            move |this, window, cx| {
                let (host, volume) = (host.clone(), name.clone());
                let task = this.call(cx, move |client| async move {
                    client.delete_volume(&host, &volume).await
                });
                this.act(None, task, |_, _, _, _| {}, window, cx);
            },
            window,
            cx,
        );
    }

    pub(super) fn check_host(
        &mut self,
        name: String,
        docker: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let host = name.clone();
        let task = self.call(cx, move |client| async move {
            client.check_host(&host, docker).await
        });
        self.act(
            Some(format!("check:{name}")),
            task,
            move |_, host, window, cx| {
                let problems = check_problems(&host.checks);
                if problems == 0 {
                    notify::success(
                        window,
                        cx,
                        format!("The host {} passed all checks.", host.name),
                    );
                } else {
                    notify::info(
                        window,
                        cx,
                        format!(
                            "The host {} has {problems} check results to look at.",
                            host.name
                        ),
                    );
                }
            },
            window,
            cx,
        );
    }

    fn edit_environment(&mut self, host: &Host, window: &mut Window, cx: &mut Context<Self>) {
        let link = self.link.clone();
        let name = host.name.clone();
        let current = host.environment.clone();
        form::open(
            format!("Environment of {name}"),
            Some("The host builds a new codespace image after a change. The next codespace waits for the build.".to_owned()),
            vec![
                Field::text("Base image")
                    .placeholder("images:debian/13")
                    .value(current.base_image.clone().unwrap_or_default())
                    .help("Empty for the default image of loom-host."),
                Field::lines("Environment variables", 3)
                    .placeholder("HTTP_PROXY=http://proxy.example.com:3128")
                    .value(variables_text(&current))
                    .help("One NAME=VALUE on each line, for example proxy settings."),
                Field::lines("CA certificates", 3)
                    .placeholder("-----BEGIN CERTIFICATE-----")
                    .value(current.ca_certificates.join("\n")),
                Field::lines("Docker registry mirrors", 2)
                    .placeholder("https://mirror.example.com")
                    .value(current.docker.registry_mirrors.join("\n"))
                    .help("One URL on each line."),
            ],
            "Save",
            move |values, done, window, cx| {
                let variables = match parse_variables(&values.lines(1)) {
                    Ok(variables) => variables,
                    Err(err) => return done.fail(err, window, cx),
                };
                let environment = Environment {
                    base_image: values.optional(0),
                    setup_script: current.setup_script.clone(),
                    variables,
                    ca_certificates: split_certificates(&values.raw(2)),
                    docker: DockerSettings {
                        registry_mirrors: values.lines(3),
                    },
                };
                let host = name.clone();
                let task = super::call(&link, cx, move |client| async move {
                    client.set_host_environment(&host, environment).await
                });
                done.wait(task, |_, _, _| {}, window, cx);
            },
            window,
            cx,
        );
    }

    fn edit_ssh(&mut self, host: &Host, window: &mut Window, cx: &mut Context<Self>) {
        let link = self.link.clone();
        let name = host.name.clone();
        form::open(
            format!("SSH destination of {name}"),
            Some("The desktop client can connect to the codespaces of this host over SSH. Give the machine where loom-host runs. Leave it empty to remove it.".to_owned()),
            vec![Field::text("SSH destination")
                .placeholder("dev@host.example.com")
                .value(host.ssh.clone().unwrap_or_default())],
            "Save",
            move |values, done, window, cx| {
                let destination = values.optional(0);
                let host = name.clone();
                let task = super::call(&link, cx, move |client| async move {
                    client.set_host_ssh(&host, destination.as_deref()).await
                });
                done.wait(task, |_, _, _| {}, window, cx);
            },
            window,
            cx,
        );
    }

    fn edit_limits(&mut self, host: &Host, window: &mut Window, cx: &mut Context<Self>) {
        let link = self.link.clone();
        let name = host.name.clone();
        let current = host.limits;
        let count = |n: Option<u32>| n.map(|n| n.to_string()).unwrap_or_default();
        form::open(
            format!("Limits of {name}"),
            Some("Leave a field empty for no maximum, or for the default of the oracle. The limits apply to new codespaces and to the next check of the oracle.".to_owned()),
            vec![
                Field::text("Maximum codespaces")
                    .placeholder("no maximum")
                    .value(count(current.max_codespaces))
                    .help("Open codespaces, running or stopped."),
                Field::text("Maximum running codespaces")
                    .placeholder("no maximum")
                    .value(count(current.max_running))
                    .help("Stop or close a codespace to create or resume another one."),
                Field::text("Idle stop")
                    .placeholder("default of the oracle")
                    .value(limit_duration_field(current.idle_stop_secs))
                    .help("Stop a codespace after this time without clients, turns, or terminals, such as 30m or 2h. 'never' turns it off."),
                Field::text("Retention")
                    .placeholder("default of the oracle")
                    .value(limit_duration_field(current.retention_secs))
                    .help("Delete a codespace after it is stopped for this time, such as 30d. 'never' keeps stopped codespaces."),
            ],
            "Save",
            move |values, done, window, cx| {
                let parsed = (|| {
                    Ok::<_, String>(HostLimits {
                        max_codespaces: parse_limit_count(&values.raw(0))?,
                        max_running: parse_limit_count(&values.raw(1))?,
                        idle_stop_secs: parse_limit_duration(&values.raw(2))?,
                        retention_secs: parse_limit_duration(&values.raw(3))?,
                    })
                })();
                let limits = match parsed {
                    Ok(limits) => limits,
                    Err(err) => return done.fail(err, window, cx),
                };
                let host = name.clone();
                let task = super::call(&link, cx, move |client| async move {
                    client.set_host_limits(&host, limits).await
                });
                done.wait(task, |_, _, _| {}, window, cx);
            },
            window,
            cx,
        );
    }

    fn remove_host(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_then(
            format!("Remove the host {name}?"),
            "The host cannot connect to the oracle again. The oracle refuses this while workspaces or codespaces use the host.".to_owned(),
            "Remove",
            move |this, window, cx| {
                let host = name.clone();
                let task = this.call(cx, move |client| async move { client.remove_host(&host).await });
                this.act(None, task, |_, _, _, _| {}, window, cx);
            },
            window,
            cx,
        );
    }

    fn open_script(&mut self, host: &Host, window: &mut Window, cx: &mut Context<Self>) {
        if self.scripts.contains_key(&host.name) {
            return;
        }
        let script = host.environment.setup_script.clone().unwrap_or_default();
        let file = TextFile::new("setup.sh", &script, window, cx);
        self.scripts.insert(host.name.clone(), file);
        cx.notify();
    }

    fn close_script(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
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

    fn save_script(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = self.scripts.get(&name) else {
            return;
        };
        let text = file.text(cx);
        let Some(host) = self.link.read(cx).hosts.iter().find(|h| h.name == name) else {
            return;
        };
        let mut environment = host.environment.clone();
        environment.setup_script = Some(text.clone()).filter(|t| !t.trim().is_empty());
        let host = name.clone();
        let task = self.call(cx, move |client| async move {
            client.set_host_environment(&host, environment).await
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
                    "Saved the setup script. The next codespace builds a new image.",
                );
            },
            window,
            cx,
        );
    }

    fn toggle_host(&mut self, name: &str, cx: &mut Context<Self>) {
        if !self.expanded_hosts.remove(name) {
            self.expanded_hosts.insert(name.to_owned());
        }
        cx.notify();
    }

    fn render_host_menu(&self, ix: usize, host: &Host, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.entity().downgrade();
        let host = host.clone();
        let can_check = host.connected && !self.is_busy(&format!("check:{}", host.name));
        Button::new(SharedString::from(format!("host-menu-{ix}")))
            .ghost()
            .xsmall()
            .icon(IconName::Ellipsis)
            .tooltip("Host actions")
            .dropdown_menu(move |menu, _, _| {
                let action =
                    |run: fn(&mut SettingsView, &Host, &mut Window, &mut Context<SettingsView>)| {
                        let this = this.clone();
                        let host = host.clone();
                        move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                            let _ = this.update(cx, |view, cx| run(view, &host, window, cx));
                        }
                    };
                menu.item(
                    PopupMenuItem::new("Check with Docker")
                        .disabled(!can_check)
                        .on_click(action(|view, host, window, cx| {
                            view.check_host(host.name.clone(), true, window, cx)
                        })),
                )
                .separator()
                .item(PopupMenuItem::new("Environment…").on_click(action(Self::edit_environment)))
                .item(PopupMenuItem::new("Setup script").on_click(action(Self::open_script)))
                .item(PopupMenuItem::new("SSH destination…").on_click(action(Self::edit_ssh)))
                .item(PopupMenuItem::new("Limits…").on_click(action(Self::edit_limits)))
                .separator()
                .item(PopupMenuItem::new("Remove host…").on_click(action(
                    |view, host, window, cx| view.remove_host(host.name.clone(), window, cx),
                )))
            })
            .into_any_element()
    }

    fn render_host(&self, ix: usize, host: &Host, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let now = now_unix();
        let name = host.name.clone();
        let checking = self.is_busy(&format!("check:{name}"));
        let update = component_update::host_outdated(host);
        let expanded = self.expanded_hosts.contains(&name);
        let mut el = card(cx)
            .debug_selector(move || format!("settings-host-{ix}"))
            .child(
                h_flex()
                    .gap_2()
                    .child({
                        let name = name.clone();
                        div()
                            .debug_selector(move || format!("host-details-{ix}"))
                            .child(
                                Button::new(SharedString::from(format!("host-details-{ix}")))
                                    .ghost()
                                    .xsmall()
                                    .icon(if expanded {
                                        IconName::ChevronDown
                                    } else {
                                        IconName::ChevronRight
                                    })
                                    .tooltip(if expanded {
                                        "Hide details"
                                    } else {
                                        "Show details"
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_host(&name, cx)
                                    })),
                            )
                    })
                    .child(
                        h_flex()
                            .flex_1()
                            .gap_2()
                            .child(div().text_sm().child(name.clone()))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(if host.connected {
                                        theme.success
                                    } else {
                                        theme.muted_foreground
                                    })
                                    .child(if host.connected {
                                        "connected"
                                    } else {
                                        "offline"
                                    }),
                            ),
                    )
                    .when_some(update, |el, version| {
                        let (link, host) = (self.link.clone(), host.clone());
                        el.child(
                            small_button(
                                SharedString::from(format!("update-host-{ix}")),
                                "Update…",
                            )
                            .tooltip(format!(
                                "Update loom-host from {version} to {}",
                                component_update::client_version()
                            ))
                            .on_click(cx.listener(
                                move |_, _, window, cx| {
                                    component_update::update_host(link.clone(), &host, window, cx)
                                },
                            )),
                        )
                    })
                    .child({
                        let name = name.clone();
                        small_button(SharedString::from(format!("check-host-{ix}")), "Check")
                            .loading(checking)
                            .disabled(!host.connected || checking)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.check_host(name.clone(), false, window, cx)
                            }))
                    })
                    .child(self.render_host_menu(ix, host, cx)),
            )
            .child(detail(summary_line(host), cx));
        for reach in &host.reach {
            if let Some(error) = &reach.error {
                el = el.child(danger(
                    format!("Cannot reach the Git provider {}: {error}", reach.name),
                    cx,
                ));
            }
        }
        let checked = host.checked_at.map(|t| age(now, t));
        if expanded {
            el = el.child(self.render_host_details(ix, host, checked, cx));
        } else {
            for check in &host.checks {
                let text = format!("{}: {}", check.name, check.detail);
                match check.status {
                    HostCheckStatus::Ok => {}
                    HostCheckStatus::Warning | HostCheckStatus::Unknown => {
                        el = el.child(warning(text, cx))
                    }
                    HostCheckStatus::Failed => el = el.child(danger(text, cx)),
                }
            }
            if !host.checks.is_empty() && check_problems(&host.checks) == 0 {
                el = el.child(detail(
                    match &checked {
                        Some(checked) => format!("Passed all checks, {checked}."),
                        None => "Passed all checks.".to_owned(),
                    },
                    cx,
                ));
            }
        }
        if let Some(script) = self.render_script(ix, &name, cx) {
            el = el.child(script);
        }
        el.into_any_element()
    }

    fn render_host_details(
        &self,
        ix: usize,
        host: &Host,
        checked: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let now = now_unix();
        let mut facts = Vec::new();
        facts.extend(report_details(host));
        facts.push(format!("Added {}", age(now, host.added_at)));
        facts.push(format!("Limits: {}", limits_line(&host.limits)));
        facts.push(match &host.ssh {
            Some(ssh) => format!("SSH destination {ssh}"),
            None => "No SSH destination".to_owned(),
        });
        facts.push(format!(
            "Environment: {}",
            environment_line(&host.environment)
        ));
        let mut el = v_flex().gap_1().pt_1();
        for fact in facts {
            el = el.child(detail(fact, cx));
        }
        for reach in &host.reach {
            if reach.error.is_none() {
                el = el.child(detail(
                    format!("Reaches the Git provider {}.", reach.name),
                    cx,
                ));
            }
        }
        if !host.checks.is_empty() {
            let title = checked
                .map(|t| format!("Checks, {t}:"))
                .unwrap_or_else(|| "Checks:".to_owned());
            el = el.child(div().pt_1().text_xs().child(title));
            for check in &host.checks {
                let text = format!("{} · {}: {}", check.status, check.name, check.detail);
                el = el.child(match check.status {
                    HostCheckStatus::Ok => detail(text, cx),
                    HostCheckStatus::Warning | HostCheckStatus::Unknown => warning(text, cx),
                    HostCheckStatus::Failed => danger(text, cx),
                });
            }
        }
        let link = self.link.read(cx);
        let volumes = volumes_on_host(&link.config.volumes, &host.name);
        let workspaces = &link.workspaces;
        el = el.child(
            h_flex()
                .pt_1()
                .gap_2()
                .child(div().flex_1().text_xs().child("Volumes"))
                .when(!volumes.is_empty(), |el| {
                    el.child(
                        Button::new(SharedString::from(format!("refresh-sizes-{ix}")))
                            .ghost()
                            .xsmall()
                            .icon(IconName::RefreshCw)
                            .tooltip("Read volume sizes")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.load_host_sizes(window, cx)),
                            ),
                    )
                })
                .child({
                    let host_name = host.name.clone();
                    small_button(
                        SharedString::from(format!("new-volume-{ix}")),
                        "New volume…",
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.new_volume(host_name.clone(), window, cx)
                    }))
                }),
        );
        if volumes.is_empty() {
            el = el.child(detail("No volumes on this host.", cx));
        }
        let sizes = self.host_sizes.get(&host.name);
        for (v_ix, volume) in volumes.iter().enumerate() {
            let size = match sizes {
                Some(Ok(usages)) => usages
                    .iter()
                    .find(|u| u.name == volume.name)
                    .map(usage_label),
                Some(Err(err)) => Some(format!("size unknown: {err}")),
                None => None,
            };
            let used: Vec<String> = workspaces
                .iter()
                .filter(|w| {
                    w.host == host.name && w.volumes.iter().any(|m| m.volume == volume.name)
                })
                .map(|w| w.name.clone())
                .collect();
            let mut parts = vec![volume_label(volume)];
            if let Some(size) = size {
                parts.push(size);
            }
            if volume.kind == VolumeKind::Incus && !volume.created_on_host {
                parts.push("not created yet".to_owned());
            }
            if !used.is_empty() {
                parts.push(format!("workspaces {}", used.join(", ")));
            }
            let (vol_host, vol_name) = (host.name.clone(), volume.name.clone());
            el = el.child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(detail(
                        format!("{} · {}", volume.name, parts.join(" · ")),
                        cx,
                    )))
                    .child(
                        div()
                            .debug_selector(move || format!("delete-volume-{ix}-{v_ix}"))
                            .child(
                                small_button(
                                    SharedString::from(format!("delete-volume-{ix}-{v_ix}")),
                                    "Delete…",
                                )
                                .danger()
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        this.delete_volume(
                                            vol_host.clone(),
                                            vol_name.clone(),
                                            window,
                                            cx,
                                        )
                                    },
                                )),
                            ),
                    ),
            );
        }
        el.into_any_element()
    }

    fn render_script(&self, ix: usize, name: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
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
                                        this.save_script(save.clone(), window, cx)
                                    })),
                            )
                            .child(
                                small_button(SharedString::from(format!("close-script-{ix}")), "Close")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.close_script(&close, window, cx)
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

    pub(super) fn render_hosts(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let hosts = self.link.read(cx).hosts.clone();
        let add = small_button("add-host", "Add host…")
            .loading(self.is_busy("pair:host"))
            .on_click(
                cx.listener(|this, _, window, cx| this.create_pairing(Role::Host, window, cx)),
            )
            .into_any_element();
        let mut page = v_flex().gap_2().child(header(
            "Hosts",
            "The machines that run codespaces with loom-host. The local rules of a host stay in the file on the host.",
            vec![add],
            cx,
        ));
        if let Some(pairing) = self.render_pairing(Role::Host, cx) {
            page = page.child(pairing);
        }
        if hosts.is_empty() {
            page = page.child(empty(
                "No hosts. Click Add host… and run loom-host join with the link on the host.",
                cx,
            ));
        }
        for (ix, host) in hosts.iter().enumerate() {
            page = page.child(self.render_host(ix, host, cx));
        }
        page.into_any_element()
    }
}
