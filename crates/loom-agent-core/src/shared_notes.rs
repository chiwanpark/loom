use std::sync::Arc;

use async_trait::async_trait;
use loom_llm::ModelRef;

use crate::notes::AgentNotes;
use crate::notes_cleanup::{self, CleanupInput, Merge};
use crate::request_meter::RequestReporter;
use crate::runtime::RuntimeCell;

const MAX_TRIES: usize = 3;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SharedText {
    pub text: String,
    pub revision: u64,
}

#[async_trait]
pub trait SharedNotes: Send + Sync {
    fn base(&self, directory: &str) -> SharedText;
    fn set_base(&self, directory: &str, base: SharedText);
    async fn latest(&self, directory: &str) -> Result<SharedText, String>;
    async fn save(&self, directory: &str, text: &str, base: u64) -> Result<Option<u64>, String>;
}

pub(crate) struct NotesSync {
    pub shared: Arc<dyn SharedNotes>,
    pub lock: tokio::sync::Mutex<()>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncOutcome {
    Unchanged,
    Saved,
    Refused,
}

pub(crate) async fn sync(
    sync: &NotesSync,
    notes: &AgentNotes,
    runtime: &RuntimeCell,
    model: Option<ModelRef>,
    mut cleanup: Option<CleanupInput>,
    reporter: &RequestReporter,
) -> Result<SyncOutcome, String> {
    let _held = sync.lock.lock().await;
    let directory = notes.directory();
    let mut base = sync.shared.base(directory);
    for _ in 0..MAX_TRIES {
        if cleanup.is_none() && notes.text() == base.text {
            return Ok(SyncOutcome::Unchanged);
        }
        let latest = sync.shared.latest(directory).await?;
        let merge = (latest.revision != base.revision && latest.text != base.text).then(|| Merge {
            base: &base.text,
            latest: &latest.text,
        });
        if (cleanup.is_some() || merge.is_some()) && !notes.text().trim().is_empty() {
            let model = cleanup
                .as_ref()
                .map(|input| input.model.clone())
                .or_else(|| model.clone())
                .ok_or("no model to merge the notes with")?;
            notes_cleanup::pass(notes, runtime, &model, cleanup.as_ref(), merge, reporter).await?;
        } else if merge.is_some() {
            notes
                .set(latest.text.clone(), None)
                .map_err(|err| err.to_string())?;
        }
        cleanup = None;
        let text = notes.text();
        if text == latest.text {
            sync.shared.set_base(directory, latest);
            return Ok(SyncOutcome::Unchanged);
        }
        match sync.shared.save(directory, &text, latest.revision).await? {
            Some(revision) => {
                sync.shared
                    .set_base(directory, SharedText { text, revision });
                return Ok(SyncOutcome::Saved);
            }
            None => base = latest,
        }
    }
    Ok(SyncOutcome::Refused)
}
