use loom_oracle_proto::{Environment, Feature, NamedFeature};
use rusqlite::{OptionalExtension, params};

use super::{Store, StoreError, StoreResult, now_unix, to_i64, to_u64};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeatureRow {
    pub id: u64,
    pub name: String,
    pub feature: Feature,
    pub created_at: u64,
    pub updated_at: u64,
}

impl From<&FeatureRow> for NamedFeature {
    fn from(row: &FeatureRow) -> Self {
        Self {
            name: row.name.clone(),
            feature: row.feature.clone(),
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

impl Store {
    fn feature_rows(
        &self,
        filter: &str,
        args: &[&dyn rusqlite::ToSql],
    ) -> StoreResult<Vec<FeatureRow>> {
        let conn = self.conn();
        let rows = conn
            .prepare(&format!(
                "SELECT id, name, data, created_at, updated_at FROM features {filter} ORDER BY name"
            ))?
            .query_map(args, |row| {
                Ok((
                    to_u64(row.get(0)?),
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    to_u64(row.get(3)?),
                    to_u64(row.get(4)?),
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(|(id, name, data, created_at, updated_at)| {
                let feature =
                    serde_json::from_str(&data).map_err(|_| StoreError::Malformed("feature"))?;
                Ok(FeatureRow {
                    id,
                    name,
                    feature,
                    created_at,
                    updated_at,
                })
            })
            .collect()
    }

    pub fn features(&self) -> StoreResult<Vec<FeatureRow>> {
        self.feature_rows("", &[])
    }

    pub fn feature_by_name(&self, name: &str) -> StoreResult<Option<FeatureRow>> {
        Ok(self
            .feature_rows("WHERE name = ?1", &[&name])?
            .into_iter()
            .next())
    }

    pub fn set_feature(&self, name: &str, feature: &Feature) -> StoreResult<FeatureRow> {
        let now = to_i64(now_unix());
        let data = serde_json::to_string(feature).unwrap_or_else(|_| "{}".to_owned());
        self.conn().execute(
            "INSERT INTO features (name, data, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?3)
             ON CONFLICT (name) DO UPDATE SET data = excluded.data, updated_at = excluded.updated_at",
            params![name, data, now],
        )?;
        self.feature_by_name(name)?
            .ok_or(StoreError::Malformed("feature"))
    }

    pub fn delete_feature(&self, name: &str) -> StoreResult<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let Some(id) = tx
            .query_row("SELECT id FROM features WHERE name = ?1", [name], |r| {
                r.get::<_, i64>(0)
            })
            .optional()?
        else {
            return Ok(false);
        };
        let environments = tx
            .prepare("SELECT name, data FROM environments ORDER BY name")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        let mut users = Vec::new();
        for (env_name, data) in environments {
            let environment: Environment =
                serde_json::from_str(&data).map_err(|_| StoreError::Malformed("environment"))?;
            if environment.features.iter().any(|f| f == name) {
                users.push(env_name);
            }
        }
        if !users.is_empty() {
            return Err(StoreError::Conflict(format!(
                "the environments {} use this feature",
                users.join(", ")
            )));
        }
        tx.execute("DELETE FROM features WHERE id = ?1", [id])?;
        tx.commit()?;
        Ok(true)
    }
}
