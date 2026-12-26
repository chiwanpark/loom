use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use loom_oracle_proto::{CodespaceState, ErrorCode, HostCall, OracleError, UpdateResult};
use loom_update::{Package, UpdateError, Updater, Version, parse_version};

use super::codespaces::conflict;
use super::{Oracle, bad_request, not_found};

const HOST_UPDATE_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const AGENT_UPDATE_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const RESTART_DELAY: Duration = Duration::from_millis(500);

#[derive(Default)]
pub(super) struct UpdateSource {
    releases: Option<String>,
    dir: Option<PathBuf>,
}

fn unavailable(message: impl Into<String>) -> OracleError {
    OracleError::new(ErrorCode::Unavailable, message)
}

fn target(version: &str) -> Result<Version, OracleError> {
    let text = version.trim();
    Version::parse(text.strip_prefix('v').unwrap_or(text))
        .map_err(|_| bad_request(format!("{version:?} is not a version, such as 0.9.0")))
}

fn newer(target: &Version, current: Option<&str>, what: &str) -> Result<(), OracleError> {
    if let Some(current) = current.and_then(parse_version)
        && *target <= current
    {
        return Err(conflict(format!(
            "{what} has version {current}; it updates only to a newer version"
        )));
    }
    Ok(())
}

fn update_failed(err: UpdateError) -> OracleError {
    let code = match err {
        UpdateError::Download { .. } | UpdateError::Release(_) => ErrorCode::Unavailable,
        _ => ErrorCode::Internal,
    };
    OracleError::new(code, format!("cannot update loom-oracle: {err}"))
}

pub fn busy_state(state: &str) -> bool {
    !matches!(state, "idle" | "completed")
}

impl Oracle {
    pub fn set_update_source(&self, releases: impl Into<String>, dir: PathBuf) {
        let mut source = self.updates.lock().unwrap_or_else(|e| e.into_inner());
        source.releases = Some(releases.into());
        source.dir = Some(dir);
    }

    pub fn restart_requested(&self) -> bool {
        self.restart.load(Ordering::SeqCst)
    }

    fn updater(&self) -> Result<(Updater, PathBuf), OracleError> {
        let source = self.updates.lock().unwrap_or_else(|e| e.into_inner());
        let updater = match &source.releases {
            Some(url) => Updater::with_releases_url(url.clone()),
            None => Updater::new(),
        };
        let dir = match &source.dir {
            Some(dir) => dir.clone(),
            None => loom_update::install_dir().map_err(update_failed)?,
        };
        Ok((updater, dir))
    }

    fn refuse_while_provisioning(&self, host: Option<u64>) -> Result<(), OracleError> {
        let creating = self
            .store
            .codespaces()?
            .into_iter()
            .filter(|row| row.state == CodespaceState::Provisioning)
            .filter(|row| host.is_none_or(|host| row.host == host))
            .count();
        if creating > 0 {
            return Err(conflict(format!(
                "{creating} codespace{} {} being created; update after {}",
                if creating == 1 { "" } else { "s" },
                if creating == 1 { "is" } else { "are" },
                if creating == 1 {
                    "it is ready"
                } else {
                    "they are ready"
                },
            )));
        }
        Ok(())
    }

    pub async fn update_oracle(
        self: &Arc<Self>,
        version: &str,
        by: Option<u64>,
    ) -> Result<UpdateResult, OracleError> {
        let target = target(version)?;
        newer(&target, Some(loom_version::VERSION), "the oracle")?;
        let Ok(_guard) = self.update_lock.try_lock() else {
            return Err(conflict("the oracle is updating already"));
        };
        if self.restart_requested() {
            return Err(conflict("the oracle is restarting already"));
        }
        self.refuse_while_provisioning(None)?;
        let (updater, dir) = self.updater()?;
        tracing::info!(%target, dir = %dir.display(), "updating the oracle");
        let installed = updater
            .install_version(Package::Oracle, &target, &dir)
            .await
            .map_err(update_failed)?;
        let new = installed
            .first()
            .map(|item| item.new.clone())
            .unwrap_or_else(|| target.to_string());
        self.audit(
            by,
            "oracle_updated",
            &format!("loom-oracle from {} to {target}", loom_version::VERSION),
        );
        tracing::info!(version = %new, "updated the oracle; restarting");
        self.schedule_restart();
        Ok(UpdateResult {
            version: target.to_string(),
        })
    }

    pub(super) fn begin_restart(&self) -> Result<(), OracleError> {
        let Ok(_guard) = self.update_lock.try_lock() else {
            return Err(conflict("the oracle is updating"));
        };
        if self.restart_requested() {
            return Err(conflict("the oracle is restarting already"));
        }
        self.refuse_while_provisioning(None)?;
        self.schedule_restart();
        Ok(())
    }

    fn schedule_restart(&self) {
        self.restart.store(true, Ordering::SeqCst);
        let shutdown = self
            .shutdown
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(shutdown) = shutdown {
            tokio::spawn(async move {
                tokio::time::sleep(RESTART_DELAY).await;
                shutdown.cancel();
            });
        }
    }

    pub async fn update_host(
        &self,
        name: &str,
        version: &str,
        by: Option<u64>,
    ) -> Result<UpdateResult, OracleError> {
        let target = target(version)?;
        let row = self
            .store
            .host_by_name(name)?
            .ok_or_else(|| not_found(format!("no host has the name {name}")))?;
        if !self.host_connected(row.peer.id) {
            return Err(unavailable(format!("the host {name} is not connected")));
        }
        let current = row.report.as_ref().map(|report| report.version.clone());
        newer(&target, current.as_deref(), &format!("the host {name}"))?;
        self.refuse_while_provisioning(Some(row.peer.id))?;
        let value = self
            .call_host(
                row.peer.id,
                HostCall::Update {
                    version: target.to_string(),
                },
                HOST_UPDATE_TIMEOUT,
            )
            .await?;
        let result: UpdateResult = serde_json::from_value(value)
            .map_err(|err| unavailable(format!("the host sent a malformed answer: {err}")))?;
        self.audit(
            by,
            "host_updated",
            &format!(
                "host {name} from {} to {}",
                current.as_deref().unwrap_or("an unknown version"),
                result.version
            ),
        );
        tracing::info!(host = %name, version = %result.version, "updated a host");
        Ok(result)
    }

    pub async fn update_codespace_agent(
        &self,
        id: &str,
        version: &str,
        by: Option<u64>,
    ) -> Result<UpdateResult, OracleError> {
        let target = target(version)?;
        let row = self
            .store
            .codespace(id)?
            .ok_or_else(|| not_found(format!("no codespace has the ID {id}")))?;
        match row.state {
            CodespaceState::Ready => {}
            CodespaceState::Stopped => {
                return Err(conflict(format!(
                    "the codespace {id} is stopped; resume it first"
                )));
            }
            state => return Err(conflict(format!("the codespace {id} is {state}"))),
        }
        if !self.host_connected(row.host) {
            return Err(unavailable(format!(
                "the host {} is not connected",
                row.host_name
            )));
        }
        let current = row.agent.as_ref().and_then(|agent| agent.version.clone());
        newer(
            &target,
            current.as_deref(),
            &format!("the agent of the codespace {id}"),
        )?;
        let busy = self
            .store
            .sessions(Some(id))?
            .into_iter()
            .filter(|row| !row.session.archived && busy_state(&row.session.state))
            .count();
        if busy > 0 {
            return Err(conflict(format!(
                "{busy} session{} of the codespace {id} {} busy; update the agent after {} turn ends",
                if busy == 1 { "" } else { "s" },
                if busy == 1 { "is" } else { "are" },
                if busy == 1 { "its" } else { "each" },
            )));
        }
        if !self.begin_transition(id) {
            return Err(conflict(format!(
                "the codespace {id} is stopping, starting, or updating already"
            )));
        }
        let result = self
            .call_host(
                row.host,
                HostCall::UpdateAgent {
                    codespace: row.id.clone(),
                    instance: row.instance.clone(),
                    version: target.to_string(),
                },
                AGENT_UPDATE_TIMEOUT,
            )
            .await;
        self.end_transition(id);
        let result: UpdateResult = serde_json::from_value(result?)
            .map_err(|err| unavailable(format!("the host sent a malformed answer: {err}")))?;
        self.audit(
            by,
            "codespace_agent_updated",
            &format!(
                "codespace {id} from {} to {}",
                current.as_deref().unwrap_or("an unknown version"),
                result.version
            ),
        );
        tracing::info!(codespace = %id, version = %result.version, "updated the agent of a codespace");
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn updates_go_only_to_newer_versions() {
        let version = target("0.9.0").unwrap();
        assert_eq!(target("v0.9.0").unwrap(), version);
        assert!(target("latest").is_err());
        assert!(newer(&version, Some("0.8.0 (30e45f51e 2026-11-28)"), "x").is_ok());
        assert!(newer(&version, None, "x").is_ok());
        assert!(newer(&version, Some("unknown"), "x").is_ok());
        let err = newer(&version, Some("0.9.0"), "the oracle").unwrap_err();
        assert_eq!(err.code, ErrorCode::Conflict);
        assert!(newer(&version, Some("1.0.0"), "x").is_err());
    }

    #[test]
    fn only_idle_and_completed_sessions_are_not_busy() {
        for state in ["thinking", "running_tool", "waiting_approval", "responding"] {
            assert!(busy_state(state), "{state}");
        }
        assert!(!busy_state("idle"));
        assert!(!busy_state("completed"));
    }
}
