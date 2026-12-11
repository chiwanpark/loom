use std::collections::{BTreeMap, BTreeSet};

use loom_oracle_proto::{
    DockerSettings, Environment, EnvironmentAccess, EnvironmentDefaults, EnvironmentVolume,
    HostEnvironment, Image, NamedEnvironment, WORKSPACES_ROOT, valid_name,
};
use rusqlite::{OptionalExtension, Transaction, params};
use serde::Deserialize;

use super::access::{environment_access, put_environment_access};
use super::volumes::{environment_volumes, put_environment_volumes};
use super::{Store, StoreError, StoreResult, now_unix, to_i64, to_u64};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvironmentRow {
    pub id: u64,
    pub name: String,
    pub host: u64,
    pub host_name: String,
    pub image: Image,
    pub volumes: Vec<EnvironmentVolume>,
    pub defaults: EnvironmentDefaults,
    pub access: EnvironmentAccess,
    pub startup_script: Option<String>,
    pub default: bool,
    pub created_at: u64,
    pub updated_at: u64,
}

impl EnvironmentRow {
    pub fn environment(&self) -> Environment {
        Environment {
            host: self.host_name.clone(),
            image: self.image.clone(),
            volumes: self.volumes.clone(),
            defaults: self.defaults.clone(),
            access: self.access.clone(),
            startup_script: self.startup_script.clone(),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
struct LegacyEnvironment {
    #[serde(default)]
    base_image: Option<String>,
    #[serde(default)]
    setup_script: Option<String>,
    #[serde(default)]
    variables: BTreeMap<String, String>,
    #[serde(default)]
    ca_certificates: Vec<String>,
    #[serde(default)]
    docker: DockerSettings,
}

pub(super) fn split_host_environments(tx: &Transaction<'_>) -> StoreResult<()> {
    let hosts: Vec<(i64, String, String)> = tx
        .prepare(
            "SELECT h.peer, p.label, h.environment
             FROM hosts h JOIN peers p ON p.id = h.peer ORDER BY p.label",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    let now = to_i64(now_unix());
    for (peer, label, raw) in hosts {
        let legacy: LegacyEnvironment =
            serde_json::from_str(&raw).map_err(|_| StoreError::Malformed("host environment"))?;
        let host_env = HostEnvironment {
            ca_certificates: legacy.ca_certificates,
            docker: legacy.docker,
        };
        let host_json = serde_json::to_string(&host_env).unwrap_or_else(|_| "{}".to_owned());
        tx.execute(
            "UPDATE hosts SET environment = ?1 WHERE peer = ?2",
            params![host_json, peer],
        )?;
        let env = Image {
            base_image: legacy.base_image,
            setup_script: legacy.setup_script,
            variables: legacy.variables,
            features: Vec::new(),
        };
        if env != Image::default() {
            let env_json = serde_json::to_string(&env).unwrap_or_else(|_| "{}".to_owned());
            tx.execute(
                "INSERT INTO environments (name, data, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?3)",
                params![label, env_json, now],
            )?;
            let id = tx.last_insert_rowid();
            tx.execute(
                "UPDATE workspaces SET environment = ?1 WHERE host = ?2",
                params![id, peer],
            )?;
        }
    }
    Ok(())
}

pub(super) const DETACH_WORKSPACES_SQL: &str = "
DROP INDEX environments_default;
ALTER TABLE environments RENAME TO legacy_environments;
ALTER TABLE workspaces RENAME TO environments;
CREATE TABLE environments_next (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE,
    host INTEGER NOT NULL REFERENCES hosts (peer),
    data TEXT NOT NULL DEFAULT '{}',
    preset INTEGER REFERENCES presets (id),
    cpus INTEGER,
    memory_mib INTEGER,
    startup_script TEXT,
    is_default INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
INSERT INTO environments_next (id, name, host, data, preset, cpus, memory_mib, created_at, updated_at)
SELECT w.id, w.name, w.host,
    coalesce(
        (SELECT e.data FROM legacy_environments e WHERE e.id = w.environment),
        (SELECT e.data FROM legacy_environments e WHERE w.environment IS NULL AND e.is_default = 1),
        '{}'
    ),
    w.preset, w.cpus, w.memory_mib, w.created_at, w.created_at
FROM environments w;
CREATE TEMP TABLE used_environments AS
    SELECT environment AS id FROM environments WHERE environment IS NOT NULL
    UNION SELECT e.id FROM legacy_environments e
    WHERE e.is_default = 1 AND EXISTS (
        SELECT 1 FROM environments w WHERE w.environment IS NULL
    );
DROP TABLE environments;
ALTER TABLE environments_next RENAME TO environments;
CREATE UNIQUE INDEX environments_default ON environments (is_default) WHERE is_default = 1;
DROP INDEX workspace_volumes_volume;
ALTER TABLE workspace_volumes RENAME TO environment_volumes;
ALTER TABLE environment_volumes RENAME COLUMN workspace TO environment;
CREATE INDEX environment_volumes_volume ON environment_volumes (volume);
DROP INDEX workspace_git_credentials_credential;
ALTER TABLE workspace_git_credentials RENAME TO environment_git_credentials;
ALTER TABLE environment_git_credentials RENAME COLUMN workspace TO environment;
CREATE INDEX environment_git_credentials_credential ON environment_git_credentials (credential);
DELETE FROM environment_git_credentials WHERE rowid IN (
    SELECT g.rowid FROM environment_git_credentials g
    JOIN git_credentials c ON c.id = g.credential
    WHERE EXISTS (
        SELECT 1 FROM environment_git_credentials h
        JOIN git_credentials d ON d.id = h.credential
        WHERE h.environment = g.environment AND d.provider = c.provider AND h.position < g.position
    )
);
DROP INDEX workspace_secrets_secret;
ALTER TABLE workspace_secrets RENAME TO environment_secrets;
ALTER TABLE environment_secrets RENAME COLUMN workspace TO environment;
CREATE INDEX environment_secrets_secret ON environment_secrets (secret);
DROP INDEX workspace_secret_files_secret;
ALTER TABLE workspace_secret_files RENAME TO environment_secret_files;
ALTER TABLE environment_secret_files RENAME COLUMN workspace TO environment;
CREATE INDEX environment_secret_files_secret ON environment_secret_files (secret);
ALTER TABLE codespaces RENAME COLUMN workspace TO environment;
ALTER TABLE codespaces ADD COLUMN name TEXT NOT NULL DEFAULT '';
CREATE TABLE notes_next (
    environment INTEGER NOT NULL REFERENCES environments (id) ON DELETE CASCADE,
    directory TEXT NOT NULL,
    text TEXT NOT NULL,
    updated_at INTEGER NOT NULL,
    revision INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (environment, directory)
);
";

const DETACH_WORKSPACES_END_SQL: &str = "
DROP TABLE notes;
ALTER TABLE notes_next RENAME TO notes;
DROP TABLE workspace_repositories;
DROP TABLE used_environments;
DROP TABLE legacy_environments;
ALTER TABLE codespaces DROP COLUMN branch;
ALTER TABLE codespaces DROP COLUMN base_branch;
ALTER TABLE codespaces DROP COLUMN repositories;
";

fn name_from_branch(branch: &str) -> Option<String> {
    let last = branch.rsplit('/').next().unwrap_or(branch);
    let mut name = String::new();
    for c in last.chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            name.push(c);
        } else if !name.is_empty() && !name.ends_with('-') {
            name.push('-');
        }
    }
    let name = name
        .trim_start_matches(|c: char| !c.is_ascii_lowercase())
        .chars()
        .take(32)
        .collect::<String>();
    let name = name.trim_end_matches('-').to_owned();
    valid_name(&name).then_some(name)
}

fn unique_name(base: String, taken: &mut BTreeSet<String>) -> String {
    let mut name = base.clone();
    let mut n = 2;
    while taken.contains(&name) {
        name = format!("{base}-{n}");
        n += 1;
    }
    taken.insert(name.clone());
    name
}

pub(super) fn detach_workspaces(tx: &Transaction<'_>) -> StoreResult<()> {
    let notes: Vec<(i64, String, i64, i64)> = tx
        .prepare("SELECT workspace, text, updated_at, revision FROM notes")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    for (environment, text, updated_at, revision) in notes {
        let directories: Vec<String> = tx
            .prepare("SELECT directory FROM workspace_repositories WHERE workspace = ?1")?
            .query_map([environment], |r| r.get(0))?
            .collect::<Result<Vec<_>, _>>()?;
        let directory = match directories.as_slice() {
            [one] => format!("{WORKSPACES_ROOT}/{one}"),
            _ => WORKSPACES_ROOT.to_owned(),
        };
        tx.execute(
            "INSERT INTO notes_next (environment, directory, text, updated_at, revision)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![environment, directory, text, updated_at, revision],
        )?;
    }
    let codespaces: Vec<(String, i64, String)> = tx
        .prepare("SELECT id, environment, branch FROM codespaces ORDER BY created_at, id")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    let mut taken: BTreeMap<i64, BTreeSet<String>> = BTreeMap::new();
    for (id, environment, branch) in codespaces {
        let base = name_from_branch(&branch).unwrap_or_else(|| id.clone());
        let name = unique_name(base, taken.entry(environment).or_default());
        tx.execute(
            "UPDATE codespaces SET name = ?1 WHERE id = ?2",
            params![name, id],
        )?;
    }
    let hosts: Vec<i64> = tx
        .prepare("SELECT peer FROM hosts")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<Vec<_>, _>>()?;
    if let [host] = hosts.as_slice() {
        let unused: Vec<(String, String, i64, i64)> = tx
            .prepare(
                "SELECT e.name, e.data, e.created_at, e.updated_at FROM legacy_environments e
                 WHERE e.id NOT IN (SELECT id FROM used_environments)
                 ORDER BY e.name",
            )?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        let mut names: BTreeSet<String> = tx
            .prepare("SELECT name FROM environments")?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        for (name, data, created_at, updated_at) in unused {
            let name = unique_name(name, &mut names);
            tx.execute(
                "INSERT INTO environments (name, host, data, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![name, host, data, created_at, updated_at],
            )?;
        }
    }
    tx.execute_batch(DETACH_WORKSPACES_END_SQL)?;
    let broken: Option<String> = tx
        .query_row("PRAGMA foreign_key_check", [], |r| r.get(0))
        .optional()?;
    if let Some(table) = broken {
        return Err(StoreError::Conflict(format!(
            "the migration to environments left a broken reference in {table}"
        )));
    }
    Ok(())
}

impl From<&EnvironmentRow> for NamedEnvironment {
    fn from(row: &EnvironmentRow) -> Self {
        Self {
            name: row.name.clone(),
            environment: row.environment(),
            default: row.default,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

fn lookup(tx: &Transaction<'_>, sql: &str, name: &str, what: &str) -> StoreResult<i64> {
    tx.query_row(sql, [name], |r| r.get(0))
        .optional()?
        .ok_or_else(|| StoreError::Conflict(format!("there is no {what} {name}")))
}

fn open_codespaces(tx: &Transaction<'_>, environment: i64) -> StoreResult<Vec<String>> {
    Ok(tx
        .prepare(
            "SELECT name FROM codespaces WHERE environment = ?1 AND state != 'closed' ORDER BY name",
        )?
        .query_map([environment], |r| r.get(0))?
        .collect::<Result<Vec<_>, _>>()?)
}

impl Store {
    fn environment_rows(
        &self,
        filter: &str,
        args: &[&dyn rusqlite::ToSql],
    ) -> StoreResult<Vec<EnvironmentRow>> {
        let conn = self.conn();
        type Raw = (EnvironmentRow, String);
        let rows: Vec<Raw> = conn
            .prepare(&format!(
                "SELECT e.id, e.name, e.host, p.label, e.data, s.name, e.cpus, e.memory_mib,
                        e.startup_script, e.is_default, e.created_at, e.updated_at
                 FROM environments e JOIN peers p ON p.id = e.host
                 LEFT JOIN presets s ON s.id = e.preset {filter} ORDER BY e.name"
            ))?
            .query_map(args, |row| {
                Ok((
                    EnvironmentRow {
                        id: to_u64(row.get(0)?),
                        name: row.get(1)?,
                        host: to_u64(row.get(2)?),
                        host_name: row.get(3)?,
                        image: Image::default(),
                        volumes: Vec::new(),
                        defaults: EnvironmentDefaults {
                            preset: row.get(5)?,
                            cpus: row
                                .get::<_, Option<i64>>(6)?
                                .and_then(|cpus| u32::try_from(cpus).ok()),
                            memory_mib: row.get::<_, Option<i64>>(7)?.map(to_u64),
                        },
                        access: EnvironmentAccess::default(),
                        startup_script: row.get(8)?,
                        default: row.get(9)?,
                        created_at: to_u64(row.get(10)?),
                        updated_at: to_u64(row.get(11)?),
                    },
                    row.get(4)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(|(mut row, data)| {
                row.image = serde_json::from_str(&data)
                    .map_err(|_| StoreError::Malformed("environment"))?;
                row.volumes = environment_volumes(&conn, row.id)?;
                row.access = environment_access(&conn, to_i64(row.id))?;
                Ok(row)
            })
            .collect()
    }

    pub fn environments(&self) -> StoreResult<Vec<EnvironmentRow>> {
        self.environment_rows("", &[])
    }

    pub fn environment_by_name(&self, name: &str) -> StoreResult<Option<EnvironmentRow>> {
        Ok(self
            .environment_rows("WHERE e.name = ?1", &[&name])?
            .into_iter()
            .next())
    }

    pub fn environment(&self, id: u64) -> StoreResult<Option<EnvironmentRow>> {
        Ok(self
            .environment_rows("WHERE e.id = ?1", &[&to_i64(id)])?
            .into_iter()
            .next())
    }

    pub fn host_environments(&self, host: u64) -> StoreResult<Vec<EnvironmentRow>> {
        self.environment_rows("WHERE e.host = ?1", &[&to_i64(host)])
    }

    pub fn default_environment(&self) -> StoreResult<Option<EnvironmentRow>> {
        Ok(self
            .environment_rows("WHERE e.is_default = 1", &[])?
            .into_iter()
            .next())
    }

    pub fn set_default_environment(&self, name: Option<&str>) -> StoreResult<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        if let Some(name) = name {
            let found = tx
                .query_row("SELECT 1 FROM environments WHERE name = ?1", [name], |_| {
                    Ok(())
                })
                .optional()?;
            if found.is_none() {
                return Ok(false);
            }
        }
        tx.execute(
            "UPDATE environments SET is_default = 0 WHERE is_default = 1",
            [],
        )?;
        if let Some(name) = name {
            tx.execute(
                "UPDATE environments SET is_default = 1 WHERE name = ?1",
                [name],
            )?;
        }
        tx.commit()?;
        Ok(true)
    }

    pub fn set_environment(
        &self,
        name: &str,
        host: u64,
        environment: &Environment,
    ) -> StoreResult<EnvironmentRow> {
        let now = to_i64(now_unix());
        let data = serde_json::to_string(&environment.image).unwrap_or_else(|_| "{}".to_owned());
        {
            let mut conn = self.conn();
            let tx = conn.transaction()?;
            for feature in &environment.image.features {
                lookup(
                    &tx,
                    "SELECT id FROM features WHERE name = ?1",
                    feature,
                    "feature",
                )?;
            }
            let preset = match &environment.defaults.preset {
                Some(preset) => Some(lookup(
                    &tx,
                    "SELECT id FROM presets WHERE name = ?1",
                    preset,
                    "preset",
                )?),
                None => None,
            };
            let current: Option<(i64, i64)> = tx
                .query_row(
                    "SELECT id, host FROM environments WHERE name = ?1",
                    [name],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let id = match current {
                Some((id, current_host)) => {
                    if current_host != to_i64(host) {
                        let open = open_codespaces(&tx, id)?;
                        if !open.is_empty() {
                            return Err(StoreError::Conflict(format!(
                                "the codespaces {} of the environment {name} are open; close them before you change the host",
                                open.join(", ")
                            )));
                        }
                    }
                    tx.execute(
                        "UPDATE environments SET host = ?1, data = ?2, preset = ?3, cpus = ?4,
                             memory_mib = ?5, startup_script = ?6, updated_at = ?7
                         WHERE id = ?8",
                        params![
                            to_i64(host),
                            data,
                            preset,
                            environment.defaults.cpus.map(i64::from),
                            environment.defaults.memory_mib.map(to_i64),
                            environment.startup_script,
                            now,
                            id
                        ],
                    )?;
                    id
                }
                None => {
                    tx.execute(
                        "INSERT INTO environments (name, host, data, preset, cpus, memory_mib,
                             startup_script, created_at, updated_at)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
                        params![
                            name,
                            to_i64(host),
                            data,
                            preset,
                            environment.defaults.cpus.map(i64::from),
                            environment.defaults.memory_mib.map(to_i64),
                            environment.startup_script,
                            now
                        ],
                    )?;
                    tx.last_insert_rowid()
                }
            };
            put_environment_volumes(&tx, id, host, &environment.volumes)?;
            put_environment_access(&tx, id, &environment.access)?;
            tx.commit()?;
        }
        self.environment_by_name(name)?
            .ok_or(StoreError::Malformed("environment"))
    }

    pub fn rename_environment(
        &self,
        name: &str,
        new_name: &str,
    ) -> StoreResult<Option<EnvironmentRow>> {
        let id = {
            let mut conn = self.conn();
            let tx = conn.transaction()?;
            let Some(id) = tx
                .query_row("SELECT id FROM environments WHERE name = ?1", [name], |r| {
                    r.get::<_, i64>(0)
                })
                .optional()?
            else {
                return Ok(None);
            };
            let taken = tx
                .query_row(
                    "SELECT 1 FROM environments WHERE name = ?1 AND id != ?2",
                    params![new_name, id],
                    |_| Ok(()),
                )
                .optional()?;
            if taken.is_some() {
                return Err(StoreError::Conflict(format!(
                    "an environment has the name {new_name} already"
                )));
            }
            tx.execute(
                "UPDATE environments SET name = ?1, updated_at = ?2 WHERE id = ?3",
                params![new_name, to_i64(now_unix()), id],
            )?;
            tx.commit()?;
            id
        };
        self.environment(to_u64(id))
    }

    pub fn copy_environment(
        &self,
        from: &str,
        name: &str,
        notes: bool,
    ) -> StoreResult<Option<EnvironmentRow>> {
        {
            let mut conn = self.conn();
            let tx = conn.transaction()?;
            let Some(source) = tx
                .query_row("SELECT id FROM environments WHERE name = ?1", [from], |r| {
                    r.get::<_, i64>(0)
                })
                .optional()?
            else {
                return Ok(None);
            };
            let taken = tx
                .query_row("SELECT 1 FROM environments WHERE name = ?1", [name], |_| {
                    Ok(())
                })
                .optional()?;
            if taken.is_some() {
                return Err(StoreError::Conflict(format!(
                    "an environment has the name {name} already"
                )));
            }
            tx.execute(
                "INSERT INTO environments (name, host, data, preset, cpus, memory_mib,
                     startup_script, created_at, updated_at)
                 SELECT ?1, host, data, preset, cpus, memory_mib, startup_script, ?2, ?2
                 FROM environments WHERE id = ?3",
                params![name, to_i64(now_unix()), source],
            )?;
            let id = tx.last_insert_rowid();
            let mut tables = vec![
                ("environment_volumes", "position, volume, path, read_only"),
                ("environment_git_credentials", "position, credential"),
                ("environment_secrets", "variable, secret"),
                ("environment_secret_files", "path, secret"),
            ];
            if notes {
                tables.push(("notes", "directory, text, updated_at, revision"));
            }
            for (table, columns) in tables {
                tx.execute(
                    &format!(
                        "INSERT INTO {table} (environment, {columns})
                         SELECT ?1, {columns} FROM {table} WHERE environment = ?2"
                    ),
                    params![id, source],
                )?;
            }
            tx.commit()?;
        }
        self.environment_by_name(name)
    }

    pub fn delete_environment(&self, name: &str) -> StoreResult<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let Some(id) = tx
            .query_row("SELECT id FROM environments WHERE name = ?1", [name], |r| {
                r.get::<_, i64>(0)
            })
            .optional()?
        else {
            return Ok(false);
        };
        let open = open_codespaces(&tx, id)?;
        if !open.is_empty() {
            return Err(StoreError::Conflict(format!(
                "the codespaces {} use this environment; close them first",
                open.join(", ")
            )));
        }
        tx.execute("DELETE FROM codespaces WHERE environment = ?1", [id])?;
        tx.execute("DELETE FROM environments WHERE id = ?1", [id])?;
        tx.commit()?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seal::MasterKey;
    use loom_oracle_proto::{Role, VolumeKind};

    fn store() -> Store {
        let store = Store::open_in_memory().unwrap();
        store.unlock(&MasterKey::generate()).unwrap();
        store
    }

    fn full_environment(store: &Store) -> (u64, Environment) {
        let (host, _) = store.add_peer(Role::Host, "box", &[1; 32], None).unwrap();
        store
            .create_volume(host.id, "cache", VolumeKind::Incus, Some(128), None)
            .unwrap();
        store.put_secret("token", "abcdefghijkl").unwrap();
        let mut environment = Environment {
            image: Image {
                base_image: Some("images:debian/13".into()),
                ..Image::default()
            },
            volumes: vec![EnvironmentVolume {
                volume: "cache".into(),
                path: "/home/dev/.cache".into(),
                read_only: true,
            }],
            defaults: EnvironmentDefaults {
                preset: None,
                cpus: Some(3),
                memory_mib: Some(2048),
            },
            startup_script: Some("git clone x".into()),
            ..Environment::default()
        };
        environment
            .access
            .secrets
            .insert("TOKEN".into(), "token".into());
        environment
            .access
            .secret_files
            .insert("~/.npmrc".into(), "token".into());
        (host.id, environment)
    }

    #[test]
    fn environments_keep_their_id_when_they_get_a_new_name() {
        let store = store();
        let (host, environment) = full_environment(&store);
        let acme = store.set_environment("acme", host, &environment).unwrap();
        store.set_environment("beta", host, &environment).unwrap();
        store.set_default_environment(Some("acme")).unwrap();
        store
            .set_notes(acme.id, "/workspaces", "notes", None)
            .unwrap();

        assert!(matches!(
            store.rename_environment("acme", "beta"),
            Err(StoreError::Conflict(_))
        ));
        assert!(store.rename_environment("none", "other").unwrap().is_none());
        let renamed = store.rename_environment("acme", "gamma").unwrap().unwrap();
        assert_eq!(renamed.id, acme.id);
        assert_eq!(renamed.name, "gamma");
        assert!(renamed.default);
        assert_eq!(renamed.environment(), acme.environment());
        assert!(store.environment_by_name("acme").unwrap().is_none());
        assert_eq!(
            store.notes(acme.id, "/workspaces").unwrap().unwrap().text,
            "notes"
        );
    }

    #[test]
    fn a_copy_of_an_environment_gets_its_fields_and_optionally_its_notes() {
        let store = store();
        let (host, environment) = full_environment(&store);
        let acme = store.set_environment("acme", host, &environment).unwrap();
        store.set_default_environment(Some("acme")).unwrap();
        store
            .set_notes(acme.id, "/workspaces/server", "notes", None)
            .unwrap();

        assert!(matches!(
            store.copy_environment("acme", "acme", false),
            Err(StoreError::Conflict(_))
        ));
        assert!(
            store
                .copy_environment("none", "copy", false)
                .unwrap()
                .is_none()
        );
        let plain = store
            .copy_environment("acme", "plain", false)
            .unwrap()
            .unwrap();
        assert_ne!(plain.id, acme.id);
        assert_eq!(plain.environment(), acme.environment());
        assert!(!plain.default);
        assert!(store.environment_notes(plain.id).unwrap().is_empty());

        let with_notes = store
            .copy_environment("acme", "noted", true)
            .unwrap()
            .unwrap();
        assert_eq!(with_notes.environment(), acme.environment());
        let notes = store.environment_notes(with_notes.id).unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].directory, "/workspaces/server");
        assert_eq!(notes[0].text, "notes");
        assert_eq!(store.environment_notes(acme.id).unwrap().len(), 1);
    }

    #[test]
    fn branches_become_codespace_names() {
        assert_eq!(name_from_branch("loom/abc123").as_deref(), Some("abc123"));
        assert_eq!(
            name_from_branch("feature/Fix_Login").as_deref(),
            Some("fix-login")
        );
        assert_eq!(name_from_branch("1234").as_deref(), None);
        assert_eq!(name_from_branch("").as_deref(), None);
        let mut taken = BTreeSet::new();
        assert_eq!(unique_name("a".into(), &mut taken), "a");
        assert_eq!(unique_name("a".into(), &mut taken), "a-2");
    }
}
