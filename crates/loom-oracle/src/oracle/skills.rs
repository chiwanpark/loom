use std::collections::{BTreeMap, HashSet};

use loom_oracle_proto::{
    Event, MAX_PRESET_FILES, MAX_PRESET_FILES_BYTES, OracleError, SKILL_FILE, Skill, SkillDetail,
    SkillFile, valid_skill_name, valid_skill_path,
};

use super::{Oracle, bad_request, not_found};
use crate::store::SkillRow;

pub(super) fn skill(row: &SkillRow) -> Skill {
    Skill {
        name: row.name.clone(),
        description: row.description.clone(),
        files: row.files.clone(),
        bytes: row.bytes,
        created_at: row.created_at,
        updated_at: row.updated_at,
    }
}

fn check_skill_files(
    name: &str,
    files: &[SkillFile],
) -> Result<Vec<(String, String)>, OracleError> {
    if files.len() > MAX_PRESET_FILES {
        return Err(bad_request(format!(
            "a skill has up to {MAX_PRESET_FILES} files"
        )));
    }
    let total: usize = files.iter().map(|f| f.content.len()).sum();
    if total > MAX_PRESET_FILES_BYTES {
        return Err(bad_request(format!(
            "the files of a skill have up to {MAX_PRESET_FILES_BYTES} bytes"
        )));
    }
    let mut seen = HashSet::new();
    let mut checked = Vec::new();
    for file in files {
        if !valid_skill_path(&file.path) {
            return Err(bad_request(format!(
                "{:?} is not a path in a skill: use letters, digits, '-', '_', and '.', with '/' between directories",
                file.path
            )));
        }
        if !seen.insert(file.path.as_str()) {
            return Err(bad_request(format!(
                "the path {} is there twice",
                file.path
            )));
        }
        if file.content.contains('\0') {
            return Err(bad_request(format!("{} is not a text file", file.path)));
        }
        checked.push((file.path.clone(), file.content.clone()));
    }
    let dirs: HashSet<String> = files
        .iter()
        .flat_map(|f| {
            let parts: Vec<&str> = f.path.split('/').collect();
            (1..parts.len()).map(move |n| parts[..n].join("/"))
        })
        .collect();
    if let Some(file) = files.iter().find(|f| dirs.contains(&f.path)) {
        return Err(bad_request(format!(
            "{} is a file and a directory",
            file.path
        )));
    }
    if !seen.contains(SKILL_FILE) {
        return Err(bad_request(format!("the skill {name} has no {SKILL_FILE}")));
    }
    checked.sort();
    Ok(checked)
}

fn check_size(preset: &str, skills: &[&SkillRow]) -> Result<(), OracleError> {
    let files: usize = skills.iter().map(|s| s.files.len()).sum();
    let bytes: u64 = skills.iter().map(|s| s.bytes).sum();
    if files > MAX_PRESET_FILES || bytes > MAX_PRESET_FILES_BYTES as u64 {
        return Err(bad_request(format!(
            "the skills of the preset {preset} have {files} files and {bytes} bytes; a preset has up to {MAX_PRESET_FILES} skill files and {MAX_PRESET_FILES_BYTES} bytes"
        )));
    }
    Ok(())
}

impl Oracle {
    pub fn skills(&self) -> Result<Vec<Skill>, OracleError> {
        Ok(self.store.skills()?.iter().map(skill).collect())
    }

    fn skill_row(&self, name: &str) -> Result<SkillRow, OracleError> {
        self.store
            .skill_by_name(name)?
            .ok_or_else(|| not_found(format!("no skill has the name {name}")))
    }

    pub fn skill_detail(&self, name: &str) -> Result<SkillDetail, OracleError> {
        let row = self.skill_row(name)?;
        let files = self
            .store
            .skill_files(row.id)?
            .into_iter()
            .map(|(path, content)| SkillFile { path, content })
            .collect();
        Ok(SkillDetail {
            skill: skill(&row),
            files,
        })
    }

    pub(super) fn preset_skill_ids(
        &self,
        preset: &str,
        names: &[String],
    ) -> Result<Vec<u64>, OracleError> {
        let all: BTreeMap<String, SkillRow> = self
            .store
            .skills()?
            .into_iter()
            .map(|row| (row.name.clone(), row))
            .collect();
        let mut chosen = Vec::new();
        for name in names {
            let row = all.get(name).ok_or_else(|| {
                bad_request(format!("preset {preset}: the oracle has no skill {name:?}"))
            })?;
            if chosen.iter().any(|known: &&SkillRow| known.id == row.id) {
                return Err(bad_request(format!(
                    "preset {preset}: the skill {name} is there twice"
                )));
            }
            chosen.push(row);
        }
        check_size(preset, &chosen)?;
        Ok(chosen.iter().map(|row| row.id).collect())
    }

    pub fn set_skill(
        &self,
        name: &str,
        files: &[SkillFile],
        by: Option<u64>,
    ) -> Result<Skill, OracleError> {
        if !valid_skill_name(name) {
            return Err(bad_request(format!(
                "{name:?} is not a skill name: use 1 to 64 lowercase letters, digits, and single '-' between them"
            )));
        }
        let files = check_skill_files(name, files)?;
        let bytes: u64 = files.iter().map(|(_, c)| c.len() as u64).sum();
        let all = self.store.skills()?;
        if let Some(old) = all.iter().find(|row| row.name == name) {
            let changed = SkillRow {
                files: files.iter().map(|(path, _)| path.clone()).collect(),
                bytes,
                ..old.clone()
            };
            for preset in &old.presets {
                let Some(row) = self.store.preset_by_name(preset)? else {
                    continue;
                };
                let skills: Vec<&SkillRow> = all
                    .iter()
                    .filter(|s| row.skills.contains(&s.name))
                    .map(|s| if s.name == name { &changed } else { s })
                    .collect();
                check_size(preset, &skills)?;
            }
        }
        let row = self.store.put_skill(name, &files)?;
        self.audit(by, "skill_set", &format!("skill {name}"));
        let skill = skill(&row);
        self.emit(Event::SkillChanged {
            skill: skill.clone(),
        });
        if !row.presets.is_empty() {
            self.emit(Event::ConfigChanged {
                presets: row.presets.clone(),
                environments: Vec::new(),
            });
        }
        Ok(skill)
    }

    pub fn delete_skill(&self, name: &str, by: Option<u64>) -> Result<(), OracleError> {
        if !self.store.delete_skill(name)? {
            return Err(not_found(format!("no skill has the name {name}")));
        }
        self.audit(by, "skill_deleted", &format!("skill {name}"));
        self.emit(Event::SkillRemoved {
            name: name.to_owned(),
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str) -> SkillFile {
        SkillFile {
            path: path.into(),
            content: "text".into(),
        }
    }

    #[test]
    fn a_skill_needs_a_skill_file_and_valid_paths() {
        assert!(check_skill_files("a", &[file("SKILL.md"), file("scripts/run.sh")]).is_ok());
        assert!(check_skill_files("a", &[file("run.sh")]).is_err());
        assert!(check_skill_files("a", &[file("SKILL.md"), file("SKILL.md")]).is_err());
        assert!(check_skill_files("a", &[file("SKILL.md"), file("../x")]).is_err());
        assert!(check_skill_files("a", &[file("SKILL.md"), file("x"), file("x/y")]).is_err());
        let large = SkillFile {
            path: "SKILL.md".into(),
            content: "x".repeat(MAX_PRESET_FILES_BYTES + 1),
        };
        assert!(check_skill_files("a", &[large]).is_err());
    }
}
