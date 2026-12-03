use std::collections::BTreeMap;

use loom_oracle_proto::{SKILL_FILE, skill_description, skill_name_from};
use rusqlite::{OptionalExtension, Transaction, params};

use super::{Store, StoreError, StoreResult, now_unix, to_i64, to_u64};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillRow {
    pub id: u64,
    pub name: String,
    pub description: String,
    pub files: Vec<String>,
    pub bytes: u64,
    pub presets: Vec<String>,
    pub created_at: u64,
    pub updated_at: u64,
}

type Files = Vec<(String, String)>;

fn insert_skill(tx: &Transaction<'_>, name: &str, files: &Files, now: i64) -> StoreResult<i64> {
    let id: i64 = tx.query_row(
        "INSERT INTO skills (name, created_at, updated_at) VALUES (?1, ?2, ?2) RETURNING id",
        params![name, now],
        |r| r.get(0),
    )?;
    for (path, content) in files {
        tx.execute(
            "INSERT INTO skill_files (skill, path, content) VALUES (?1, ?2, ?3)",
            params![id, path, content],
        )?;
    }
    Ok(id)
}

fn unique_name(made: &BTreeMap<String, (i64, Files)>, base: &str, preset: &str) -> String {
    if !made.contains_key(base) {
        return base.to_owned();
    }
    let named = skill_name_from(&format!("{base}-{preset}"));
    if !made.contains_key(&named) {
        return named;
    }
    (2..)
        .map(|n| {
            let suffix = format!("-{n}");
            let mut stem = named.clone();
            stem.truncate(loom_oracle_proto::MAX_SKILL_NAME - suffix.len());
            format!("{}{suffix}", stem.trim_end_matches('-'))
        })
        .find(|name| !made.contains_key(name))
        .unwrap_or_default()
}

pub(super) fn move_preset_files(tx: &Transaction<'_>) -> StoreResult<()> {
    let rows = tx
        .prepare(
            "SELECT f.preset, p.name, f.path, f.content FROM preset_files f
             JOIN presets p ON p.id = f.preset ORDER BY p.name, f.path",
        )?
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut presets: BTreeMap<(String, i64), BTreeMap<String, Files>> = BTreeMap::new();
    for (preset, preset_name, path, content) in rows {
        let mut parts = path.splitn(3, '/');
        let (Some(_), Some(dir), Some(relative)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        presets
            .entry((preset_name, preset))
            .or_default()
            .entry(dir.to_owned())
            .or_default()
            .push((relative.to_owned(), content));
    }
    let now = to_i64(now_unix());
    let mut made: BTreeMap<String, (i64, Files)> = BTreeMap::new();
    for ((preset_name, preset), dirs) in presets {
        for (dir, files) in dirs {
            if !files.iter().any(|(path, _)| path == SKILL_FILE) {
                continue;
            }
            let base = skill_name_from(&dir);
            let same = made
                .get(&base)
                .filter(|(_, known)| *known == files)
                .map(|(id, _)| *id)
                .or_else(|| {
                    made.values()
                        .find(|(_, known)| *known == files)
                        .map(|(id, _)| *id)
                });
            let id = match same {
                Some(id) => id,
                None => {
                    let name = unique_name(&made, &base, &preset_name);
                    let id = insert_skill(tx, &name, &files, now)?;
                    made.insert(name, (id, files));
                    id
                }
            };
            tx.execute(
                "INSERT OR IGNORE INTO preset_skills (preset, skill) VALUES (?1, ?2)",
                params![preset, id],
            )?;
        }
    }
    tx.execute_batch("DROP TABLE preset_files;")?;
    Ok(())
}

impl Store {
    fn skill_rows(
        &self,
        filter: &str,
        args: &[&dyn rusqlite::ToSql],
    ) -> StoreResult<Vec<SkillRow>> {
        let conn = self.conn();
        let mut rows = conn
            .prepare(&format!(
                "SELECT id, name, created_at, updated_at FROM skills {filter} ORDER BY name"
            ))?
            .query_map(args, |r| {
                Ok(SkillRow {
                    id: to_u64(r.get(0)?),
                    name: r.get(1)?,
                    description: String::new(),
                    files: Vec::new(),
                    bytes: 0,
                    presets: Vec::new(),
                    created_at: to_u64(r.get(2)?),
                    updated_at: to_u64(r.get(3)?),
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        for row in &mut rows {
            let files = conn
                .prepare(
                    "SELECT path, length(CAST(content AS BLOB)) FROM skill_files
                     WHERE skill = ?1 ORDER BY path",
                )?
                .query_map([to_i64(row.id)], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            row.bytes = files.iter().map(|(_, size)| to_u64(*size)).sum();
            row.files = files.into_iter().map(|(path, _)| path).collect();
            let main: Option<String> = conn
                .query_row(
                    "SELECT content FROM skill_files WHERE skill = ?1 AND path = ?2",
                    params![to_i64(row.id), SKILL_FILE],
                    |r| r.get(0),
                )
                .optional()?;
            row.description = main.as_deref().map(skill_description).unwrap_or_default();
            row.presets = conn
                .prepare(
                    "SELECT p.name FROM preset_skills s JOIN presets p ON p.id = s.preset
                     WHERE s.skill = ?1 ORDER BY p.name",
                )?
                .query_map([to_i64(row.id)], |r| r.get(0))?
                .collect::<Result<Vec<String>, _>>()?;
        }
        Ok(rows)
    }

    pub fn skills(&self) -> StoreResult<Vec<SkillRow>> {
        self.skill_rows("", &[])
    }

    pub fn skill_by_name(&self, name: &str) -> StoreResult<Option<SkillRow>> {
        Ok(self
            .skill_rows("WHERE name = ?1", &[&name])?
            .into_iter()
            .next())
    }

    pub fn skill_files(&self, skill: u64) -> StoreResult<Files> {
        let files = self
            .conn()
            .prepare("SELECT path, content FROM skill_files WHERE skill = ?1 ORDER BY path")?
            .query_map([to_i64(skill)], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(files)
    }

    pub fn put_skill(&self, name: &str, files: &Files) -> StoreResult<SkillRow> {
        {
            let mut conn = self.conn();
            let tx = conn.transaction()?;
            let id: i64 = tx.query_row(
                "INSERT INTO skills (name, created_at, updated_at) VALUES (?1, ?2, ?2)
                 ON CONFLICT (name) DO UPDATE SET updated_at = excluded.updated_at
                 RETURNING id",
                params![name, to_i64(now_unix())],
                |r| r.get(0),
            )?;
            tx.execute("DELETE FROM skill_files WHERE skill = ?1", [id])?;
            for (path, content) in files {
                tx.execute(
                    "INSERT INTO skill_files (skill, path, content) VALUES (?1, ?2, ?3)",
                    params![id, path, content],
                )?;
            }
            tx.commit()?;
        }
        self.skill_by_name(name)?
            .ok_or(StoreError::Malformed("new skill"))
    }

    pub fn delete_skill(&self, name: &str) -> StoreResult<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let Some(id) = tx
            .query_row("SELECT id FROM skills WHERE name = ?1", [name], |r| {
                r.get::<_, i64>(0)
            })
            .optional()?
        else {
            return Ok(false);
        };
        let presets = tx
            .prepare(
                "SELECT p.name FROM preset_skills s JOIN presets p ON p.id = s.preset
                 WHERE s.skill = ?1 ORDER BY p.name",
            )?
            .query_map([id], |r| r.get(0))?
            .collect::<Result<Vec<String>, _>>()?;
        if !presets.is_empty() {
            return Err(StoreError::Conflict(format!(
                "the presets {} use this skill",
                presets.join(", ")
            )));
        }
        tx.execute("DELETE FROM skills WHERE id = ?1", [id])?;
        tx.commit()?;
        Ok(true)
    }

    pub fn preset_skill_files(&self, preset: u64) -> StoreResult<Vec<(String, String, String)>> {
        let files = self
            .conn()
            .prepare(
                "SELECT k.name, f.path, f.content FROM preset_skills s
                 JOIN skills k ON k.id = s.skill JOIN skill_files f ON f.skill = k.id
                 WHERE s.preset = ?1 ORDER BY k.name, f.path",
            )?
            .query_map([to_i64(preset)], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(files)
    }
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;

    use super::*;
    use crate::store::MIGRATIONS;

    fn files(list: &[(&str, &str)]) -> Files {
        list.iter()
            .map(|(path, content)| ((*path).to_owned(), (*content).to_owned()))
            .collect()
    }

    #[test]
    fn skills_keep_their_files_and_refuse_deletion_while_presets_use_them() {
        let store = Store::open_in_memory().unwrap();
        let skill = store
            .put_skill(
                "review",
                &files(&[
                    (
                        "SKILL.md",
                        "---\nname: review\ndescription: Reviews.\n---\n",
                    ),
                    ("scripts/run.sh", "echo hi\n"),
                ]),
            )
            .unwrap();
        assert_eq!(skill.description, "Reviews.");
        assert_eq!(skill.files, ["SKILL.md", "scripts/run.sh"]);
        assert_eq!(skill.bytes, 51);
        let again = store
            .put_skill("review", &files(&[("SKILL.md", "x")]))
            .unwrap();
        assert_eq!(again.id, skill.id);
        assert_eq!(again.files, ["SKILL.md"]);
        let preset = store
            .put_preset(&crate::store::PresetInput {
                name: "dev",
                yaml: "",
                skills: Some(&[skill.id]),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(preset.skills, ["review"]);
        assert_eq!(
            store.skill_by_name("review").unwrap().unwrap().presets,
            ["dev"]
        );
        assert_eq!(
            store.preset_skill_files(preset.id).unwrap(),
            [("review".to_owned(), "SKILL.md".to_owned(), "x".to_owned())]
        );
        assert!(matches!(
            store.delete_skill("review"),
            Err(StoreError::Conflict(_))
        ));
        store
            .put_preset(&crate::store::PresetInput {
                name: "dev",
                yaml: "",
                skills: Some(&[]),
                ..Default::default()
            })
            .unwrap();
        assert!(store.delete_skill("review").unwrap());
        assert!(!store.delete_skill("review").unwrap());
    }

    #[test]
    fn the_skill_files_of_presets_become_skills() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        let tx = conn.transaction().unwrap();
        for migration in &MIGRATIONS[..crate::store::SKILLS_MIGRATION] {
            tx.execute_batch(migration).unwrap();
        }
        tx.pragma_update(None, "user_version", crate::store::SKILLS_MIGRATION as i64)
            .unwrap();
        for (id, name) in [(1, "alpha"), (2, "beta"), (3, "gamma")] {
            tx.execute(
                "INSERT INTO presets (id, name, yaml, created_at, updated_at)
                 VALUES (?1, ?2, '', 0, 0)",
                params![id, name],
            )
            .unwrap();
        }
        for (preset, path, content) in [
            (1, "skills/review/SKILL.md", "same"),
            (1, "skills/review/run.sh", "run"),
            (2, "skills/review/SKILL.md", "same"),
            (2, "skills/review/run.sh", "run"),
            (3, "skills/review/SKILL.md", "other"),
            (3, "skills/My_Tool/SKILL.md", "tool"),
            (3, "skills/broken/notes.md", "no main file"),
        ] {
            tx.execute(
                "INSERT INTO preset_files (preset, path, content) VALUES (?1, ?2, ?3)",
                params![preset, path, content],
            )
            .unwrap();
        }
        tx.commit().unwrap();
        let store = Store::setup(conn).unwrap();
        let names: Vec<(String, Vec<String>)> = store
            .skills()
            .unwrap()
            .into_iter()
            .map(|s| (s.name, s.presets))
            .collect();
        assert_eq!(
            names,
            [
                ("my-tool".to_owned(), vec!["gamma".to_owned()]),
                (
                    "review".to_owned(),
                    vec!["alpha".to_owned(), "beta".to_owned()]
                ),
                ("review-gamma".to_owned(), vec!["gamma".to_owned()]),
            ]
        );
        let review = store.skill_by_name("review").unwrap().unwrap();
        assert_eq!(
            store.skill_files(review.id).unwrap(),
            files(&[("SKILL.md", "same"), ("run.sh", "run")])
        );
        let gone: Option<String> = store
            .conn()
            .query_row(
                "SELECT name FROM sqlite_master WHERE name = 'preset_files'",
                [],
                |r| r.get(0),
            )
            .optional()
            .unwrap();
        assert_eq!(gone, None);
    }
}
