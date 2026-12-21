use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Secret;

pub const MAX_PRESET_YAML: usize = 256 * 1024;
pub const MAX_AGENTS_MD: usize = 256 * 1024;
pub const MAX_PRESET_FILES: usize = 200;
pub const MAX_PRESET_FILES_BYTES: usize = 512 * 1024;
pub const MAX_SECRET: usize = 64 * 1024;
pub const MAX_NOTES: usize = 256 * 1024;
pub const MAX_FIRST_MESSAGE: usize = 64 * 1024;
pub const SKILLS_DIR: &str = "skills";
pub const SKILL_FILE: &str = "SKILL.md";
pub const MAX_SKILL_NAME: usize = 64;
pub const ANTIGRAVITY_PROVIDER: &str = "antigravity";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountKind {
    #[default]
    SignIn,
    ApiKey,
    #[serde(other)]
    Unknown,
}

impl AccountKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SignIn => "sign_in",
            Self::ApiKey => "api_key",
            Self::Unknown => "unknown",
        }
    }

    pub fn parse(text: &str) -> Self {
        match text {
            "sign_in" => Self::SignIn,
            "api_key" => Self::ApiKey,
            _ => Self::Unknown,
        }
    }
}

impl fmt::Display for AccountKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelAccount {
    pub name: String,
    pub provider: String,
    pub kind: AccountKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub presets: Vec<String>,
    pub created_at: u64,
    pub updated_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ModelLoginMethod {
    Browser {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        redirect_uri: Option<String>,
    },
    DeviceCode,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ModelLoginPrompt {
    OpenUrl {
        url: String,
        redirect_uri: String,
    },
    DeviceCode {
        user_code: String,
        verification_uri: String,
        expires_in_secs: u64,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ModelLoginInput {
    Redirect { url: String },
    Code { code: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelLogin {
    pub login: String,
    pub account: String,
    pub provider: String,
    pub prompt: ModelLoginPrompt,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelAccounts {
    pub accounts: Vec<ModelAccount>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelAccountResult {
    pub account: ModelAccount,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelEntry {
    pub id: String,
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Models {
    pub models: Vec<ModelEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<String>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelCredentials {
    #[serde(default)]
    pub sections: BTreeMap<String, Value>,
    #[serde(default)]
    pub accounts: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub valid_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<String>,
}

impl fmt::Debug for ModelCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ModelCredentials")
            .field("providers", &self.sections.keys().collect::<Vec<_>>())
            .field("accounts", &self.accounts)
            .field("valid_secs", &self.valid_secs)
            .field("errors", &self.errors)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretInfo {
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub environments: Vec<String>,
    pub created_at: u64,
    pub updated_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Secrets {
    pub secrets: Vec<SecretInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretResult {
    pub secret: SecretInfo,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresetFile {
    pub path: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresetDetail {
    pub preset: crate::Preset,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillFile {
    pub path: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skill {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub bytes: u64,
    pub created_at: u64,
    pub updated_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillDetail {
    pub skill: Skill,
    #[serde(default)]
    pub files: Vec<SkillFile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skills {
    pub skills: Vec<Skill>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillResult {
    pub skill: Skill,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresetBundle {
    pub name: String,
    pub yaml: String,
    #[serde(default)]
    pub agents_md: String,
    #[serde(default)]
    pub files: Vec<PresetFile>,
    #[serde(default)]
    pub secrets: BTreeMap<String, Secret>,
    #[serde(default)]
    pub secret_files: BTreeMap<String, Secret>,
    #[serde(default)]
    pub accounts: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectoryNotes {
    pub environment: String,
    pub directory: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotesList {
    #[serde(default)]
    pub notes: Vec<DirectoryNotes>,
}

pub fn valid_notes_directory(directory: &str) -> bool {
    crate::valid_absolute_path(directory)
        && (directory == crate::WORKSPACES_ROOT
            || directory
                .strip_prefix(crate::WORKSPACES_ROOT)
                .is_some_and(|rest| rest.starts_with('/')))
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedNotes {
    pub text: String,
    pub revision: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedNotes {
    pub saved: bool,
    pub revision: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSummary {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub state: String,
    #[serde(default)]
    pub archived: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default)]
    pub created_at: u64,
    #[serde(default)]
    pub updated_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodespaceSession {
    pub codespace: String,
    pub environment: String,
    pub session: SessionSummary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sessions {
    pub sessions: Vec<CodespaceSession>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirstMessage {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirstMessageResult {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<FirstMessage>,
}

fn valid_path_part(part: &str) -> bool {
    !part.is_empty()
        && part != "."
        && part != ".."
        && part.len() <= 100
        && part
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

pub fn valid_preset_path(path: &str) -> bool {
    let mut parts = path.split('/');
    parts.next() == Some(SKILLS_DIR)
        && path.split('/').count() >= 3
        && path.len() <= 300
        && parts.all(valid_path_part)
}

pub fn valid_skill_path(path: &str) -> bool {
    path.len() <= 300 && path.split('/').all(valid_path_part)
}

pub fn valid_skill_name(name: &str) -> bool {
    (1..=MAX_SKILL_NAME).contains(&name.len())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.contains("--")
}

pub fn skill_name_from(text: &str) -> String {
    let mut name = String::new();
    for c in text.chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            name.push(c);
        } else if !name.is_empty() && !name.ends_with('-') {
            name.push('-');
        }
    }
    name.truncate(MAX_SKILL_NAME);
    let name = name.trim_end_matches('-');
    if name.is_empty() {
        "skill".to_owned()
    } else {
        name.to_owned()
    }
}

pub fn skill_description(text: &str) -> String {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.lines();
    if lines.next().map(str::trim_end) != Some("---") {
        return String::new();
    }
    let mut description: Option<Vec<String>> = None;
    for line in lines {
        if line.trim_end() == "---" {
            break;
        }
        let top = !line.starts_with(char::is_whitespace);
        if let Some(parts) = &mut description {
            if top {
                break;
            }
            parts.push(line.trim().to_owned());
            continue;
        }
        if !top {
            continue;
        }
        if let Some(value) = line.strip_prefix("description:") {
            let value = value.trim();
            let value = if matches!(value.chars().next(), Some('>' | '|')) {
                ""
            } else {
                value
                    .strip_prefix('"')
                    .and_then(|v| v.strip_suffix('"'))
                    .or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
                    .unwrap_or(value)
            };
            description = Some(vec![value.to_owned()]);
        }
    }
    let parts = description.unwrap_or_default();
    parts
        .iter()
        .map(|p| p.as_str())
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn preset_files_are_in_skill_directories() {
        for path in ["skills/review/SKILL.md", "skills/a/scripts/run.sh"] {
            assert!(valid_preset_path(path), "{path}");
        }
        for path in [
            "SKILL.md",
            "skills/SKILL.md",
            "skills/../x/y",
            "skills//x",
            "/skills/a/b",
            "skills/a b/c",
            "agents/a/b",
        ] {
            assert!(!valid_preset_path(path), "{path}");
        }
    }

    #[test]
    fn skill_names_and_paths_are_checked() {
        for name in ["review", "pdf-tools", "a1"] {
            assert!(valid_skill_name(name), "{name}");
        }
        for name in ["", "Review", "-a", "a-", "a--b", "a_b", &"a".repeat(65)] {
            assert!(!valid_skill_name(name), "{name}");
        }
        assert_eq!(skill_name_from("My_Skill.v2"), "my-skill-v2");
        assert_eq!(skill_name_from("__"), "skill");
        assert!(valid_skill_path("SKILL.md"));
        assert!(valid_skill_path("scripts/run.sh"));
        for path in ["", "/a", "a//b", "../a", "a b"] {
            assert!(!valid_skill_path(path), "{path}");
        }
    }

    #[test]
    fn descriptions_come_from_the_frontmatter() {
        assert_eq!(
            skill_description("---\nname: a\ndescription: \"Reviews code.\"\n---\nBody\n"),
            "Reviews code."
        );
        assert_eq!(
            skill_description("---\ndescription: >\n  Reviews\n  code.\nname: a\n---\n"),
            "Reviews code."
        );
        assert_eq!(skill_description("# Review\n"), "");
        assert_eq!(
            skill_description("---\nname: a\nmetadata:\n  description: x\n---\n"),
            ""
        );
    }

    #[test]
    fn credentials_do_not_show_in_debug_output() {
        let credentials = ModelCredentials {
            sections: [("anthropic".to_owned(), json!({"access_token": "sk-secret"}))]
                .into_iter()
                .collect(),
            accounts: BTreeMap::new(),
            valid_secs: Some(60),
            errors: Vec::new(),
        };
        assert!(!format!("{credentials:?}").contains("sk-secret"));
    }

    #[test]
    fn login_prompts_tolerate_new_kinds() {
        let prompt: ModelLoginPrompt =
            serde_json::from_value(json!({"type": "qr_code", "data": "x"})).unwrap();
        assert_eq!(prompt, ModelLoginPrompt::Unknown);
        assert_eq!(AccountKind::parse("api_key"), AccountKind::ApiKey);
        let method: ModelLoginMethod = serde_json::from_value(json!({"type": "browser"})).unwrap();
        assert_eq!(method, ModelLoginMethod::Browser { redirect_uri: None });
    }
}
