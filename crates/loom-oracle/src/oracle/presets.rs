use std::collections::BTreeMap;

use loom_config::{AgentConfig, ConfigDocument};
use loom_llm::{limit_to_accounts, validate_config};
use loom_oracle_proto::{
    CodespaceSession, Event, FirstMessage, MAX_AGENTS_MD, MAX_FIRST_MESSAGE, MAX_SECRET,
    OracleError, Preset, PresetBundle, PresetDetail, PresetFile, SKILLS_DIR, Secret, SecretInfo,
    SessionSummary, valid_name,
};

use super::git::{parse_preset, preset};
use super::{Oracle, bad_request, not_found};
use crate::store::{PresetInput, SecretRow, SessionRow};

const MAX_SESSIONS: usize = 500;
const MAX_TITLE: usize = 500;

fn session(row: &SessionRow) -> CodespaceSession {
    CodespaceSession {
        codespace: row.codespace.clone(),
        environment: row.environment.clone(),
        session: row.session.clone(),
    }
}

fn check_summary(summary: &SessionSummary) -> Result<(), OracleError> {
    let short = |text: &str, max: usize| {
        !text.is_empty() && text.len() <= max && !text.chars().any(char::is_control)
    };
    if !short(&summary.id, 128)
        || !short(&summary.state, 64)
        || summary
            .title
            .as_ref()
            .is_some_and(|title| title.len() > MAX_TITLE || title.contains('\0'))
        || summary
            .model
            .as_ref()
            .is_some_and(|model| !short(model, 200))
    {
        return Err(bad_request("a session summary is not valid"));
    }
    Ok(())
}

impl Oracle {
    pub fn set_preset(
        &self,
        name: &str,
        yaml: &str,
        agents_md: Option<&str>,
        skills: Option<&[String]>,
        by: Option<u64>,
    ) -> Result<Preset, OracleError> {
        if !valid_name(name) {
            return Err(bad_request(format!(
                "{name:?} is not a preset name: use 1 to 40 lowercase letters, digits, and '-', and start with a letter"
            )));
        }
        let config = parse_preset(name, yaml)?;
        AgentConfig::check_new_preset(yaml, &format!("preset {name}"))
            .map_err(|err| bad_request(err.to_string()))?;
        let mut accounts = Vec::new();
        for (provider, account) in &config.llm.accounts {
            let row = self.store.model_account_by_name(account)?.ok_or_else(|| {
                bad_request(format!(
                    "preset {name}: llm.accounts names {account:?}, but the oracle has no such model account"
                ))
            })?;
            if &row.provider != provider {
                return Err(bad_request(format!(
                    "preset {name}: llm.accounts.{provider} names {account:?}, which is an account of {}",
                    row.provider
                )));
            }
            accounts.push((provider.clone(), row.id));
        }
        let mut llm = config.llm.clone();
        limit_to_accounts(&mut llm);
        validate_config(&llm).map_err(|err| {
            bad_request(format!(
                "preset {name}: {err}; a provider needs an account in llm.accounts"
            ))
        })?;
        if agents_md.is_some_and(|text| text.len() > MAX_AGENTS_MD || text.contains('\0')) {
            return Err(bad_request(format!(
                "AGENTS.md of a preset is a text of up to {MAX_AGENTS_MD} bytes"
            )));
        }
        let skills = skills
            .map(|skills| self.preset_skill_ids(name, skills))
            .transpose()?;
        let row = self.store.put_preset(&PresetInput {
            name,
            yaml,
            agents_md,
            skills: skills.as_deref(),
            accounts: &accounts,
        })?;
        self.audit(by, "preset_set", &format!("preset {name}"));
        let preset = preset(&row);
        self.emit(Event::PresetChanged {
            preset: preset.clone(),
        });
        self.emit(Event::ConfigChanged {
            presets: vec![name.to_owned()],
            environments: Vec::new(),
        });
        Ok(preset)
    }

    pub fn preset_detail(&self, name: &str) -> Result<PresetDetail, OracleError> {
        let row = self.preset_by_name(name)?;
        Ok(PresetDetail {
            preset: preset(&row),
        })
    }

    pub(super) fn agent_bundle(
        &self,
        preset: Option<u64>,
        environment: u64,
    ) -> Result<PresetBundle, OracleError> {
        let Some(row) = preset
            .map(|id| self.store.preset(id))
            .transpose()?
            .flatten()
        else {
            return Err(not_found("the preset of the codespace is gone"));
        };
        let files = self
            .store
            .preset_skill_files(row.id)?
            .into_iter()
            .map(|(skill, path, content)| PresetFile {
                path: format!("{SKILLS_DIR}/{skill}/{path}"),
                content,
            })
            .collect();
        let bindings = self.store.environment_secret_bindings(environment)?;
        let value = |id| -> Result<Secret, OracleError> {
            Ok(Secret::new(self.store.secret_value(id)?.as_str()))
        };
        let mut secret_files = BTreeMap::new();
        let mut yaml = row.yaml.clone();
        if !bindings.files.is_empty() {
            let mut doc = ConfigDocument::parse(&yaml, &row.name)
                .map_err(|err| bad_request(err.to_string()))?;
            let mut names = BTreeMap::new();
            for (target, (id, name)) in bindings.files {
                names.insert(target.clone(), name);
                secret_files.insert(target, value(id)?);
            }
            doc.set("environment.secret_files", serde_json::json!(names));
            yaml = doc.to_yaml();
        }
        Ok(PresetBundle {
            name: row.name.clone(),
            yaml,
            agents_md: row.agents_md.clone(),
            files,
            secrets: bindings
                .variables
                .into_iter()
                .map(|(target, id)| Ok((target, value(id)?)))
                .collect::<Result<_, OracleError>>()?,
            secret_files,
            accounts: row
                .accounts
                .iter()
                .map(|(provider, _, name)| (provider.clone(), name.clone()))
                .collect(),
        })
    }

    fn secret_info(&self, row: &SecretRow) -> Result<SecretInfo, OracleError> {
        Ok(SecretInfo {
            name: row.name.clone(),
            environments: self.store.environments_with_secret(row.id)?,
            created_at: row.created_at,
            updated_at: row.updated_at,
        })
    }

    pub fn secrets(&self) -> Result<Vec<SecretInfo>, OracleError> {
        self.store
            .secrets()?
            .iter()
            .map(|row| self.secret_info(row))
            .collect()
    }

    pub fn set_secret(
        &self,
        name: &str,
        value: &Secret,
        by: Option<u64>,
    ) -> Result<SecretInfo, OracleError> {
        if !valid_name(name) {
            return Err(bad_request(format!(
                "{name:?} is not a secret name: use 1 to 40 lowercase letters, digits, and '-', and start with a letter"
            )));
        }
        let value = value.expose();
        if value.is_empty() || value.len() > MAX_SECRET || value.contains('\0') {
            return Err(bad_request(format!(
                "a secret is a text of 1 to {MAX_SECRET} bytes"
            )));
        }
        let row = self.store.put_secret(name, value)?;
        self.audit(by, "secret_set", &format!("secret {name}"));
        let info = self.secret_info(&row)?;
        if !info.environments.is_empty() {
            self.emit(Event::ConfigChanged {
                presets: Vec::new(),
                environments: info.environments.clone(),
            });
        }
        self.emit(Event::SecretChanged {
            secret: info.clone(),
        });
        Ok(info)
    }

    pub fn delete_secret(&self, name: &str, by: Option<u64>) -> Result<(), OracleError> {
        if !self.store.delete_secret(name)? {
            return Err(not_found(format!("no secret has the name {name}")));
        }
        self.audit(by, "secret_deleted", &format!("secret {name}"));
        self.emit(Event::SecretRemoved {
            name: name.to_owned(),
        });
        Ok(())
    }

    pub fn sessions(&self, codespace: Option<&str>) -> Result<Vec<CodespaceSession>, OracleError> {
        Ok(self
            .store
            .sessions(codespace)?
            .iter()
            .map(session)
            .collect())
    }

    pub fn session_summaries(
        &self,
        peer: u64,
        sessions: &[SessionSummary],
        removed: &[String],
        full: bool,
    ) -> Result<(), OracleError> {
        let row = self.codespace_of_peer(peer)?;
        if sessions.len() > MAX_SESSIONS || removed.len() > MAX_SESSIONS {
            return Err(bad_request(format!(
                "send up to {MAX_SESSIONS} session summaries at a time"
            )));
        }
        for summary in sessions {
            check_summary(summary)?;
        }
        let deleted = self.store.put_sessions(&row.id, sessions, removed, full)?;
        for id in deleted {
            self.emit(Event::SessionRemoved {
                codespace: row.id.clone(),
                id,
            });
        }
        for summary in sessions {
            self.emit(Event::SessionChanged {
                session: CodespaceSession {
                    codespace: row.id.clone(),
                    environment: row.environment_name.clone(),
                    session: summary.clone(),
                },
            });
        }
        Ok(())
    }

    pub(super) fn check_first_message(message: &FirstMessage) -> Result<String, OracleError> {
        if message.text.trim().is_empty()
            || message.text.len() > MAX_FIRST_MESSAGE
            || message.text.contains('\0')
        {
            return Err(bad_request(format!(
                "the first message is a text of 1 to {MAX_FIRST_MESSAGE} bytes"
            )));
        }
        if message.model.as_ref().is_some_and(|model| {
            model.is_empty() || model.len() > 200 || !model.chars().all(|c| c.is_ascii_graphic())
        }) {
            return Err(bad_request("the model of the first message is not a model"));
        }
        serde_json::to_string(message).map_err(|err| bad_request(err.to_string()))
    }

    pub fn take_first_message(&self, peer: u64) -> Result<Option<FirstMessage>, OracleError> {
        let row = self.codespace_of_peer(peer)?;
        let Some(text) = self.store.take_first_message(&row.id)? else {
            return Ok(None);
        };
        let message = serde_json::from_str(&text).ok();
        if let Ok(Some(row)) = self.store.codespace(&row.id) {
            self.emit(Event::CodespaceChanged {
                codespace: self.view(&row),
            });
        }
        Ok(message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summaries_are_checked() {
        let mut summary = SessionSummary {
            id: "s1".into(),
            title: Some("Fix the build".into()),
            state: "idle".into(),
            archived: false,
            model: Some("anthropic/claude".into()),
            created_at: 1,
            updated_at: 2,
        };
        assert!(check_summary(&summary).is_ok());
        summary.id = String::new();
        assert!(check_summary(&summary).is_err());
    }
}
