use std::path::Path;

use loom_config::{Dirs, strip_managed_sections};
use loom_oracle_proto::{SKILL_FILE, SKILLS_DIR, SkillFile, skill_name_from};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedSkill {
    pub name: String,
    pub files: Vec<SkillFile>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedPreset {
    pub yaml: String,
    pub agents_md: String,
    pub skills: Vec<ImportedSkill>,
    pub removed: Vec<&'static str>,
}

fn read_optional(path: &Path) -> Result<Option<String>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(format!("cannot read {}: {err}", path.display())),
    }
}

fn sorted_entries(dir: &Path) -> Result<Vec<std::fs::DirEntry>, String> {
    let read_error = |err: std::io::Error| format!("cannot read {}: {err}", dir.display());
    let mut entries = std::fs::read_dir(dir)
        .map_err(read_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(read_error)?;
    entries.sort_by_key(|entry| entry.file_name());
    Ok(entries)
}

pub fn read_skill(dir: &Path) -> Result<Vec<SkillFile>, String> {
    fn walk(dir: &Path, prefix: &str, files: &mut Vec<SkillFile>) -> Result<(), String> {
        for entry in sorted_entries(dir)? {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let path = entry.path();
            let relative = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            if path.is_dir() {
                walk(&path, &relative, files)?;
            } else {
                let content = std::fs::read_to_string(&path)
                    .map_err(|err| format!("cannot read {} as text: {err}", path.display()))?;
                files.push(SkillFile {
                    path: relative,
                    content,
                });
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    walk(dir, "", &mut files)?;
    if !files.iter().any(|f| f.path == SKILL_FILE) {
        return Err(format!("{} has no {SKILL_FILE}", dir.display()));
    }
    Ok(files)
}

pub fn read_skills(root: &Path) -> Result<Vec<ImportedSkill>, String> {
    let mut skills = Vec::new();
    for entry in sorted_entries(root)? {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || !path.join(SKILL_FILE).is_file() {
            continue;
        }
        skills.push(ImportedSkill {
            name: skill_name_from(&name),
            files: read_skill(&path)?,
        });
    }
    Ok(skills)
}

pub fn import_local_preset(dirs: &Dirs) -> Result<ImportedPreset, String> {
    let yaml = read_optional(&dirs.default_agent_config())?.unwrap_or_default();
    let (yaml, removed) = strip_managed_sections(&yaml).map_err(|err| err.to_string())?;
    let agents_md = read_optional(&dirs.system_agents_md())?.unwrap_or_default();
    let skills = dirs.config_dir().join(SKILLS_DIR);
    let skills = if skills.is_dir() {
        read_skills(&skills)?
    } else {
        Vec::new()
    };
    Ok(ImportedPreset {
        yaml,
        agents_md,
        skills,
        removed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_local_configuration_becomes_a_preset() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = Dirs {
            home: dir.path().to_path_buf(),
            config_home: dir.path().join("config"),
            data_home: dir.path().join("data"),
            state_home: dir.path().join("state"),
            runtime_dir: None,
        };
        let empty = import_local_preset(&dirs).unwrap();
        assert_eq!((empty.yaml.as_str(), empty.skills.len()), ("", 0));
        let config = dirs.config_dir();
        std::fs::create_dir_all(config.join("skills/Review/.git")).unwrap();
        std::fs::create_dir_all(config.join("skills/Review/scripts")).unwrap();
        std::fs::create_dir_all(config.join("skills/notes")).unwrap();
        std::fs::write(
            config.join("agent.yaml"),
            "socket: /tmp/x.sock\nllm:\n  default_model: a/b\n",
        )
        .unwrap();
        std::fs::write(config.join("AGENTS.md"), "Be brief.\n").unwrap();
        std::fs::write(config.join("skills/Review/SKILL.md"), "# Review\n").unwrap();
        std::fs::write(config.join("skills/Review/scripts/run.sh"), "echo\n").unwrap();
        std::fs::write(config.join("skills/Review/.git/HEAD"), "x").unwrap();
        std::fs::write(config.join("skills/notes/README.md"), "x").unwrap();
        let imported = import_local_preset(&dirs).unwrap();
        assert_eq!(imported.removed, ["socket"]);
        assert!(!imported.yaml.contains("socket"), "{}", imported.yaml);
        assert_eq!(imported.agents_md, "Be brief.\n");
        assert_eq!(
            imported.skills,
            [ImportedSkill {
                name: "review".into(),
                files: vec![
                    SkillFile {
                        path: "SKILL.md".into(),
                        content: "# Review\n".into(),
                    },
                    SkillFile {
                        path: "scripts/run.sh".into(),
                        content: "echo\n".into(),
                    },
                ],
            }]
        );
        assert!(read_skill(&config.join("skills/notes")).is_err());
    }
}
