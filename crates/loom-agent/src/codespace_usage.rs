use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use loom_agent_core::{RequestReport, RequestStatus, SessionObserver};
use loom_client::OracleClient;
use loom_client::oracle_proto::{MAX_USAGE_RECORDS, USAGE_HOUR_SECS, UsageRecord, UsageTotals};
use loom_proto::{SessionEvent, SessionId};
use loom_telemetry::Pricing;
use tokio::sync::watch;

use crate::codespace_agent::{remove_file, write_private};

pub const USAGE_FILE: &str = "unsent-usage.json";
pub const LAST_SEND: Duration = Duration::from_secs(5);
const SEND: Duration = Duration::from_secs(30);
const CHECK: Duration = Duration::from_secs(10);
const RETRY: Duration = Duration::from_secs(60);
const KEEP_SENT_SECS: u64 = 2 * USAGE_HOUR_SECS;
const MICROS: f64 = 1_000_000.0;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    run: String,
    hour: u64,
    provider: String,
    model: String,
}

impl Key {
    fn of(record: &UsageRecord) -> Self {
        Self {
            run: record.run.clone(),
            hour: record.hour,
            provider: record.provider.clone(),
            model: record.model.clone(),
        }
    }
}

#[derive(Default)]
struct Count {
    totals: UsageTotals,
    cost: Option<f64>,
    sent: u64,
}

impl Count {
    fn add(&mut self, report: &RequestReport, cost: Option<f64>) {
        let totals = &mut self.totals;
        let millis = |duration: Duration| u64::try_from(duration.as_millis()).unwrap_or(u64::MAX);
        totals.requests += 1;
        match report.status {
            RequestStatus::Completed => {
                totals.duration_ms += millis(report.duration);
                totals.first_chunk_ms += millis(report.first_chunk.unwrap_or(report.duration));
            }
            RequestStatus::Cancelled => totals.cancelled += 1,
            RequestStatus::Failed { .. } => totals.failed += 1,
        }
        totals.input += report.usage.input;
        totals.output += report.usage.output;
        totals.cache_read += report.usage.cache_read;
        totals.cache_write += report.usage.cache_write;
        if let Some(cost) = cost {
            *self.cost.get_or_insert(0.0) += cost;
        }
    }
}

pub struct UsageLog {
    run: String,
    path: PathBuf,
    pricing: Pricing,
    counts: Mutex<BTreeMap<Key, Count>>,
}

fn load(path: &Path) -> Vec<UsageRecord> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(err) => {
            tracing::warn!(error = %err, path = %path.display(), "cannot read the unsent usage");
            return Vec::new();
        }
    };
    serde_json::from_slice(&bytes).unwrap_or_else(|err| {
        tracing::warn!(error = %err, path = %path.display(), "cannot parse the unsent usage");
        Vec::new()
    })
}

impl UsageLog {
    pub fn load(data_dir: &Path, pricing: Pricing) -> Arc<Self> {
        let path = data_dir.join(USAGE_FILE);
        let counts = load(&path)
            .into_iter()
            .map(|record| {
                let count = Count {
                    totals: record.totals,
                    cost: record.totals.cost_micros.map(|cost| cost as f64 / MICROS),
                    sent: 0,
                };
                (Key::of(&record), count)
            })
            .collect();
        Arc::new(Self {
            run: crate::serve::new_instance_id(),
            path,
            pricing,
            counts: Mutex::new(counts),
        })
    }

    fn counts(&self) -> MutexGuard<'_, BTreeMap<Key, Count>> {
        self.counts.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn record(&self, report: &RequestReport, now: u64) {
        let Some((provider, model)) = report.model.split_once('/') else {
            return;
        };
        let cost = self.pricing.cost(&report.model, &report.usage);
        let key = Key {
            run: self.run.clone(),
            hour: now - now % USAGE_HOUR_SECS,
            provider: provider.to_owned(),
            model: model.to_owned(),
        };
        self.counts().entry(key).or_default().add(report, cost);
    }

    fn unsent(&self) -> Vec<UsageRecord> {
        self.counts()
            .iter()
            .filter(|(_, count)| count.totals.requests > count.sent)
            .map(|(key, count)| UsageRecord {
                run: key.run.clone(),
                hour: key.hour,
                provider: key.provider.clone(),
                model: key.model.clone(),
                totals: UsageTotals {
                    cost_micros: count.cost.map(|cost| (cost * MICROS).round() as u64),
                    ..count.totals
                },
            })
            .collect()
    }

    fn sent(&self, records: &[UsageRecord], now: u64) {
        let mut counts = self.counts();
        for record in records {
            if let Some(count) = counts.get_mut(&Key::of(record)) {
                count.sent = count.sent.max(record.totals.requests);
            }
        }
        counts.retain(|key, count| {
            count.totals.requests > count.sent
                || (key.run == self.run && key.hour + KEEP_SENT_SECS > now)
        });
    }

    fn save(&self) {
        let saved = serde_json::to_vec(&self.unsent())
            .map_err(anyhow::Error::from)
            .and_then(|bytes| write_private(&self.path, &bytes));
        if let Err(err) = saved {
            tracing::warn!(error = %format!("{err:#}"), "cannot save the unsent usage");
        }
    }

    pub async fn send(&self, client: &OracleClient, limit: Duration) -> bool {
        let records = self.unsent();
        if records.is_empty() {
            return true;
        }
        let sending = async {
            for part in records.chunks(MAX_USAGE_RECORDS) {
                client.report_usage(part.to_vec()).await?;
                self.sent(part, loom_llm::now_unix());
            }
            anyhow::Ok(())
        };
        let result = match tokio::time::timeout(limit, sending).await {
            Ok(result) => result,
            Err(_) => Err(anyhow::anyhow!("the oracle did not answer in time")),
        };
        match result {
            Ok(()) => {
                if let Err(err) = remove_file(&self.path) {
                    tracing::warn!(error = %format!("{err:#}"), "cannot delete the sent usage");
                }
                true
            }
            Err(err) => {
                tracing::warn!(error = %format!("{err:#}"), "cannot send the usage to the oracle");
                self.save();
                false
            }
        }
    }
}

impl SessionObserver for UsageLog {
    fn event(&self, _session: &SessionId, _event: &SessionEvent) {}

    fn request(&self, _session: &SessionId, report: &RequestReport) {
        self.record(report, loom_llm::now_unix());
    }
}

pub async fn report_usage(log: Arc<UsageLog>, mut clients: watch::Receiver<OracleClient>) {
    loop {
        let client = clients.borrow_and_update().clone();
        let wait = if log.send(&client, SEND).await {
            CHECK
        } else {
            RETRY
        };
        tokio::select! {
            _ = tokio::time::sleep(wait) => {}
            changed = clients.changed() => {
                if changed.is_err() {
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use loom_agent_core::RequestSource;
    use loom_proto::Usage;

    use super::*;

    const NOW: u64 = 1_000 * USAGE_HOUR_SECS + 5;

    fn report(model: &str, status: RequestStatus) -> RequestReport {
        RequestReport {
            model: model.into(),
            source: RequestSource::Main,
            status,
            usage: Usage {
                input: 1_000_000,
                output: 2,
                cache_read: 3,
                cache_write: 4,
                reasoning: 0,
                total: 1_000_009,
            },
            duration: Duration::from_millis(900),
            first_chunk: Some(Duration::from_millis(200)),
            trace: Default::default(),
        }
    }

    fn open(dir: &Path) -> Arc<UsageLog> {
        UsageLog::load(dir, Pricing::new(BTreeMap::new()))
    }

    #[test]
    fn requests_add_up_per_provider_model_and_hour() {
        let dir = tempfile::tempdir().unwrap();
        let log = open(dir.path());
        let failed = RequestStatus::Failed {
            error: "overloaded".into(),
            status_code: Some(529),
        };
        log.record(
            &report("anthropic/claude-opus-5", RequestStatus::Completed),
            NOW,
        );
        log.record(
            &report("anthropic/claude-opus-5", RequestStatus::Cancelled),
            NOW,
        );
        log.record(&report("anthropic/claude-opus-5", failed), NOW);
        log.record(&report("router/acme/m", RequestStatus::Completed), NOW);
        log.record(
            &report("router/acme/m", RequestStatus::Completed),
            NOW + USAGE_HOUR_SECS,
        );
        let records = log.unsent();
        let names: Vec<_> = records
            .iter()
            .map(|r| (r.hour / USAGE_HOUR_SECS, r.provider.as_str(), &r.model[..]))
            .collect();
        assert_eq!(
            names,
            [
                (1_000, "anthropic", "claude-opus-5"),
                (1_000, "router", "acme/m"),
                (1_001, "router", "acme/m"),
            ]
        );
        let totals = records[0].totals;
        assert_eq!(
            (totals.requests, totals.failed, totals.cancelled),
            (3, 1, 1)
        );
        assert_eq!((totals.input, totals.output), (3_000_000, 6));
        assert_eq!((totals.duration_ms, totals.first_chunk_ms), (900, 200));
        assert!(totals.cost_micros.unwrap() >= 15_000_000);
        assert_eq!(records[1].totals.cost_micros, None);
    }

    #[test]
    fn a_request_during_a_send_stays_unsent() {
        let dir = tempfile::tempdir().unwrap();
        let log = open(dir.path());
        let request = report("openai/gpt-5", RequestStatus::Completed);
        log.record(&request, NOW);
        let sending = log.unsent();
        log.record(&request, NOW);
        log.sent(&sending, NOW);
        let rest = log.unsent();
        assert_eq!(rest[0].totals.requests, 2);
        log.sent(&rest, NOW);
        assert!(log.unsent().is_empty());
        log.record(&request, NOW);
        assert_eq!(log.unsent()[0].totals.requests, 3);
        log.sent(&log.unsent(), NOW + KEEP_SENT_SECS);
        assert!(log.counts().is_empty());
    }

    #[test]
    fn unsent_usage_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let log = open(dir.path());
        let request = report("anthropic/claude-opus-5", RequestStatus::Completed);
        log.record(&request, NOW);
        let before = log.unsent();
        log.save();
        let log = open(dir.path());
        assert_eq!(log.unsent(), before);
        log.record(&request, NOW);
        assert_eq!(log.unsent().len(), 2);
        std::fs::write(dir.path().join(USAGE_FILE), "{").unwrap();
        assert!(open(dir.path()).unsent().is_empty());
    }
}
