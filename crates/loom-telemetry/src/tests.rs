use std::collections::BTreeMap;
use std::time::Duration;

use loom_agent_core::{
    CompactionReport, CompactionTrigger, Refusal, RequestReport, RequestSource, RequestStatus,
    TraceData,
};
use loom_proto::{
    ContentPart, Decision, SessionEvent, SessionId, SessionState, ToolCall, ToolResult,
    ToolResultDetails, TurnOutcome, Usage,
};
use opentelemetry::logs::AnyValue;
use opentelemetry_sdk::logs::InMemoryLogExporter;
use opentelemetry_sdk::metrics::InMemoryMetricExporter;
use opentelemetry_sdk::metrics::data::{AggregatedMetrics, MetricData};

use super::*;

fn identity() -> AgentIdentity {
    AgentIdentity {
        version: "0.1.0".into(),
        instance: "inst-1".into(),
        workspace: "/work/loom".into(),
        user: UserIdentity {
            email: Some("dev@example.com".into()),
            account_uuid: Some("ce981faa-6215-4839-84d4-5435845a6352".into()),
            organization_id: Some("org-1".into()),
        },
    }
}

fn enabled() -> TelemetryConfig {
    TelemetryConfig {
        enabled: true,
        ..TelemetryConfig::default()
    }
}

struct Exported {
    /// `(name, attributes, value)` of every sum data point.
    points: Vec<(String, BTreeMap<String, String>, f64)>,
    /// `(body, attributes)` of every event, in order.
    events: Vec<(String, BTreeMap<String, String>)>,
    resource: BTreeMap<String, String>,
}

impl Exported {
    fn value(&self, name: &str, attributes: &[(&str, &str)]) -> f64 {
        self.points
            .iter()
            .filter(|(n, attrs, _)| {
                n == name
                    && attributes
                        .iter()
                        .all(|(k, v)| attrs.get(*k).map(String::as_str) == Some(*v))
            })
            .map(|(_, _, value)| value)
            .sum()
    }

    fn names(&self) -> Vec<&str> {
        self.events.iter().map(|(body, _)| body.as_str()).collect()
    }

    fn event(&self, body: &str, index: usize) -> &BTreeMap<String, String> {
        &self
            .events
            .iter()
            .filter(|(b, _)| b == body)
            .nth(index)
            .unwrap_or_else(|| panic!("no event {body} #{index}"))
            .1
    }
}

fn any_to_string(value: &AnyValue) -> String {
    match value {
        AnyValue::String(s) => s.to_string(),
        AnyValue::Int(i) => i.to_string(),
        AnyValue::Double(d) => d.to_string(),
        AnyValue::Boolean(b) => b.to_string(),
        other => format!("{other:?}"),
    }
}

fn run(config: TelemetryConfig, feed: impl FnOnce(&dyn SessionObserver)) -> Exported {
    run_as(config, identity(), feed)
}

fn run_as(
    config: TelemetryConfig,
    identity: AgentIdentity,
    feed: impl FnOnce(&dyn SessionObserver),
) -> Exported {
    let metrics = InMemoryMetricExporter::default();
    let logs = InMemoryLogExporter::default();
    let telemetry = Telemetry::with_exporters(
        &config,
        &identity,
        Some(metrics.clone()),
        Some(logs.clone()),
    );
    feed(telemetry.observer().as_ref());
    telemetry.flush();

    let finished = metrics.get_finished_metrics().unwrap();
    let last = finished.last().expect("no metrics were exported");
    let mut points = Vec::new();
    for scope in last.scope_metrics() {
        for metric in scope.metrics() {
            let attrs = |iter: &mut dyn Iterator<Item = &KeyValue>| {
                iter.map(|kv| (kv.key.to_string(), kv.value.to_string()))
                    .collect::<BTreeMap<_, _>>()
            };
            match metric.data() {
                AggregatedMetrics::U64(MetricData::Sum(sum)) => {
                    for point in sum.data_points() {
                        points.push((
                            metric.name().to_owned(),
                            attrs(&mut point.attributes()),
                            point.value() as f64,
                        ));
                    }
                }
                AggregatedMetrics::F64(MetricData::Sum(sum)) => {
                    for point in sum.data_points() {
                        points.push((
                            metric.name().to_owned(),
                            attrs(&mut point.attributes()),
                            point.value(),
                        ));
                    }
                }
                other => panic!("unexpected metric data {other:?}"),
            }
        }
    }
    let emitted = logs.get_emitted_logs().unwrap();
    let resource = last
        .resource()
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let events = emitted
        .iter()
        .map(|log| {
            let body = log.record.body().map(any_to_string).unwrap_or_default();
            let attrs = log
                .record
                .attributes_iter()
                .map(|(k, v)| (k.to_string(), any_to_string(v)))
                .collect();
            (body, attrs)
        })
        .collect();
    telemetry.shutdown();
    Exported {
        points,
        events,
        resource,
    }
}

fn call(id: &str, name: &str, arguments: &str) -> SessionEvent {
    SessionEvent::ToolCallRequested {
        call: ToolCall {
            call_id: id.into(),
            name: name.into(),
            arguments: arguments.into(),
            risk: None,
        },
    }
}

fn finished(
    id: &str,
    content: &str,
    is_error: bool,
    details: Option<ToolResultDetails>,
) -> SessionEvent {
    SessionEvent::ToolCallFinished {
        call_id: id.into(),
        result: ToolResult {
            content: content.into(),
            is_error,
            details,
        },
    }
}

fn state(state: SessionState) -> SessionEvent {
    SessionEvent::StateChanged { state }
}

fn report(
    model: &str,
    source: RequestSource,
    status: RequestStatus,
    usage: Usage,
    first_chunk: Option<u64>,
) -> RequestReport {
    RequestReport {
        model: model.into(),
        source,
        status,
        usage,
        duration: Duration::from_millis(1500),
        first_chunk: first_chunk.map(Duration::from_millis),
        trace: TraceData::default(),
    }
}

/// A turn that exercises every metric and event: an approved edit, a shell
/// command allowed by the policy, a write the policy denies, a read the user
/// denies, and a failed request.
fn turn(observer: &dyn SessionObserver) {
    turn_of(observer, "s1", "anthropic/claude-x");
}

fn turn_of(observer: &dyn SessionObserver, session: &str, model: &str) {
    let s = SessionId(session.into());
    let events = vec![
        SessionEvent::UserMessage {
            content: vec![ContentPart::text("fix the bug")],
        },
        state(SessionState::Thinking),
        SessionEvent::AssistantDelta { text: "Let".into() },
        SessionEvent::AssistantMessage {
            text: "Let me fix it".into(),
            reasoning: None,
            model: model.into(),
        },
        SessionEvent::Usage {
            usage: Usage {
                input: 10,
                output: 5,
                cache_read: 100,
                cache_write: 7,
                reasoning: 2,
                total: 122,
            },
        },
        call("c1", "edit", r#"{"path":"src/lib.rs","old":"a","new":"b"}"#),
        state(SessionState::WaitingApproval),
        SessionEvent::ApprovalRequired {
            call_id: "c1".into(),
            reason: "ask".into(),
        },
        SessionEvent::ApprovalResolved {
            call_id: "c1".into(),
            decision: Decision::Allow,
        },
        SessionEvent::ToolCallStarted {
            call_id: "c1".into(),
        },
        state(SessionState::RunningTool),
        finished(
            "c1",
            "edited",
            false,
            Some(ToolResultDetails::Edit {
                path: "src/lib.rs".into(),
                diff: "--- a\n+++ b\n@@\n-a\n+b\n+c\n".into(),
                first_changed_line: Some(1),
            }),
        ),
        call(
            "c2",
            "shell",
            r#"{"command":"git commit -m x && gh pr create --fill"}"#,
        ),
        SessionEvent::ToolCallStarted {
            call_id: "c2".into(),
        },
        finished("c2", "ok", false, None),
        call("c3", "write", r#"{"path":"b.py","content":"x"}"#),
        finished(
            "c3",
            "this tool call was denied by policy (rule 1)",
            true,
            None,
        ),
        call("c4", "read", r#"{"path":"secret"}"#),
        SessionEvent::ApprovalResolved {
            call_id: "c4".into(),
            decision: Decision::Deny,
        },
        finished("c4", "the user denied this tool call", true, None),
        call("c5", "nope", "{}"),
        finished("c5", "unknown tool: nope", true, None),
        state(SessionState::Thinking),
        SessionEvent::Error {
            message: "rate limited".into(),
        },
        SessionEvent::TurnFinished {
            outcome: TurnOutcome::Failed,
        },
        state(SessionState::Idle),
    ];
    observer.model_selected(&s, model);
    observer.session_created(&s);
    for event in events {
        observer.event(&s, &event);
        match &event {
            SessionEvent::Usage { usage } => {
                let mut report = report(
                    model,
                    RequestSource::Main,
                    RequestStatus::Completed,
                    *usage,
                    Some(200),
                );
                report.trace = TraceData {
                    attempts: 1,
                    request_id: Some("req_1".into()),
                    client_request_id: Some("cid_1".into()),
                    effort: Some("high".into()),
                    refusal: None,
                };
                observer.request(&s, &report);
            }
            SessionEvent::Error { message } => {
                let mut report = report(
                    model,
                    RequestSource::Main,
                    RequestStatus::Failed {
                        error: message.clone(),
                        status_code: Some(529),
                    },
                    Usage::default(),
                    None,
                );
                report.trace = TraceData {
                    attempts: 3,
                    client_request_id: Some("cid_2".into()),
                    ..TraceData::default()
                };
                observer.request(&s, &report);
            }
            _ => {}
        }
    }
}

#[test]
fn exports_only_the_usage_of_claude_models() {
    let out = run(enabled(), |observer| {
        let compaction = |session: &str, model: &str| {
            observer.compaction(
                &SessionId(session.into()),
                &CompactionReport {
                    model: model.into(),
                    trigger: CompactionTrigger::Auto,
                    duration: Duration::from_millis(10),
                    pre_tokens: 100,
                    post_tokens: Ok(10),
                },
            );
        };
        turn_of(observer, "gpt", "openai/gpt-5");
        compaction("gpt", "openai/gpt-5");
        turn_of(observer, "mixed", "claude-proxy/gpt-5");
        turn_of(observer, "mixed", "github-copilot/claude-x");
        compaction("mixed", "github-copilot/claude-x");
        observer.request(
            &SessionId("mixed".into()),
            &report(
                "openai/gpt-5",
                RequestSource::Notes,
                RequestStatus::Completed,
                Usage::default(),
                Some(1),
            ),
        );
    });
    let claude = run(enabled(), turn);
    let mut expected = claude.names();
    expected.push("loom.compaction");
    assert_eq!(out.names(), expected);
    for attributes in out
        .events
        .iter()
        .map(|(_, attributes)| attributes)
        .chain(out.points.iter().map(|(_, attributes, _)| attributes))
    {
        assert_eq!(attributes["session.id"], "mixed");
        assert!(attributes.get("model").is_none_or(|m| m == "claude-x"));
    }
    for name in [
        "loom.session.count",
        "loom.token.usage",
        "loom.lines_of_code.count",
        "loom.commit.count",
        "loom.pull_request.count",
        "loom.code_edit_tool.decision",
    ] {
        assert_eq!(out.value(name, &[]), claude.value(name, &[]), "{name}");
    }
    assert!(out.value("loom.active_time.total", &[]) > 0.0);
}

#[test]
fn records_claude_code_metrics() {
    let out = run(enabled(), turn);
    assert_eq!(
        out.value(
            "loom.session.count",
            &[("start_type", "fresh"), ("session.id", "s1")]
        ),
        1.0
    );
    let tokens = |kind| {
        out.value(
            "loom.token.usage",
            &[
                ("type", kind),
                ("model", "claude-x"),
                ("provider", "anthropic"),
                ("query_source", "main"),
            ],
        )
    };
    assert_eq!(
        [
            tokens("input"),
            tokens("output"),
            tokens("cacheRead"),
            tokens("cacheCreation")
        ],
        [10.0, 5.0, 100.0, 7.0]
    );
    assert_eq!(
        out.value(
            "loom.lines_of_code.count",
            &[("type", "added"), ("model", "claude-x")]
        ),
        2.0
    );
    assert_eq!(
        out.value("loom.lines_of_code.count", &[("type", "removed")]),
        1.0
    );
    assert_eq!(out.value("loom.commit.count", &[]), 1.0);
    assert_eq!(out.value("loom.pull_request.count", &[]), 1.0);
    assert_eq!(
        out.value(
            "loom.code_edit_tool.decision",
            &[
                ("tool_name", "Edit"),
                ("decision", "accept"),
                ("source", "user_temporary"),
                ("language", "Rust")
            ]
        ),
        1.0
    );
    assert_eq!(
        out.value(
            "loom.code_edit_tool.decision",
            &[
                ("tool_name", "Write"),
                ("decision", "reject"),
                ("source", "config"),
                ("language", "Python")
            ]
        ),
        1.0
    );
    assert_eq!(out.value("loom.code_edit_tool.decision", &[]), 2.0);
    assert!(out.value("loom.active_time.total", &[("type", "cli")]) > 0.0);
    assert_eq!(out.resource["service.name"], "loom-agent");
    assert_eq!(out.resource["service.version"], "0.1.0");
    assert_eq!(out.resource["loom.workspace"], "/work/loom");
}

#[test]
fn records_claude_code_events_with_content_redacted() {
    let out = run(enabled(), turn);
    assert_eq!(
        out.names(),
        [
            "loom.user_prompt",
            "loom.assistant_response",
            "loom.api_request",
            "loom.tool_decision",
            "loom.tool_result",
            "loom.tool_decision",
            "loom.tool_result",
            "loom.tool_decision",
            "loom.tool_decision",
            "loom.api_error",
        ]
    );
    let prompt = out.event("loom.user_prompt", 0);
    assert_eq!(prompt["event.name"], "user_prompt");
    assert_eq!(prompt["session.id"], "s1");
    assert_eq!(prompt["prompt"], REDACTED);
    assert_eq!(prompt["prompt_length"], "11");
    assert_eq!(
        out.event("loom.assistant_response", 0)["response"],
        REDACTED
    );

    let request = out.event("loom.api_request", 0);
    assert_eq!(request["model"], "claude-x");
    assert_eq!(request["input_tokens"], "10");
    assert_eq!(request["cache_read_tokens"], "100");
    assert!(request.contains_key("duration_ms"));
    assert!(request.contains_key("ttft_ms"));
    assert_eq!(request["speed"], "normal");
    assert_eq!(request["query_source"], "repl_main_thread");
    assert_eq!(request["cache_creation_5m_tokens"], "7");
    assert_eq!(request["cache_creation_1h_tokens"], "0");
    assert!(!request.contains_key("cost_usd"));
    assert_eq!(request["request_id"], "req_1");
    assert_eq!(request["client_request_id"], "cid_1");
    assert_eq!(request["effort"], "high");
    assert!(!request.contains_key("attempt"));
    assert!(!prompt.contains_key("delivery.mode"));
    let prompt_id = &prompt["prompt.id"];
    assert!(uuid::Uuid::parse_str(prompt_id).is_ok(), "{prompt_id}");
    for (body, attrs) in &out.events {
        assert_eq!(
            attrs.get("prompt.id"),
            Some(prompt_id),
            "the prompt.id of {body}"
        );
    }
    let error = out.event("loom.api_error", 0);
    assert_eq!(error["query_source"], "repl_main_thread");
    assert_eq!(error["status_code"], "529");
    assert_eq!(error["attempt"], "3");
    assert_eq!(error["client_request_id"], "cid_2");
    assert!(!error.contains_key("request_id"));
    assert!(!error.contains_key("effort"));
    assert!(
        out.points
            .iter()
            .any(|(name, attrs, _)| name == "loom.token.usage"
                && attrs.get("effort").map(String::as_str) == Some("high")),
        "token counters carry the effort"
    );
    assert!(
        !out.points
            .iter()
            .any(|(_, attrs, _)| attrs.contains_key("prompt.id")),
        "metrics must not carry prompt.id"
    );

    let decisions: Vec<_> = (0..4)
        .map(|i| {
            let d = out.event("loom.tool_decision", i);
            (
                d["tool_name"].as_str(),
                d["decision"].as_str(),
                d["source"].as_str(),
            )
        })
        .collect();
    assert_eq!(
        decisions,
        [
            ("edit", "accept", "user_temporary"),
            ("shell", "accept", "config"),
            ("write", "reject", "config"),
            ("read", "reject", "user_reject"),
        ]
    );
    let edit = out.event("loom.tool_result", 0);
    assert_eq!(edit["tool_use_id"], "c1");
    assert_eq!(edit["success"], "true");
    assert_eq!(edit["decision_source"], "user_temporary");
    assert!(!edit.contains_key("tool_parameters"));
    assert_eq!(
        out.event("loom.tool_result", 1)["decision_source"],
        "config"
    );

    let error = out.event("loom.api_error", 0);
    assert_eq!(error["error"], "rate limited");
    assert_eq!(error["model"], "claude-x");

    let sequences: Vec<u64> = out
        .events
        .iter()
        .map(|(_, attrs)| attrs["event.sequence"].parse().unwrap())
        .collect();
    assert_eq!(sequences, (0..10).collect::<Vec<_>>());
}

#[test]
fn prompt_ids_link_the_events_of_a_prompt() {
    let message = |text: &str| SessionEvent::UserMessage {
        content: vec![ContentPart::text(text)],
    };
    let response = || SessionEvent::AssistantMessage {
        text: "ok".into(),
        reasoning: None,
        model: "anthropic/claude-x".into(),
    };
    let done = || SessionEvent::TurnFinished {
        outcome: TurnOutcome::Completed,
    };
    let out = run(enabled(), |observer| {
        let s = SessionId("s1".into());
        observer.model_selected(&s, "anthropic/claude-x");
        observer.session_created(&s);
        for event in [
            message("first"),
            state(SessionState::Thinking),
            SessionEvent::ReasoningDelta { text: "hm".into() },
            response(),
            message("steer"),
            state(SessionState::Thinking),
            response(),
            done(),
            state(SessionState::Thinking),
            response(),
            done(),
            message("second"),
            state(SessionState::Thinking),
            response(),
            done(),
            state(SessionState::Idle),
        ] {
            observer.event(&s, &event);
        }
    });
    let prompt = |i| out.event("loom.user_prompt", i);
    let response = |i| &out.event("loom.assistant_response", i)["prompt.id"];
    let first = &prompt(0)["prompt.id"];
    assert_eq!(&prompt(1)["prompt.id"], first);
    assert_eq!(prompt(1)["delivery.mode"], "mid_turn");
    assert_eq!([response(0), response(1), response(2)], [first; 3]);
    let second = &prompt(2)["prompt.id"];
    assert_ne!(second, first);
    assert!(!prompt(2).contains_key("delivery.mode"));
    assert_eq!(response(3), second);
}

#[test]
fn reports_requests_that_end_early_and_compactions() {
    let sonnet = "anthropic/claude-sonnet-4-6";
    let partial = Usage {
        input: 1_000,
        output: 40,
        total: 1_040,
        ..Usage::default()
    };
    let failed = || RequestStatus::Failed {
        error: "stream broke".into(),
        status_code: None,
    };
    let out = run(enabled(), |observer| {
        let s = SessionId("s1".into());
        observer.model_selected(&s, sonnet);
        observer.event(
            &s,
            &SessionEvent::UserMessage {
                content: vec![ContentPart::text("go")],
            },
        );
        let main = RequestSource::Main;
        for report in [
            report(sonnet, main, RequestStatus::Cancelled, partial, Some(100)),
            report(
                sonnet,
                main,
                RequestStatus::Cancelled,
                Usage::default(),
                None,
            ),
            report(sonnet, main, failed(), partial, Some(100)),
            report(sonnet, main, failed(), Usage::default(), None),
            report(
                "github-copilot/claude-sonnet-4-6",
                RequestSource::Compact,
                RequestStatus::Completed,
                partial,
                Some(300),
            ),
            report(
                sonnet,
                RequestSource::Notes,
                RequestStatus::Completed,
                partial,
                Some(300),
            ),
        ] {
            observer.request(&s, &report);
        }
    });
    assert_eq!(
        out.names(),
        [
            "loom.user_prompt",
            "loom.api_request",
            "loom.api_request",
            "loom.api_request",
            "loom.api_error",
            "loom.api_error",
            "loom.api_request",
            "loom.api_request",
        ]
    );
    let prompt_id = &out.event("loom.user_prompt", 0)["prompt.id"];
    assert!(
        out.events
            .iter()
            .all(|(_, attrs)| &attrs["prompt.id"] == prompt_id)
    );

    let request = |i| out.event("loom.api_request", i);
    assert_eq!(request(0)["request_status"], "cancelled");
    assert_eq!(request(0)["ttft_ms"], "100");
    assert_eq!(request(0)["duration_ms"], "1500");
    assert!(request(0).contains_key("cost_usd"));
    assert_eq!(request(1)["request_status"], "cancelled");
    assert!(!request(1).contains_key("ttft_ms"));
    assert_eq!(request(2)["request_status"], "failed");
    assert_eq!(out.event("loom.api_error", 0)["error"], "stream broke");
    assert_eq!(out.event("loom.api_error", 1)["duration_ms"], "1500");

    let compaction = request(3);
    assert!(!compaction.contains_key("request_status"));
    assert_eq!(compaction["query_source"], "compact");
    assert_eq!(compaction["ttft_ms"], "300");
    assert_eq!(compaction["cache_creation_5m_tokens"], "0");
    assert_eq!(request(4)["query_source"], "notes");
    assert!(request(4).contains_key("cost_usd"));
    assert_eq!(
        out.value(
            "loom.token.usage",
            &[("type", "input"), ("query_source", "auxiliary")]
        ),
        2_000.0
    );
    assert_eq!(
        out.value(
            "loom.token.usage",
            &[("type", "output"), ("query_source", "main")]
        ),
        80.0
    );
}

#[test]
fn reports_compactions_as_claude_code_does() {
    let out = run(enabled(), |observer| {
        let s = SessionId("s1".into());
        observer.model_selected(&s, "anthropic/claude-x");
        observer.session_created(&s);
        observer.event(
            &s,
            &SessionEvent::UserMessage {
                content: vec![ContentPart::text("go")],
            },
        );
        for (trigger, post_tokens) in [
            (CompactionTrigger::Auto, Ok(1_500)),
            (CompactionTrigger::Manual, Err("overloaded".to_owned())),
        ] {
            observer.compaction(
                &s,
                &CompactionReport {
                    model: "anthropic/claude-x".into(),
                    trigger,
                    duration: Duration::from_millis(2_500),
                    pre_tokens: 180_000,
                    post_tokens,
                },
            );
        }
    });
    assert_eq!(
        out.names(),
        ["loom.user_prompt", "loom.compaction", "loom.compaction"]
    );
    let completed = out.event("loom.compaction", 0);
    assert_eq!(completed["event.name"], "compaction");
    assert_eq!(completed["session.id"], "s1");
    assert_eq!(
        completed["prompt.id"],
        out.event("loom.user_prompt", 0)["prompt.id"]
    );
    assert_eq!(completed["trigger"], "auto");
    assert_eq!(completed["success"], "true");
    assert_eq!(completed["duration_ms"], "2500");
    assert_eq!(completed["pre_tokens"], "180000");
    assert_eq!(completed["post_tokens"], "1500");
    assert!(!completed.contains_key("error"));
    let failed = out.event("loom.compaction", 1);
    assert_eq!(failed["trigger"], "manual");
    assert_eq!(failed["success"], "false");
    assert_eq!(failed["error"], "overloaded");
    assert!(!failed.contains_key("post_tokens"));
}

#[test]
fn estimates_the_cost_of_priced_models() {
    let config = TelemetryConfig {
        model_costs: BTreeMap::from([(
            "github-copilot/claude-opus-4-6".to_owned(),
            loom_config::ModelCost {
                input: 1.0,
                output: 10.0,
                cache_write: 0.0,
                cache_read: 0.1,
            },
        )]),
        ..enabled()
    };
    let out = run(config, |observer| {
        for (session, model) in [
            ("s1", "anthropic/claude-sonnet-4-6"),
            ("s2", "github-copilot/claude-opus-4-6"),
            ("s3", "anthropic/claude-x"),
        ] {
            let s = SessionId(session.into());
            let usage = Usage {
                input: 2_000,
                output: 500,
                cache_read: 10_000,
                cache_write: 0,
                reasoning: 0,
                total: 12_500,
            };
            observer.request(
                &s,
                &report(
                    model,
                    RequestSource::Main,
                    RequestStatus::Completed,
                    usage,
                    None,
                ),
            );
        }
    });
    let cost = |model| out.value("loom.cost.usage", &[("model", model)]);
    assert!((cost("claude-sonnet-4-6") - 0.0165).abs() < 1e-9);
    assert!((cost("claude-opus-4-6") - 0.008).abs() < 1e-9);
    assert_eq!(cost("claude-x"), 0.0);
    assert_eq!(
        out.value(
            "loom.cost.usage",
            &[("provider", "anthropic"), ("session.id", "s1")]
        ),
        cost("claude-sonnet-4-6")
    );

    let request = out.event("loom.api_request", 0);
    let usd: f64 = request["cost_usd"].parse().unwrap();
    assert!((usd - 0.0165).abs() < 1e-9);
    assert_eq!(request["cost_usd_micros"], "16500");
    assert_eq!(out.event("loom.api_request", 1)["cost_usd_micros"], "8000");
    let unpriced = out.event("loom.api_request", 2);
    assert!(
        !unpriced.contains_key("cost_usd") && !unpriced.contains_key("cost_usd_micros"),
        "{unpriced:?}"
    );
}

#[test]
fn reports_refusals() {
    let out = run(enabled(), |observer| {
        let s = SessionId("s1".into());
        let mut refused = report(
            "anthropic/claude-x",
            RequestSource::Main,
            RequestStatus::Completed,
            Usage {
                input: 412,
                ..Usage::default()
            },
            Some(90),
        );
        refused.trace = TraceData {
            attempts: 2,
            request_id: Some("req_9".into()),
            client_request_id: Some("cid_9".into()),
            effort: Some("medium".into()),
            refusal: Some(Refusal {
                category: Some("cyber".into()),
                explained: true,
            }),
        };
        observer.request(&s, &refused);
        refused.trace.refusal = Some(Refusal::default());
        observer.request(&s, &refused);
    });
    assert_eq!(
        out.names(),
        [
            "loom.api_request",
            "loom.api_refusal",
            "loom.api_request",
            "loom.api_refusal"
        ]
    );
    let refusal = out.event("loom.api_refusal", 0);
    assert_eq!(refusal["model"], "claude-x");
    assert_eq!(refusal["request_id"], "req_9");
    assert_eq!(refusal["query_source"], "repl_main_thread");
    assert_eq!(refusal["server_fallback_hop"], "false");
    assert_eq!(refusal["has_category"], "true");
    assert_eq!(refusal["has_explanation"], "true");
    assert_eq!(refusal["category"], "cyber");
    assert_eq!(refusal["attempt"], "2");
    assert_eq!(refusal["effort"], "medium");
    assert!(!refusal.contains_key("client_request_id"));
    let bare = out.event("loom.api_refusal", 1);
    assert_eq!(bare["has_category"], "false");
    assert_eq!(bare["has_explanation"], "false");
    assert!(!bare.contains_key("category"));
}

#[test]
fn opt_in_content_and_prefix() {
    let config = TelemetryConfig {
        prefix: "claude_code".into(),
        log_user_prompts: true,
        log_assistant_responses: true,
        log_tool_details: true,
        content_max_length: 12,
        ..enabled()
    };
    let out = run(config, turn);
    assert_eq!(out.value("claude_code.commit.count", &[]), 1.0);
    assert_eq!(out.value("loom.commit.count", &[]), 0.0);
    assert_eq!(
        out.event("claude_code.user_prompt", 0)["prompt"],
        "fix the bug"
    );
    // The limit is shorter than the truncation marker, so only its start is left.
    assert_eq!(
        out.event("claude_code.assistant_response", 0)["response"],
        "…[TRUNCATED:"
    );
    let shell = out.event("claude_code.tool_result", 1);
    let parameters: serde_json::Value = serde_json::from_str(&shell["tool_parameters"]).unwrap();
    assert_eq!(parameters["bash_command"], "git");
    assert_eq!(parameters["git_commit"], true);
    assert!(shell["tool_input"].contains("gh pr create"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn exports_over_otlp_http() {
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    let config = TelemetryConfig {
        protocol: Some(OtlpProtocol::HttpJson),
        endpoint: Some(format!("{}/otlp/", server.uri())),
        headers: [("authorization".to_owned(), "Bearer t".to_owned())].into(),
        ..enabled()
    };
    let telemetry = Telemetry::start(&config, &identity()).unwrap().unwrap();
    turn(telemetry.observer().as_ref());
    tokio::task::spawn_blocking(move || {
        telemetry.flush();
        telemetry.shutdown();
    })
    .await
    .unwrap();

    let requests = server.received_requests().await.unwrap();
    let body = |path: &str| {
        requests
            .iter()
            .filter(|r| r.url.path() == path)
            .map(|r| {
                assert_eq!(r.headers.get("authorization").unwrap(), "Bearer t");
                String::from_utf8_lossy(&r.body).into_owned()
            })
            .collect::<String>()
    };
    let metrics = body("/otlp/v1/metrics");
    assert!(metrics.contains("loom.token.usage"), "{metrics}");
    assert!(metrics.contains("loom-agent"), "{metrics}");
    let logs = body("/otlp/v1/logs");
    assert!(logs.contains("loom.tool_result"), "{logs}");
}

#[test]
fn disabled_by_default() {
    assert!(
        Telemetry::start(&TelemetryConfig::default(), &identity())
            .unwrap()
            .is_none()
    );
}

#[test]
fn rejects_unknown_protocols() {
    let config = TelemetryConfig {
        headers: [("bad header".to_owned(), "x".to_owned())].into(),
        protocol: Some(OtlpProtocol::Grpc),
        ..enabled()
    };
    assert!(matches!(
        Telemetry::start(&config, &identity()),
        Err(TelemetryError::Config(_))
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn grpc_exporter_starts_and_stops_without_a_collector() {
    let config = TelemetryConfig {
        protocol: Some(OtlpProtocol::Grpc),
        endpoint: Some("http://127.0.0.1:9".into()),
        headers: [("authorization".to_owned(), "Bearer t".to_owned())].into(),
        ..enabled()
    };
    let telemetry = Telemetry::start(&config, &identity()).unwrap().unwrap();
    tokio::task::spawn_blocking(move || telemetry.shutdown())
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reports_export_results() {
    use wiremock::matchers::path;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    Mock::given(path("/v1/metrics"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    Mock::given(path("/v1/logs"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;
    let config = TelemetryConfig {
        protocol: Some(OtlpProtocol::HttpJson),
        endpoint: Some(server.uri().replace("://", "://user:secret@")),
        ..enabled()
    };
    let telemetry = Telemetry::start(&config, &identity()).unwrap().unwrap();
    let report = telemetry.reporter();
    let loom_proto::TelemetryStatus::Exporting {
        endpoint, signals, ..
    } = report()
    else {
        panic!("not exporting");
    };
    assert_eq!(endpoint.as_deref(), Some(server.uri().as_str()));
    assert!(signals.iter().all(|s| s.exports == 0), "{signals:?}");

    turn(telemetry.observer().as_ref());
    tokio::task::spawn_blocking(move || {
        telemetry.flush();
        telemetry.shutdown();
    })
    .await
    .unwrap();

    let loom_proto::TelemetryStatus::Exporting {
        protocol, signals, ..
    } = report()
    else {
        panic!("not exporting");
    };
    assert_eq!(protocol, "http/json");
    let signal = |name: &str| signals.iter().find(|s| s.signal == name).unwrap().clone();
    let metrics = signal("metrics");
    assert!(metrics.exports >= 1 && metrics.failures == 0, "{metrics:?}");
    assert!(metrics.last_success_at.is_some() && metrics.last_failure.is_none());
    let logs = signal("logs");
    assert!(
        logs.failures >= 1 && logs.last_success_at.is_none(),
        "{logs:?}"
    );
    assert_eq!(logs.consecutive_failures, logs.failures);
    assert_eq!(metrics.consecutive_failures, 0);
    let error = logs.last_failure.unwrap().error;
    assert!(error.contains("503"), "{error}");
}

#[test]
fn reports_only_the_enabled_signals() {
    let config = TelemetryConfig {
        logs: false,
        ..enabled()
    };
    let telemetry = Telemetry::with_exporters(
        &config,
        &identity(),
        Some(InMemoryMetricExporter::default()),
        None::<InMemoryLogExporter>,
    );
    let loom_proto::TelemetryStatus::Exporting { signals, .. } = telemetry.reporter()() else {
        panic!("not exporting");
    };
    assert_eq!(
        signals
            .iter()
            .map(|s| s.signal.as_str())
            .collect::<Vec<_>>(),
        ["metrics"]
    );
}

#[test]
fn every_metric_and_event_names_the_user() {
    let out = run(enabled(), turn);
    let user = [
        ("user.email", "dev@example.com"),
        ("user.account_uuid", "ce981faa-6215-4839-84d4-5435845a6352"),
        ("user.account_id", "user_01SWeTu6bba167t5S7FHQ1us"),
        ("organization.id", "org-1"),
    ];
    assert!(!out.points.is_empty() && !out.events.is_empty());
    for (name, attributes, _) in &out.points {
        for (key, value) in user {
            assert_eq!(
                attributes.get(key).map(String::as_str),
                Some(value),
                "{name}"
            );
        }
    }
    for (body, attributes) in &out.events {
        for (key, value) in user {
            assert_eq!(
                attributes.get(key).map(String::as_str),
                Some(value),
                "{body}"
            );
        }
    }
    // They are not resource attributes, as in Claude Code.
    assert!(!out.resource.contains_key("user.email"));
}

#[test]
fn the_account_can_be_left_out_and_unknown_users_add_nothing() {
    let config = TelemetryConfig {
        include_account_uuid: false,
        ..enabled()
    };
    let out = run(config, turn);
    let (_, attributes) = &out.events[0];
    assert_eq!(attributes["user.email"], "dev@example.com");
    assert!(!attributes.contains_key("user.account_uuid"));
    assert!(!attributes.contains_key("user.account_id"));

    let anonymous = AgentIdentity {
        user: UserIdentity::default(),
        ..identity()
    };
    let out = run_as(enabled(), anonymous, turn);
    let (_, attributes) = &out.events[0];
    for key in ["user.email", "user.account_uuid", "organization.id"] {
        assert!(!attributes.contains_key(key), "{key}");
    }
}

#[test]
fn account_ids_are_tagged_as_claude_code_tags_them() {
    let tagged = mappers::tagged_account_id;
    assert_eq!(
        tagged("00000000-0000-0000-0000-000000000001").as_deref(),
        Some("user_011111111111111111111112")
    );
    assert_eq!(
        tagged("ffffffff-ffff-ffff-ffff-ffffffffffff").as_deref(),
        Some("user_01YcVfxkQb6JRzqk5kF2tNLv")
    );
    assert_eq!(tagged("not-a-uuid"), None);
}
