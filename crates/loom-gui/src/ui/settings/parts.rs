use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, Div, FontWeight, InteractiveElement, IntoElement, ParentElement,
    SharedString, Stateful, StatefulInteractiveElement, Styled, Window, div,
    prelude::FluentBuilder, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::menu::{DropdownMenu, PopupMenuItem};
use gpui_component::tooltip::Tooltip;
use gpui_component::{ActiveTheme, Icon, Sizable, h_flex, v_flex};
use gpui_kit_assets::IconName;
use loom_client::oracle_proto::HostCheckStatus;
use loom_view_model::settings::age;

use super::SettingsView;

pub(super) const INDENT: f32 = 22.;

pub(super) fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

pub(super) fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

pub(super) fn status_color(status: HostCheckStatus, cx: &App) -> gpui::Hsla {
    let theme = cx.theme();
    match status {
        HostCheckStatus::Ok => theme.muted_foreground,
        HostCheckStatus::Warning | HostCheckStatus::Unknown => theme.warning,
        HostCheckStatus::Failed => theme.danger,
    }
}

pub(super) fn status_icon(status: HostCheckStatus, cx: &App) -> Icon {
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

pub(super) fn with_tooltip(el: Stateful<Div>, tooltip: Option<String>) -> Stateful<Div> {
    match tooltip {
        Some(text) => el.tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx)),
        None => el,
    }
}

pub(super) fn stats() -> Div {
    h_flex().flex_wrap().gap_x_3().gap_y_1()
}

pub(super) fn stat(
    id: impl Into<SharedString>,
    icon: IconName,
    text: impl Into<SharedString>,
    tooltip: Option<String>,
    cx: &App,
) -> Stateful<Div> {
    with_tooltip(
        h_flex()
            .id(id.into())
            .gap_1()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(Icon::new(icon).xsmall())
            .child(text.into()),
        tooltip,
    )
}

pub(super) fn age_stat(
    id: impl Into<SharedString>,
    verb: &str,
    now: u64,
    at: u64,
    cx: &App,
) -> Stateful<Div> {
    let text = age(now, at);
    stat(
        id,
        IconName::Clock,
        text.clone(),
        Some(format!("{verb} {text}")),
        cx,
    )
}

pub(super) fn status_line(
    id: impl Into<SharedString>,
    status: HostCheckStatus,
    text: impl Into<SharedString>,
    tooltip: Option<String>,
    cx: &App,
) -> Stateful<Div> {
    with_tooltip(
        h_flex()
            .id(id.into())
            .gap_1p5()
            .text_xs()
            .text_color(status_color(status, cx))
            .child(status_icon(status, cx))
            .child(div().min_w_0().truncate().child(text.into())),
        tooltip,
    )
}

pub(super) fn short_error(error: &str) -> &str {
    error.rsplit(": ").next().unwrap_or(error)
}

pub(super) fn title(icon: IconName, name: impl Into<SharedString>, cx: &App) -> Div {
    h_flex()
        .gap_2()
        .min_w_0()
        .child(
            Icon::new(icon)
                .small()
                .text_color(cx.theme().muted_foreground),
        )
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .truncate()
                .child(name.into()),
        )
}

pub(super) fn badge(icon: Option<IconName>, text: impl Into<SharedString>, cx: &App) -> Div {
    let theme = cx.theme();
    h_flex()
        .gap_1()
        .px_1p5()
        .rounded_sm()
        .bg(theme.muted)
        .text_xs()
        .text_color(theme.muted_foreground)
        .when_some(icon, |el, icon| el.child(Icon::new(icon).xsmall()))
        .child(text.into())
}

pub(super) fn dot(
    id: impl Into<SharedString>,
    on: bool,
    tip: (&'static str, &'static str),
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme();
    div()
        .id(id.into())
        .size(px(8.))
        .flex_none()
        .rounded_full()
        .bg(if on {
            theme.success
        } else {
            theme.muted_foreground
        })
        .tooltip(move |window, cx| Tooltip::new(if on { tip.0 } else { tip.1 }).build(window, cx))
}

pub(super) fn icon_button(
    id: impl Into<SharedString>,
    icon: IconName,
    tooltip: impl Into<SharedString>,
) -> Button {
    let id: SharedString = id.into();
    Button::new(id.clone())
        .debug_selector(move || id.to_string())
        .ghost()
        .xsmall()
        .icon(Icon::new(icon))
        .tooltip(tooltip.into())
}

type Run = Rc<dyn Fn(&mut SettingsView, &mut Window, &mut Context<SettingsView>)>;

pub(super) enum MenuEntry {
    Item {
        label: SharedString,
        disabled: bool,
        run: Run,
    },
    Separator,
}

impl MenuEntry {
    pub(super) fn new(
        label: impl Into<SharedString>,
        run: impl Fn(&mut SettingsView, &mut Window, &mut Context<SettingsView>) + 'static,
    ) -> Self {
        MenuEntry::Item {
            label: label.into(),
            disabled: false,
            run: Rc::new(run),
        }
    }

    pub(super) fn disabled(self, value: bool) -> Self {
        match self {
            MenuEntry::Item { label, run, .. } => MenuEntry::Item {
                label,
                disabled: value,
                run,
            },
            MenuEntry::Separator => MenuEntry::Separator,
        }
    }
}

pub(super) fn menu_button(
    id: impl Into<SharedString>,
    tooltip: impl Into<SharedString>,
    entries: Vec<MenuEntry>,
    cx: &Context<SettingsView>,
) -> AnyElement {
    let this = cx.entity().downgrade();
    let entries = Rc::new(entries);
    icon_button(id, IconName::Ellipsis, tooltip)
        .dropdown_menu(move |mut menu, _, _| {
            for entry in entries.iter() {
                menu = match entry {
                    MenuEntry::Separator => menu.separator(),
                    MenuEntry::Item {
                        label,
                        disabled,
                        run,
                    } => {
                        let (this, run) = (this.clone(), run.clone());
                        menu.item(
                            PopupMenuItem::new(label.clone())
                                .disabled(*disabled)
                                .on_click(move |_, window, cx| {
                                    let _ = this.update(cx, |view, cx| run(view, window, cx));
                                }),
                        )
                    }
                };
            }
            menu
        })
        .into_any_element()
}

pub(super) fn list(cx: &App) -> Div {
    v_flex()
        .w_full()
        .rounded_md()
        .border_1()
        .border_color(cx.theme().border)
}

pub(super) fn list_row(first: bool, cx: &App) -> Div {
    v_flex()
        .w_full()
        .gap_1()
        .px_2()
        .py_1p5()
        .when(!first, |el| el.border_t_1().border_color(cx.theme().border))
}

pub(super) fn section(
    title: &str,
    note: Option<String>,
    actions: Vec<AnyElement>,
    cx: &App,
) -> Div {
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
