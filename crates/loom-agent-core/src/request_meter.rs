use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt;
use loom_llm::{
    AssistantMessage, CompletionChunk, CompletionRequest, LlmError, LlmProvider, ModelRef,
    RequestTrace, Usage,
};
use loom_proto::SessionId;

use crate::convert;
use crate::observer::{RequestReport, RequestSource, RequestStatus, SessionObserver};

pub(crate) struct RequestReporter {
    pub observer: Arc<dyn SessionObserver>,
    pub session: SessionId,
}

impl RequestReporter {
    pub fn report(&self, report: &RequestReport) {
        self.observer.request(&self.session, report);
    }
}

pub(crate) struct RequestMeter {
    model: String,
    source: RequestSource,
    trace: RequestTrace,
    started: Instant,
    first_chunk: Option<Duration>,
    usage: Option<Usage>,
    output_chars: u64,
    status_code: Option<u16>,
}

impl RequestMeter {
    pub fn new(model: &ModelRef, source: RequestSource, trace: &RequestTrace) -> Self {
        Self {
            model: model.to_string(),
            source,
            trace: trace.clone(),
            started: Instant::now(),
            first_chunk: None,
            usage: None,
            output_chars: 0,
            status_code: None,
        }
    }

    pub fn chunk(&mut self, chunk: &CompletionChunk) {
        if self.first_chunk.is_none() {
            self.first_chunk = Some(self.started.elapsed());
        }
        match chunk {
            CompletionChunk::Usage(usage) => self.usage = Some(*usage),
            CompletionChunk::TextDelta { delta, .. }
            | CompletionChunk::ReasoningDelta { delta, .. }
            | CompletionChunk::ToolCallDelta { delta, .. } => {
                self.output_chars += delta.chars().count() as u64;
            }
            _ => {}
        }
    }

    pub fn note_error(&mut self, error: &LlmError) {
        if let LlmError::Api { status, .. } = error {
            self.status_code = Some(*status);
        }
    }

    pub fn finished(&mut self, result: &loom_llm::Result<AssistantMessage>) -> RequestReport {
        match result {
            Ok(message) => self.completed(&message.usage),
            Err(err) => {
                self.note_error(err);
                self.failed(err.to_string())
            }
        }
    }

    pub fn completed(&self, usage: &Usage) -> RequestReport {
        self.report(RequestStatus::Completed, Some(usage))
    }

    pub fn cancelled(&self) -> RequestReport {
        self.report(RequestStatus::Cancelled, None)
    }

    pub fn failed(&self, error: String) -> RequestReport {
        self.report(
            RequestStatus::Failed {
                error,
                status_code: self.status_code,
            },
            None,
        )
    }

    fn report(&self, status: RequestStatus, usage: Option<&Usage>) -> RequestReport {
        let usage = match usage {
            Some(usage) => convert::usage(usage),
            None => {
                let mut usage = convert::usage(&self.usage.unwrap_or_default());
                usage.output = usage.output.max(self.output_chars.div_ceil(4));
                usage.total = usage.context_tokens();
                usage
            }
        };
        RequestReport {
            model: self.model.clone(),
            source: self.source,
            status,
            usage,
            duration: self.started.elapsed(),
            first_chunk: self.first_chunk,
            trace: self.trace.get(),
        }
    }
}

pub(crate) async fn collect_metered(
    provider: &dyn LlmProvider,
    request: CompletionRequest,
    meter: &mut RequestMeter,
) -> loom_llm::Result<AssistantMessage> {
    let mut stream = provider.stream(request).await?;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        meter.chunk(&chunk);
        if let CompletionChunk::Done(message) = chunk {
            return Ok(message);
        }
    }
    loom_llm::collect(stream).await
}
