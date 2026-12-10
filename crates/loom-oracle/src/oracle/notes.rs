use std::collections::BTreeMap;
use std::time::Duration;

use loom_oracle_proto::{
    DirectoryNotes, ErrorCode, Event, MAX_NOTES, NotesList, OracleError, SavedNotes, SharedNotes,
    valid_notes_directory,
};
use tokio::sync::broadcast;

use super::{Oracle, bad_request, not_found};
use crate::store::{CodespaceRow, EnvironmentRow, NotesRow};

const NOTES_WAIT: Duration = Duration::from_secs(3 * 60);

fn check_directory(directory: &str) -> Result<(), OracleError> {
    if valid_notes_directory(directory) {
        Ok(())
    } else {
        Err(bad_request(format!(
            "{directory:?} is not a directory in /workspaces"
        )))
    }
}

fn directory_notes(environment: &str, row: NotesRow) -> DirectoryNotes {
    DirectoryNotes {
        environment: environment.to_owned(),
        directory: row.directory,
        text: row.text,
        updated_at: Some(row.updated_at),
    }
}

impl Oracle {
    fn notes_environment(&self, environment: &str) -> Result<EnvironmentRow, OracleError> {
        self.store
            .environment_by_name(environment)?
            .ok_or_else(|| not_found(format!("no environment has the name {environment}")))
    }

    pub fn list_notes(&self, environment: &str) -> Result<NotesList, OracleError> {
        let row = self.notes_environment(environment)?;
        let notes = self
            .store
            .environment_notes(row.id)?
            .into_iter()
            .map(|notes| directory_notes(&row.name, notes))
            .collect();
        Ok(NotesList { notes })
    }

    pub fn notes(&self, environment: &str, directory: &str) -> Result<DirectoryNotes, OracleError> {
        check_directory(directory)?;
        let row = self.notes_environment(environment)?;
        Ok(match self.store.notes(row.id, directory)? {
            Some(notes) => directory_notes(&row.name, notes),
            None => DirectoryNotes {
                environment: row.name,
                directory: directory.to_owned(),
                text: String::new(),
                updated_at: None,
            },
        })
    }

    fn store_notes(
        &self,
        environment: u64,
        name: &str,
        directory: &str,
        text: &str,
        base: Option<u64>,
    ) -> Result<Option<NotesRow>, OracleError> {
        check_directory(directory)?;
        if text.len() > MAX_NOTES || text.contains('\0') {
            return Err(bad_request(format!(
                "the notes are a text of up to {MAX_NOTES} bytes"
            )));
        }
        let saved = self.store.set_notes(environment, directory, text, base)?;
        if let Some(row) = &saved {
            self.emit(Event::NotesChanged {
                environment: name.to_owned(),
                directory: directory.to_owned(),
                updated_at: Some(row.updated_at),
            });
        }
        Ok(saved)
    }

    pub fn set_notes(
        &self,
        environment: &str,
        directory: &str,
        text: &str,
        by: Option<u64>,
    ) -> Result<DirectoryNotes, OracleError> {
        let row = self.notes_environment(environment)?;
        let saved = self.store_notes(row.id, &row.name, directory, text, None)?;
        self.audit(
            by,
            "notes_set",
            &format!("notes of {directory} in environment {}", row.name),
        );
        Ok(DirectoryNotes {
            environment: row.name,
            directory: directory.to_owned(),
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
        directory: &str,
        text: &str,
        base: Option<u64>,
    ) -> Result<SavedNotes, OracleError> {
        let row = self.open_codespace_of_peer(peer)?;
        match self.store_notes(
            row.environment,
            &row.environment_name,
            directory,
            text,
            base,
        )? {
            Some(saved) => Ok(SavedNotes {
                saved: true,
                revision: saved.revision,
            }),
            None => Ok(SavedNotes {
                saved: false,
                revision: self.shared_notes(row.environment, directory)?.revision,
            }),
        }
    }

    pub fn codespace_latest_notes(
        &self,
        peer: u64,
        directory: &str,
    ) -> Result<SharedNotes, OracleError> {
        check_directory(directory)?;
        let row = self.open_codespace_of_peer(peer)?;
        self.shared_notes(row.environment, directory)
    }

    fn shared_notes(&self, environment: u64, directory: &str) -> Result<SharedNotes, OracleError> {
        Ok(self
            .store
            .notes(environment, directory)?
            .map(|row| SharedNotes {
                text: row.text,
                revision: row.revision,
            })
            .unwrap_or_default())
    }

    pub(super) fn all_shared_notes(
        &self,
        environment: u64,
    ) -> Result<BTreeMap<String, SharedNotes>, OracleError> {
        Ok(self
            .store
            .environment_notes(environment)?
            .into_iter()
            .map(|row| {
                (
                    row.directory,
                    SharedNotes {
                        text: row.text,
                        revision: row.revision,
                    },
                )
            })
            .collect())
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
