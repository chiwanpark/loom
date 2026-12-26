use std::collections::BTreeMap;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use loom_agent_core::{Agent, SharedNotes, SharedText};
use loom_client::OracleClient;
use loom_client::oracle_proto::{SharedNotes as OracleText, WORKSPACES_ROOT};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::codespace_usage::{LAST_SEND, UsageLog};

pub const NOTES_BASE_FILE: &str = "notes_base.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct StoredBase {
    text: String,
    revision: u64,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum StoredBases {
    Directories(BTreeMap<String, StoredBase>),
    One(StoredBase),
}

type Bases = BTreeMap<String, SharedText>;

fn read_bases(path: &Path, legacy_directory: &str) -> Bases {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Bases::new(),
        Err(err) => {
            tracing::warn!(error = %err, path = %path.display(), "cannot read the base of the notes");
            return Bases::new();
        }
    };
    let shared = |base: StoredBase| SharedText {
        text: base.text,
        revision: base.revision,
    };
    match serde_json::from_slice::<StoredBases>(&bytes) {
        Ok(StoredBases::Directories(bases)) => bases
            .into_iter()
            .map(|(directory, base)| (directory, shared(base)))
            .collect(),
        Ok(StoredBases::One(base)) => Bases::from([(legacy_directory.to_owned(), shared(base))]),
        Err(err) => {
            tracing::warn!(error = %err, path = %path.display(), "cannot parse the base of the notes");
            Bases::new()
        }
    }
}

fn write_bases(path: &Path, bases: &Bases) -> std::io::Result<()> {
    let partial = path.with_extension("json.partial");
    let stored: BTreeMap<&str, StoredBase> = bases
        .iter()
        .map(|(directory, base)| {
            (
                directory.as_str(),
                StoredBase {
                    text: base.text.clone(),
                    revision: base.revision,
                },
            )
        })
        .collect();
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
    root: PathBuf,
    path: PathBuf,
    stored: Bases,
    bases: Mutex<Bases>,
}

pub fn oracle_directory(root: &Path, local: &Path) -> Option<String> {
    let relative = local.strip_prefix(root).ok()?;
    Some(if relative.as_os_str().is_empty() {
        WORKSPACES_ROOT.to_owned()
    } else {
        format!("{WORKSPACES_ROOT}/{}", relative.display())
    })
}

pub fn local_directory(root: &Path, oracle: &str) -> Option<PathBuf> {
    let rest = oracle.strip_prefix(WORKSPACES_ROOT)?;
    if rest.is_empty() {
        return Some(root.to_path_buf());
    }
    Some(root.join(rest.strip_prefix('/')?))
}

impl OracleNotes {
    pub fn load(
        clients: watch::Receiver<OracleClient>,
        root: &Path,
        data_dir: &Path,
        legacy_directory: &str,
    ) -> Arc<Self> {
        let path = data_dir.join(NOTES_BASE_FILE);
        let stored = read_bases(&path, legacy_directory);
        Arc::new(Self {
            clients,
            root: root.to_path_buf(),
            path,
            bases: Mutex::new(stored.clone()),
            stored,
        })
    }

    fn client(&self) -> OracleClient {
        self.clients.borrow().clone()
    }

    fn oracle(&self, directory: &str) -> Result<String, String> {
        oracle_directory(&self.root, Path::new(directory))
            .ok_or_else(|| format!("{directory} is not in the workspaces"))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Bases> {
        self.bases.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn start(&self, agent: &Agent, notes: &BTreeMap<String, OracleText>) {
        for (directory, latest) in notes {
            let latest = SharedText {
                text: latest.text.clone(),
                revision: latest.revision,
            };
            let Some(local_dir) = local_directory(&self.root, directory) else {
                continue;
            };
            let local_dir = local_dir.display().to_string();
            let local = match agent.notes_in(Some(&local_dir)) {
                Ok(local) => local,
                Err(err) => {
                    tracing::warn!(error = %err, directory, "cannot read the notes");
                    continue;
                }
            };
            let stored = self.stored.get(directory);
            let take = takes_latest(stored, &local);
            if take
                && local != latest.text
                && let Err(err) = agent.set_notes_in(Some(&local_dir), latest.text.clone())
            {
                tracing::warn!(error = %err, directory, "cannot write the shared notes");
                continue;
            }
            if take || stored.is_none() {
                self.set_oracle_base(directory, latest);
            }
        }
    }

    fn set_oracle_base(&self, directory: &str, base: SharedText) {
        let mut bases = self.lock();
        bases.insert(directory.to_owned(), base);
        if let Err(err) = write_bases(&self.path, &bases) {
            tracing::warn!(error = %err, path = %self.path.display(), "cannot write the base of the notes");
        }
    }
}

#[async_trait]
impl SharedNotes for OracleNotes {
    fn base(&self, directory: &str) -> SharedText {
        let Ok(directory) = self.oracle(directory) else {
            return SharedText::default();
        };
        self.lock().get(&directory).cloned().unwrap_or_default()
    }

    fn set_base(&self, directory: &str, base: SharedText) {
        if let Ok(directory) = self.oracle(directory) {
            self.set_oracle_base(&directory, base);
        }
    }

    async fn latest(&self, directory: &str) -> Result<SharedText, String> {
        let directory = self.oracle(directory)?;
        let notes = self
            .client()
            .codespace_latest_notes(&directory)
            .await
            .map_err(|err| err.to_string())?;
        Ok(SharedText {
            text: notes.text,
            revision: notes.revision,
        })
    }

    async fn save(&self, directory: &str, text: &str, base: u64) -> Result<Option<u64>, String> {
        let directory = self.oracle(directory)?;
        let saved = self
            .client()
            .save_codespace_notes(&directory, text, base)
            .await
            .map_err(|err| err.to_string())?;
        Ok(saved.saved.then_some(saved.revision))
    }
}

pub async fn save_for_oracle(agent: Agent, client: OracleClient, usage: Arc<UsageLog>) {
    usage.send(&client, LAST_SEND).await;
    if let Err(err) = agent.save_shared_notes().await {
        tracing::warn!(error = %err, "cannot save the notes for the oracle");
    }
    usage.send(&client, LAST_SEND).await;
    if let Err(err) = client.codespace_notes_done().await {
        tracing::warn!(error = %err, "cannot tell the oracle that the notes are saved");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bases_survive_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(NOTES_BASE_FILE);
        assert_eq!(read_bases(&path, "/workspaces"), Bases::new());
        let base = SharedText {
            text: "# A\n".into(),
            revision: 4,
        };
        let bases = Bases::from([("/workspaces/app".to_owned(), base.clone())]);
        write_bases(&path, &bases).unwrap();
        assert_eq!(read_bases(&path, "/workspaces"), bases);
        std::fs::write(&path, r##"{"text":"# A\n","revision":4}"##).unwrap();
        assert_eq!(
            read_bases(&path, "/workspaces/web"),
            Bases::from([("/workspaces/web".to_owned(), base)])
        );
    }

    #[test]
    fn directories_map_between_the_root_and_the_oracle() {
        let root = Path::new("/tmp/root");
        assert_eq!(oracle_directory(root, root).unwrap(), "/workspaces");
        assert_eq!(
            oracle_directory(root, &root.join("acme/lib")).unwrap(),
            "/workspaces/acme/lib"
        );
        assert_eq!(oracle_directory(root, Path::new("/tmp/other")), None);
        assert_eq!(local_directory(root, "/workspaces").unwrap(), root);
        assert_eq!(
            local_directory(root, "/workspaces/acme/lib").unwrap(),
            root.join("acme/lib")
        );
        assert_eq!(local_directory(root, "/workspacesx"), None);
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
