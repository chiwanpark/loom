//! Hooks that see every session event as it happens, for exporters such as
//! OpenTelemetry.

use std::sync::Arc;
use std::time::Duration;

use loom_llm::TraceData;
use loom_proto::{SessionEvent, SessionId, Usage};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestSource {
    Main,
    Compact,
    Notes,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequestStatus {
    Completed,
    Cancelled,
    Failed {
        error: String,
        status_code: Option<u16>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct RequestReport {
    pub model: String,
    pub source: RequestSource,
    pub status: RequestStatus,
    pub usage: Usage,
    pub duration: Duration,
    pub first_chunk: Option<Duration>,
    pub trace: TraceData,
}

impl RequestReport {
    pub fn responded(&self) -> bool {
        self.first_chunk.is_some()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompactionTrigger {
    Auto,
    Manual,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactionReport {
    pub model: String,
    pub trigger: CompactionTrigger,
    pub duration: Duration,
    pub pre_tokens: u64,
    pub post_tokens: Result<u64, String>,
}

/// Receives the events of every session of an agent.
///
/// The methods run synchronously on the thread that produced the event, after
/// the event is recorded and with no session lock held, so they must be quick
/// and must not block.
pub trait SessionObserver: Send + Sync {
    /// A client created a new session. Sessions restored when the agent starts
    /// are not reported.
    fn session_created(&self, _session: &SessionId) {}

    /// An event of a live session, in order. Events replayed from storage are
    /// not reported.
    fn event(&self, session: &SessionId, event: &SessionEvent);

    fn model_selected(&self, _session: &SessionId, _model: &str) {}

    fn request(&self, _session: &SessionId, _report: &RequestReport) {}

    fn compaction(&self, _session: &SessionId, _report: &CompactionReport) {}

    fn seen(&self, _session: &SessionId) {}
}

/// Several observers that see the same events, in order.
pub struct Observers(pub Vec<Arc<dyn SessionObserver>>);

impl SessionObserver for Observers {
    fn session_created(&self, session: &SessionId) {
        for observer in &self.0 {
            observer.session_created(session);
        }
    }

    fn event(&self, session: &SessionId, event: &SessionEvent) {
        for observer in &self.0 {
            observer.event(session, event);
        }
    }

    fn model_selected(&self, session: &SessionId, model: &str) {
        for observer in &self.0 {
            observer.model_selected(session, model);
        }
    }

    fn request(&self, session: &SessionId, report: &RequestReport) {
        for observer in &self.0 {
            observer.request(session, report);
        }
    }

    fn compaction(&self, session: &SessionId, report: &CompactionReport) {
        for observer in &self.0 {
            observer.compaction(session, report);
        }
    }

    fn seen(&self, session: &SessionId) {
        for observer in &self.0 {
            observer.seen(session);
        }
    }
}
