use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::dirs::expand_home;
use crate::error::ConfigError;
use crate::units::{ByteSize, HumanDuration};

pub const CONFIG_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct AgentConfig {
    pub version: u32,
    pub allowed_roots: Vec<PathBuf>,
    pub relay: RelayConfig,
    pub socket: SocketConfig,
    pub storage: StorageConfig,
    pub lifecycle: LifecycleConfig,
    pub instructions: InstructionsConfig,
    pub skills: SkillsConfig,
    pub llm: LlmConfig,
    pub tools: ToolsConfig,
    pub terminal: TerminalConfig,
    pub policy: PolicyConfig,
    pub environment: EnvironmentConfig,
    #[serde(skip_serializing_if = "GitConfig::is_default")]
    pub git: GitConfig,
    pub context: ContextConfig,
    pub limits: LimitsConfig,
    pub logging: LoggingConfig,
    pub telemetry: TelemetryConfig,
    #[serde(skip)]
    #[schemars(skip)]
    pub legacy_sandbox: bool,
    #[serde(skip)]
    #[schemars(skip)]
    pub legacy_system_prompt: bool,
    #[serde(skip)]
    #[schemars(skip)]
    pub legacy_allowed_dirs: bool,
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            allowed_roots: vec![PathBuf::from("~")],
            relay: RelayConfig::default(),
            socket: SocketConfig::default(),
            storage: StorageConfig::default(),
            lifecycle: LifecycleConfig::default(),
            instructions: InstructionsConfig::default(),
            skills: SkillsConfig::default(),
            llm: LlmConfig::default(),
            tools: ToolsConfig::default(),
            terminal: TerminalConfig::default(),
            policy: PolicyConfig::default(),
            environment: EnvironmentConfig::default(),
            git: GitConfig::default(),
            context: ContextConfig::default(),
            limits: LimitsConfig::default(),
            logging: LoggingConfig::default(),
            telemetry: TelemetryConfig::default(),
            legacy_sandbox: false,
            legacy_system_prompt: false,
            legacy_allowed_dirs: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct RelayConfig {
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cloudflare_access: Option<CloudflareAccessConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CloudflareAccessConfig {
    pub client_id_env: String,
    pub client_secret_env: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct TerminalConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shell: Option<PathBuf>,
    /// How long a terminal survives without a connected client, so a client that
    /// reconnects can reattach to it. `0s` closes terminals on disconnect.
    pub detached_timeout: HumanDuration,
}

impl Default for TerminalConfig {
    fn default() -> Self {
        Self {
            shell: None,
            detached_timeout: HumanDuration::from_secs(600),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct SocketConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct StorageConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct LifecycleConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_workspace: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct InstructionsConfig {
    pub max_bytes: ByteSize,
}

impl Default for InstructionsConfig {
    fn default() -> Self {
        Self {
            max_bytes: ByteSize::kib(64),
        }
    }
}

/// Skills in the Agent Skills format: directories with a `SKILL.md` file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct SkillsConfig {
    /// Whether the agent offers skills to the model.
    pub enabled: bool,
    /// More directories of skills, after the ones of the workspace and the
    /// user. A relative path is relative to the workspace. A directory can
    /// hold skills or be one skill.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<PathBuf>,
    /// The names of skills not to offer.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub disabled: Vec<String>,
}

impl Default for SkillsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            paths: Vec::new(),
            disabled: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct LlmConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_model: Option<String>,
    /// The reasoning effort of new sessions.
    pub default_reasoning_effort: ReasoningEffort,
    pub providers: ProvidersConfig,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub accounts: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct ProvidersConfig(pub BTreeMap<String, Option<Value>>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderSetting<'a> {
    Default,
    Disabled,
    Configured(&'a Value),
}

impl ProvidersConfig {
    pub fn setting(&self, provider: &str) -> ProviderSetting<'_> {
        match self.0.get(provider) {
            None => ProviderSetting::Default,
            Some(None) | Some(Some(Value::Null)) => ProviderSetting::Disabled,
            Some(Some(value)) => ProviderSetting::Configured(value),
        }
    }

    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ToolsConfig {
    pub parallel_calls: bool,
    pub read: ReadToolConfig,
    pub shell: ShellToolConfig,
    pub web_search: WebSearchToolConfig,
    pub notes: NotesToolConfig,
    pub tasks: TasksToolConfig,
    pub comment_guard: CommentGuardConfig,
}

impl Default for ToolsConfig {
    fn default() -> Self {
        Self {
            parallel_calls: true,
            read: ReadToolConfig::default(),
            shell: ShellToolConfig::default(),
            web_search: WebSearchToolConfig::default(),
            notes: NotesToolConfig::default(),
            tasks: TasksToolConfig::default(),
            comment_guard: CommentGuardConfig::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct CommentGuardConfig {
    pub mode: CommentGuardMode,
    pub allow_directives: bool,
    pub allow_patterns: Vec<String>,
    pub ignore_paths: Vec<String>,
}

impl Default for CommentGuardConfig {
    fn default() -> Self {
        Self {
            mode: CommentGuardMode::Block,
            allow_directives: true,
            allow_patterns: Vec::new(),
            ignore_paths: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CommentGuardMode {
    Off,
    Warn,
    #[default]
    Block,
}

/// The notes: the knowledge about each directory of the workspace that the
/// sessions in it share, which the agent and the user both read and edit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct NotesToolConfig {
    /// The largest notes, in bytes, that the agent or the user may save.
    pub max_bytes: ByteSize,
    pub cleanup: bool,
}

impl Default for NotesToolConfig {
    fn default() -> Self {
        Self {
            max_bytes: ByteSize::kib(64),
            cleanup: true,
        }
    }
}

/// The task list each session keeps, which the agent and the user both
/// read and change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct TasksToolConfig {
    /// The most tasks a session's list may hold.
    pub max_items: u32,
}

impl Default for TasksToolConfig {
    fn default() -> Self {
        Self { max_items: 100 }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ReadToolConfig {
    pub max_lines: usize,
    pub max_bytes: ByteSize,
}

impl Default for ReadToolConfig {
    fn default() -> Self {
        Self {
            max_lines: 2000,
            max_bytes: ByteSize::kib(50),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ShellToolConfig {
    pub program: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout: Option<HumanDuration>,
    pub max_lines: usize,
    pub max_bytes: ByteSize,
    pub pty: bool,
    pub max_saved_output: ByteSize,
    pub background: BackgroundJobsConfig,
}

impl Default for ShellToolConfig {
    fn default() -> Self {
        Self {
            program: PathBuf::from("/bin/bash"),
            timeout: None,
            max_lines: 2000,
            max_bytes: ByteSize::kib(50),
            pty: false,
            max_saved_output: ByteSize::mib(1),
            background: BackgroundJobsConfig::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct BackgroundJobsConfig {
    pub enabled: bool,
    pub max_jobs: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_duration: Option<HumanDuration>,
}

impl Default for BackgroundJobsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_jobs: 8,
            max_duration: None,
        }
    }
}

/// The `search_web` tool, which asks an OpenAI model to search the web. It
/// signs in with the `openai-codex` credentials and is blocked without them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct WebSearchToolConfig {
    /// The model that searches.
    pub model: String,
    /// How many sources a search returns when the model doesn't say.
    pub max_sources: usize,
    /// The most sources the model may ask for.
    pub max_allowed_sources: usize,
    pub timeout: HumanDuration,
    /// The Responses endpoint of the ChatGPT backend.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    /// How hard the searching model reasons. Unset leaves it to the model.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<ReasoningEffort>,
}

impl Default for WebSearchToolConfig {
    fn default() -> Self {
        Self {
            model: "gpt-5.6-luna".into(),
            max_sources: 5,
            max_allowed_sources: 10,
            timeout: HumanDuration::from_secs(120),
            endpoint: None,
            reasoning_effort: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReasoningEffort {
    None,
    Minimal,
    Low,
    #[default]
    Medium,
    High,
    Xhigh,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct PolicyConfig {
    pub default: PolicyAction,
    pub rules: Vec<PolicyRule>,
    pub harmful: HarmfulConfig,
}

impl Default for PolicyConfig {
    fn default() -> Self {
        Self {
            default: PolicyAction::Ask,
            rules: vec![PolicyRule {
                tool: "read".into(),
                action: PolicyAction::Allow,
                command_prefix: Vec::new(),
            }],
            harmful: HarmfulConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct HarmfulConfig {
    pub deny_paths: Vec<String>,
    pub allow_paths: Vec<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PolicyRule {
    pub tool: String,
    pub action: PolicyAction,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub command_prefix: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PolicyAction {
    Allow,
    #[default]
    Ask,
    Deny,
    AllowHarmful,
}

/// The environment variables of the commands that the agent runs: shell
/// tool calls and terminals.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct EnvironmentConfig {
    /// Which variables of the agent's own environment commands get.
    pub inherit: InheritEnvironment,
    /// Keep the variables of the agent's environment whose names contain
    /// KEY, SECRET, TOKEN, or PASSWORD, which are dropped by default.
    pub ignore_default_excludes: bool,
    /// Name patterns (`*` and `?`, case-insensitive) of variables of the
    /// agent's environment to drop.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub exclude: Vec<String>,
    /// Name patterns of the only variables that commands get, applied last.
    /// Empty keeps all.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub include_only: Vec<String>,
    /// Variables to set, after the env file.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub set: BTreeMap<String, String>,
    /// A dotenv file of variables for commands, relative to the workspace.
    /// `null` reads none.
    pub env_file: Option<PathBuf>,
    pub redaction: RedactionConfig,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub secrets: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub secret_files: BTreeMap<String, String>,
}

impl Default for EnvironmentConfig {
    fn default() -> Self {
        Self {
            inherit: InheritEnvironment::All,
            ignore_default_excludes: false,
            exclude: Vec::new(),
            include_only: Vec::new(),
            set: BTreeMap::new(),
            env_file: Some(PathBuf::from(".env")),
            redaction: RedactionConfig::default(),
            secrets: BTreeMap::new(),
            secret_files: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InheritEnvironment {
    /// Every variable.
    #[default]
    All,
    /// Only HOME, LOGNAME, PATH, SHELL, USER, USERNAME, the temporary
    /// directories, the locale, and TZ.
    Core,
    /// None.
    None,
}

/// What the agent hides from the model: the values of the variables from
/// the env file and `set`, and of the agent's variables with secret names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct RedactionConfig {
    pub enabled: bool,
    /// Names of variables whose values are not secret, such as AWS_REGION.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub allow: Vec<String>,
}

impl Default for RedactionConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            allow: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct GitConfig {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub credentials: Vec<String>,
}

impl GitConfig {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// The context window when neither the config nor the provider gives one.
pub const DEFAULT_WINDOW_TOKENS: u64 = 200_000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ContextConfig {
    pub max_tool_output_tokens: u32,
    /// The context window to compact against. Unset, it is the window the
    /// provider reports for the model, or [`DEFAULT_WINDOW_TOKENS`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window_tokens: Option<u64>,
    pub compaction_threshold: f64,
}

impl Default for ContextConfig {
    fn default() -> Self {
        Self {
            max_tool_output_tokens: 8000,
            window_tokens: None,
            compaction_threshold: 0.8,
        }
    }
}

/// Limits on how long the agent works on one request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct LimitsConfig {
    /// The most model calls one request may make, each a reply and the tool
    /// calls it asks for, before the turn stops; 0 means no limit. It guards
    /// against a model stuck in a loop while no one is watching.
    pub max_rounds_per_turn: u32,
}

impl Default for LimitsConfig {
    fn default() -> Self {
        Self {
            max_rounds_per_turn: 200,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct LoggingConfig {
    pub level: LogLevel,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LogLevel {
    Error,
    Warn,
    #[default]
    Info,
    Debug,
    Trace,
}

/// OpenTelemetry export of session metrics and events over OTLP.
///
/// Unset connection settings fall back to the standard `OTEL_EXPORTER_OTLP_*`
/// environment variables, and `OTEL_RESOURCE_ATTRIBUTES` is honoured. Changes
/// take effect when the agent restarts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct TelemetryConfig {
    pub enabled: bool,
    /// `http/protobuf` unless `OTEL_EXPORTER_OTLP_PROTOCOL` says otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub protocol: Option<OtlpProtocol>,
    /// The collector's base URL, such as `http://localhost:4318`. Over HTTP,
    /// `/v1/metrics` and `/v1/logs` are appended.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    /// Extra request headers, for example an `authorization` token.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    pub metrics: bool,
    pub logs: bool,
    pub metrics_interval: HumanDuration,
    pub logs_interval: HumanDuration,
    pub temporality: Temporality,
    /// The prefix of metric and event names. `claude_code` makes the data
    /// match Claude Code's, so its dashboards work unchanged.
    pub prefix: String,
    pub service_name: String,
    /// Added to the resource of every metric and event.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub resource_attributes: BTreeMap<String, String>,
    /// The `user.email` attribute of every metric and event. Unset, it is
    /// the email of the Anthropic sign-in, else `git config --global
    /// user.email`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_email: Option<String>,
    /// The `user.account_uuid` attribute of every metric and event. Unset,
    /// it is the account of the Anthropic sign-in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_uuid: Option<String>,
    /// The `organization.id` attribute of every metric and event. Unset, it
    /// is the organization of the Anthropic sign-in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub organization_id: Option<String>,
    /// Add `user.account_uuid` and `user.account_id`, as Claude Code does
    /// unless `OTEL_METRICS_INCLUDE_ACCOUNT_UUID` is false.
    pub include_account_uuid: bool,
    /// Include the prompt text in `user_prompt` events instead of `<REDACTED>`.
    pub log_user_prompts: bool,
    /// Include the response text in `assistant_response` events.
    pub log_assistant_responses: bool,
    /// Include tool arguments, commands and error messages in tool events.
    pub log_tool_details: bool,
    /// The longest text attribute, in characters, before it is truncated.
    pub content_max_length: usize,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub model_costs: BTreeMap<String, ModelCost>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ModelCost {
    pub input: f64,
    pub output: f64,
    pub cache_write: f64,
    pub cache_read: f64,
}

impl Default for TelemetryConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            protocol: None,
            endpoint: None,
            headers: BTreeMap::new(),
            metrics: true,
            logs: true,
            metrics_interval: HumanDuration::from_secs(60),
            logs_interval: HumanDuration::from_secs(5),
            temporality: Temporality::default(),
            prefix: "loom".into(),
            service_name: "loom-agent".into(),
            resource_attributes: BTreeMap::new(),
            user_email: None,
            account_uuid: None,
            organization_id: None,
            include_account_uuid: true,
            log_user_prompts: false,
            log_assistant_responses: false,
            log_tool_details: false,
            content_max_length: 61_440,
            model_costs: BTreeMap::new(),
        }
    }
}

impl TelemetryConfig {
    pub fn validate(&self, origin: &str) -> Result<(), ConfigError> {
        let invalid = |field: &str, message: String| ConfigError::invalid(origin, field, message);
        if self
            .endpoint
            .as_deref()
            .is_some_and(|url| check_url_scheme(url, &["http://", "https://"]).is_err())
        {
            return Err(invalid(
                "telemetry.endpoint",
                "must start with http:// or https://".into(),
            ));
        }
        for (field, interval) in [
            ("telemetry.metrics_interval", self.metrics_interval),
            ("telemetry.logs_interval", self.logs_interval),
        ] {
            if interval.as_duration().is_zero() {
                return Err(invalid(field, "must be greater than zero".into()));
            }
        }
        if self.prefix.trim().is_empty() {
            return Err(invalid("telemetry.prefix", "must not be empty".into()));
        }
        if self.service_name.trim().is_empty() {
            return Err(invalid(
                "telemetry.service_name",
                "must not be empty".into(),
            ));
        }
        for (field, value) in [
            ("telemetry.user_email", &self.user_email),
            ("telemetry.account_uuid", &self.account_uuid),
            ("telemetry.organization_id", &self.organization_id),
        ] {
            if value.as_deref().is_some_and(|v| v.trim().is_empty()) {
                return Err(invalid(
                    field,
                    "must not be empty; leave it out to use the sign-in".into(),
                ));
            }
        }
        for (model, cost) in &self.model_costs {
            let field = format!("telemetry.model_costs.{model}");
            if !model
                .split_once('/')
                .is_some_and(|(provider, name)| !provider.is_empty() && !name.is_empty())
            {
                return Err(invalid(
                    &field,
                    "must be named provider/model, such as openai/gpt-5".into(),
                ));
            }
            if [cost.input, cost.output, cost.cache_write, cost.cache_read]
                .iter()
                .any(|price| !(price.is_finite() && *price >= 0.0))
            {
                return Err(invalid(
                    &field,
                    "prices must be zero or more USD per million tokens".into(),
                ));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum OtlpProtocol {
    #[serde(rename = "grpc")]
    Grpc,
    #[serde(rename = "http/protobuf")]
    HttpProtobuf,
    #[serde(rename = "http/json")]
    HttpJson,
}

impl std::str::FromStr for OtlpProtocol {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim() {
            "grpc" => Ok(Self::Grpc),
            "http/protobuf" => Ok(Self::HttpProtobuf),
            "http/json" => Ok(Self::HttpJson),
            other => Err(format!(
                "unknown OTLP protocol {other:?}; expected grpc, http/protobuf or http/json"
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Temporality {
    #[default]
    Cumulative,
    Delta,
}

impl AgentConfig {
    pub fn runtime_dir(&self, dirs: &crate::Dirs) -> PathBuf {
        self.socket
            .dir
            .clone()
            .unwrap_or_else(|| dirs.default_runtime_dir())
    }

    pub fn data_dir(&self, dirs: &crate::Dirs) -> PathBuf {
        self.storage
            .data_dir
            .clone()
            .unwrap_or_else(|| dirs.default_data_dir())
    }

    pub fn expand_paths(&mut self, home: &Path) {
        let expand = |path: &mut PathBuf| *path = expand_home(path, home);
        self.allowed_roots.iter_mut().for_each(expand);
        self.socket.dir.iter_mut().for_each(expand);
        self.storage.data_dir.iter_mut().for_each(expand);
        self.lifecycle.default_workspace.iter_mut().for_each(expand);
        self.terminal.shell.iter_mut().for_each(expand);
        self.policy.harmful.allow_paths.iter_mut().for_each(expand);
        self.skills.paths.iter_mut().for_each(expand);
        expand(&mut self.tools.shell.program);
    }

    pub fn validate(&self, origin: &str) -> Result<(), ConfigError> {
        let invalid = |field: &str, message: String| ConfigError::invalid(origin, field, message);

        if self.version != CONFIG_VERSION {
            return Err(invalid(
                "version",
                format!(
                    "unsupported version {}; expected {CONFIG_VERSION}",
                    self.version
                ),
            ));
        }
        for (index, root) in self.allowed_roots.iter().enumerate() {
            if !root.is_absolute() {
                return Err(invalid(
                    &format!("allowed_roots[{index}]"),
                    format!("{} must be an absolute path", root.display()),
                ));
            }
        }
        for (index, path) in self.policy.harmful.allow_paths.iter().enumerate() {
            if !path.is_absolute() {
                return Err(invalid(
                    &format!("policy.harmful.allow_paths[{index}]"),
                    format!("{} must be an absolute path", path.display()),
                ));
            }
        }

        if self.relay.enabled {
            match &self.relay.url {
                None => {
                    return Err(invalid(
                        "relay.url",
                        "is required when the relay is enabled".into(),
                    ));
                }
                Some(url) => check_url_scheme(url, &["wss://", "ws://"])
                    .map_err(|message| invalid("relay.url", message))?,
            }
        }
        if let Some(access) = &self.relay.cloudflare_access {
            if access.client_id_env.trim().is_empty() {
                return Err(invalid(
                    "relay.cloudflare_access.client_id_env",
                    "must not be empty".into(),
                ));
            }
            if access.client_secret_env.trim().is_empty() {
                return Err(invalid(
                    "relay.cloudflare_access.client_secret_env",
                    "must not be empty".into(),
                ));
            }
        }

        self.telemetry.validate(origin)?;
        self.tools.web_search.validate(origin)?;
        self.tools.comment_guard.validate(origin)?;

        if self.instructions.max_bytes.as_u64() == 0 {
            return Err(invalid(
                "instructions.max_bytes",
                "must be greater than zero".into(),
            ));
        }

        if let Some(model) = &self.llm.default_model {
            let Some((provider, name)) = model.split_once('/') else {
                return Err(invalid(
                    "llm.default_model",
                    format!("{model:?} must have the form <provider>/<model>"),
                ));
            };
            if provider.is_empty() || name.is_empty() {
                return Err(invalid(
                    "llm.default_model",
                    format!("{model:?} must have the form <provider>/<model>"),
                ));
            }
        }
        for id in self.llm.providers.ids() {
            if id.is_empty() || id.contains('/') {
                return Err(invalid(
                    "llm.providers",
                    format!("{id:?} is not a valid provider ID"),
                ));
            }
        }
        for (provider, account) in &self.llm.accounts {
            if provider.is_empty() || provider.contains('/') {
                return Err(invalid(
                    "llm.accounts",
                    format!("{provider:?} is not a valid provider ID"),
                ));
            }
            if account.trim().is_empty() {
                return Err(invalid(
                    &format!("llm.accounts.{provider}"),
                    "must name a model account".into(),
                ));
            }
        }

        if self.tools.read.max_lines == 0 {
            return Err(invalid(
                "tools.read.max_lines",
                "must be greater than zero".into(),
            ));
        }
        if self.tools.read.max_bytes.as_u64() == 0 {
            return Err(invalid(
                "tools.read.max_bytes",
                "must be greater than zero".into(),
            ));
        }
        if self.tools.notes.max_bytes.as_u64() == 0 {
            return Err(invalid(
                "tools.notes.max_bytes",
                "must be greater than zero".into(),
            ));
        }
        if self.tools.tasks.max_items == 0 {
            return Err(invalid(
                "tools.tasks.max_items",
                "must be greater than zero".into(),
            ));
        }
        if self.tools.shell.program.as_os_str().is_empty() {
            return Err(invalid("tools.shell.program", "must not be empty".into()));
        }
        if self.tools.shell.max_lines == 0 {
            return Err(invalid(
                "tools.shell.max_lines",
                "must be greater than zero".into(),
            ));
        }
        if self.tools.shell.max_bytes.as_u64() == 0 {
            return Err(invalid(
                "tools.shell.max_bytes",
                "must be greater than zero".into(),
            ));
        }
        if self
            .tools
            .shell
            .timeout
            .is_some_and(|timeout| timeout.as_duration().is_zero())
        {
            return Err(invalid(
                "tools.shell.timeout",
                "must be greater than zero".into(),
            ));
        }
        if self.tools.shell.background.max_jobs == 0 {
            return Err(invalid(
                "tools.shell.background.max_jobs",
                "must be greater than zero".into(),
            ));
        }
        if self
            .tools
            .shell
            .background
            .max_duration
            .is_some_and(|duration| duration.as_duration().is_zero())
        {
            return Err(invalid(
                "tools.shell.background.max_duration",
                "must be greater than zero".into(),
            ));
        }

        for (index, rule) in self.policy.rules.iter().enumerate() {
            let field = format!("policy.rules[{index}]");
            if rule.tool.trim().is_empty() {
                return Err(invalid(
                    &format!("{field}.tool"),
                    "must not be empty".into(),
                ));
            }
            if !rule.command_prefix.is_empty() && rule.tool != "shell" {
                return Err(invalid(
                    &format!("{field}.command_prefix"),
                    "is only allowed for the shell tool".into(),
                ));
            }
            if rule
                .command_prefix
                .iter()
                .any(|prefix| prefix.trim().is_empty())
            {
                return Err(invalid(
                    &format!("{field}.command_prefix"),
                    "must not contain empty prefixes".into(),
                ));
            }
        }

        self.environment.validate(origin)?;

        if self.tools.shell.max_saved_output.as_u64() == 0 {
            return Err(invalid(
                "tools.shell.max_saved_output",
                "must be greater than zero".into(),
            ));
        }
        if self.context.max_tool_output_tokens == 0 {
            return Err(invalid(
                "context.max_tool_output_tokens",
                "must be greater than zero".into(),
            ));
        }
        if self.context.window_tokens.is_some_and(|n| n < 1000) {
            return Err(invalid(
                "context.window_tokens",
                "must be at least 1000".into(),
            ));
        }
        let threshold = self.context.compaction_threshold;
        if !(threshold > 0.0 && threshold <= 1.0) {
            return Err(invalid(
                "context.compaction_threshold",
                format!("{threshold} must be greater than 0 and at most 1"),
            ));
        }
        Ok(())
    }
}

impl EnvironmentConfig {
    fn validate(&self, origin: &str) -> Result<(), ConfigError> {
        let invalid = |field: String, message: String| {
            ConfigError::invalid(origin, format!("environment.{field}"), message)
        };
        for (field, patterns) in [
            ("exclude", &self.exclude),
            ("include_only", &self.include_only),
        ] {
            for (index, pattern) in patterns.iter().enumerate() {
                if pattern.trim().is_empty() {
                    return Err(invalid(
                        format!("{field}[{index}]"),
                        "must not be empty".into(),
                    ));
                }
            }
        }
        for name in self.set.keys() {
            if !valid_variable_name(name) {
                return Err(invalid(
                    format!("set.{name}"),
                    format!("{name:?} is not a valid variable name"),
                ));
            }
        }
        for (index, name) in self.redaction.allow.iter().enumerate() {
            if !valid_variable_name(name) {
                return Err(invalid(
                    format!("redaction.allow[{index}]"),
                    format!("{name:?} is not a valid variable name"),
                ));
            }
        }
        for (name, secret) in &self.secrets {
            if !valid_variable_name(name) {
                return Err(invalid(
                    format!("secrets.{name}"),
                    format!("{name:?} is not a valid variable name"),
                ));
            }
            if secret.trim().is_empty() {
                return Err(invalid(
                    format!("secrets.{name}"),
                    "must name a secret".into(),
                ));
            }
        }
        for (path, secret) in &self.secret_files {
            if !valid_secret_file_path(path) {
                return Err(invalid(
                    format!("secret_files.{path}"),
                    format!(
                        "{path:?} is not a path of a file: start it with ~/ or /, and do not use . or .. in it"
                    ),
                ));
            }
            if secret.trim().is_empty() {
                return Err(invalid(
                    format!("secret_files.{path}"),
                    "must name a secret".into(),
                ));
            }
        }
        if self
            .env_file
            .as_ref()
            .is_some_and(|path| path.as_os_str().is_empty())
        {
            return Err(invalid(
                "env_file".into(),
                "must not be empty; set it to null to read no file".into(),
            ));
        }
        Ok(())
    }
}

/// Whether `name` can be the name of an environment variable.
pub fn valid_variable_name(name: &str) -> bool {
    !name.is_empty() && !name.contains(['=', '\0']) && !name.chars().any(char::is_whitespace)
}

pub fn valid_secret_file_path(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("~/").or_else(|| path.strip_prefix('/')) else {
        return false;
    };
    path.len() <= 1024
        && !path.chars().any(char::is_control)
        && rest
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

pub fn secret_file_path(path: &str, home: &Path) -> PathBuf {
    expand_home(Path::new(path), home)
}

impl CommentGuardConfig {
    fn validate(&self, origin: &str) -> Result<(), ConfigError> {
        for (index, pattern) in self.allow_patterns.iter().enumerate() {
            if let Err(err) = regex::Regex::new(pattern) {
                return Err(ConfigError::invalid(
                    origin,
                    format!("tools.comment_guard.allow_patterns[{index}]"),
                    err.to_string(),
                ));
            }
        }
        Ok(())
    }
}

impl WebSearchToolConfig {
    fn validate(&self, origin: &str) -> Result<(), ConfigError> {
        let invalid = |field: &str, message: &str| {
            ConfigError::invalid(origin, format!("tools.web_search.{field}"), message)
        };
        if self.model.trim().is_empty() {
            return Err(invalid("model", "must not be empty"));
        }
        if self.max_sources == 0 {
            return Err(invalid("max_sources", "must be greater than zero"));
        }
        if self.max_allowed_sources == 0 {
            return Err(invalid("max_allowed_sources", "must be greater than zero"));
        }
        if self.timeout.as_duration().is_zero() {
            return Err(invalid("timeout", "must be greater than zero"));
        }
        if let Some(url) = &self.endpoint {
            check_url_scheme(url, &["http://", "https://"])
                .map_err(|message| invalid("endpoint", &message))?;
        }
        Ok(())
    }
}

fn check_url_scheme(url: &str, schemes: &[&str]) -> Result<(), String> {
    let lower = url.to_ascii_lowercase();
    match schemes.iter().find(|scheme| lower.starts_with(**scheme)) {
        Some(scheme) if url.len() > scheme.len() => Ok(()),
        _ => Err(format!("{url:?} must start with {}", schemes.join(" or "))),
    }
}
