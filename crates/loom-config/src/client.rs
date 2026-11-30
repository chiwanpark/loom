use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::agent::CloudflareAccessConfig;
use crate::dirs::Dirs;
use crate::error::ConfigError;
use crate::load::parse_yaml;

pub const CLIENT_CONFIG_FILE: &str = "client.yaml";

const REMOVED_HOST_KINDS: &[&str] = &["local", "ssh", "relay"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ClientConfig {
    pub version: u32,
    pub hosts: Vec<HostEntry>,
    pub appearance: AppearanceConfig,
    pub keymap: BTreeMap<String, String>,
    /// Whether the desktop client looks for a newer release when it starts.
    #[serde(skip_serializing_if = "is_true")]
    pub check_for_updates: bool,
    #[serde(skip)]
    #[schemars(skip)]
    pub removed_hosts: Vec<String>,
}

fn is_true(value: &bool) -> bool {
    *value
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            version: crate::CONFIG_VERSION,
            hosts: Vec::new(),
            appearance: AppearanceConfig::default(),
            keymap: BTreeMap::new(),
            check_for_updates: true,
            removed_hosts: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum HostEntry {
    Oracle {
        name: String,
        url: String,
        host_id: String,
        host_key: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cloudflare_access: Option<CloudflareAccessConfig>,
    },
}

impl HostEntry {
    pub fn name(&self) -> &str {
        match self {
            Self::Oracle { name, .. } => name,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    Dark,
    Light,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct AppearanceConfig {
    pub theme: Theme,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ui_font: Option<String>,
    pub ui_font_size: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mono_font: Option<String>,
    pub mono_font_size: f32,
    /// Families tried in order for glyphs the monospace font lacks, for example
    /// `D2Coding` or `Noto Sans Mono CJK KR` for Hangul in terminals.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub mono_font_fallbacks: Vec<String>,
    /// Whether file and diff views wrap long lines when they open. Each view
    /// can still toggle wrapping on its own.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub wrap_lines: bool,
    /// The color that marks each host's codespaces, as `#rrggbb`, by the
    /// oracle's name and then the host's name. Hosts without one have no
    /// mark.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub host_colors: BTreeMap<String, BTreeMap<String, String>>,
}

impl Default for AppearanceConfig {
    fn default() -> Self {
        Self {
            theme: Theme::Dark,
            theme_name: None,
            ui_font: None,
            ui_font_size: 15.0,
            mono_font: None,
            mono_font_size: 14.0,
            mono_font_fallbacks: Vec::new(),
            wrap_lines: false,
            host_colors: BTreeMap::new(),
        }
    }
}

impl ClientConfig {
    pub fn default_path(dirs: &Dirs) -> PathBuf {
        dirs.config_dir().join(CLIENT_CONFIG_FILE)
    }

    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let origin = path.display().to_string();
        match std::fs::read_to_string(path) {
            Ok(text) => Self::parse(&text, &origin),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(source) => Err(ConfigError::Io {
                path: path.to_path_buf(),
                source,
            }),
        }
    }

    pub fn parse(text: &str, origin: &str) -> Result<Self, ConfigError> {
        let (text, removed_hosts) = migrate(text, origin)?;
        let mut config: Self = parse_yaml(&text, origin)?;
        config.validate(origin)?;
        config.removed_hosts = removed_hosts;
        Ok(config)
    }

    pub fn validate(&self, origin: &str) -> Result<(), ConfigError> {
        let invalid = |field: String, message: &str| ConfigError::invalid(origin, field, message);
        if self.version != crate::CONFIG_VERSION {
            return Err(invalid("version".into(), "unsupported version"));
        }
        let mut names = std::collections::BTreeSet::new();
        for (index, host) in self.hosts.iter().enumerate() {
            let field = |name: &str| format!("hosts[{index}].{name}");
            if host.name().trim().is_empty() {
                return Err(invalid(field("name"), "must not be empty"));
            }
            if !names.insert(host.name()) {
                return Err(invalid(field("name"), "is used by another host"));
            }
            let HostEntry::Oracle {
                url,
                host_id,
                host_key,
                ..
            } = host;
            if !(url.starts_with("wss://") || url.starts_with("ws://")) {
                return Err(invalid(field("url"), "must start with wss:// or ws://"));
            }
            if host_id.len() != 64 || !host_id.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err(invalid(field("host_id"), "expected a 64 character host ID"));
            }
            if host_key.len() != 43 {
                return Err(invalid(field("host_key"), "expected a base64url key"));
            }
        }
        let sizes = [
            ("appearance.ui_font_size", self.appearance.ui_font_size),
            ("appearance.mono_font_size", self.appearance.mono_font_size),
        ];
        for (field, size) in sizes {
            if !(6.0..=72.0).contains(&size) {
                return Err(invalid(field.into(), "must be between 6 and 72"));
            }
        }
        for (index, family) in self.appearance.mono_font_fallbacks.iter().enumerate() {
            if family.trim().is_empty() {
                return Err(invalid(
                    format!("appearance.mono_font_fallbacks[{index}]"),
                    "must not be empty",
                ));
            }
        }
        for (oracle, hosts) in &self.appearance.host_colors {
            for (host, color) in hosts {
                if !is_hex_color(color) {
                    return Err(invalid(
                        format!("appearance.host_colors.{oracle}.{host}"),
                        "expected a color such as #3b82f6",
                    ));
                }
            }
        }
        Ok(())
    }

    pub fn to_yaml(&self) -> String {
        serde_saphyr::to_string(self).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("yaml.tmp");
        std::fs::write(&tmp, self.to_yaml())?;
        std::fs::rename(tmp, path)
    }
}

fn migrate(text: &str, origin: &str) -> Result<(String, Vec<String>), ConfigError> {
    let parse_error = |message: String| ConfigError::Parse {
        origin: origin.to_string(),
        message,
    };
    let mut document: serde_json::Value =
        serde_saphyr::from_str(text).map_err(|err| parse_error(err.to_string()))?;
    let mut removed = Vec::new();
    if let Some(hosts) = document
        .get_mut("hosts")
        .and_then(serde_json::Value::as_array_mut)
    {
        hosts.retain(|host| {
            let kind = host.get("kind").and_then(serde_json::Value::as_str);
            if !kind.is_some_and(|kind| REMOVED_HOST_KINDS.contains(&kind)) {
                return true;
            }
            let name = host.get("name").and_then(serde_json::Value::as_str);
            removed.push(name.unwrap_or_default().to_owned());
            false
        });
    }
    let mut changed = !removed.is_empty();
    if let Some(colors) = document
        .get_mut("appearance")
        .and_then(|appearance| appearance.get_mut("host_colors"))
        .and_then(serde_json::Value::as_object_mut)
    {
        let before = colors.len();
        colors.retain(|_, hosts| !hosts.is_string());
        changed |= colors.len() != before;
    }
    if !changed {
        return Ok((text.to_owned(), removed));
    }
    let yaml = serde_saphyr::to_string(&document).map_err(|err| parse_error(err.to_string()))?;
    Ok((yaml, removed))
}

/// Whether `color` is a `#rrggbb` color.
pub fn is_hex_color(color: &str) -> bool {
    color
        .strip_prefix('#')
        .is_some_and(|hex| hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_round_trips_hosts() {
        let text = format!(
            "hosts:\n- kind: oracle\n  name: home\n  url: wss://oracle.example.com\n  host_id: {}\n  host_key: {}\n  cloudflare_access:\n    client_id_env: ID\n    client_secret_env: SECRET\n- kind: oracle\n  name: next\n  url: wss://next.example.com\n  host_id: {}\n  host_key: {}\nappearance:\n  theme: light\n  theme_name: Gruvbox Light\n",
            "a".repeat(64),
            "b".repeat(43),
            "c".repeat(64),
            "d".repeat(43)
        );
        let config = ClientConfig::parse(&text, "client.yaml").unwrap();
        assert_eq!(config.hosts.len(), 2);
        assert_eq!(config.hosts[1].name(), "next");
        assert!(config.removed_hosts.is_empty());
        assert_eq!(config.appearance.theme, Theme::Light);
        assert_eq!(
            config.appearance.theme_name.as_deref(),
            Some("Gruvbox Light")
        );
        let again = ClientConfig::parse(&config.to_yaml(), "client.yaml").unwrap();
        assert_eq!(again, config);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("loom/client.yaml");
        config.save(&path).unwrap();
        assert_eq!(ClientConfig::load(&path).unwrap(), config);
        assert_eq!(
            ClientConfig::load(&dir.path().join("missing.yaml")).unwrap(),
            ClientConfig::default()
        );
    }

    #[test]
    fn drops_the_hosts_of_the_classic_modes() {
        let text = format!(
            "hosts:\n- kind: local\n  name: here\n- kind: ssh\n  name: box\n  destination: me@box\n- kind: relay\n  name: home\n  url: wss://relay.example.com\n  host_id: {}\n  host_key: {}\n  instance: abc\n- kind: oracle\n  name: next\n  url: wss://oracle.example.com\n  host_id: {}\n  host_key: {}\n",
            "a".repeat(64),
            "b".repeat(43),
            "c".repeat(64),
            "d".repeat(43)
        );
        let config = ClientConfig::parse(&text, "client.yaml").unwrap();
        assert_eq!(config.hosts.len(), 1);
        assert_eq!(config.hosts[0].name(), "next");
        assert_eq!(config.removed_hosts, ["here", "box", "home"]);
    }

    #[test]
    fn parses_mono_font_fallbacks() {
        let text = "appearance:\n  mono_font_fallbacks:\n  - D2Coding\n  - Noto Sans Mono CJK KR\n";
        let config = ClientConfig::parse(text, "client.yaml").unwrap();
        assert_eq!(
            config.appearance.mono_font_fallbacks,
            ["D2Coding", "Noto Sans Mono CJK KR"]
        );
        let again = ClientConfig::parse(&config.to_yaml(), "client.yaml").unwrap();
        assert_eq!(again, config);
        assert!(
            !ClientConfig::default()
                .to_yaml()
                .contains("mono_font_fallbacks")
        );
    }

    #[test]
    fn parses_wrap_lines() {
        let config =
            ClientConfig::parse("appearance:\n  wrap_lines: true\n", "client.yaml").unwrap();
        assert!(config.appearance.wrap_lines);
        let again = ClientConfig::parse(&config.to_yaml(), "client.yaml").unwrap();
        assert_eq!(again, config);
        // Off is the default and is not written out.
        assert!(!ClientConfig::default().appearance.wrap_lines);
        assert!(!ClientConfig::default().to_yaml().contains("wrap_lines"));
    }

    #[test]
    fn parses_host_colors() {
        let config = ClientConfig::parse(
            "appearance:\n  host_colors:\n    lab:\n      box-1: '#3b82f6'\n",
            "client.yaml",
        )
        .unwrap();
        assert_eq!(
            config
                .appearance
                .host_colors
                .get("lab")
                .and_then(|hosts| hosts.get("box-1"))
                .map(String::as_str),
            Some("#3b82f6")
        );
        let again = ClientConfig::parse(&config.to_yaml(), "client.yaml").unwrap();
        assert_eq!(again, config);
        assert!(!ClientConfig::default().to_yaml().contains("host_colors"));
        for bad in ["blue", "'#3b82f'", "'3b82f6'"] {
            let text = format!("appearance:\n  host_colors:\n    lab:\n      box-1: {bad}\n");
            assert!(ClientConfig::parse(&text, "client.yaml").is_err(), "{bad}");
        }
        assert!(is_hex_color("#ABCdef"));
        assert!(!is_hex_color("#abcdeg"));
    }

    #[test]
    fn drops_the_colors_of_whole_oracles() {
        let config = ClientConfig::parse(
            "appearance:\n  host_colors:\n    old: '#22c55e'\n    lab:\n      box-1: '#3b82f6'\n",
            "client.yaml",
        )
        .unwrap();
        let oracles: Vec<&String> = config.appearance.host_colors.keys().collect();
        assert_eq!(oracles, ["lab"]);
    }

    #[test]
    fn rejects_bad_hosts() {
        for text in [
            "hosts:\n- kind: oracle\n  name: a\n  url: https://x\n  host_id: x\n  host_key: y\n",
            "hosts:\n- kind: oracle\n  name: a\n  url: wss://x\n  host_id: x\n  host_key: y\n",
            "hosts:\n- kind: telnet\n  name: a\n",
            "appearance:\n  ui_font_size: 2\n",
            "appearance:\n  mono_font_fallbacks: [\" \"]\n",
        ] {
            assert!(ClientConfig::parse(text, "client.yaml").is_err(), "{text}");
        }
    }
}
