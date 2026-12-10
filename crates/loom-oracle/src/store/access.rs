use std::collections::BTreeMap;

use loom_config::{ConfigDocument, WORKSPACE_ACCESS_SECTIONS};
use loom_oracle_proto::EnvironmentAccess;
use rusqlite::{Connection, OptionalExtension, Transaction, params};

use super::{Store, StoreError, StoreResult, to_i64, to_u64};

pub(super) fn move_preset_access(tx: &Transaction<'_>) -> StoreResult<()> {
    tx.execute_batch(
        "CREATE TEMP TABLE access_sources AS
         SELECT w.id AS workspace, coalesce(w.preset, (
             SELECT c.preset FROM codespaces c WHERE c.workspace = w.id AND c.preset IS NOT NULL
             ORDER BY c.created_at DESC, c.id DESC LIMIT 1
         )) AS preset FROM workspaces w;
         INSERT INTO workspace_git_credentials
         SELECT s.workspace, g.position, g.credential FROM access_sources s
         JOIN preset_git_credentials g ON g.preset = s.preset;
         INSERT INTO workspace_secrets
         SELECT s.workspace, g.variable, g.secret FROM access_sources s
         JOIN preset_secrets g ON g.preset = s.preset;
         INSERT INTO workspace_secret_files
         SELECT s.workspace, g.path, g.secret FROM access_sources s
         JOIN preset_secret_files g ON g.preset = s.preset;
         DROP TABLE access_sources;
         DROP TABLE preset_git_credentials;
         DROP TABLE preset_secrets;
         DROP TABLE preset_secret_files;",
    )?;
    let presets = tx
        .prepare("SELECT id, yaml FROM presets")?
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    for (id, yaml) in presets {
        let mut doc = ConfigDocument::parse(&yaml, "preset")
            .map_err(|_| StoreError::Malformed("preset YAML"))?;
        let mut changed = false;
        for path in WORKSPACE_ACCESS_SECTIONS {
            changed |= doc.remove(path);
        }
        if changed {
            tx.execute(
                "UPDATE presets SET yaml = ?1 WHERE id = ?2",
                params![doc.to_yaml(), id],
            )?;
        }
    }
    Ok(())
}

pub(super) fn environment_access(conn: &Connection, id: i64) -> StoreResult<EnvironmentAccess> {
    let git_credentials = conn.prepare(
        "SELECT c.name FROM environment_git_credentials g JOIN git_credentials c ON c.id = g.credential
         WHERE g.environment = ?1 ORDER BY g.position",
    )?.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?;
    let bindings = |table, key| -> StoreResult<_> {
        Ok(conn
            .prepare(&format!(
                "SELECT g.{key}, s.name FROM {table} g JOIN secrets s ON s.id = g.secret
             WHERE g.environment = ?1",
            ))?
            .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?)
    };
    Ok(EnvironmentAccess {
        git_credentials,
        secrets: bindings("environment_secrets", "variable")?,
        secret_files: bindings("environment_secret_files", "path")?,
    })
}

pub struct SecretBindings {
    pub variables: BTreeMap<String, u64>,
    pub files: BTreeMap<String, (u64, String)>,
}

impl Store {
    pub fn environment_secret_bindings(&self, environment: u64) -> StoreResult<SecretBindings> {
        let conn = self.conn();
        let id = to_i64(environment);
        let variables = conn
            .prepare("SELECT variable, secret FROM environment_secrets WHERE environment = ?1")?
            .query_map([id], |r| Ok((r.get(0)?, to_u64(r.get(1)?))))?
            .collect::<Result<_, _>>()?;
        let files = conn
            .prepare(
                "SELECT f.path, f.secret, s.name FROM environment_secret_files f
             JOIN secrets s ON s.id = f.secret WHERE f.environment = ?1",
            )?
            .query_map([id], |r| Ok((r.get(0)?, (to_u64(r.get(1)?), r.get(2)?))))?
            .collect::<Result<_, _>>()?;
        Ok(SecretBindings { variables, files })
    }
}

pub(super) fn put_environment_access(
    tx: &Transaction<'_>,
    id: i64,
    access: &EnvironmentAccess,
) -> StoreResult<()> {
    tx.execute(
        "DELETE FROM environment_git_credentials WHERE environment = ?1",
        [id],
    )?;
    for (position, credential) in access.git_credentials.iter().enumerate() {
        let credential_id: i64 = tx
            .query_row(
                "SELECT id FROM git_credentials WHERE name = ?1",
                [credential],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| {
                StoreError::Conflict(format!("no Git credential has the name {credential}"))
            })?;
        tx.execute(
            "INSERT INTO environment_git_credentials (environment, position, credential) VALUES (?1, ?2, ?3)",
            params![id, position as i64, credential_id],
        )?;
    }
    for (table, key, bindings) in [
        ("environment_secrets", "variable", &access.secrets),
        ("environment_secret_files", "path", &access.secret_files),
    ] {
        tx.execute(&format!("DELETE FROM {table} WHERE environment = ?1"), [id])?;
        for (target, secret) in bindings {
            let secret_id: i64 = tx
                .query_row("SELECT id FROM secrets WHERE name = ?1", [secret], |r| {
                    r.get(0)
                })
                .optional()?
                .ok_or_else(|| StoreError::Conflict(format!("no secret has the name {secret}")))?;
            tx.execute(
                &format!("INSERT INTO {table} (environment, {key}, secret) VALUES (?1, ?2, ?3)"),
                params![id, target, secret_id],
            )?;
        }
    }
    Ok(())
}
