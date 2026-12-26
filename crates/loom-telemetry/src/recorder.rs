//! Turns session events and request reports into OpenTelemetry metrics and
//! log events, named and shaped like Claude Code's so the same dashboards work.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use jiff::Timestamp;
use loom_agent_core::policy::DENIED_BY_POLICY;
use loom_agent_core::{
    CompactionReport, CompactionTrigger, Refusal, RequestReport, RequestSource, RequestStatus,
    SessionObserver,
};
use loom_config::TelemetryConfig;
use loom_proto::{
    ContentPart, Decision, SessionEvent, SessionId, SessionState, ToolResult, ToolResultDetails,
};
use opentelemetry::logs::{AnyValue, LogRecord, Logger, Severity};
use opentelemetry::metrics::{Counter, Meter};
use opentelemetry::{KeyValue, Value};
use opentelemetry_sdk::logs::SdkLogger;
use serde_json::Value as Json;

use crate::mappers;
use crate::pricing::Pricing;

pub const REDACTED: &str = "<REDACTED>";

const ANTHROPIC: &str = "anthropic";
const MAIN_QUERY_SOURCE: &str = "repl_main_thread";
const MAIN_QUERY_CATEGORY: &str = "main";
const COMPACT_QUERY_SOURCE: &str = "compact";
const NOTES_QUERY_SOURCE: &str = "notes";
const AUXILIARY_QUERY_CATEGORY: &str = "auxiliary";

pub(crate) struct Counters {
    session: Counter<u64>,
    cost: Counter<f64>,
    tokens: Counter<u64>,
    lines: Counter<u64>,
    commits: Counter<u64>,
    pull_requests: Counter<u64>,
    edit_decisions: Counter<u64>,
    active_time: Counter<f64>,
}

impl Counters {
    pub(crate) fn new(meter: &Meter, prefix: &str) -> Self {
        let name = |suffix: &str| format!("{prefix}.{suffix}");
        Self {
            session: meter
                .u64_counter(name("session.count"))
                .with_description("Count of sessions started")
                .build(),
            cost: meter
                .f64_counter(name("cost.usage"))
                .with_description("Cost of the session")
                .with_unit("USD")
                .build(),
            tokens: meter
                .u64_counter(name("token.usage"))
                .with_description("Number of tokens used")
                .with_unit("tokens")
                .build(),
            lines: meter
                .u64_counter(name("lines_of_code.count"))
                .with_description(
                    "Count of lines of code modified, with the 'type' attribute indicating \
                     whether lines were added or removed",
                )
                .build(),
            commits: meter
                .u64_counter(name("commit.count"))
                .with_description("Number of git commits created")
                .build(),
            pull_requests: meter
                .u64_counter(name("pull_request.count"))
                .with_description("Number of pull requests created")
                .build(),
            edit_decisions: meter
                .u64_counter(name("code_edit_tool.decision"))
                .with_description(
                    "Count of code editing tool permission decisions (accept/reject) for the \
                     edit and write tools",
                )
                .build(),
            active_time: meter
                .f64_counter(name("active_time.total"))
                .with_description("Total active time in seconds")
                .with_unit("s")
                .build(),
        }
    }
}

/// What the recorder remembers about one session between its events.
#[derive(Default)]
struct Track {
    claude_selected: bool,
    uncounted: bool,
    /// `provider/model` of the last response.
    model: Option<String>,
    /// When the session last left the idle state.
    busy_since: Option<Instant>,
    prompt_id: Option<String>,
    in_turn: bool,
    tools: HashMap<String, ToolTrack>,
}

struct ToolTrack {
    name: String,
    arguments: Json,
    started: Option<Instant>,
    /// `(decision, source)`, once known.
    decision: Option<(&'static str, &'static str)>,
}

pub(crate) struct Recorder {
    config: TelemetryConfig,
    pricing: Pricing,
    version: String,
    /// Who uses the agent; every metric and event gets these.
    user: Attributes,
    counters: Option<Counters>,
    logger: Option<SdkLogger>,
    sequence: AtomicU64,
    sessions: Mutex<HashMap<SessionId, Track>>,
}

/// Attributes of one data point or event.
type Attributes = Vec<KeyValue>;

fn kv(key: &'static str, value: impl Into<Value>) -> KeyValue {
    KeyValue::new(key, value)
}

fn any_value(value: Value) -> AnyValue {
    match value {
        Value::Bool(b) => AnyValue::Boolean(b),
        Value::I64(i) => AnyValue::Int(i),
        Value::F64(f) => AnyValue::Double(f),
        Value::String(s) => AnyValue::String(s),
        other => AnyValue::String(other.to_string().into()),
    }
}

fn millis(duration: Duration) -> i64 {
    i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}

fn int(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn new_prompt_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn provider(model: Option<&str>) -> Option<&str> {
    model
        .and_then(|m| m.split_once('/'))
        .map(|(provider, _)| provider)
}

fn is_claude(model: Option<&str>) -> bool {
    model
        .and_then(|m| m.split_once('/'))
        .is_some_and(|(_, name)| name.contains("claude"))
}

/// Splits `provider/model` into its parts.
fn model_attributes(model: Option<&str>) -> Attributes {
    match model.and_then(|m| m.split_once('/')) {
        Some((provider, name)) => vec![
            kv("model", name.to_owned()),
            kv("provider", provider.to_owned()),
        ],
        None => model
            .map(|m| vec![kv("model", m.to_owned())])
            .unwrap_or_default(),
    }
}

fn prompt_text(content: &[ContentPart]) -> String {
    content
        .iter()
        .filter_map(|part| match part {
            ContentPart::Text { text } => Some(text.as_str()),
            ContentPart::Image { .. } => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Lines added and removed by a successful edit or write.
fn line_counts(track: &ToolTrack, result: &ToolResult) -> Option<(u64, u64)> {
    match &result.details {
        Some(
            ToolResultDetails::Edit { diff, .. } | ToolResultDetails::WriteWithDiff { diff, .. },
        ) => Some(mappers::diff_line_counts(diff)),
        Some(ToolResultDetails::Patch { files }) => Some(files.iter().fold((0, 0), |sum, file| {
            let (added, removed) = mappers::diff_line_counts(&file.diff);
            (sum.0 + added, sum.1 + removed)
        })),
        Some(ToolResultDetails::Write { .. }) => mappers::string_arg(&track.arguments, "content")
            .filter(|content| !content.is_empty())
            .map(|content| (content.lines().count() as u64, 0)),
        _ => None,
    }
}

impl Recorder {
    pub(crate) fn new(
        config: TelemetryConfig,
        version: String,
        user: Attributes,
        counters: Option<Counters>,
        logger: Option<SdkLogger>,
    ) -> Self {
        Self {
            pricing: Pricing::new(config.model_costs.clone()),
            config,
            version,
            user,
            counters,
            logger,
            sequence: AtomicU64::new(0),
            sessions: Mutex::new(HashMap::new()),
        }
    }

    fn base(&self, session: &SessionId) -> Attributes {
        let mut attributes = vec![
            kv("session.id", session.0.clone()),
            kv("app.version", self.version.clone()),
        ];
        attributes.extend(self.user.iter().cloned());
        attributes
    }

    fn content(&self, enabled: bool, text: &str) -> String {
        if enabled {
            mappers::truncate(text, self.config.content_max_length)
        } else {
            REDACTED.into()
        }
    }

    fn add(
        &self,
        counter: impl Fn(&Counters) -> &Counter<u64>,
        value: u64,
        attributes: &[KeyValue],
    ) {
        if let Some(counters) = &self.counters {
            counter(counters).add(value, attributes);
        }
    }

    fn event(&self, name: &str, prompt: Option<&str>, mut attributes: Attributes) {
        let Some(logger) = &self.logger else {
            return;
        };
        let now = SystemTime::now();
        let timestamp = Timestamp::try_from(now).unwrap_or_default();
        let sequence = self.sequence.fetch_add(1, Ordering::Relaxed);
        let mut head = vec![
            kv("event.name", name.to_owned()),
            kv("event.timestamp", format!("{timestamp:.3}")),
            kv("event.sequence", int(sequence)),
        ];
        if let Some(prompt) = prompt {
            head.push(kv("prompt.id", prompt.to_owned()));
        }
        attributes.splice(0..0, head);
        let mut record = logger.create_log_record();
        record.set_body(AnyValue::from(format!("{}.{name}", self.config.prefix)));
        record.set_timestamp(now);
        record.set_observed_timestamp(now);
        record.set_severity_number(Severity::Info);
        record.set_severity_text("INFO");
        record.add_attributes(
            attributes
                .into_iter()
                .map(|KeyValue { key, value, .. }| (key, any_value(value))),
        );
        logger.emit(record);
    }

    fn decision(
        &self,
        session: &SessionId,
        prompt: Option<&str>,
        call_id: &str,
        track: &ToolTrack,
        decision: &'static str,
        source: &'static str,
    ) {
        let mut attributes = self.base(session);
        attributes.extend([
            kv("tool_name", track.name.clone()),
            kv("tool_use_id", call_id.to_owned()),
            kv("decision", decision),
            kv("source", source),
        ]);
        if self.config.log_tool_details {
            attributes.push(kv(
                "tool_parameters",
                mappers::tool_parameters(&track.name, &track.arguments).to_string(),
            ));
        }
        self.event("tool_decision", prompt, attributes);

        if let Some(tool) = mappers::code_edit_tool(&track.name) {
            let mut attributes = self.base(session);
            attributes.extend([
                kv("decision", decision),
                kv("source", source),
                kv("tool_name", tool),
            ]);
            if let Some(language) = mappers::file_arg(&track.arguments).and_then(mappers::language)
            {
                attributes.push(kv("language", language));
            }
            self.add(|c| &c.edit_decisions, 1, &attributes);
        }
    }

    fn tool_result(
        &self,
        session: &SessionId,
        prompt: Option<&str>,
        call_id: &str,
        track: &ToolTrack,
        model: Option<&str>,
        result: &ToolResult,
    ) {
        let duration = track.started.map(|t| t.elapsed()).unwrap_or_default();
        let (decision, source) = track.decision.unwrap_or(("accept", "config"));
        let mut attributes = self.base(session);
        attributes.extend([
            kv("tool_name", track.name.clone()),
            kv("tool_use_id", call_id.to_owned()),
            kv("success", if result.is_error { "false" } else { "true" }),
            kv("duration_ms", millis(duration)),
            kv("decision_type", decision),
            kv("decision_source", source),
            kv(
                "tool_input_size_bytes",
                int(track.arguments.to_string().len() as u64),
            ),
            kv("tool_result_size_bytes", int(result.content.len() as u64)),
        ]);
        if result.is_error {
            attributes.push(kv("error_type", mappers::error_type(&result.content)));
        }
        if self.config.log_tool_details {
            if result.is_error {
                attributes.push(kv(
                    "error",
                    mappers::truncate(&result.content, self.config.content_max_length),
                ));
            }
            attributes.extend([
                kv(
                    "tool_parameters",
                    mappers::tool_parameters(&track.name, &track.arguments).to_string(),
                ),
                kv("tool_input", mappers::tool_input(&track.arguments)),
            ]);
        }
        self.event("tool_result", prompt, attributes);

        if result.is_error {
            return;
        }
        if mappers::code_edit_tool(&track.name).is_some()
            && let Some((added, removed)) = line_counts(track, result)
        {
            let mut attributes = self.base(session);
            attributes.extend(model_attributes(model));
            for (kind, lines) in [("added", added), ("removed", removed)] {
                let mut attributes = attributes.clone();
                attributes.push(kv("type", kind));
                self.add(|c| &c.lines, lines, &attributes);
            }
        }
        if mappers::is_shell(&track.name)
            && let Some(command) = mappers::string_arg(&track.arguments, "command")
        {
            let attributes = self.base(session);
            if mappers::creates_commit(command) {
                self.add(|c| &c.commits, 1, &attributes);
            }
            let pull_requests = mappers::pull_requests_created(command);
            if pull_requests > 0 {
                self.add(|c| &c.pull_requests, pull_requests, &attributes);
            }
        }
    }

    fn request_attributes(report: &RequestReport) -> Attributes {
        let trace = &report.trace;
        let mut attributes = Vec::new();
        if let Some(id) = &trace.request_id {
            attributes.push(kv("request_id", id.clone()));
        }
        if let Some(id) = &trace.client_request_id {
            attributes.push(kv("client_request_id", id.clone()));
        }
        attributes.extend(Self::effort(report));
        attributes
    }

    fn effort(report: &RequestReport) -> Option<KeyValue> {
        let effort = report.trace.effort.as_ref()?;
        Some(kv("effort", effort.clone()))
    }

    fn attempt(report: &RequestReport) -> Option<KeyValue> {
        (report.trace.attempts > 0).then(|| kv("attempt", i64::from(report.trace.attempts)))
    }

    fn api_error(
        &self,
        session: &SessionId,
        prompt: Option<&str>,
        report: &RequestReport,
        query_source: &'static str,
        error: &str,
        status_code: Option<u16>,
    ) {
        let mut attributes = self.base(session);
        attributes.extend(model_attributes(Some(&report.model)));
        attributes.extend([
            kv(
                "error",
                mappers::truncate(error, self.config.content_max_length),
            ),
            kv("speed", "normal"),
            kv("query_source", query_source),
            kv("duration_ms", millis(report.duration)),
        ]);
        if let Some(status) = status_code {
            attributes.push(kv("status_code", i64::from(status)));
        }
        attributes.extend(Self::attempt(report));
        attributes.extend(Self::request_attributes(report));
        self.event("api_error", prompt, attributes);
    }

    fn api_refusal(
        &self,
        session: &SessionId,
        prompt: Option<&str>,
        report: &RequestReport,
        query_source: &'static str,
        refusal: &Refusal,
    ) {
        let mut attributes = self.base(session);
        attributes.extend(model_attributes(Some(&report.model)));
        if let Some(id) = &report.trace.request_id {
            attributes.push(kv("request_id", id.clone()));
        }
        attributes.extend([
            kv("query_source", query_source),
            kv("speed", "normal"),
            kv("server_fallback_hop", false),
            kv("has_category", refusal.category.is_some()),
            kv("has_explanation", refusal.explained),
        ]);
        if let Some(category) = &refusal.category {
            attributes.push(kv("category", category.clone()));
        }
        attributes.extend(Self::attempt(report));
        attributes.extend(Self::effort(report));
        self.event("api_refusal", prompt, attributes);
    }

    fn api_request(
        &self,
        session: &SessionId,
        prompt: Option<&str>,
        report: &RequestReport,
        (query_source, query_category): (&'static str, &'static str),
    ) {
        let usage = &report.usage;
        let model = model_attributes(Some(&report.model));
        let cost = self.pricing.cost(&report.model, usage);
        let mut attributes = self.base(session);
        attributes.extend(model.iter().cloned());
        attributes.extend([
            kv("input_tokens", int(usage.input)),
            kv("output_tokens", int(usage.output)),
            kv("cache_read_tokens", int(usage.cache_read)),
            kv("cache_creation_tokens", int(usage.cache_write)),
            kv("reasoning_tokens", int(usage.reasoning)),
            kv("speed", "normal"),
            kv("query_source", query_source),
            kv("duration_ms", millis(report.duration)),
        ]);
        let five_minutes = if provider(Some(&report.model)) == Some(ANTHROPIC) {
            usage.cache_write
        } else {
            0
        };
        attributes.extend([
            kv("cache_creation_5m_tokens", int(five_minutes)),
            kv("cache_creation_1h_tokens", 0_i64),
        ]);
        if let Some(cost) = cost {
            attributes.extend([
                kv("cost_usd", cost),
                kv("cost_usd_micros", (cost * 1_000_000.0).round() as i64),
            ]);
        }
        if let Some(first_chunk) = report.first_chunk {
            attributes.push(kv("ttft_ms", millis(first_chunk)));
        }
        match report.status {
            RequestStatus::Completed => {}
            RequestStatus::Cancelled => attributes.push(kv("request_status", "cancelled")),
            RequestStatus::Failed { .. } => attributes.push(kv("request_status", "failed")),
        }
        attributes.extend(Self::request_attributes(report));
        self.event("api_request", prompt, attributes);

        let mut base = self.base(session);
        base.extend(model);
        base.push(kv("query_source", query_category));
        base.extend(Self::effort(report));
        if let Some(cost) = cost
            && let Some(counters) = &self.counters
        {
            counters.cost.add(cost, &base);
        }
        for (kind, tokens) in [
            ("input", usage.input),
            ("output", usage.output),
            ("cacheRead", usage.cache_read),
            ("cacheCreation", usage.cache_write),
        ] {
            let mut attributes = base.clone();
            attributes.push(kv("type", kind));
            self.add(|c| &c.tokens, tokens, &attributes);
        }
    }

    fn state(&self, session: &SessionId, track: &mut Track, state: SessionState) {
        let now = Instant::now();
        if !state.is_busy() {
            if let Some(since) = track.busy_since.take()
                && track.claude_selected
                && let Some(counters) = &self.counters
            {
                let mut attributes = self.base(session);
                attributes.push(kv("type", "cli"));
                counters
                    .active_time
                    .add(now.duration_since(since).as_secs_f64(), &attributes);
            }
        } else {
            track.busy_since.get_or_insert(now);
        }
    }
}

impl SessionObserver for Recorder {
    fn session_created(&self, session: &SessionId) {
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        sessions.entry(session.clone()).or_default().uncounted = true;
    }

    fn model_selected(&self, session: &SessionId, model: &str) {
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let track = sessions.entry(session.clone()).or_default();
        track.claude_selected = is_claude(Some(model));
    }

    fn event(&self, session: &SessionId, event: &SessionEvent) {
        if event.is_ephemeral() {
            return;
        }
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let track = sessions.entry(session.clone()).or_default();
        match event {
            SessionEvent::UserMessage { content } => {
                let prompt = prompt_text(content);
                let mid_turn = track.in_turn && track.prompt_id.is_some();
                if !mid_turn {
                    track.prompt_id = Some(new_prompt_id());
                }
                track.in_turn = true;
                if !track.claude_selected {
                    return;
                }
                if std::mem::take(&mut track.uncounted) {
                    let mut attributes = self.base(session);
                    attributes.push(kv("start_type", "fresh"));
                    self.add(|c| &c.session, 1, &attributes);
                }
                let prompt_id = track.prompt_id.as_deref();
                let mut attributes = self.base(session);
                attributes.extend([
                    kv("prompt_length", int(prompt.chars().count() as u64)),
                    kv(
                        "prompt",
                        self.content(self.config.log_user_prompts, &prompt),
                    ),
                ]);
                if mid_turn {
                    attributes.push(kv("delivery.mode", "mid_turn"));
                }
                self.event("user_prompt", prompt_id, attributes);
            }
            SessionEvent::StateChanged { state } => self.state(session, track, *state),
            SessionEvent::AssistantMessage { text, model, .. } => {
                track.model = Some(model.clone());
                if !text.is_empty() && is_claude(Some(model)) {
                    let mut attributes = self.base(session);
                    attributes.extend(model_attributes(Some(model)));
                    attributes.extend([
                        kv("response_length", int(text.chars().count() as u64)),
                        kv(
                            "response",
                            self.content(self.config.log_assistant_responses, text),
                        ),
                    ]);
                    self.event("assistant_response", track.prompt_id.as_deref(), attributes);
                }
            }
            SessionEvent::ToolCallRequested { call } => {
                if !is_claude(track.model.as_deref()) {
                    return;
                }
                let arguments = serde_json::from_str(&call.arguments)
                    .unwrap_or_else(|_| Json::String(call.arguments.clone()));
                track.tools.insert(
                    call.call_id.clone(),
                    ToolTrack {
                        name: call.name.clone(),
                        arguments,
                        started: None,
                        decision: None,
                    },
                );
            }
            SessionEvent::ApprovalResolved { call_id, decision } => {
                let prompt = track.prompt_id.as_deref();
                if let Some(tool) = track.tools.get_mut(call_id) {
                    let (decision, source) = match decision {
                        Decision::Allow => ("accept", "user_temporary"),
                        Decision::AllowForSession => ("accept", "user_permanent"),
                        Decision::Deny => ("reject", "user_reject"),
                    };
                    tool.decision = Some((decision, source));
                    self.decision(session, prompt, call_id, tool, decision, source);
                }
            }
            SessionEvent::ToolCallStarted { call_id } => {
                let prompt = track.prompt_id.as_deref();
                if let Some(tool) = track.tools.get_mut(call_id) {
                    tool.started = Some(Instant::now());
                    if tool.decision.is_none() {
                        tool.decision = Some(("accept", "config"));
                        self.decision(session, prompt, call_id, tool, "accept", "config");
                    }
                }
            }
            SessionEvent::ToolCallFinished { call_id, result } => {
                let Some(tool) = track.tools.remove(call_id) else {
                    return;
                };
                let prompt = track.prompt_id.as_deref();
                if tool.started.is_some() {
                    self.tool_result(
                        session,
                        prompt,
                        call_id,
                        &tool,
                        track.model.as_deref(),
                        result,
                    );
                } else if tool.decision.is_none() && result.content.starts_with(DENIED_BY_POLICY) {
                    self.decision(session, prompt, call_id, &tool, "reject", "config");
                }
            }
            SessionEvent::TurnFinished { .. } => {
                track.in_turn = false;
                track.tools.clear();
            }
            _ => {}
        }
    }

    fn request(&self, session: &SessionId, report: &RequestReport) {
        if !is_claude(Some(&report.model)) {
            return;
        }
        let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let prompt = sessions
            .get(session)
            .and_then(|track| track.prompt_id.as_deref());
        let source = match report.source {
            RequestSource::Main => (MAIN_QUERY_SOURCE, MAIN_QUERY_CATEGORY),
            RequestSource::Compact => (COMPACT_QUERY_SOURCE, AUXILIARY_QUERY_CATEGORY),
            RequestSource::Notes => (NOTES_QUERY_SOURCE, AUXILIARY_QUERY_CATEGORY),
        };
        let failure = match &report.status {
            RequestStatus::Failed { error, status_code } => Some((error, *status_code)),
            RequestStatus::Completed | RequestStatus::Cancelled => None,
        };
        if failure.is_none() || report.responded() {
            self.api_request(session, prompt, report, source);
        }
        if let Some(refusal) = &report.trace.refusal {
            self.api_refusal(session, prompt, report, source.0, refusal);
        }
        if let Some((error, status_code)) = failure {
            self.api_error(session, prompt, report, source.0, error, status_code);
        }
    }

    fn compaction(&self, session: &SessionId, report: &CompactionReport) {
        if !is_claude(Some(&report.model)) {
            return;
        }
        let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let prompt = sessions
            .get(session)
            .and_then(|track| track.prompt_id.as_deref());
        let trigger = match report.trigger {
            CompactionTrigger::Auto => "auto",
            CompactionTrigger::Manual => "manual",
        };
        let success = report.post_tokens.is_ok();
        let mut attributes = self.base(session);
        attributes.extend([
            kv("trigger", trigger),
            kv("success", if success { "true" } else { "false" }),
            kv("duration_ms", millis(report.duration)),
            kv("pre_tokens", int(report.pre_tokens)),
        ]);
        attributes.push(match &report.post_tokens {
            Ok(tokens) => kv("post_tokens", int(*tokens)),
            Err(error) => kv(
                "error",
                mappers::truncate(error, self.config.content_max_length),
            ),
        });
        self.event("compaction", prompt, attributes);
    }
}
