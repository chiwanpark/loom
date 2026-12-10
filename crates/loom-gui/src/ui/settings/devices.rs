use gpui::{
    AnyElement, ClipboardItem, Context, InteractiveElement, IntoElement, ParentElement, Styled,
    Window, div, prelude::FluentBuilder,
};
use gpui_component::{ActiveTheme, h_flex, v_flex};
use gpui_kit_assets::IconName;
use loom_client::oracle_proto::{Device, PairingLink, Role};
use loom_view_model::settings::{age, until};

use super::form::{self, Field};
use super::parts::{
    MenuEntry, badge, capitalize, dot, icon_button, list, list_row, menu_button, stat, stats, title,
};
use super::qr::qr_code;
use super::{SettingsView, card, detail, empty, header, now_unix, small_button, subheader};
use crate::ui::notify;

pub struct ShownPairing {
    pub role: Role,
    pub link: PairingLink,
}

impl SettingsView {
    pub(super) fn create_pairing(
        &mut self,
        role: Role,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let task = self.call(cx, move |client| async move {
            match role {
                Role::Host => client.create_host_pairing(None).await,
                _ => client.create_device_pairing(None).await,
            }
        });
        self.act(
            Some(format!("pair:{role}")),
            task,
            move |this, link, _, cx| {
                this.pairing = Some(ShownPairing { role, link });
                cx.notify();
            },
            window,
            cx,
        );
    }

    pub(super) fn cancel_pairing(
        &mut self,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .pairing
            .as_ref()
            .is_some_and(|p| p.link.pairing.id == id)
        {
            self.pairing = None;
        }
        let task = self.call(
            cx,
            move |client| async move { client.cancel_pairing(&id).await },
        );
        self.act(None, task, |_, _, _, _| {}, window, cx);
    }

    pub(super) fn render_pairing(&self, role: Role, cx: &mut Context<Self>) -> Option<AnyElement> {
        let shown = self.pairing.as_ref().filter(|p| p.role == role)?;
        let pairing = &shown.link.pairing;
        let used = !self
            .link
            .read(cx)
            .config
            .pairings
            .iter()
            .any(|p| p.id == pairing.id);
        let link = shown.link.link.clone();
        let id = pairing.id.clone();
        let theme = cx.theme().clone();
        let instructions = match role {
            Role::Host => format!(
                "On the host, run: loom-host join '{link}'. Then start loom-host serve as a service."
            ),
            _ => "Open this link in the desktop client of the new device, or scan the QR code with the Android app.".to_owned(),
        };
        let copy = link.clone();
        let mut el = card(cx)
            .debug_selector(|| "settings-pairing".into())
            .child(div().text_sm().whitespace_normal().child(instructions))
            .child(
                div()
                    .p_2()
                    .rounded_md()
                    .bg(theme.muted)
                    .font_family(theme.mono_font_family.clone())
                    .text_xs()
                    .whitespace_normal()
                    .child(link.clone()),
            );
        if role != Role::Host
            && let Some(qr) = qr_code(&link, 200.)
        {
            el = el.child(qr);
        }
        let status = if used {
            "The link was used or canceled.".to_owned()
        } else {
            format!(
                "The link works once and {}.",
                until(now_unix(), pairing.expires_at)
            )
        };
        Some(
            el.child(detail(status, cx))
                .child(
                    h_flex()
                        .gap_2()
                        .child(small_button("pairing-copy", "Copy link").on_click(
                            move |_, window, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                                notify::info(window, cx, "Copied the link.");
                            },
                        ))
                        .child(
                            small_button(
                                "pairing-done",
                                if used { "Close" } else { "Cancel link" },
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    if used {
                                        this.pairing = None;
                                        cx.notify();
                                    } else {
                                        this.cancel_pairing(id.clone(), window, cx);
                                    }
                                },
                            )),
                        ),
                )
                .into_any_element(),
        )
    }

    fn rename_device(&mut self, device: &Device, window: &mut Window, cx: &mut Context<Self>) {
        let link = self.link.clone();
        let id = device.id;
        form::open(
            "Rename device",
            None,
            vec![Field::text("Name").value(device.label.clone())],
            "Rename",
            move |values, done, window, cx| {
                let label = values.text(0);
                if label.is_empty() {
                    return done.fail("Give a name.", window, cx);
                }
                let task = super::call(&link, cx, move |client| async move {
                    client.rename_device(id, &label).await
                });
                done.wait(task, |_, _, _| {}, window, cx);
            },
            window,
            cx,
        );
    }

    fn revoke_device(&mut self, device: &Device, window: &mut Window, cx: &mut Context<Self>) {
        let id = device.id;
        self.confirm_then(
            format!("Revoke {}?", device.label),
            "The device cannot connect to the oracle or to its codespaces again. To use it again, pair it again.".to_owned(),
            "Revoke",
            move |this, window, cx| {
                let task = this.call(cx, move |client| async move { client.revoke_device(id).await });
                this.act(None, task, |_, _, window, cx| notify::success(window, cx, "Revoked the device."), window, cx);
            },
            window,
            cx,
        );
    }

    pub(super) fn render_devices(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let now = now_unix();
        let config = self.link.read(cx).config.clone();
        let add = small_button("add-device", "Add device…")
            .loading(self.is_busy("pair:device"))
            .on_click(
                cx.listener(|this, _, window, cx| this.create_pairing(Role::Device, window, cx)),
            )
            .into_any_element();
        let mut page = v_flex().gap_2().child(header(
            "Devices",
            "Devices that can use this oracle. Each device can change all settings and gets codespace notifications.",
            vec![add],
            cx,
        ));
        if let Some(pairing) = self.render_pairing(Role::Device, cx) {
            page = page.child(pairing);
        }
        if config.devices.is_empty() {
            page = page.child(empty("No devices.", cx));
        } else {
            let mut rows = list(cx);
            for (ix, device) in config.devices.iter().enumerate() {
                let me = config.me == Some(device.id);
                let (rename, revoke) = (device.clone(), device.clone());
                let mut entries = vec![MenuEntry::new("Rename…", move |this, window, cx| {
                    this.rename_device(&rename, window, cx)
                })];
                if !me {
                    entries.push(MenuEntry::Separator);
                    entries.push(MenuEntry::new("Revoke…", move |this, window, cx| {
                        this.revoke_device(&revoke, window, cx)
                    }));
                }
                let seen = if device.connected {
                    None
                } else {
                    device.last_seen.map(|seen| {
                        stat(
                            format!("device-seen-{ix}"),
                            IconName::Clock,
                            format!("Seen {}", age(now, seen)),
                            None,
                            cx,
                        )
                    })
                };
                rows = rows.child(
                    list_row(ix == 0, cx).child(
                        h_flex()
                            .gap_2()
                            .child(title(IconName::MonitorSmartphone, device.label.clone(), cx))
                            .child(dot(
                                format!("device-status-{ix}"),
                                device.connected,
                                ("Connected", "Offline"),
                                cx,
                            ))
                            .when(me, |el| el.child(badge(None, "This device", cx)))
                            .child(div().flex_1())
                            .child(
                                stats()
                                    .when(device.push, |el| {
                                        el.child(stat(
                                            format!("device-push-{ix}"),
                                            IconName::Bell,
                                            "Push",
                                            Some("Gets push notifications".to_owned()),
                                            cx,
                                        ))
                                    })
                                    .children(seen)
                                    .child(stat(
                                        format!("device-added-{ix}"),
                                        IconName::Calendar,
                                        format!("Added {}", age(now, device.added_at)),
                                        None,
                                        cx,
                                    )),
                            )
                            .child(menu_button(
                                format!("device-menu-{ix}"),
                                "Device actions",
                                entries,
                                cx,
                            )),
                    ),
                );
            }
            page = page.child(rows);
        }
        if !config.pairings.is_empty() {
            page = page.child(subheader("Open links", Vec::new()));
            let mut rows = list(cx);
            for (ix, pairing) in config.pairings.iter().enumerate() {
                let id = pairing.id.clone();
                let kind = match pairing.role {
                    Role::Host => "Host link",
                    _ => "Device link",
                };
                rows = rows.child(
                    list_row(ix == 0, cx).child(
                        h_flex()
                            .gap_2()
                            .child(title(IconName::Link, kind, cx))
                            .child(div().flex_1())
                            .child(stat(
                                format!("pairing-expires-{ix}"),
                                IconName::Hourglass,
                                capitalize(&until(now, pairing.expires_at)),
                                Some(format!("Made {}", age(now, pairing.created_at))),
                                cx,
                            ))
                            .child(
                                icon_button(
                                    format!("cancel-pairing-{ix}"),
                                    IconName::Close,
                                    "Cancel the link",
                                )
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        this.cancel_pairing(id.clone(), window, cx)
                                    },
                                )),
                            ),
                    ),
                );
            }
            page = page.child(rows);
        }
        page.into_any_element()
    }
}
