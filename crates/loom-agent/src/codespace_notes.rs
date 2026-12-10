use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use loom_agent_core::{Agent, SharedNotes, SharedText};
use loom_client::OracleClient;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

pub const NOTES_BASE_FILE: &str = "notes_base.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct StoredBase {
    text: String,
    revision: u64,
}

fn read_base(path: &Path) -> Option<SharedText> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return None,
        Err(err) => {
            tracing::warn!(error = %err, path = %path.display(), "cannot read the base of the notes");
            return None;
        }
    };
    match serde_json::from_slice::<StoredBase>(&bytes) {
        Ok(base) => Some(SharedText {
            text: base.text,
            revision: base.revision,
        }),
        Err(err) => {
            tracing::warn!(error = %err, path = %path.display(), "cannot parse the base of the notes");
            None
        }
    }
}

fn write_base(path: &Path, base: &SharedText) -> std::io::Result<()> {
    let partial = path.with_extension("json.partial");
    let stored = StoredBase {
        text: base.text.clone(),
        revision: base.revision,
    };
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&partial)?;
    file.write_all(&serde_json::to_vec(&stored)?)?;
    file.sync_all()?;
    std::fs::rename(&partial, path)
}

fn takes_latest(stored: Option<&SharedText>, local: &str) -> bool {
    match stored {
        Some(base) => local == base.text,
        None => local.trim().is_empty(),
    }
}

pub struct OracleNotes {
    clients: watch::Receiver<OracleClient>,
    directory: String,
    path: PathBuf,
    stored: Option<SharedText>,
    base: Mutex<SharedText>,
}

impl OracleNotes {
    pub fn load(
        clients: watch::Receiver<OracleClient>,
        data_dir: &Path,
        directory: &str,
    ) -> Arc<Self> {
        let path = data_dir.join(NOTES_BASE_FILE);
        let stored = read_base(&path);
        Arc::new(Self {
            clients,
            directory: directory.to_owned(),
            path,
            base: Mutex::new(stored.clone().unwrap_or_default()),
            stored,
        })
    }

    fn client(&self) -> OracleClient {
        self.clients.borrow().clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, SharedText> {
        self.base.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn start(&self, agent: &Agent, latest: SharedText) {
        let local = agent.notes();
        let take = takes_latest(self.stored.as_ref(), &local);
        if take
            && local != latest.text
            && let Err(err) = agent.set_notes(latest.text.clone())
        {
            tracing::warn!(error = %err, "cannot write the shared notes");
            return;
        }
        if take || self.stored.is_none() {
            self.set_base(latest);
        }
    }
}

#[async_trait]
impl SharedNotes for OracleNotes {
    fn base(&self) -> SharedText {
        self.lock().clone()
    }

    fn set_base(&self, base: SharedText) {
        if let Err(err) = write_base(&self.path, &base) {
            tracing::warn!(error = %err, path = %self.path.display(), "cannot write the base of the notes");
        }
        *self.lock() = base;
    }

    async fn latest(&self) -> Result<SharedText, String> {
        let notes = self
            .client()
            .codespace_latest_notes(&self.directory)
            .await
            .map_err(|err| err.to_string())?;
        Ok(SharedText {
            text: notes.text,
            revision: notes.revision,
        })
    }

    async fn save(&self, text: &str, base: u64) -> Result<Option<u64>, String> {
        let saved = self
            .client()
            .save_codespace_notes(&self.directory, text, base)
            .await
            .map_err(|err| err.to_string())?;
        Ok(saved.saved.then_some(saved.revision))
    }
}

pub async fn save_for_oracle(agent: Agent, client: OracleClient) {
    if let Err(err) = agent.save_shared_notes().await {
        tracing::warn!(error = %err, "cannot save the notes for the oracle");
    }
    if let Err(err) = client.codespace_notes_done().await {
        tracing::warn!(error = %err, "cannot tell the oracle that the notes are saved");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_base_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(NOTES_BASE_FILE);
        assert_eq!(read_base(&path), None);
        let base = SharedText {
            text: "# A\n".into(),
            revision: 4,
        };
        write_base(&path, &base).unwrap();
        assert_eq!(read_base(&path), Some(base));
    }

    #[test]
    fn the_latest_notes_replace_only_notes_without_own_changes() {
        let base = SharedText {
            text: "# A\n".into(),
            revision: 4,
        };
        assert!(takes_latest(None, ""));
        assert!(!takes_latest(None, "# Mine\n"));
        assert!(takes_latest(Some(&base), "# A\n"));
        assert!(!takes_latest(Some(&base), "# A\n- more\n"));
    }
}
