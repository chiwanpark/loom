use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::provider::ProviderId;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum InputContent {
    Text { text: String },
    Image { mime_type: String, data: String },
}

impl InputContent {
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text { text: text.into() }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    pub call_id: String,
    pub name: String,
    pub arguments: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_data: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AssistantContent {
    Text {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        provider_data: Option<Value>,
    },
    Reasoning {
        summary: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        provider_data: Option<Value>,
    },
    ToolCall(ToolCall),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    Stop,
    Length,
    ToolUse,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    /// Uncached input tokens.
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub reasoning: u64,
    pub total: u64,
}

impl Usage {
    /// Every prompt token of the request. `input` counts only uncached tokens;
    /// cache reads and writes are reported separately by the providers.
    pub fn prompt_tokens(&self) -> u64 {
        self.input + self.cache_read + self.cache_write
    }

    /// Tokens in the context after the response: the whole prompt plus the output.
    pub fn context_tokens(&self) -> u64 {
        self.prompt_tokens() + self.output
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssistantMessage {
    pub provider: ProviderId,
    pub model: String,
    pub content: Vec<AssistantContent>,
    #[serde(default)]
    pub usage: Usage,
    pub stop_reason: StopReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_id: Option<String>,
}

impl AssistantContent {
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text {
            text: text.into(),
            provider_data: None,
        }
    }
}

impl AssistantMessage {
    pub fn text(&self) -> String {
        self.content
            .iter()
            .filter_map(|c| match c {
                AssistantContent::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    pub fn tool_calls(&self) -> impl Iterator<Item = &ToolCall> {
        self.content.iter().filter_map(|c| match c {
            AssistantContent::ToolCall(call) => Some(call),
            _ => None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "role", rename_all = "snake_case")]
pub enum Message {
    User {
        content: Vec<InputContent>,
    },
    Assistant(AssistantMessage),
    ToolResult {
        call_id: String,
        tool_name: String,
        content: Vec<InputContent>,
        #[serde(default)]
        is_error: bool,
    },
}

impl Message {
    pub fn user_text(text: impl Into<String>) -> Self {
        Self::User {
            content: vec![InputContent::text(text)],
        }
    }
}

/// Ordered from no reasoning to the most.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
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

impl ReasoningEffort {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Minimal => "minimal",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Xhigh => "xhigh",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CompletionRequest {
    pub model: String,
    pub system: Option<String>,
    pub messages: Vec<Message>,
    pub tools: Vec<ToolDefinition>,
    pub reasoning: Option<ReasoningEffort>,
    pub max_output_tokens: Option<u32>,
    pub session_id: Option<String>,
    /// What the provider reported about the model, when known. Providers
    /// use it to pick request settings the model accepts.
    pub capabilities: ModelCapabilities,
    pub trace: RequestTrace,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Refusal {
    pub category: Option<String>,
    pub explained: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TraceData {
    pub attempts: u32,
    pub request_id: Option<String>,
    pub client_request_id: Option<String>,
    pub effort: Option<String>,
    pub refusal: Option<Refusal>,
}

#[derive(Debug, Clone, Default)]
pub struct RequestTrace(Arc<Mutex<TraceData>>);

impl RequestTrace {
    pub fn get(&self) -> TraceData {
        self.lock().clone()
    }

    pub fn update(&self, change: impl FnOnce(&mut TraceData)) {
        change(&mut self.lock());
    }

    pub(crate) fn record_effort(&self, body: &Value) {
        let effort = [
            "/output_config/effort",
            "/reasoning/effort",
            "/reasoning_effort",
        ]
        .iter()
        .find_map(|path| body.pointer(path).and_then(Value::as_str))
        .map(str::to_owned);
        self.update(|data| data.effort = effort);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, TraceData> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl PartialEq for RequestTrace {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.get() == other.get()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum CompletionChunk {
    Start {
        response_id: Option<String>,
    },
    TextStart {
        index: usize,
    },
    TextDelta {
        index: usize,
        delta: String,
    },
    TextEnd {
        index: usize,
        text: String,
    },
    ReasoningStart {
        index: usize,
    },
    ReasoningDelta {
        index: usize,
        delta: String,
    },
    ReasoningEnd {
        index: usize,
        summary: String,
    },
    ToolCallStart {
        index: usize,
        call_id: String,
        name: String,
    },
    ToolCallDelta {
        index: usize,
        delta: String,
    },
    ToolCallEnd {
        index: usize,
        call: ToolCall,
    },
    Usage(Usage),
    Done(AssistantMessage),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelInfo {
    pub id: String,
    pub display_name: String,
    #[serde(default)]
    pub capabilities: ModelCapabilities,
}

impl ModelInfo {
    /// A model the provider says nothing more about.
    pub fn named(id: impl Into<String>) -> Self {
        let id = id.into();
        Self {
            display_name: id.clone(),
            id,
            capabilities: ModelCapabilities::default(),
        }
    }
}

/// What a provider reports about a model. Every field is `None` when the
/// provider does not say.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelCapabilities {
    /// The most input tokens the model takes: its context window.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
    /// The most output tokens one response may have.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u32>,
    /// Whether the model takes adaptive thinking (it decides how much to
    /// think, guided by an effort) rather than a fixed token budget.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub adaptive_thinking: Option<bool>,
    /// Whether the model takes budget-based thinking.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub budget_thinking: Option<bool>,
    /// Whether thinking can be turned off.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking_off: Option<bool>,
    /// The reasoning efforts the model accepts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub efforts: Option<Vec<ReasoningEffort>>,
}

impl ModelCapabilities {
    /// The nearest effort the model accepts: the requested one, else the
    /// closest lower one, else the lowest it has. `None` when the model
    /// does not list its efforts.
    pub fn nearest_effort(&self, wanted: ReasoningEffort) -> Option<ReasoningEffort> {
        let efforts = self.efforts.as_ref().filter(|e| !e.is_empty())?;
        efforts
            .iter()
            .copied()
            .filter(|e| *e <= wanted)
            .max()
            .or_else(|| efforts.iter().copied().min())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn traces_record_the_effort_a_body_sends() {
        let effort = |body: Value| {
            let trace = RequestTrace::default();
            trace.record_effort(&body);
            trace.get().effort
        };
        assert_eq!(
            effort(json!({"output_config": {"effort": "xhigh"}})).as_deref(),
            Some("xhigh")
        );
        assert_eq!(
            effort(json!({"reasoning": {"effort": "low"}})).as_deref(),
            Some("low")
        );
        assert_eq!(
            effort(json!({"reasoning_effort": "high"})).as_deref(),
            Some("high")
        );
        assert_eq!(effort(json!({"thinking": {"type": "enabled"}})), None);
    }
}
