use std::collections::BTreeMap;

use loom_config::{ClientConfig, Theme};

use crate::ui::number::NumberSpec;
use crate::ui::settings::{Field, Values};

const THEME: usize = 0;
const UI_FONT: usize = 1;
const UI_FONT_SIZE: usize = 2;
const MONO_FONT: usize = 3;
const MONO_FONT_SIZE: usize = 4;
const FALLBACKS: usize = 5;
const WRAP_LINES: usize = 6;
const CHECK_FOR_UPDATES: usize = 7;
const KEYMAP: usize = 8;

#[derive(Debug, Clone, PartialEq)]
pub struct Themes {
    pub names: Vec<(String, bool)>,
    pub default_dark: String,
    pub default_light: String,
}

impl Themes {
    pub fn installed(cx: &gpui::App) -> Self {
        let registry = gpui_component::ThemeRegistry::global(cx);
        Self {
            names: crate::themes::names(cx)
                .into_iter()
                .map(|(name, mode)| (name.to_string(), mode.is_dark()))
                .collect(),
            default_dark: registry.default_dark_theme().name.to_string(),
            default_light: registry.default_light_theme().name.to_string(),
        }
    }

    fn is_dark(&self, name: &str) -> Option<bool> {
        self.names
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, dark)| *dark)
    }
}

pub fn installed_fonts(cx: &gpui::App) -> Vec<String> {
    let mut names: Vec<String> = cx
        .text_system()
        .all_font_names()
        .into_iter()
        .filter(|name| !name.is_empty() && !name.starts_with('.'))
        .collect();
    names.sort_by_key(|name| name.to_lowercase());
    names.dedup();
    names
}

fn font_choices(fonts: &[String], default: &str) -> Vec<(String, String)> {
    std::iter::once((String::new(), default.to_owned()))
        .chain(fonts.iter().map(|name| (name.clone(), name.clone())))
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct ClientForm {
    pub theme: String,
    pub ui_font: String,
    pub ui_font_size: String,
    pub mono_font: String,
    pub mono_font_size: String,
    pub fallbacks: String,
    pub wrap_lines: bool,
    pub check_for_updates: bool,
    pub keymap: String,
}

impl ClientForm {
    pub fn of(config: &ClientConfig, themes: &Themes) -> Self {
        let appearance = &config.appearance;
        let theme = match (&appearance.theme_name, appearance.theme) {
            (Some(name), _) => name.clone(),
            (None, Theme::Dark) => themes.default_dark.clone(),
            (None, Theme::Light) => themes.default_light.clone(),
        };
        Self {
            theme,
            ui_font: appearance.ui_font.clone().unwrap_or_default(),
            ui_font_size: appearance.ui_font_size.to_string(),
            mono_font: appearance.mono_font.clone().unwrap_or_default(),
            mono_font_size: appearance.mono_font_size.to_string(),
            fallbacks: appearance.mono_font_fallbacks.join("\n"),
            wrap_lines: appearance.wrap_lines,
            check_for_updates: config.check_for_updates,
            keymap: config
                .keymap
                .iter()
                .map(|(keys, action)| format!("{keys} = {action}"))
                .collect::<Vec<_>>()
                .join("\n"),
        }
    }

    pub fn from_values(values: &Values) -> Self {
        Self {
            theme: values.raw(THEME),
            ui_font: values.text(UI_FONT),
            ui_font_size: values.text(UI_FONT_SIZE),
            mono_font: values.text(MONO_FONT),
            mono_font_size: values.text(MONO_FONT_SIZE),
            fallbacks: values.raw(FALLBACKS),
            wrap_lines: values.checked(WRAP_LINES),
            check_for_updates: values.checked(CHECK_FOR_UPDATES),
            keymap: values.raw(KEYMAP),
        }
    }

    pub fn fields(&self, themes: &Themes, fonts: &[String]) -> Vec<Field> {
        let mut names: Vec<String> = themes.names.iter().map(|(name, _)| name.clone()).collect();
        if !names.contains(&self.theme) {
            names.push(self.theme.clone());
        }
        let size = NumberSpec::decimal(6., 1.).max(Some(72.));
        vec![
            Field::choice("Theme", names).value(self.theme.clone()),
            Field::search("UI font", font_choices(fonts, "The font of the theme"))
                .value(self.ui_font.clone())
                .half(),
            Field::number("UI font size", size)
                .placeholder("15")
                .value(self.ui_font_size.clone())
                .half(),
            Field::search(
                "Monospace font",
                font_choices(fonts, "The monospace font of the theme"),
            )
            .value(self.mono_font.clone())
            .half(),
            Field::number("Monospace font size", size)
                .placeholder("14")
                .value(self.mono_font_size.clone())
                .half(),
            Field::ordered("Fallback fonts", fonts.to_vec())
                .help("For the glyphs that the monospace font does not have, in this sequence.")
                .value(self.fallbacks.clone()),
            Field::check("Wrap long lines when a file or diff view opens", self.wrap_lines),
            Field::check(
                "Look for a newer release when the client starts and one time each day",
                self.check_for_updates,
            ),
            Field::lines("Key bindings", 3)
                .placeholder("ctrl-shift-k = loom::NewTerminal")
                .help("One binding on each line: the keys, =, and the action. Changes to key bindings apply when the client starts again.")
                .value(self.keymap.clone()),
        ]
    }

    pub fn apply(&self, config: &ClientConfig, themes: &Themes) -> Result<ClientConfig, String> {
        let mut next = config.clone();
        let appearance = &mut next.appearance;
        if self.theme != Self::of(config, themes).theme {
            if let Some(dark) = themes.is_dark(&self.theme) {
                appearance.theme = if dark { Theme::Dark } else { Theme::Light };
            }
            appearance.theme_name = Some(self.theme.clone());
        }
        appearance.ui_font = optional(&self.ui_font);
        appearance.ui_font_size = parse_size("UI font size", &self.ui_font_size)?;
        appearance.mono_font = optional(&self.mono_font);
        appearance.mono_font_size = parse_size("Monospace font size", &self.mono_font_size)?;
        appearance.mono_font_fallbacks = lines(&self.fallbacks).map(str::to_owned).collect();
        appearance.wrap_lines = self.wrap_lines;
        next.check_for_updates = self.check_for_updates;
        next.keymap = parse_keymap(&self.keymap)?;
        next.validate(loom_config::CLIENT_CONFIG_FILE)
            .map_err(|err| err.to_string())?;
        Ok(next)
    }
}

fn optional(text: &str) -> Option<String> {
    Some(text.trim().to_owned()).filter(|text| !text.is_empty())
}

fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines().map(str::trim).filter(|line| !line.is_empty())
}

fn parse_size(label: &str, text: &str) -> Result<f32, String> {
    text.trim()
        .parse::<f32>()
        .ok()
        .filter(|size| (6.0..=72.0).contains(size))
        .ok_or_else(|| format!("{label} must be a number from 6 to 72."))
}

fn parse_keymap(text: &str) -> Result<BTreeMap<String, String>, String> {
    let mut keymap = BTreeMap::new();
    for line in lines(text) {
        let binding = line
            .rsplit_once('=')
            .map(|(keys, action)| (keys.trim(), action.trim()))
            .filter(|(keys, action)| !keys.is_empty() && !action.is_empty());
        let Some((keys, action)) = binding else {
            return Err(format!(
                "Key bindings: write \"{line}\" as the keys, =, and the action, such as ctrl-shift-k = loom::NewTerminal."
            ));
        };
        keymap.insert(keys.to_owned(), action.to_owned());
    }
    Ok(keymap)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn themes() -> Themes {
        Themes {
            names: vec![
                ("Default Light".into(), false),
                ("Default Dark".into(), true),
                ("Catppuccin Latte".into(), false),
                ("Nord".into(), true),
            ],
            default_dark: "Default Dark".into(),
            default_light: "Default Light".into(),
        }
    }

    #[test]
    fn an_unchanged_form_keeps_the_config() {
        let themes = themes();
        let config = ClientConfig::default();
        assert_eq!(ClientForm::of(&config, &themes).theme, "Default Dark");
        assert_eq!(
            ClientForm::of(&config, &themes).apply(&config, &themes),
            Ok(config.clone())
        );

        let mut config = ClientConfig::default();
        config.appearance.theme_name = Some("Gone".into());
        config.appearance.mono_font_fallbacks = vec!["D2Coding".into()];
        config.appearance.ui_font_size = 13.5;
        config
            .keymap
            .insert("ctrl-k ctrl-t".into(), "loom::SelectTheme".into());
        config
            .keymap
            .insert("ctrl-=".into(), "loom::NewTerminal".into());
        let form = ClientForm::of(&config, &themes);
        assert_eq!(form.ui_font_size, "13.5");
        assert!(form.fields(&themes, &[]).len() == KEYMAP + 1);
        assert_eq!(form.apply(&config, &themes), Ok(config));
    }

    #[test]
    fn the_theme_sets_its_mode() {
        let themes = themes();
        let config = ClientConfig::default();
        let mut form = ClientForm::of(&config, &themes);
        form.theme = "Catppuccin Latte".into();
        let next = form.apply(&config, &themes).unwrap();
        assert_eq!(next.appearance.theme, Theme::Light);
        assert_eq!(
            next.appearance.theme_name.as_deref(),
            Some("Catppuccin Latte")
        );
        form.theme = "Nord".into();
        let next = form.apply(&next, &themes).unwrap();
        assert_eq!(next.appearance.theme, Theme::Dark);
        assert_eq!(next.appearance.theme_name.as_deref(), Some("Nord"));
    }

    #[test]
    fn the_form_reads_fonts_and_key_bindings() {
        let themes = themes();
        let config = ClientConfig::default();
        let mut form = ClientForm::of(&config, &themes);
        form.ui_font = "  Inter ".into();
        form.mono_font_size = "16".into();
        form.fallbacks = "D2Coding\n\n Noto Sans Mono CJK KR \n".into();
        form.wrap_lines = true;
        form.check_for_updates = false;
        form.keymap = "ctrl-= = loom::NewTerminal\n\nctrl-k ctrl-t=loom::SelectTheme".into();
        let next = form.apply(&config, &themes).unwrap();
        assert_eq!(next.appearance.ui_font.as_deref(), Some("Inter"));
        assert_eq!(next.appearance.mono_font_size, 16.0);
        assert_eq!(
            next.appearance.mono_font_fallbacks,
            ["D2Coding", "Noto Sans Mono CJK KR"]
        );
        assert!(next.appearance.wrap_lines);
        assert!(!next.check_for_updates);
        assert_eq!(next.keymap["ctrl-="], "loom::NewTerminal");
        assert_eq!(next.keymap["ctrl-k ctrl-t"], "loom::SelectTheme");
    }

    #[test]
    fn the_form_refuses_bad_values() {
        let themes = themes();
        let config = ClientConfig::default();
        let mut form = ClientForm::of(&config, &themes);
        form.ui_font_size = "big".into();
        assert_eq!(
            form.apply(&config, &themes),
            Err("UI font size must be a number from 6 to 72.".into())
        );
        form.ui_font_size = "80".into();
        assert!(form.apply(&config, &themes).is_err());
        form.ui_font_size = "15".into();
        form.keymap = "loom::NewTerminal".into();
        assert!(
            form.apply(&config, &themes)
                .unwrap_err()
                .starts_with("Key bindings")
        );
    }
}
