use std::collections::BTreeMap;

use loom_oracle_proto::{DockerSettings, Environment, HostEnvironment, NamedEnvironment};
use rusqlite::{OptionalExtension, Transaction, params};
use serde::Deserialize;

use super::{Store, StoreError, StoreResult, now_unix, to_i64, to_u64};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvironmentRow {
    pub id: u64,
    pub name: String,
    pub environment: Environment,
    pub default: bool,
    pub created_at: u64,
    pub updated_at: u64,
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
        let env = Environment {
            base_image: legacy.base_image,
            setup_script: legacy.setup_script,
            variables: legacy.variables,
            features: Vec::new(),
        };
        if env != Environment::default() {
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

impl From<&EnvironmentRow> for NamedEnvironment {
    fn from(row: &EnvironmentRow) -> Self {
        Self {
            name: row.name.clone(),
            environment: row.environment.clone(),
            default: row.default,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

impl Store {
    fn environment_rows(
        &self,
        filter: &str,
        args: &[&dyn rusqlite::ToSql],
    ) -> StoreResult<Vec<EnvironmentRow>> {
        let conn = self.conn();
        let rows = conn
            .prepare(&format!(
                "SELECT id, name, data, is_default, created_at, updated_at FROM environments {filter} ORDER BY name"
            ))?
            .query_map(args, |row| {
                Ok((
                    to_u64(row.get(0)?),
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, bool>(3)?,
                    to_u64(row.get(4)?),
                    to_u64(row.get(5)?),
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(|(id, name, data, default, created_at, updated_at)| {
                let environment = serde_json::from_str(&data)
                    .map_err(|_| StoreError::Malformed("environment"))?;
                Ok(EnvironmentRow {
                    id,
                    name,
                    environment,
                    default,
                    created_at,
                    updated_at,
                })
            })
            .collect()
    }

    pub fn environments(&self) -> StoreResult<Vec<EnvironmentRow>> {
        self.environment_rows("", &[])
    }

    pub fn environment_by_name(&self, name: &str) -> StoreResult<Option<EnvironmentRow>> {
        Ok(self
            .environment_rows("WHERE name = ?1", &[&name])?
            .into_iter()
            .next())
    }

    pub fn default_environment(&self) -> StoreResult<Option<EnvironmentRow>> {
        Ok(self
            .environment_rows("WHERE is_default = 1", &[])?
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
        environment: &Environment,
    ) -> StoreResult<EnvironmentRow> {
        let now = to_i64(now_unix());
        let data = serde_json::to_string(environment).unwrap_or_else(|_| "{}".to_owned());
        {
            let mut conn = self.conn();
            let tx = conn.transaction()?;
            for feature in &environment.features {
                let found = tx
                    .query_row("SELECT 1 FROM features WHERE name = ?1", [feature], |_| {
                        Ok(())
                    })
                    .optional()?;
                if found.is_none() {
                    return Err(StoreError::Conflict(format!(
                        "no feature has the name {feature}"
                    )));
                }
            }
            tx.execute(
                "INSERT INTO environments (name, data, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?3)
                 ON CONFLICT (name) DO UPDATE SET data = excluded.data, updated_at = excluded.updated_at",
                params![name, data, now],
            )?;
            tx.commit()?;
        }
        self.environment_by_name(name)?
            .ok_or(StoreError::Malformed("environment"))
    }

    pub fn delete_environment(&self, name: &str) -> StoreResult<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let Some((id, default)) = tx
            .query_row(
                "SELECT id, is_default FROM environments WHERE name = ?1",
                [name],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, bool>(1)?)),
            )
            .optional()?
        else {
            return Ok(false);
        };
        let workspaces = tx
            .prepare("SELECT name FROM workspaces WHERE environment = ?1 ORDER BY name")?
            .query_map([id], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        if !workspaces.is_empty() {
            return Err(StoreError::Conflict(format!(
                "the workspaces {} use this environment",
                workspaces.join(", ")
            )));
        }
        if default {
            let workspaces = tx
                .prepare("SELECT name FROM workspaces WHERE environment IS NULL ORDER BY name")?
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            if !workspaces.is_empty() {
                return Err(StoreError::Conflict(format!(
                    "the workspaces {} use this environment as the default environment",
                    workspaces.join(", ")
                )));
            }
        }
        tx.execute("DELETE FROM environments WHERE id = ?1", [id])?;
        tx.commit()?;
        Ok(true)
    }
}
