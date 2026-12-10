use gpui::{
    AnyElement, App, ClickEvent, Context, Div, FontWeight, InteractiveElement, IntoElement,
    ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled, Window, div,
    prelude::FluentBuilder, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::menu::{DropdownMenu, PopupMenuItem};
use gpui_component::tooltip::Tooltip;
use gpui_component::{ActiveTheme, Disableable, Icon, Sizable, h_flex, v_flex};
use gpui_kit_assets::IconName;
use loom_client::oracle_proto::{
    DockerSettings, Host, HostCheck, HostCheckStatus, HostEnvironment, HostLimits, Role,
    VolumeInput, VolumeKind, valid_name,
};
use loom_view_model::codespaces::{format_memory, parse_memory};
use loom_view_model::settings::{
    age, check_problems, limit_duration_field, limits_line, parse_limit_count,
    parse_limit_duration, split_certificates, usage_label, volumes_on_host,
};

use super::form::{self, Field};
use super::{SettingsView, card, detail, empty, header, now_unix, small_button};
use crate::ui::component_update;
use crate::ui::notify;

fn plural(n: u32, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

fn status_color(status: HostCheckStatus, cx: &App) -> gpui::Hsla {
    let theme = cx.theme();
    match status {
        HostCheckStatus::Ok => theme.muted_foreground,
        HostCheckStatus::Warning | HostCheckStatus::Unknown => theme.warning,
        HostCheckStatus::Failed => theme.danger,
    }
}

fn status_icon(status: HostCheckStatus, cx: &App) -> Icon {
    let theme = cx.theme();
    let (icon, color) = match status {
        HostCheckStatus::Ok => (IconName::CircleCheck, theme.success),
        HostCheckStatus::Warning | HostCheckStatus::Unknown => {
            (IconName::TriangleAlert, theme.warning)
        }
        HostCheckStatus::Failed => (IconName::CircleX, theme.danger),
    };
    Icon::new(icon).xsmall().text_color(color)
}

fn with_tooltip(el: Stateful<Div>, tooltip: Option<String>) -> Stateful<Div> {
    match tooltip {
        Some(text) => el.tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx)),
        None => el,
    }
}

fn stat(
    id: String,
    icon: IconName,
    text: impl Into<SharedString>,
    tooltip: Option<String>,
    cx: &App,
) -> Stateful<Div> {
    with_tooltip(
        h_flex()
            .id(SharedString::from(id))
            .gap_1()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(Icon::new(icon).xsmall())
            .child(text.into()),
        tooltip,
    )
}

fn status_line(
    id: String,
    status: HostCheckStatus,
    text: impl Into<SharedString>,
    tooltip: Option<String>,
    cx: &App,
) -> Stateful<Div> {
    with_tooltip(
        h_flex()
            .id(SharedString::from(id))
            .gap_1p5()
            .text_xs()
            .text_color(status_color(status, cx))
            .child(status_icon(status, cx))
            .child(div().min_w_0().truncate().child(text.into())),
        tooltip,
    )
}

fn short_error(error: &str) -> &str {
    error.rsplit(": ").next().unwrap_or(error)
}

fn check_text(check: &HostCheck) -> &str {
    check.summary.as_deref().unwrap_or(&check.detail)
}

fn check_tooltip(check: &HostCheck) -> Option<String> {
    match &check.summary {
        None => Some(check.detail.clone()),
        Some(_) if check.notes.is_empty() => None,
        Some(_) => Some(check.notes.join("\n")),
    }
}

fn host_stats(ix: usize, host: &Host, cx: &App) -> Div {
    let mut row = h_flex()
        .flex_wrap()
        .gap_x_3()
        .gap_y_1()
        .child(stat(
            format!("host-codespaces-{ix}"),
            IconName::Box,
            plural(host.codespaces, "codespace", "codespaces"),
            None,
            cx,
        ))
        .child(stat(
            format!("host-running-{ix}"),
            IconName::Play,
            format!("{} running", host.running),
            None,
            cx,
        ));
    let Some(report) = &host.report else {
        return row.child(detail("No report yet", cx));
    };
    let mut storage = vec![format!("{} driver", report.driver)];
    storage.extend(
        report
            .storage_driver
            .as_ref()
            .map(|s| format!("{s} storage")),
    );
    storage.extend(report.incus_version.as_ref().map(|v| format!("Incus {v}")));
    storage.extend(report.architecture.clone());
    let version = report.version.split_whitespace().next().unwrap_or_default();
    row = row
        .child(stat(
            format!("host-cpus-{ix}"),
            IconName::Cpu,
            format!("{} CPUs", report.cpus),
            None,
            cx,
        ))
        .child(stat(
            format!("host-memory-{ix}"),
            IconName::MemoryStick,
            format_memory(report.memory_mib),
            None,
            cx,
        ))
        .child(stat(
            format!("host-storage-{ix}"),
            IconName::HardDrive,
            report
                .storage_driver
                .clone()
                .unwrap_or_else(|| report.driver.clone()),
            Some(storage.join(" · ")),
            cx,
        ))
        .child(stat(
            format!("host-version-{ix}"),
            IconName::Tag,
            format!("v{version}"),
            Some(format!("loom-host {}", report.version)),
            cx,
        ));
    row
}

fn section(title: &str, note: Option<String>, actions: Vec<AnyElement>, cx: &App) -> Div {
    h_flex()
        .pt_2()
        .gap_2()
        .min_h(px(26.))
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .child(title.to_owned()),
        )
        .when_some(note, |el, note| {
            el.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(note),
            )
        })
        .child(div().flex_1())
        .children(actions)
}

fn host_environment_line(environment: &HostEnvironment) -> String {
    let mut parts = Vec::new();
    let count = |n: usize, one: &str, many: &str| {
        if n == 1 {
            format!("1 {one}")
        } else {
            format!("{n} {many}")
        }
    };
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
    if parts.is_empty() {
        return "No CA certificates".to_owned();
    }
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
            "The host deletes the files of the volume. The oracle refuses this while an environment or open codespace uses the volume.".to_owned(),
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

    fn edit_host_environment(&mut self, host: &Host, window: &mut Window, cx: &mut Context<Self>) {
        let link = self.link.clone();
        let name = host.name.clone();
        let current = host.environment.clone();
        form::open(
            format!("Environment of {name}"),
            Some("CA certificates and Docker registry mirrors apply to every codespace image built on this host.".to_owned()),
            vec![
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
                let environment = HostEnvironment {
                    ca_certificates: split_certificates(&values.raw(0)),
                    docker: DockerSettings {
                        registry_mirrors: values.lines(1),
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
            "The host cannot connect to the oracle again. The oracle refuses this while environments or codespaces use the host.".to_owned(),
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
                .item(
                    PopupMenuItem::new("Environment…")
                        .on_click(action(Self::edit_host_environment)),
                )
                .item(PopupMenuItem::new("SSH destination…").on_click(action(Self::edit_ssh)))
                .item(PopupMenuItem::new("Limits…").on_click(action(Self::edit_limits)))
                .separator()
                .item(PopupMenuItem::new("Remove host…").on_click(action(
                    |view, host, window, cx| view.remove_host(host.name.clone(), window, cx),
                )))
            })
            .into_any_element()
    }

    fn setting_button(
        &self,
        id: String,
        icon: IconName,
        label: String,
        host: &Host,
        edit: fn(&mut Self, &Host, &mut Window, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) -> Button {
        let host = host.clone();
        Button::new(SharedString::from(id))
            .outline()
            .xsmall()
            .icon(Icon::new(icon))
            .label(label)
            .on_click(cx.listener(move |this, _, window, cx| edit(this, &host, window, cx)))
    }

    fn render_host(&self, ix: usize, host: &Host, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let now = now_unix();
        let name = host.name.clone();
        let checking = self.is_busy(&format!("check:{name}"));
        let update = component_update::host_outdated(host);
        let expanded = self.expanded_hosts.contains(&name);
        let connected = host.connected;
        let header = h_flex()
            .gap_2()
            .child({
                let name = name.clone();
                div()
                    .debug_selector(move || format!("host-details-{ix}"))
                    .child(
                        Button::new(SharedString::from(format!("host-details-{ix}")))
                            .ghost()
                            .xsmall()
                            .icon(Icon::new(if expanded {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            }))
                            .tooltip(if expanded {
                                "Hide details"
                            } else {
                                "Show details"
                            })
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.toggle_host(&name, cx)),
                            ),
                    )
            })
            .child(
                Icon::new(IconName::Server)
                    .small()
                    .text_color(theme.muted_foreground),
            )
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name.clone()),
            )
            .child(
                div()
                    .id(SharedString::from(format!("host-status-{ix}")))
                    .size(px(8.))
                    .rounded_full()
                    .bg(if connected {
                        theme.success
                    } else {
                        theme.muted_foreground
                    })
                    .tooltip(move |window, cx| {
                        Tooltip::new(if connected { "Connected" } else { "Offline" })
                            .build(window, cx)
                    }),
            )
            .when(!connected, |el| el.child(detail("offline", cx)))
            .child(div().flex_1())
            .when_some(update, |el, version| {
                let (link, host) = (self.link.clone(), host.clone());
                el.child(
                    small_button(SharedString::from(format!("update-host-{ix}")), "Update…")
                        .tooltip(format!(
                            "Update loom-host from {version} to {}",
                            component_update::client_version()
                        ))
                        .on_click(cx.listener(move |_, _, window, cx| {
                            component_update::update_host(link.clone(), &host, window, cx)
                        })),
                )
            })
            .child({
                let name = name.clone();
                Button::new(SharedString::from(format!("check-host-{ix}")))
                    .ghost()
                    .xsmall()
                    .icon(Icon::new(IconName::ShieldCheck))
                    .tooltip("Check the host")
                    .loading(checking)
                    .disabled(!connected || checking)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.check_host(name.clone(), false, window, cx)
                    }))
            })
            .child(self.render_host_menu(ix, host, cx));
        let mut el = card(cx)
            .debug_selector(move || format!("settings-host-{ix}"))
            .child(header)
            .child(div().pl_8().child(host_stats(ix, host, cx)));
        let checked = host.checked_at.map(|t| age(now, t));
        if expanded {
            el = el.child(self.render_host_details(ix, host, checked, cx));
        } else {
            let mut problems = v_flex().pl_8().gap_1();
            let mut count = 0;
            for (r, reach) in host.reach.iter().enumerate() {
                if let Some(error) = &reach.error {
                    count += 1;
                    problems = problems.child(status_line(
                        format!("host-reach-{ix}-{r}"),
                        HostCheckStatus::Failed,
                        format!("Cannot reach {}: {}", reach.name, short_error(error)),
                        Some(error.clone()),
                        cx,
                    ));
                }
            }
            for (c, check) in host.checks.iter().enumerate() {
                if check.status != HostCheckStatus::Ok {
                    count += 1;
                    problems = problems.child(status_line(
                        format!("host-problem-{ix}-{c}"),
                        check.status,
                        format!("{}: {}", check.name, check_text(check)),
                        check_tooltip(check),
                        cx,
                    ));
                }
            }
            if count == 0 && !host.checks.is_empty() {
                problems = problems.child(status_line(
                    format!("host-passed-{ix}"),
                    HostCheckStatus::Ok,
                    match &checked {
                        Some(checked) => format!("All checks passed · {checked}"),
                        None => "All checks passed".to_owned(),
                    },
                    None,
                    cx,
                ));
            }
            el = el.child(problems);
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
        let theme = cx.theme().clone();
        let now = now_unix();
        let mut el = v_flex().pl_8().gap_1();
        el = el.child(section(
            "Checks",
            Some(checked.unwrap_or_else(|| "not checked yet".to_owned())),
            Vec::new(),
            cx,
        ));
        for (c, check) in host.checks.iter().enumerate() {
            let tooltip = check_tooltip(check);
            let more = tooltip.is_some();
            el = el.child(with_tooltip(
                h_flex()
                    .id(SharedString::from(format!("host-check-{ix}-{c}")))
                    .gap_2()
                    .text_xs()
                    .child(status_icon(check.status, cx))
                    .child(div().w(px(80.)).flex_none().child(check.name.clone()))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(status_color(check.status, cx))
                            .child(check_text(check).to_owned()),
                    )
                    .when(more, |el| {
                        el.child(
                            Icon::new(IconName::Info)
                                .xsmall()
                                .text_color(theme.muted_foreground),
                        )
                    }),
                tooltip,
            ));
        }
        if !host.reach.is_empty() {
            el = el.child(section("Git providers", None, Vec::new(), cx));
            let mut row = h_flex().flex_wrap().gap_x_4().gap_y_1();
            for (r, reach) in host.reach.iter().enumerate() {
                let (status, text) = match &reach.error {
                    None => (HostCheckStatus::Ok, reach.name.clone()),
                    Some(error) => (
                        HostCheckStatus::Failed,
                        format!("{}: {}", reach.name, short_error(error)),
                    ),
                };
                row = row.child(status_line(
                    format!("host-reach-{ix}-{r}"),
                    status,
                    text,
                    reach.error.clone(),
                    cx,
                ));
            }
            el = el.child(row);
        }
        el = el.child(section("Settings", None, Vec::new(), cx));
        el = el.child(
            h_flex()
                .flex_wrap()
                .gap_2()
                .child(self.setting_button(
                    format!("host-limits-{ix}"),
                    IconName::Hourglass,
                    limits_line(&host.limits),
                    host,
                    Self::edit_limits,
                    cx,
                ))
                .child(self.setting_button(
                    format!("host-ssh-{ix}"),
                    IconName::SquareTerminal,
                    host.ssh.clone().unwrap_or_else(|| "No SSH".to_owned()),
                    host,
                    Self::edit_ssh,
                    cx,
                ))
                .child(self.setting_button(
                    format!("host-environment-{ix}"),
                    IconName::KeyRound,
                    host_environment_line(&host.environment),
                    host,
                    Self::edit_host_environment,
                    cx,
                ))
                .child(stat(
                    format!("host-added-{ix}"),
                    IconName::Calendar,
                    format!("Added {}", age(now, host.added_at)),
                    None,
                    cx,
                )),
        );
        let link = self.link.read(cx);
        let volumes = volumes_on_host(&link.config.volumes, &host.name);
        let environments = link.environments();
        let mut actions = Vec::new();
        if !volumes.is_empty() {
            actions.push(
                Button::new(SharedString::from(format!("refresh-sizes-{ix}")))
                    .ghost()
                    .xsmall()
                    .icon(Icon::new(IconName::RefreshCw))
                    .tooltip("Read volume sizes")
                    .on_click(cx.listener(|this, _, window, cx| this.load_host_sizes(window, cx)))
                    .into_any_element(),
            );
        }
        actions.push({
            let host_name = host.name.clone();
            Button::new(SharedString::from(format!("new-volume-{ix}")))
                .ghost()
                .xsmall()
                .icon(Icon::new(IconName::Plus))
                .tooltip("New volume")
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.new_volume(host_name.clone(), window, cx)
                }))
                .into_any_element()
        });
        el = el.child(section("Volumes", None, actions, cx));
        if volumes.is_empty() {
            el = el.child(detail("No volumes", cx));
        }
        let sizes = self.host_sizes.get(&host.name);
        for (v_ix, volume) in volumes.iter().enumerate() {
            let size = match sizes {
                Some(Ok(usages)) => usages
                    .iter()
                    .find(|u| u.name == volume.name)
                    .map(usage_label),
                Some(Err(_)) => Some("size unknown".to_owned()),
                None => None,
            };
            let used: Vec<String> = environments
                .iter()
                .filter(|e| {
                    e.environment.host == host.name
                        && (e.environment.volumes.iter()).any(|m| m.volume == volume.name)
                })
                .map(|e| e.name.clone())
                .collect();
            let directory = volume.kind == VolumeKind::Directory;
            let info = if directory {
                volume.path.clone().unwrap_or_default()
            } else {
                let mut parts = vec![size.unwrap_or_else(|| match volume.size_mib {
                    Some(mib) => format!("{} limit", format_memory(mib)),
                    None => "no limit".to_owned(),
                })];
                if !volume.created_on_host {
                    parts.push("not created yet".to_owned());
                }
                parts.join(" · ")
            };
            let (vol_host, vol_name) = (host.name.clone(), volume.name.clone());
            el =
                el.child(
                    h_flex()
                        .gap_2()
                        .text_xs()
                        .child(
                            Icon::new(if directory {
                                IconName::Folder
                            } else {
                                IconName::HardDrive
                            })
                            .xsmall()
                            .text_color(theme.muted_foreground),
                        )
                        .child(div().flex_none().child(volume.name.clone()))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(theme.muted_foreground)
                                .child(info),
                        )
                        .when(!used.is_empty(), |el| {
                            el.child(stat(
                                format!("volume-environments-{ix}-{v_ix}"),
                                IconName::FolderGit2,
                                used.join(", "),
                                Some("Environments that use this volume".to_owned()),
                                cx,
                            ))
                        })
                        .child(
                            div()
                                .debug_selector(move || format!("delete-volume-{ix}-{v_ix}"))
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "delete-volume-{ix}-{v_ix}"
                                    )))
                                    .ghost()
                                    .xsmall()
                                    .icon(Icon::new(IconName::Trash).text_color(theme.danger))
                                    .tooltip("Delete the volume")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.delete_volume(
                                            vol_host.clone(),
                                            vol_name.clone(),
                                            window,
                                            cx,
                                        )
                                    })),
                                ),
                        ),
                );
        }
        el.into_any_element()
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
            "Machines that run codespaces with loom-host.",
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

#[cfg(test)]
mod tests {
    use super::*;

    fn check(summary: Option<&str>, notes: &[&str]) -> HostCheck {
        HostCheck {
            name: "pool".into(),
            status: HostCheckStatus::Ok,
            detail: "default (dir), new instances are full copies of the image".into(),
            summary: summary.map(str::to_owned),
            notes: notes.iter().map(|n| n.to_string()).collect(),
        }
    }

    #[test]
    fn a_check_shows_its_summary_and_its_notes_on_hover() {
        let old = check(None, &[]);
        assert_eq!(check_text(&old), old.detail);
        assert_eq!(check_tooltip(&old), Some(old.detail.clone()));
        let plain = check(Some("default (dir)"), &[]);
        assert_eq!(check_text(&plain), "default (dir)");
        assert_eq!(check_tooltip(&plain), None);
        let noted = check(Some("default (dir)"), &["One.", "Two."]);
        assert_eq!(check_tooltip(&noted).as_deref(), Some("One.\nTwo."));
    }

    #[test]
    fn a_git_error_shows_its_last_part() {
        assert_eq!(
            short_error("error sending request for url (https://x/api/v3): operation timed out"),
            "operation timed out"
        );
        assert_eq!(short_error("refused"), "refused");
    }
}
