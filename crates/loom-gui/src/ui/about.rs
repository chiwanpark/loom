use std::collections::HashMap;
use std::sync::LazyLock;

use gpui::{
    App, AppContext, Context, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement,
    Render, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Subscription, Task,
    Window, div, img, point, prelude::FluentBuilder, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::list::{List, ListDelegate, ListEvent, ListItem, ListState};
use gpui_component::{ActiveTheme, IconName, IndexPath, Sizable, WindowExt, h_flex, v_flex};
use serde::Deserialize;

const LICENSE: &str = include_str!("../../../../LICENSE");
const NOTICE: &str = include_str!("../../../../NOTICE");
const LICENSES_JSON: &str = include_str!("../../assets/licenses.json");
const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
const COPYRIGHT: &str = "Copyright (C) Chiwan Park";
const LEGAL: &str = "Loom is free software: you can redistribute it and/or modify it under the terms of the GNU General Public License, version 3 or (at your option) any later version. Loom comes with ABSOLUTELY NO WARRANTY.";

struct BundledFont {
    name: &'static str,
    version: &'static str,
    license: &'static str,
    url: &'static str,
    text: &'static str,
}

const FONTS: &[BundledFont] = &[
    BundledFont {
        name: "Symbols Nerd Font Mono",
        version: "3.4.0",
        license: "OFL-1.1",
        url: "https://github.com/ryanoasis/nerd-fonts",
        text: include_str!("../../assets/fonts/SymbolsNerdFont-LICENSE.txt"),
    },
    BundledFont {
        name: "Noto Sans Symbols 2",
        version: "2.008",
        license: "OFL-1.1",
        url: "https://github.com/notofonts/symbols",
        text: include_str!("../../assets/fonts/NotoSansSymbols2-OFL.txt"),
    },
];

#[derive(Deserialize)]
struct Licenses {
    packages: Vec<Package>,
    texts: HashMap<String, String>,
}

#[derive(Deserialize)]
struct Package {
    name: String,
    version: String,
    license: String,
    url: String,
    licenses: Vec<LicenseText>,
}

#[derive(Deserialize)]
struct LicenseText {
    id: String,
    text: String,
}

fn licenses() -> &'static Licenses {
    static LICENSES: LazyLock<Licenses> = LazyLock::new(|| {
        serde_json::from_str(LICENSES_JSON).expect("assets/licenses.json is not a license list")
    });
    &LICENSES
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Entry {
    License,
    Notice,
    Font(usize),
    Package(usize),
}

struct EntryDelegate {
    matches: Vec<usize>,
    selected: Option<IndexPath>,
}

impl EntryDelegate {
    fn new() -> Self {
        let mut this = Self {
            matches: Vec::new(),
            selected: Some(IndexPath::new(0)),
        };
        this.search("");
        this
    }

    fn search(&mut self, query: &str) {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        self.matches = licenses()
            .packages
            .iter()
            .enumerate()
            .filter(|(_, package)| {
                let haystack = format!("{} {} {}", package.name, package.version, package.license)
                    .to_lowercase();
                words.iter().all(|word| haystack.contains(word.as_str()))
            })
            .map(|(ix, _)| ix)
            .collect();
    }

    fn entry(&self, ix: IndexPath) -> Option<Entry> {
        match ix.section {
            0 => [Entry::License, Entry::Notice].get(ix.row).copied(),
            1 => (ix.row < FONTS.len()).then_some(Entry::Font(ix.row)),
            _ => self.matches.get(ix.row).map(|&ix| Entry::Package(ix)),
        }
    }

    fn selected(&self) -> Entry {
        self.selected
            .and_then(|ix| self.entry(ix))
            .unwrap_or(Entry::License)
    }
}

impl ListDelegate for EntryDelegate {
    type Item = ListItem;

    fn perform_search(
        &mut self,
        query: &str,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Task<()> {
        self.search(query);
        cx.notify();
        Task::ready(())
    }

    fn sections_count(&self, _: &App) -> usize {
        3
    }

    fn items_count(&self, section: usize, _: &App) -> usize {
        match section {
            0 => 2,
            1 => FONTS.len(),
            _ => self.matches.len(),
        }
    }

    fn render_section_header(
        &mut self,
        section: usize,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<impl IntoElement> {
        let label = match section {
            0 => "Loom".to_owned(),
            1 => "Fonts".to_owned(),
            _ => format!("Rust crates ({})", self.matches.len()),
        };
        Some(
            div()
                .px_2()
                .pt_2()
                .pb_1()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(cx.theme().muted_foreground)
                .child(label),
        )
    }

    fn render_item(
        &mut self,
        ix: IndexPath,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<Self::Item> {
        let (label, detail) = match self.entry(ix)? {
            Entry::License => ("License".to_owned(), "GPL-3.0-or-later".to_owned()),
            Entry::Notice => ("Notice".to_owned(), "Third-party parts".to_owned()),
            Entry::Font(font) => {
                let font = &FONTS[font];
                (
                    format!("{} {}", font.name, font.version),
                    font.license.to_owned(),
                )
            }
            Entry::Package(package) => {
                let package = &licenses().packages[package];
                (
                    format!("{} {}", package.name, package.version),
                    package.license.clone(),
                )
            }
        };
        Some(
            ListItem::new(("about-entry", ix.section * 100_000 + ix.row))
                .selected(self.selected == Some(ix))
                .child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .child(div().flex_none().text_sm().child(label))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .text_right()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(detail),
                        ),
                ),
        )
    }

    fn set_selected_index(
        &mut self,
        ix: Option<IndexPath>,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) {
        if ix.is_some() {
            self.selected = ix;
        }
        cx.notify();
    }
}

struct AboutView {
    list: Entity<ListState<EntryDelegate>>,
    shown: Entry,
    scroll: ScrollHandle,
    height: gpui::Pixels,
    _subscriptions: Vec<Subscription>,
}

impl AboutView {
    fn new(height: gpui::Pixels, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let list = cx.new(|cx| ListState::new(EntryDelegate::new(), window, cx).searchable(true));
        let subscriptions =
            vec![
                cx.subscribe(&list, |this: &mut Self, list, _: &ListEvent, cx| {
                    let shown = list.read(cx).delegate().selected();
                    if shown != this.shown {
                        this.shown = shown;
                        this.scroll.set_offset(point(px(0.), px(0.)));
                        cx.notify();
                    }
                }),
            ];
        Self {
            list,
            shown: Entry::License,
            scroll: ScrollHandle::new(),
            height,
            _subscriptions: subscriptions,
        }
    }

    fn render_header(&self, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        h_flex()
            .gap_3()
            .items_start()
            .child(img(crate::assets::logo()).flex_none().size(px(48.)))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_baseline()
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Loom"),
                            )
                            .child(
                                div()
                                    .debug_selector(|| "about-version".into())
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child(loom_version::VERSION),
                            ),
                    )
                    .child(div().text_sm().child(COPYRIGHT))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(LEGAL),
                    ),
            )
            .child(
                Button::new("about-source")
                    .ghost()
                    .small()
                    .icon(IconName::ExternalLink)
                    .label("Source code")
                    .tooltip(REPOSITORY)
                    .on_click(|_, _, cx| cx.open_url(REPOSITORY)),
            )
    }

    fn render_detail(&self, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        let (title, subtitle, url, texts): (String, String, Option<String>, Vec<_>) =
            match self.shown {
                Entry::License => (
                    "Loom".to_owned(),
                    "GPL-3.0-or-later".to_owned(),
                    Some(REPOSITORY.to_owned()),
                    vec![(None, LICENSE)],
                ),
                Entry::Notice => (
                    "Notice".to_owned(),
                    "Parts of Loom that come from other projects".to_owned(),
                    None,
                    vec![(None, NOTICE)],
                ),
                Entry::Font(ix) => {
                    let font = &FONTS[ix];
                    (
                        format!("{} {}", font.name, font.version),
                        font.license.to_owned(),
                        Some(font.url.to_owned()),
                        vec![(Some(font.license.to_owned()), font.text)],
                    )
                }
                Entry::Package(ix) => {
                    let all = licenses();
                    let package = &all.packages[ix];
                    let texts = package
                        .licenses
                        .iter()
                        .map(|license| {
                            let text = all.texts.get(&license.text).map_or("", String::as_str);
                            (Some(license.id.clone()), text)
                        })
                        .collect();
                    (
                        format!("{} {}", package.name, package.version),
                        package.license.clone(),
                        Some(package.url.clone()),
                        texts,
                    )
                }
            };
        let link = url.map(|url| {
            let open = url.clone();
            Button::new("about-link")
                .link()
                .xsmall()
                .label(SharedString::from(url))
                .on_click(move |_, _, cx| cx.open_url(&open))
        });
        v_flex()
            .size_full()
            .min_w_0()
            .child(
                v_flex()
                    .gap_1()
                    .pb_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .gap_2()
                            .items_baseline()
                            .child(
                                div()
                                    .debug_selector(|| "about-title".into())
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(title),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child(subtitle),
                            ),
                    )
                    .child(h_flex().children(link)),
            )
            .child(
                div()
                    .id("about-text")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .pt_2()
                    .child(
                        v_flex()
                            .gap_3()
                            .children(texts.into_iter().map(|(id, text)| {
                                v_flex()
                                    .gap_1()
                                    .when_some(id, |el, id| {
                                        el.child(
                                            div()
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(id),
                                        )
                                    })
                                    .child(
                                        div()
                                            .font_family(theme.mono_font_family.clone())
                                            .text_xs()
                                            .child(text),
                                    )
                            })),
                    ),
            )
    }
}

impl Render for AboutView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        v_flex().gap_3().child(self.render_header(cx)).child(
            h_flex()
                .h(self.height)
                .gap_3()
                .items_start()
                .border_t_1()
                .border_color(theme.border)
                .pt_3()
                .child(
                    div()
                        .w(px(280.))
                        .h_full()
                        .flex_none()
                        .debug_selector(|| "about-list".into())
                        .child(
                            List::new(&self.list)
                                .search_placeholder("Search crates")
                                .scrollbar_visible(true),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .h_full()
                        .min_w_0()
                        .child(self.render_detail(cx)),
                ),
        )
    }
}

pub fn open_about(window: &mut Window, cx: &mut App) {
    let viewport = window.viewport_size();
    let width = (viewport.width * 0.9).min(px(1120.));
    let height = (viewport.height * 0.85 - px(240.)).clamp(px(200.), px(560.));
    let view = cx.new(|cx| AboutView::new(height, window, cx));
    let list = view.read(cx).list.clone();
    window.open_dialog(cx, move |dialog, _, _| {
        dialog
            .title("About Loom")
            .w(width)
            .margin_top(viewport.height * 0.05)
            .child(view.clone())
    });
    window.defer(cx, move |window, cx| {
        list.update(cx, |list, cx| {
            list.set_selected_index(Some(IndexPath::new(0)), window, cx);
            list.focus(window, cx);
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_crate_has_its_license_texts() {
        let all = licenses();
        assert!(all.packages.len() > 100, "too few crates");
        for package in &all.packages {
            assert!(
                !package.licenses.is_empty(),
                "{} has no license",
                package.name
            );
            assert!(
                !package.license.is_empty(),
                "{} has no expression",
                package.name
            );
            assert!(
                package.url.starts_with("http"),
                "{} has no page",
                package.name
            );
            for license in &package.licenses {
                let text = all.texts.get(&license.text);
                assert!(
                    text.is_some_and(|text| !text.trim().is_empty()),
                    "{} has no text for {}",
                    package.name,
                    license.id
                );
            }
        }
    }

    #[test]
    fn lists_the_crates_the_client_is_built_from() {
        let names: Vec<&str> = licenses()
            .packages
            .iter()
            .map(|p| p.name.as_str())
            .collect();
        for name in ["gpui-pre", "gpui-component", "tokio", "serde"] {
            assert!(names.contains(&name), "{name} is missing");
        }
        assert!(!names.iter().any(|name| name.starts_with("loom-")));
        assert!(!names.contains(&"uniffi"));
    }

    #[test]
    fn search_matches_name_version_and_license() {
        let mut delegate = EntryDelegate::new();
        assert_eq!(delegate.matches.len(), licenses().packages.len());
        delegate.search("TOKIO");
        assert!(!delegate.matches.is_empty());
        assert!(delegate.matches.iter().all(|&ix| {
            licenses().packages[ix].name.contains("tokio")
                || licenses().packages[ix]
                    .license
                    .to_lowercase()
                    .contains("tokio")
        }));
        delegate.search("zlib serde");
        assert!(delegate.matches.iter().all(|&ix| {
            let p = &licenses().packages[ix];
            p.license.to_lowercase().contains("zlib") && p.name.contains("serde")
        }));
        delegate.search("no-such-crate-anywhere");
        assert!(delegate.matches.is_empty());
        assert_eq!(delegate.entry(IndexPath::new(1)), Some(Entry::Notice));
    }

    #[test]
    fn lists_the_bundled_fonts_with_their_licenses() {
        let delegate = EntryDelegate::new();
        let families: Vec<&str> = FONTS.iter().map(|font| font.name).collect();
        assert_eq!(families, crate::assets::FONT_FAMILIES);
        for (row, font) in FONTS.iter().enumerate() {
            let ix = IndexPath::new(row).section(1);
            assert_eq!(delegate.entry(ix), Some(Entry::Font(row)));
            assert!(font.text.contains("SIL OPEN FONT LICENSE Version 1.1"));
        }
        assert_eq!(delegate.entry(IndexPath::new(FONTS.len()).section(1)), None);
    }
}
