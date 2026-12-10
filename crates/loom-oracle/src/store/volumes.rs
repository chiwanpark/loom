use std::collections::{BTreeMap, BTreeSet};

use loom_oracle_proto::{CodespaceState, EnvironmentVolume, InstanceVolume, VolumeKind};
use rusqlite::{OptionalExtension, Row, Transaction, params};

use super::{Store, StoreError, StoreResult, now_unix, to_i64, to_u64};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeRow {
    pub id: u64,
    pub host: u64,
    pub host_name: String,
    pub name: String,
    pub kind: VolumeKind,
    pub size_mib: Option<u64>,
    pub path: Option<String>,
    pub created_on_host: bool,
    pub created_at: u64,
}

pub(super) fn scope_volumes_to_hosts(tx: &Transaction<'_>) -> StoreResult<()> {
    struct OldVolume {
        id: i64,
        name: String,
        kind: String,
        size_mib: Option<i64>,
        path: Option<String>,
        created_at: i64,
    }

    let old_volumes = tx
        .prepare("SELECT id, name, kind, size_mib, path, created_at FROM volumes ORDER BY id")?
        .query_map([], |r| {
            Ok(OldVolume {
                id: r.get(0)?,
                name: r.get(1)?,
                kind: r.get(2)?,
                size_mib: r.get(3)?,
                path: r.get(4)?,
                created_at: r.get(5)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let volume_hosts: Vec<(i64, i64)> = tx
        .prepare("SELECT volume, host FROM volume_hosts ORDER BY volume, host")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    let workspace_mounts: Vec<(i64, i64, i64)> = tx
        .prepare(
            "SELECT wv.volume, wv.workspace, w.host
             FROM workspace_volumes wv JOIN workspaces w ON w.id = wv.workspace",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    let codespace_mounts: Vec<(i64, String, i64)> = tx
        .prepare(
            "SELECT cv.volume, cv.codespace, c.host
             FROM codespace_volumes cv JOIN codespaces c ON c.id = cv.codespace",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<Vec<_>, _>>()?;

    let mut host_labels: BTreeMap<i64, String> = BTreeMap::new();
    for row in tx
        .prepare("SELECT id, label FROM peers WHERE role = 'host'")?
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
    {
        let (id, label) = row?;
        host_labels.insert(id, label);
    }

    tx.execute_batch(
        "CREATE TABLE volumes_new (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             host INTEGER NOT NULL REFERENCES hosts (peer),
             name TEXT NOT NULL,
             kind TEXT NOT NULL,
             size_mib INTEGER,
             path TEXT,
             created_on_host INTEGER NOT NULL DEFAULT 0,
             created_at INTEGER NOT NULL,
             UNIQUE (host, name)
         );
         CREATE INDEX volumes_host ON volumes_new (host);",
    )?;

    let mut mapping: BTreeMap<(i64, i64), i64> = BTreeMap::new();
    let mut only_host_for: BTreeMap<i64, i64> = BTreeMap::new();
    for vol in &old_volumes {
        let created_hosts: BTreeSet<i64> = volume_hosts
            .iter()
            .filter(|(v, _)| *v == vol.id)
            .map(|(_, h)| *h)
            .collect();
        let ws_hosts: BTreeSet<i64> = workspace_mounts
            .iter()
            .filter(|(v, _, _)| *v == vol.id)
            .map(|(_, _, h)| *h)
            .collect();
        let cs_hosts: BTreeSet<i64> = codespace_mounts
            .iter()
            .filter(|(v, _, _)| *v == vol.id)
            .map(|(_, _, h)| *h)
            .collect();
        let mut targets: BTreeSet<i64> = created_hosts.iter().copied().collect();
        if targets.is_empty() {
            targets.extend(ws_hosts.iter().copied());
            targets.extend(cs_hosts.iter().copied());
        } else {
            for host in ws_hosts.union(&cs_hosts) {
                targets.insert(*host);
            }
        }
        if targets.is_empty() {
            if host_labels.len() == 1 {
                targets.extend(host_labels.keys().copied());
            } else {
                return Err(StoreError::Conflict(format!(
                    "cannot assign a host to the unused volume {}",
                    vol.name
                )));
            }
        }
        if targets.len() == 1 {
            only_host_for.insert(vol.id, *targets.iter().next().unwrap());
        }
        for host in targets {
            let created = i64::from(created_hosts.contains(&host));
            tx.execute(
                "INSERT INTO volumes_new (host, name, kind, size_mib, path, created_on_host, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    host,
                    vol.name,
                    vol.kind,
                    vol.size_mib,
                    vol.path,
                    created,
                    vol.created_at
                ],
            )?;
            mapping.insert((vol.id, host), tx.last_insert_rowid());
        }
    }

    let ws_rows = tx
        .prepare(
            "SELECT wv.workspace, wv.position, wv.volume, w.host, wv.path, wv.read_only
             FROM workspace_volumes wv JOIN workspaces w ON w.id = wv.workspace",
        )?
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, bool>(5)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let cs_rows = tx
        .prepare(
            "SELECT cv.codespace, cv.volume, c.host
             FROM codespace_volumes cv JOIN codespaces c ON c.id = cv.codespace",
        )?
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;

    tx.execute_batch(
        "DROP TABLE workspace_volumes;
         DROP TABLE codespace_volumes;
         DROP TABLE volume_hosts;
         DROP TABLE volumes;
         ALTER TABLE volumes_new RENAME TO volumes;
         CREATE TABLE workspace_volumes (
             workspace INTEGER NOT NULL REFERENCES workspaces (id) ON DELETE CASCADE,
             position INTEGER NOT NULL,
             volume INTEGER NOT NULL REFERENCES volumes (id),
             path TEXT NOT NULL,
             read_only INTEGER NOT NULL,
             PRIMARY KEY (workspace, position)
         );
         CREATE INDEX workspace_volumes_volume ON workspace_volumes (volume);
         CREATE TABLE codespace_volumes (
             codespace TEXT NOT NULL REFERENCES codespaces (id) ON DELETE CASCADE,
             volume INTEGER NOT NULL REFERENCES volumes (id) ON DELETE CASCADE,
             PRIMARY KEY (codespace, volume)
         );
         CREATE INDEX codespace_volumes_volume ON codespace_volumes (volume);",
    )?;

    for (workspace, position, old_vol, host, path, read_only) in ws_rows {
        let new_vol = mapping
            .get(&(old_vol, host))
            .copied()
            .or_else(|| {
                only_host_for
                    .get(&old_vol)
                    .and_then(|h| mapping.get(&(old_vol, *h)).copied())
            })
            .ok_or(StoreError::Malformed("migrated workspace volume"))?;
        tx.execute(
            "INSERT INTO workspace_volumes (workspace, position, volume, path, read_only)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![workspace, position, new_vol, path, read_only],
        )?;
    }
    for (codespace, old_vol, host) in cs_rows {
        let new_vol = mapping
            .get(&(old_vol, host))
            .copied()
            .ok_or(StoreError::Malformed("migrated codespace volume"))?;
        tx.execute(
            "INSERT INTO codespace_volumes (codespace, volume) VALUES (?1, ?2)",
            params![codespace, new_vol],
        )?;
    }
    Ok(())
}

fn volume_row(row: &Row<'_>) -> rusqlite::Result<VolumeRow> {
    Ok(VolumeRow {
        id: to_u64(row.get(0)?),
        host: to_u64(row.get(1)?),
        host_name: row.get(2)?,
        name: row.get(3)?,
        kind: VolumeKind::parse(&row.get::<_, String>(4)?),
        size_mib: row.get::<_, Option<i64>>(5)?.map(to_u64),
        path: row.get(6)?,
        created_on_host: row.get(7)?,
        created_at: to_u64(row.get(8)?),
    })
}

pub(super) fn environment_volumes(
    conn: &rusqlite::Connection,
    environment: u64,
) -> StoreResult<Vec<EnvironmentVolume>> {
    let rows = conn
        .prepare(
            "SELECT v.name, e.path, e.read_only FROM environment_volumes e
             JOIN volumes v ON v.id = e.volume WHERE e.environment = ?1 ORDER BY e.position",
        )?
        .query_map([to_i64(environment)], |row| {
            Ok(EnvironmentVolume {
                volume: row.get(0)?,
                path: row.get(1)?,
                read_only: row.get(2)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn volume_on_host(tx: &Transaction<'_>, host: u64, name: &str) -> StoreResult<i64> {
    tx.query_row(
        "SELECT id FROM volumes WHERE host = ?1 AND name = ?2",
        params![to_i64(host), name],
        |r| r.get(0),
    )
    .optional()?
    .ok_or_else(|| StoreError::Conflict(format!("the host has no volume {name}")))
}

pub(super) fn put_environment_volumes(
    tx: &Transaction<'_>,
    environment: i64,
    host: u64,
    volumes: &[EnvironmentVolume],
) -> StoreResult<()> {
    tx.execute(
        "DELETE FROM environment_volumes WHERE environment = ?1",
        [environment],
    )?;
    for (position, volume) in volumes.iter().enumerate() {
        let id = volume_on_host(tx, host, &volume.volume)?;
        tx.execute(
            "INSERT INTO environment_volumes (environment, position, volume, path, read_only)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                environment,
                position as i64,
                id,
                volume.path,
                volume.read_only
            ],
        )?;
    }
    Ok(())
}

pub(super) fn put_codespace_volumes(
    tx: &Transaction<'_>,
    codespace: &str,
    host: u64,
    volumes: &[InstanceVolume],
) -> StoreResult<()> {
    for volume in volumes {
        let id = volume_on_host(tx, host, &volume.name)?;
        tx.execute(
            "INSERT INTO codespace_volumes (codespace, volume) VALUES (?1, ?2)",
            params![codespace, id],
        )?;
        if volume.kind == VolumeKind::Incus {
            tx.execute("UPDATE volumes SET created_on_host = 1 WHERE id = ?1", [id])?;
        }
    }
    Ok(())
}

impl Store {
    fn volume_rows(
        &self,
        filter: &str,
        args: &[&dyn rusqlite::ToSql],
    ) -> StoreResult<Vec<VolumeRow>> {
        let conn = self.conn();
        let rows = conn
            .prepare(&format!(
                "SELECT v.id, v.host, p.label, v.name, v.kind, v.size_mib, v.path, v.created_on_host, v.created_at
                 FROM volumes v JOIN peers p ON p.id = v.host {filter} ORDER BY p.label, v.name"
            ))?
            .query_map(args, volume_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn volumes(&self) -> StoreResult<Vec<VolumeRow>> {
        self.volume_rows("", &[])
    }

    pub fn volumes_of_host(&self, host: u64) -> StoreResult<Vec<VolumeRow>> {
        self.volume_rows("WHERE v.host = ?1", &[&to_i64(host)])
    }

    pub fn volume(&self, host: u64, name: &str) -> StoreResult<Option<VolumeRow>> {
        Ok(self
            .volume_rows("WHERE v.host = ?1 AND v.name = ?2", &[&to_i64(host), &name])?
            .into_iter()
            .next())
    }

    pub fn create_volume(
        &self,
        host: u64,
        name: &str,
        kind: VolumeKind,
        size_mib: Option<u64>,
        path: Option<&str>,
    ) -> StoreResult<VolumeRow> {
        let inserted = self.conn().execute(
            "INSERT INTO volumes (host, name, kind, size_mib, path, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (host, name) DO NOTHING",
            params![
                to_i64(host),
                name,
                kind.as_str(),
                size_mib.map(to_i64),
                path,
                to_i64(now_unix())
            ],
        )?;
        if inserted == 0 {
            return Err(StoreError::Conflict(format!(
                "a volume on this host has the name {name} already"
            )));
        }
        self.volume(host, name)?
            .ok_or(StoreError::Malformed("new volume"))
    }

    pub fn check_volume_delete(&self, id: u64) -> StoreResult<()> {
        let conn = self.conn();
        let environments = conn
            .prepare(
                "SELECT DISTINCT e.name FROM environment_volumes v JOIN environments e ON e.id = v.environment
                 WHERE v.volume = ?1 ORDER BY e.name",
            )?
            .query_map([to_i64(id)], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        if !environments.is_empty() {
            return Err(StoreError::Conflict(format!(
                "the environments {} use this volume",
                environments.join(", ")
            )));
        }
        let codespaces = conn
            .prepare(
                "SELECT c.id FROM codespace_volumes v JOIN codespaces c ON c.id = v.codespace
                 WHERE v.volume = ?1 AND c.state != ?2 ORDER BY c.id",
            )?
            .query_map(params![to_i64(id), CodespaceState::Closed.as_str()], |r| {
                r.get::<_, String>(0)
            })?
            .collect::<Result<Vec<_>, _>>()?;
        if !codespaces.is_empty() {
            return Err(StoreError::Conflict(format!(
                "the codespaces {} use this volume; close them first",
                codespaces.join(", ")
            )));
        }
        Ok(())
    }

    pub fn mark_volume_removed(&self, id: u64) -> StoreResult<()> {
        self.conn().execute(
            "UPDATE volumes SET created_on_host = 0 WHERE id = ?1",
            [to_i64(id)],
        )?;
        Ok(())
    }

    pub fn delete_volume(&self, id: u64) -> StoreResult<()> {
        self.check_volume_delete(id)?;
        self.conn()
            .execute("DELETE FROM volumes WHERE id = ?1", [to_i64(id)])?;
        Ok(())
    }
}
