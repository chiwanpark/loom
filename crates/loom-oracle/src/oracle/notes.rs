use std::time::Duration;

use loom_oracle_proto::{
    ErrorCode, Event, MAX_NOTES, OracleError, SavedNotes, SharedNotes, WorkspaceNotes,
};
use tokio::sync::broadcast;

use super::{Oracle, bad_request, not_found};
use crate::store::{CodespaceRow, NotesRow};

const NOTES_WAIT: Duration = Duration::from_secs(3 * 60);

impl Oracle {
    pub fn workspace_notes(&self, workspace: &str) -> Result<WorkspaceNotes, OracleError> {
        let row = self
            .store
            .workspace_by_name(workspace)?
            .ok_or_else(|| not_found(format!("no workspace has the name {workspace}")))?;
        let notes = self.store.notes(row.id)?;
        Ok(WorkspaceNotes {
            workspace: row.name,
            text: notes.as_ref().map(|n| n.text.clone()).unwrap_or_default(),
            updated_at: notes.map(|n| n.updated_at),
        })
    }

    fn store_notes(
        &self,
        workspace: u64,
        name: &str,
        text: &str,
        base: Option<u64>,
    ) -> Result<Option<NotesRow>, OracleError> {
        if text.len() > MAX_NOTES || text.contains('\0') {
            return Err(bad_request(format!(
                "the notes are a text of up to {MAX_NOTES} bytes"
            )));
        }
        let saved = self.store.set_notes(workspace, text, base)?;
        if let Some(row) = &saved {
            self.emit(Event::WorkspaceNotesChanged {
                workspace: name.to_owned(),
                updated_at: Some(row.updated_at),
            });
        }
        Ok(saved)
    }

    pub fn set_workspace_notes(
        &self,
        workspace: &str,
        text: &str,
        by: Option<u64>,
    ) -> Result<WorkspaceNotes, OracleError> {
        let row = self
            .store
            .workspace_by_name(workspace)?
            .ok_or_else(|| not_found(format!("no workspace has the name {workspace}")))?;
        let saved = self.store_notes(row.id, &row.name, text, None)?;
        self.audit(by, "notes_set", &format!("notes of workspace {}", row.name));
        Ok(WorkspaceNotes {
            workspace: row.name,
            text: text.to_owned(),
            updated_at: saved.map(|saved| saved.updated_at),
        })
    }

    fn open_codespace_of_peer(&self, peer: u64) -> Result<CodespaceRow, OracleError> {
        let row = self.codespace_of_peer(peer)?;
        if !row.state.is_open() {
            return Err(OracleError::new(
                ErrorCode::Conflict,
                format!("the codespace is {}", row.state),
            ));
        }
        Ok(row)
    }

    pub fn codespace_notes(
        &self,
        peer: u64,
        text: &str,
        base: Option<u64>,
    ) -> Result<SavedNotes, OracleError> {
        let row = self.open_codespace_of_peer(peer)?;
        match self.store_notes(row.workspace, &row.workspace_name, text, base)? {
            Some(saved) => Ok(SavedNotes {
                saved: true,
                revision: saved.revision,
            }),
            None => Ok(SavedNotes {
                saved: false,
                revision: self.shared_notes(row.workspace)?.revision,
            }),
        }
    }

    pub fn codespace_latest_notes(&self, peer: u64) -> Result<SharedNotes, OracleError> {
        let row = self.open_codespace_of_peer(peer)?;
        self.shared_notes(row.workspace)
    }

    pub(super) fn shared_notes(&self, workspace: u64) -> Result<SharedNotes, OracleError> {
        Ok(self
            .store
            .notes(workspace)?
            .map(|row| SharedNotes {
                text: row.text,
                revision: row.revision,
            })
            .unwrap_or_default())
    }

    pub fn codespace_notes_done(&self, peer: u64) -> Result<(), OracleError> {
        let row = self.codespace_of_peer(peer)?;
        let _ = self.notes_done.send(row.id);
        Ok(())
    }

    pub fn event_for_codespace(&self, peer: u64, event: &Event) -> bool {
        match event {
            Event::CodespaceNotesWanted { codespace } => self
                .codespace_of_peer(peer)
                .is_ok_and(|row| &row.id == codespace),
            _ => true,
        }
    }

    pub(super) async fn collect_notes(&self, row: &CodespaceRow) {
        let syncs = row.agent.as_ref().is_some_and(|agent| agent.notes_sync);
        if !syncs || !row.peer.is_some_and(|peer| self.is_connected(peer)) {
            return;
        }
        let mut done = self.notes_done.subscribe();
        self.emit(Event::CodespaceNotesWanted {
            codespace: row.id.clone(),
        });
        tracing::info!(codespace = %row.id, "waiting for the notes of a codespace");
        let wait = async {
            loop {
                match done.recv().await {
                    Ok(id) if id == row.id => return,
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => return,
                }
            }
        };
        if tokio::time::timeout(NOTES_WAIT, wait).await.is_err() {
            tracing::warn!(codespace = %row.id, "the codespace did not save its notes in time");
        }
    }
}
