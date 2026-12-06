use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Duration;

use loom_crypto::decode_key;
use loom_oracle_proto::{
    AgentAddress, Bootstrap, Bundle, CONNECTION_RELAY, CONNECTION_SSH, Codespace, CodespaceResult,
    CodespaceState, CreateInstance, DEFAULT_CPUS, DEFAULT_MEMORY_MIB, DeviceKey, Environment,
    ErrorCode, Event, FirstMessage, Host, HostCall, HostChecks, HostEnvironment, HostReport,
    InstanceEnvironment, InstanceReport, NamedEnvironment, OracleError, PrebuildImage,
    PrebuildResult, Reply, Repository, Role, ServerMessage, VolumeKind, VolumeUsage, VolumeUsages,
    Workspace, WorkspaceAccess, WorkspaceDefaults, WorkspaceResult, WorkspaceVolume, valid_name,
    valid_ssh_destination,
};
use loom_proto::relay::HostId;
use serde_json::Value;
use tokio::sync::{mpsc, oneshot};

use super::{Oracle, bad_request, not_found, pairing_link};
use crate::store::{CodespaceRow, HostRow, PresetRow, WorkspaceRow, now_unix};

#[derive(Debug, Clone, Default)]
pub struct NewCodespaceArgs {
    pub workspace: String,
    pub preset: Option<String>,
    pub cpus: Option<u32>,
    pub memory_mib: Option<u64>,
    pub base_branch: Option<String>,
    pub base_branches: BTreeMap<String, String>,
    pub branch: Option<String>,
    pub branches: BTreeMap<String, String>,
    pub skip_repositories: Vec<String>,
    pub client_version: Option<String>,
    pub first_message: Option<FirstMessage>,
}

const BOOTSTRAP_TTL: Duration = Duration::from_secs(6 * 3600);
const CREATE_TIMEOUT: Duration = Duration::from_secs(45 * 60);
const DELETE_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const CHECK_TIMEOUT: Duration = Duration::from_secs(2 * 60);
const DOCKER_CHECK_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const USAGE_TIMEOUT: Duration = Duration::from_secs(60);
const CALL_QUEUE: usize = 32;
pub(super) const LOST_GRACE_SECS: u64 = 60;
const MIN_MEMORY_MIB: u64 = 256;
pub(super) const MAX_SCRIPT: usize = 256 * 1024;
pub(super) const MAX_VALUE: usize = 4096;

pub(super) struct HostLink {
    session: u64,
    tx: mpsc::Sender<ServerMessage>,
}

pub(super) struct PendingCall {
    host: u64,
    tx: oneshot::Sender<Result<Value, OracleError>>,
}

fn unavailable(message: impl Into<String>) -> OracleError {
    OracleError::new(ErrorCode::Unavailable, message)
}

pub(super) fn conflict(message: impl Into<String>) -> OracleError {
    OracleError::new(ErrorCode::Conflict, message)
}

pub(super) fn forbidden(message: impl Into<String>) -> OracleError {
    OracleError::new(ErrorCode::Forbidden, message)
}

fn new_codespace_id() -> String {
    const LETTERS: &[u8] = b"abcdefghijklmnopqrstuvwxyz";
    const CHARS: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    let mut bytes = [0u8; 8];
    rand::fill(&mut bytes);
    bytes
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let set = if i == 0 { LETTERS } else { CHARS };
            set[usize::from(*b) % set.len()] as char
        })
        .collect()
}

pub fn valid_branch(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && !name.starts_with(['-', '/', '.'])
        && !name.ends_with(['/', '.'])
        && !name.ends_with(".lock")
        && !name.contains("..")
        && !name.contains("//")
        && !name.contains("@{")
        && name
            .chars()
            .all(|c| c.is_ascii_graphic() && !matches!(c, '~' | '^' | ':' | '?' | '*' | '[' | '\\'))
}

fn valid_url(url: &str) -> bool {
    (url.starts_with("https://") || url.starts_with("http://"))
        && url.len() <= 500
        && url.len() > "https://".len()
        && url.chars().all(|c| c.is_ascii_graphic())
}

fn valid_variable(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && name.len() <= 128
}

pub fn validate_environment(environment: &Environment) -> Result<(), OracleError> {
    if let Some(image) = &environment.base_image
        && (image.is_empty() || image.len() > 200 || !image.chars().all(|c| c.is_ascii_graphic()))
    {
        return Err(bad_request(format!("{image:?} is not an image name")));
    }
    validate_script(environment.setup_script.as_deref())?;
    validate_variables(&environment.variables)?;
    super::features::validate_feature_names(&environment.features)
}

pub(super) fn validate_variables(variables: &BTreeMap<String, String>) -> Result<(), OracleError> {
    for (name, value) in variables {
        if !valid_variable(name) {
            return Err(bad_request(format!(
                "{name:?} is not a name of an environment variable"
            )));
        }
        if value.len() > MAX_VALUE || value.contains(['\0', '\n']) {
            return Err(bad_request(format!(
                "the value of {name} must be one line of up to {MAX_VALUE} bytes"
            )));
        }
    }
    Ok(())
}

pub(super) fn validate_script(script: Option<&str>) -> Result<(), OracleError> {
    if script.is_some_and(|script| script.len() > MAX_SCRIPT) {
        return Err(bad_request(format!(
            "the setup script is longer than {MAX_SCRIPT} bytes"
        )));
    }
    Ok(())
}

pub fn validate_host_environment(environment: &HostEnvironment) -> Result<(), OracleError> {
    let certificates: usize = environment.ca_certificates.iter().map(String::len).sum();
    if certificates > MAX_SCRIPT
        || environment
            .ca_certificates
            .iter()
            .any(|pem| !pem.contains("-----BEGIN CERTIFICATE-----"))
    {
        return Err(bad_request(
            "each CA certificate must be in PEM form, and all of them up to 256 KiB",
        ));
    }
    if let Some(mirror) = environment
        .docker
        .registry_mirrors
        .iter()
        .find(|mirror| !valid_url(mirror))
    {
        return Err(bad_request(format!(
            "{mirror:?} is not an HTTP or HTTPS URL"
        )));
    }
    Ok(())
}

fn check_limits(
    host: &HostRow,
    cpus: Option<u32>,
    memory_mib: Option<u64>,
) -> Result<(), OracleError> {
    let name = &host.peer.label;
    let report = host.report.as_ref();
    if let Some(cpus) = cpus
        && (cpus == 0 || report.is_some_and(|r| cpus > r.cpus))
    {
        return Err(bad_request(match report {
            Some(report) => format!(
                "the CPU limit must be 1 to {}, the CPUs of the host {name}",
                report.cpus
            ),
            None => "the CPU limit must be 1 or more".to_owned(),
        }));
    }
    if let Some(memory_mib) = memory_mib
        && (memory_mib < MIN_MEMORY_MIB || report.is_some_and(|r| memory_mib > r.memory_mib))
    {
        return Err(bad_request(match report {
            Some(report) => format!(
                "the memory limit must be {MIN_MEMORY_MIB} to {} MiB, the memory of the host {name}",
                report.memory_mib
            ),
            None => format!("the memory limit must be {MIN_MEMORY_MIB} MiB or more"),
        }));
    }
    Ok(())
}

fn workspace(row: &WorkspaceRow) -> Workspace {
    Workspace {
        name: row.name.clone(),
        host: row.host_name.clone(),
        environment: row.environment_name.clone(),
        repositories: row.repositories.clone(),
        volumes: row.volumes.clone(),
        defaults: row.defaults.clone(),
        access: row.access.clone(),
        created_at: row.created_at,
    }
}

pub(super) fn codespace(row: &CodespaceRow) -> Codespace {
    Codespace {
        id: row.id.clone(),
        workspace: row.workspace_name.clone(),
        host: row.host_name.clone(),
        preset: row.preset_name.clone(),
        state: row.state,
        cpus: row.cpus,
        memory_mib: row.memory_mib,
        instance: row.instance.clone(),
        branch: row.branch.clone(),
        base_branch: row.base_branch.clone(),
        repositories: row.repositories.clone(),
        agent: row.agent.clone(),
        step: row.step.clone(),
        error: row.error.clone(),
        first_message: row.first_message.is_some(),
        created_at: row.created_at,
        updated_at: row.updated_at,
        active: row.active,
        active_at: row.active_at,
        metrics: row.metrics.clone(),
        stopped_at: row.stopped_at,
        stop_at: None,
        delete_at: None,
        archive: None,
    }
}

pub(super) fn admitted_agent(row: &CodespaceRow) -> Option<HostId> {
    let open = matches!(
        row.state,
        CodespaceState::Starting | CodespaceState::Ready | CodespaceState::Lost
    );
    open.then(|| row.agent.as_ref()?.host_id.parse().ok())
        .flatten()
}

impl Oracle {
    pub(super) fn lock_links(&self) -> std::sync::MutexGuard<'_, HashMap<u64, HostLink>> {
        self.links.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn lock_calls(&self) -> std::sync::MutexGuard<'_, HashMap<u64, PendingCall>> {
        self.calls.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn host_connected(&self, host: u64) -> bool {
        self.lock_links().contains_key(&host)
    }

    pub fn attach_host(self: &Arc<Self>, host: u64, session: u64) -> mpsc::Receiver<ServerMessage> {
        let (tx, rx) = mpsc::channel(CALL_QUEUE);
        self.lock_links().insert(host, HostLink { session, tx });
        self.host_changed(host);
        self.refresh_reach(host);
        rx
    }

    pub fn detach_host(&self, host: u64, session: u64) {
        let removed = {
            let mut links = self.lock_links();
            match links.get(&host) {
                Some(link) if link.session == session => links.remove(&host).is_some(),
                _ => false,
            }
        };
        if removed {
            self.lock_calls().retain(|_, call| call.host != host);
            self.host_changed(host);
        }
    }

    pub fn reply(&self, host: u64, reply: Reply) {
        let pending = {
            let mut calls = self.lock_calls();
            match calls.get(&reply.id) {
                Some(call) if call.host == host => calls.remove(&reply.id),
                _ => None,
            }
        };
        let Some(pending) = pending else {
            tracing::debug!(id = reply.id, "ignored a reply to an unknown call");
            return;
        };
        let result = match reply.error {
            Some(error) => Err(error),
            None => Ok(reply.result.unwrap_or(Value::Null)),
        };
        let _ = pending.tx.send(result);
    }

    pub(super) async fn call_host(
        &self,
        host: u64,
        call: HostCall,
        timeout: Duration,
    ) -> Result<Value, OracleError> {
        let link = self.lock_links().get(&host).map(|link| link.tx.clone());
        let Some(link) = link else {
            return Err(unavailable("the host is not connected"));
        };
        let id = self
            .next_call
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.lock_calls().insert(id, PendingCall { host, tx });
        if link.send(ServerMessage::Call { id, call }).await.is_err() {
            self.lock_calls().remove(&id);
            return Err(unavailable("the host is not connected"));
        }
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(unavailable("the host disconnected")),
            Err(_) => {
                self.lock_calls().remove(&id);
                Err(unavailable("the host did not answer in time"))
            }
        }
    }

    fn host(&self, row: &HostRow) -> Host {
        let mut report = row.report.clone();
        if let Some(report) = &mut report
            && row.ssh.is_some()
            && !report.connection_types.iter().any(|t| t == CONNECTION_SSH)
        {
            report.connection_types.push(CONNECTION_SSH.into());
        }
        Host {
            id: row.peer.id,
            name: row.peer.label.clone(),
            added_at: row.peer.added_at,
            connected: self.host_connected(row.peer.id),
            report,
            reported_at: row.reported_at,
            environment: row.environment.clone(),
            codespaces: self.store.count_open_codespaces(row.peer.id).unwrap_or(0),
            running: self
                .store
                .count_running_codespaces(row.peer.id)
                .unwrap_or(0),
            limits: row.limits,
            reach: self.host_reach(row.peer.id),
            ssh: row.ssh.clone(),
            checks: row.checks.clone(),
            checked_at: row.checked_at,
        }
    }

    pub(super) fn host_changed(&self, peer: u64) {
        match self.store.host(peer) {
            Ok(Some(row)) => self.emit(Event::HostChanged {
                host: self.host(&row),
            }),
            Ok(None) => {}
            Err(err) => tracing::error!(error = %err, "cannot read a host"),
        }
    }

    pub fn hosts(&self) -> Result<Vec<Host>, OracleError> {
        Ok(self
            .store
            .hosts()?
            .iter()
            .map(|row| self.host(row))
            .collect())
    }

    fn host_by_name(&self, name: &str) -> Result<HostRow, OracleError> {
        self.store
            .host_by_name(name)?
            .ok_or_else(|| not_found(format!("no host has the name {name}")))
    }

    pub fn remove_host(&self, name: &str, by: Option<u64>) -> Result<(), OracleError> {
        let row = self.host_by_name(name)?;
        let closed = self.closed_codespaces(|c| c.host == row.peer.id)?;
        self.store
            .remove_host(row.peer.id)?
            .ok_or_else(|| not_found(format!("no host has the name {name}")))?;
        self.close_sessions(row.peer.id);
        self.audit(by, "host_removed", &format!("host {name}"));
        tracing::info!(host = %name, "removed a host");
        self.codespaces_removed(closed);
        self.emit(Event::HostRemoved {
            name: name.to_owned(),
        });
        Ok(())
    }

    pub fn set_host_environment(
        &self,
        name: &str,
        environment: &HostEnvironment,
        by: Option<u64>,
    ) -> Result<Host, OracleError> {
        validate_host_environment(environment)?;
        let row = self.host_by_name(name)?;
        self.store.set_host_environment(row.peer.id, environment)?;
        self.audit(by, "host_environment_set", &format!("host {name}"));
        let row = self.host_by_name(name)?;
        let host = self.host(&row);
        self.emit(Event::HostChanged { host: host.clone() });
        Ok(host)
    }

    pub fn environments(&self) -> Result<Vec<NamedEnvironment>, OracleError> {
        Ok(self
            .store
            .environments()?
            .iter()
            .map(NamedEnvironment::from)
            .collect())
    }

    pub fn set_environment(
        &self,
        name: &str,
        environment: &Environment,
        by: Option<u64>,
    ) -> Result<NamedEnvironment, OracleError> {
        if !valid_name(name) {
            return Err(bad_request(format!(
                "{name:?} is not an environment name: use 1 to 40 lowercase letters, digits, and '-', and start with a letter"
            )));
        }
        validate_environment(environment)?;
        self.compose_environment(environment)?;
        let row = self.store.set_environment(name, environment)?;
        self.audit(by, "environment_set", &format!("environment {name}"));
        let env = NamedEnvironment::from(&row);
        self.emit(Event::EnvironmentChanged {
            environment: env.clone(),
        });
        Ok(env)
    }

    pub fn delete_environment(&self, name: &str, by: Option<u64>) -> Result<(), OracleError> {
        if !self.store.delete_environment(name)? {
            return Err(not_found(format!("no environment has the name {name}")));
        }
        self.audit(by, "environment_deleted", &format!("environment {name}"));
        self.emit(Event::EnvironmentRemoved {
            name: name.to_owned(),
        });
        Ok(())
    }

    pub fn set_default_environment(
        &self,
        name: Option<&str>,
        by: Option<u64>,
    ) -> Result<Vec<NamedEnvironment>, OracleError> {
        let name = name.filter(|n| !n.is_empty());
        let before = self.environments()?;
        if !self.store.set_default_environment(name)? {
            let name = name.unwrap_or_default();
            return Err(not_found(format!("no environment has the name {name}")));
        }
        let what = match name {
            Some(name) => format!("environment {name}"),
            None => "no environment".to_owned(),
        };
        self.audit(by, "default_environment_set", &what);
        let after = self.environments()?;
        for env in &after {
            let changed = before
                .iter()
                .find(|b| b.name == env.name)
                .is_none_or(|b| b.default != env.default);
            if changed {
                self.emit(Event::EnvironmentChanged {
                    environment: env.clone(),
                });
            }
        }
        Ok(after)
    }

    fn default_environment(&self) -> Result<Environment, OracleError> {
        match self.store.default_environment()? {
            Some(row) => self.compose_environment(&row.environment),
            None => Ok(Environment::default()),
        }
    }

    fn instance_environment(
        &self,
        host: &HostRow,
        name: Option<&str>,
    ) -> Result<InstanceEnvironment, OracleError> {
        let environment = match name {
            Some(name) => {
                let environment = self
                    .store
                    .environment_by_name(name)?
                    .ok_or_else(|| not_found(format!("no environment has the name {name}")))?
                    .environment;
                self.compose_environment(&environment)?
            }
            None => self.default_environment()?,
        };
        Ok(InstanceEnvironment {
            environment,
            ca_certificates: host.environment.ca_certificates.clone(),
            docker: host.environment.docker.clone(),
        })
    }

    fn keep_environments(&self, host: &HostRow) -> Result<Vec<InstanceEnvironment>, OracleError> {
        let envs = self.store.environments()?;
        let mut keep = Vec::new();
        let mut names = std::collections::BTreeSet::new();
        let mut has_default = false;
        for ws in self.store.workspaces()? {
            if ws.host != host.peer.id {
                continue;
            }
            match ws.environment_name {
                Some(name) => {
                    names.insert(name);
                }
                None => has_default = true,
            }
        }
        if has_default && let Ok(environment) = self.default_environment() {
            keep.push(InstanceEnvironment {
                environment,
                ca_certificates: host.environment.ca_certificates.clone(),
                docker: host.environment.docker.clone(),
            });
        }
        for row in envs {
            if names.contains(&row.name)
                && let Ok(environment) = self.compose_environment(&row.environment)
            {
                keep.push(InstanceEnvironment {
                    environment,
                    ca_certificates: host.environment.ca_certificates.clone(),
                    docker: host.environment.docker.clone(),
                });
            }
        }
        Ok(keep)
    }

    pub async fn prebuild_environment(
        &self,
        host_name: &str,
        environment_name: Option<&str>,
        by: Option<u64>,
    ) -> Result<PrebuildResult, OracleError> {
        let host = self.host_by_name(host_name)?;
        let environment = self.instance_environment(&host, environment_name)?;
        let keep_environments = self.keep_environments(&host)?;
        let value = self
            .call_host(
                host.peer.id,
                HostCall::PrebuildImage(Box::new(PrebuildImage {
                    environment,
                    keep_environments,
                })),
                CREATE_TIMEOUT,
            )
            .await?;
        let result: PrebuildResult = serde_json::from_value(value).map_err(|err| {
            OracleError::new(
                ErrorCode::Internal,
                format!("the host sent a malformed prebuild result: {err}"),
            )
        })?;
        let what = environment_name.unwrap_or("default");
        self.audit(
            by,
            "environment_prebuilt",
            &format!("environment {what} on {host_name}"),
        );
        Ok(result)
    }

    pub fn set_host_ssh(
        &self,
        name: &str,
        destination: Option<&str>,
        by: Option<u64>,
    ) -> Result<Host, OracleError> {
        let destination = destination.map(str::trim).filter(|d| !d.is_empty());
        if let Some(destination) = destination
            && !valid_ssh_destination(destination)
        {
            return Err(bad_request(format!(
                "{destination:?} is not an SSH destination, such as user@host or ssh://user@host:2222"
            )));
        }
        let row = self.host_by_name(name)?;
        self.store.set_host_ssh(row.peer.id, destination)?;
        self.audit(by, "host_ssh_set", &format!("host {name}"));
        let host = self.host(&self.host_by_name(name)?);
        self.emit(Event::HostChanged { host: host.clone() });
        Ok(host)
    }

    pub async fn run_host_check(
        &self,
        name: &str,
        docker: bool,
        by: Option<u64>,
    ) -> Result<Host, OracleError> {
        let row = self.host_by_name(name)?;
        let timeout = if docker {
            DOCKER_CHECK_TIMEOUT
        } else {
            CHECK_TIMEOUT
        };
        let value = self
            .call_host(row.peer.id, HostCall::Check { docker }, timeout)
            .await?;
        let checks: HostChecks = serde_json::from_value(value)
            .map_err(|err| unavailable(format!("the host sent malformed checks: {err}")))?;
        self.store.set_host_checks(row.peer.id, &checks.checks)?;
        self.audit(by, "host_checked", &format!("host {name}"));
        let host = self.host(&self.host_by_name(name)?);
        self.emit(Event::HostChanged { host: host.clone() });
        Ok(host)
    }

    pub async fn host_volumes(&self, name: &str) -> Result<VolumeUsages, OracleError> {
        let row = self.host_by_name(name)?;
        let volumes: Vec<String> = self
            .store
            .volumes_of_host(row.peer.id)?
            .into_iter()
            .filter(|v| v.kind == VolumeKind::Incus && v.created_on_host)
            .map(|v| v.name)
            .collect();
        if volumes.is_empty() {
            return Ok(VolumeUsages::default());
        }
        let value = self
            .call_host(
                row.peer.id,
                HostCall::VolumeUsage {
                    volumes: volumes.clone(),
                },
                USAGE_TIMEOUT,
            )
            .await?;
        let reported: VolumeUsages = serde_json::from_value(value)
            .map_err(|err| unavailable(format!("the host sent malformed sizes: {err}")))?;
        let mut usages = Vec::with_capacity(volumes.len());
        for name in volumes {
            usages.push(match reported.volumes.iter().find(|u| u.name == name) {
                Some(usage) => usage.clone(),
                None => VolumeUsage {
                    name,
                    used_bytes: None,
                    total_bytes: None,
                    error: Some("the host did not report this volume".into()),
                },
            });
        }
        Ok(VolumeUsages { volumes: usages })
    }

    pub fn workspaces(&self) -> Result<Vec<Workspace>, OracleError> {
        Ok(self.store.workspaces()?.iter().map(workspace).collect())
    }

    async fn check_host(
        &self,
        host: &HostRow,
        repositories: &[Repository],
        volumes: &[WorkspaceVolume],
        required: bool,
    ) -> Result<(), OracleError> {
        let (id, name) = (host.peer.id, &host.peer.label);
        self.check_reach(id, name, repositories, required).await?;
        self.check_volumes(id, name, volumes, required).await
    }

    pub(super) fn chosen_preset(
        &self,
        workspace: &WorkspaceRow,
        preset: Option<String>,
    ) -> Result<PresetRow, OracleError> {
        let name = preset
            .or_else(|| workspace.defaults.preset.clone())
            .ok_or_else(|| {
                bad_request(format!(
                    "select a preset: the workspace {} has no default preset",
                    workspace.name
                ))
            })?;
        self.preset_by_name(&name)
    }

    fn check_defaults(
        &self,
        host: &HostRow,
        defaults: &WorkspaceDefaults,
    ) -> Result<(), OracleError> {
        if let Some(preset) = &defaults.preset {
            self.preset_by_name(preset)?;
        }
        check_limits(host, defaults.cpus, defaults.memory_mib)
            .map_err(|err| bad_request(format!("the default of the workspace: {}", err.message)))
    }

    fn check_access(
        &self,
        name: &str,
        repositories: &[Repository],
        access: &WorkspaceAccess,
    ) -> Result<Vec<String>, OracleError> {
        let credentials = self.resolve_workspace_credentials(name, &access.git_credentials)?;
        for variable in access.secrets.keys() {
            if !loom_config::valid_variable_name(variable) {
                return Err(bad_request(format!(
                    "{variable:?} is not an environment variable name"
                )));
            }
        }
        for path in access.secret_files.keys() {
            if !loom_config::valid_secret_file_path(path) {
                return Err(bad_request(format!(
                    "{path:?} is not a valid secret file path"
                )));
            }
        }
        for name in access.secrets.values().chain(access.secret_files.values()) {
            if self.store.secret_by_name(name)?.is_none() {
                return Err(bad_request(format!("no secret has the name {name:?}")));
            }
        }
        self.credential_warnings(name, repositories, &credentials)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create_workspace(
        self: &Arc<Self>,
        name: &str,
        host: &str,
        environment: Option<&str>,
        repositories: &[Repository],
        volumes: &[WorkspaceVolume],
        defaults: &WorkspaceDefaults,
        by: Option<u64>,
    ) -> Result<Workspace, OracleError> {
        Ok(self
            .create_workspace_with_access(
                name,
                host,
                environment,
                repositories,
                volumes,
                defaults,
                &WorkspaceAccess::default(),
                by,
            )
            .await?
            .workspace)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create_workspace_with_access(
        self: &Arc<Self>,
        name: &str,
        host: &str,
        environment: Option<&str>,
        repositories: &[Repository],
        volumes: &[WorkspaceVolume],
        defaults: &WorkspaceDefaults,
        access: &WorkspaceAccess,
        by: Option<u64>,
    ) -> Result<WorkspaceResult, OracleError> {
        let _workspace_guard = self.workspace_lock.lock().await;
        if !valid_name(name) {
            return Err(bad_request(format!(
                "{name:?} is not a workspace name: use 1 to 40 lowercase letters, digits, and '-', and start with a letter"
            )));
        }
        if self.store.workspace_by_name(name)?.is_some() {
            return Err(conflict(format!("a workspace has the name {name} already")));
        }
        let host = self.host_by_name(host)?;
        if let Some(env) = environment
            && self.store.environment_by_name(env)?.is_none()
        {
            return Err(not_found(format!("no environment has the name {env}")));
        }
        let repositories = self.resolve_repositories(repositories)?;
        let volumes =
            self.resolve_volumes(host.peer.id, &host.peer.label, &repositories, volumes)?;
        self.check_defaults(&host, defaults)?;
        let mut warnings = self.check_access(name, &repositories, access)?;
        self.check_host(&host, &repositories, &volumes, false)
            .await?;
        let repositories = self
            .with_default_branches(repositories, &mut warnings)
            .await?;
        let row = self.store.create_workspace_in(
            name,
            host.peer.id,
            environment,
            &repositories,
            &volumes,
            defaults,
            access,
        )?;
        self.audit(by, "workspace_created", &format!("workspace {name}"));
        let workspace = workspace(&row);
        self.emit(Event::WorkspaceChanged {
            workspace: workspace.clone(),
        });
        Ok(WorkspaceResult {
            workspace,
            warnings,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn update_workspace(
        self: &Arc<Self>,
        name: &str,
        host: Option<&str>,
        environment: Option<Option<&str>>,
        repositories: Option<&[Repository]>,
        volumes: Option<&[WorkspaceVolume]>,
        defaults: Option<&WorkspaceDefaults>,
        by: Option<u64>,
    ) -> Result<Workspace, OracleError> {
        Ok(self
            .update_workspace_with_access(
                name,
                host,
                environment,
                repositories,
                volumes,
                defaults,
                None,
                by,
            )
            .await?
            .workspace)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn update_workspace_with_access(
        self: &Arc<Self>,
        name: &str,
        host: Option<&str>,
        environment: Option<Option<&str>>,
        repositories: Option<&[Repository]>,
        volumes: Option<&[WorkspaceVolume]>,
        defaults: Option<&WorkspaceDefaults>,
        access: Option<&WorkspaceAccess>,
        by: Option<u64>,
    ) -> Result<WorkspaceResult, OracleError> {
        let _workspace_guard = self.workspace_lock.lock().await;
        let current = self
            .store
            .workspace_by_name(name)?
            .ok_or_else(|| not_found(format!("no workspace has the name {name}")))?;
        let repositories = match repositories {
            Some(repositories) => Some(self.resolve_repositories(repositories)?),
            None => None,
        };
        let checked = repositories.as_ref().unwrap_or(&current.repositories);
        let host = match host {
            Some(host) => self.host_by_name(host)?,
            None => self
                .store
                .host(current.host)?
                .ok_or_else(|| not_found("the host of the workspace is gone"))?,
        };
        if let Some(Some(env)) = environment
            && self.store.environment_by_name(env)?.is_none()
        {
            return Err(not_found(format!("no environment has the name {env}")));
        }
        let mounts = volumes.unwrap_or(&current.volumes);
        let mounts = self.resolve_volumes(host.peer.id, &host.peer.label, checked, mounts)?;
        if defaults.is_some() || host.peer.id != current.host {
            self.check_defaults(&host, defaults.unwrap_or(&current.defaults))?;
        }
        let mut warnings = self.check_access(name, checked, access.unwrap_or(&current.access))?;
        self.check_host(&host, checked, &mounts, false).await?;
        let repositories = match repositories {
            Some(repositories) => Some(
                self.with_default_branches(repositories, &mut warnings)
                    .await?,
            ),
            None => None,
        };
        let row = self
            .store
            .update_workspace_in(
                name,
                Some(host.peer.id),
                environment,
                repositories.as_deref(),
                volumes.is_some().then_some(mounts.as_slice()),
                defaults,
                access,
            )?
            .ok_or_else(|| not_found(format!("no workspace has the name {name}")))?;
        self.audit(by, "workspace_changed", &format!("workspace {name}"));
        let workspace = workspace(&row);
        self.emit(Event::WorkspaceChanged {
            workspace: workspace.clone(),
        });
        if workspace.access.git_credentials != current.access.git_credentials {
            self.emit(Event::GitChanged {
                workspaces: vec![name.to_owned()],
            });
        }
        if workspace.access.secrets != current.access.secrets
            || workspace.access.secret_files != current.access.secret_files
        {
            self.emit(Event::ConfigChanged {
                presets: Vec::new(),
                workspaces: vec![name.to_owned()],
            });
        }
        Ok(WorkspaceResult {
            workspace,
            warnings,
        })
    }

    pub async fn delete_workspace(&self, name: &str, by: Option<u64>) -> Result<(), OracleError> {
        let _workspace_guard = self.workspace_lock.lock().await;
        let closed = self.closed_codespaces(|c| c.workspace_name == name)?;
        if !self.store.delete_workspace(name)? {
            return Err(not_found(format!("no workspace has the name {name}")));
        }
        self.audit(by, "workspace_deleted", &format!("workspace {name}"));
        self.codespaces_removed(closed);
        self.emit(Event::WorkspaceRemoved {
            name: name.to_owned(),
        });
        Ok(())
    }

    fn closed_codespaces(
        &self,
        filter: impl Fn(&CodespaceRow) -> bool,
    ) -> Result<Vec<String>, OracleError> {
        Ok(self
            .store
            .codespaces()?
            .into_iter()
            .filter(|c| c.state == CodespaceState::Closed && filter(c))
            .map(|c| c.id)
            .collect())
    }

    fn codespaces_removed(&self, ids: Vec<String>) {
        for id in ids {
            self.emit(Event::CodespaceRemoved { id });
        }
    }

    pub fn codespaces(&self) -> Result<Vec<Codespace>, OracleError> {
        let rows = self.store.codespaces()?;
        let limits = self.lifecycle_limits()?;
        Ok(rows
            .iter()
            .map(|row| self.view_with(row, &limits))
            .collect())
    }

    pub(super) fn update_codespace(
        &self,
        id: &str,
        change: impl FnOnce(&mut CodespaceRow) -> bool,
    ) -> Result<Option<CodespaceRow>, OracleError> {
        self.change_codespace(id, true, change)
    }

    pub(super) fn change_codespace(
        &self,
        id: &str,
        touch: bool,
        change: impl FnOnce(&mut CodespaceRow) -> bool,
    ) -> Result<Option<CodespaceRow>, OracleError> {
        let row = {
            let _guard = self
                .codespace_lock
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let Some(mut row) = self.store.codespace(id)? else {
                return Ok(None);
            };
            if !change(&mut row) {
                return Ok(Some(row));
            }
            if touch {
                row.updated_at = now_unix();
            }
            self.store.save_codespace(&row)?;
            row
        };
        self.emit(Event::CodespaceChanged {
            codespace: self.view(&row),
        });
        Ok(Some(row))
    }

    pub async fn create_codespace(
        self: &Arc<Self>,
        args: NewCodespaceArgs,
        by: Option<u64>,
    ) -> Result<CodespaceResult, OracleError> {
        let NewCodespaceArgs {
            workspace,
            preset,
            cpus,
            memory_mib,
            base_branch,
            base_branches,
            branch,
            branches,
            skip_repositories,
            client_version,
            first_message,
        } = args;
        let _workspace_guard = self.workspace_lock.lock().await;
        let workspace = self
            .store
            .workspace_by_name(&workspace)?
            .ok_or_else(|| not_found(format!("no workspace has the name {workspace}")))?;
        let preset = self.chosen_preset(&workspace, preset)?;
        let first_message = first_message
            .as_ref()
            .map(Oracle::check_first_message)
            .transpose()?;
        let host = self
            .store
            .host(workspace.host)?
            .ok_or_else(|| not_found("the host of the workspace is gone"))?;
        let name = &host.peer.label;
        if !self.host_connected(host.peer.id) {
            return Err(unavailable(format!("the host {name} is not connected")));
        }
        if host.report.is_none() {
            return Err(unavailable(format!("the host {name} has not reported yet")));
        }
        if let Some(branch) = &base_branch
            && !valid_branch(branch)
        {
            return Err(bad_request(format!("{branch:?} is not a branch name")));
        }
        if let Some(branch) = &branch
            && !valid_branch(branch)
        {
            return Err(bad_request(format!("{branch:?} is not a branch name")));
        }
        let repositories = super::git::with_base_branches(
            &workspace.repositories,
            base_branch.as_deref(),
            &base_branches,
        )?;
        let repositories =
            super::git::chosen_repositories(repositories, &skip_repositories, &branches)?;
        let branch = branch.or_else(|| super::git::shared_branch(&repositories));
        if client_version.as_ref().is_some_and(|v| {
            v.is_empty() || v.len() > 64 || !v.chars().all(|c| c.is_ascii_graphic())
        }) {
            return Err(bad_request("the client version is not a version"));
        }
        let cpus = cpus.or(workspace.defaults.cpus).unwrap_or(DEFAULT_CPUS);
        let memory_mib = memory_mib
            .or(workspace.defaults.memory_mib)
            .unwrap_or(DEFAULT_MEMORY_MIB);
        check_limits(&host, Some(cpus), Some(memory_mib))?;
        self.check_host(&host, &repositories, &workspace.volumes, true)
            .await?;
        let empty_bases = self.empty_repository_bases(&repositories).await?;
        let volumes = self.instance_volumes(host.peer.id, &host.peer.label, &workspace.volumes)?;
        let guard = self
            .codespace_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        self.check_host_room(&host, true)?;
        let mut id = new_codespace_id();
        while self.store.codespace(&id)?.is_some() {
            id = new_codespace_id();
        }
        let branch = branch.unwrap_or_else(|| format!("loom/{id}"));
        let mut warnings = Vec::new();
        let repositories: Vec<Repository> = repositories
            .into_iter()
            .zip(empty_bases)
            .map(|(repository, empty_base)| {
                let planned = repository.branch.clone().unwrap_or_else(|| branch.clone());
                let chosen = match empty_base {
                    Some(base) if base != planned => {
                        warnings.push(format!(
                            "{} has no branches yet, so the codespace uses the branch {base} instead of {planned}",
                            repository.directory.as_deref().unwrap_or(&repository.url)
                        ));
                        base
                    }
                    _ => planned,
                };
                Repository {
                    branch: Some(chosen),
                    ..repository
                }
            })
            .collect();
        let branch = if warnings.is_empty() {
            branch
        } else {
            super::git::shared_branch(&repositories).unwrap_or(branch)
        };
        for other in self.store.codespaces()? {
            if other.workspace != workspace.id || other.state == CodespaceState::Closed {
                continue;
            }
            let used = repositories.iter().find(|repository| {
                let name = repository.branch.as_deref();
                if other.repositories.is_empty() {
                    return name == Some(other.branch.as_str());
                }
                other.repositories.iter().any(|theirs| {
                    theirs.directory == repository.directory
                        && theirs.branch.as_deref().unwrap_or(&other.branch) == name.unwrap_or("")
                })
            });
            if let Some(repository) = used {
                return Err(conflict(format!(
                    "the codespace {} of the workspace {} uses the branch {} in {} already",
                    other.id,
                    workspace.name,
                    repository.branch.as_deref().unwrap_or_default(),
                    repository
                        .directory
                        .as_deref()
                        .unwrap_or(repository.url.as_str())
                )));
            }
        }
        let now = now_unix();
        let row = CodespaceRow {
            id: id.clone(),
            workspace: workspace.id,
            workspace_name: workspace.name.clone(),
            host: host.peer.id,
            host_name: name.clone(),
            preset: Some(preset.id),
            preset_name: Some(preset.name.clone()),
            peer: None,
            state: CodespaceState::Provisioning,
            cpus,
            memory_mib,
            instance: format!("loom-{id}"),
            branch,
            base_branch,
            repositories,
            client_version,
            agent: None,
            step: None,
            error: None,
            first_message,
            created_at: now,
            updated_at: now,
            stopped_at: None,
            active: None,
            active_at: None,
            metrics: None,
            archive: None,
        };
        let (_, secret) =
            self.store
                .create_pairing_for(Role::Codespace, BOOTSTRAP_TTL, by, Some(&id))?;
        if let Err(err) = self.store.insert_codespace(&row, &volumes) {
            let _ = self.store.cancel_pairings_for(&id);
            return Err(err.into());
        }
        drop(guard);
        let link = pairing_link(&self.url, &self.identity, &secret);
        self.audit(
            by,
            "codespace_created",
            &format!(
                "codespace {id} of workspace {} on host {name}",
                workspace.name
            ),
        );
        tracing::info!(codespace = %id, workspace = %workspace.name, host = %name, "creating a codespace");
        let created = self.view(&row);
        self.emit(Event::CodespaceChanged {
            codespace: created.clone(),
        });
        self.host_changed(host.peer.id);
        let environment =
            self.instance_environment(&host, workspace.environment_name.as_deref())?;
        let keep_environments = self.keep_environments(&host)?;
        let call = CreateInstance {
            codespace: id,
            instance: row.instance.clone(),
            cpus,
            memory_mib,
            environment,
            bootstrap: Bootstrap {
                link,
                codespace: row.id.clone(),
                workspaces_root: None,
            },
            agent_version: row.client_version.clone(),
            volumes,
            keep_environments,
        };
        self.volume_hosts_changed(host.peer.id, name, &call.volumes);
        tokio::spawn(self.clone().provision(row, call));
        Ok(CodespaceResult {
            codespace: created,
            warnings,
        })
    }

    async fn provision(self: Arc<Self>, row: CodespaceRow, call: CreateInstance) {
        let id = row.id.clone();
        let result = self
            .call_host(
                row.host,
                HostCall::CreateInstance(Box::new(call)),
                CREATE_TIMEOUT,
            )
            .await;
        let update = match result {
            Ok(_) => self.update_codespace(&id, |row| {
                if row.state == CodespaceState::Provisioning {
                    row.state = CodespaceState::Starting;
                    true
                } else {
                    false
                }
            }),
            Err(err) => {
                tracing::warn!(codespace = %id, error = %err, "the host cannot create the instance");
                if let Err(err) = self.store.cancel_pairings_for(&id) {
                    tracing::error!(error = %err, "cannot cancel the pairing of a codespace");
                }
                self.update_codespace(&id, |row| {
                    if matches!(
                        row.state,
                        CodespaceState::Provisioning | CodespaceState::Starting
                    ) {
                        row.state = CodespaceState::Failed;
                        row.error = Some(err.message.clone());
                        true
                    } else {
                        false
                    }
                })
            }
        };
        if let Err(err) = update {
            tracing::error!(codespace = %id, error = %err, "cannot save the state of a codespace");
        }
    }

    pub fn close_codespace(
        self: &Arc<Self>,
        id: &str,
        by: Option<u64>,
    ) -> Result<Codespace, OracleError> {
        self.close_with(id, by, "codespace_closed")
    }

    pub(super) fn close_with(
        self: &Arc<Self>,
        id: &str,
        by: Option<u64>,
        action: &str,
    ) -> Result<Codespace, OracleError> {
        let mut start = false;
        let row = self
            .update_codespace(id, |row| match row.state {
                CodespaceState::Closed | CodespaceState::Closing => false,
                _ => {
                    row.state = CodespaceState::Closing;
                    row.error = None;
                    row.active = None;
                    start = true;
                    true
                }
            })?
            .ok_or_else(|| not_found(format!("no codespace has the ID {id}")))?;
        if start {
            self.audit(by, action, &format!("codespace {id}"));
            tracing::info!(codespace = %id, "closing a codespace");
            tokio::spawn(self.clone().close_instance(row.clone()));
        }
        Ok(self.view(&row))
    }

    fn revoke_codespace(&self, row: &CodespaceRow) {
        if let Some(peer) = row.peer {
            if let Err(err) = self.store.remove_peer(peer) {
                tracing::error!(error = %err, "cannot remove the peer of a codespace");
            }
            self.close_sessions(peer);
        }
        if let Err(err) = self.store.cancel_pairings_for(&row.id) {
            tracing::error!(error = %err, "cannot cancel the pairing of a codespace");
        }
        if let Some(host) = row
            .agent
            .as_ref()
            .and_then(|agent| agent.host_id.parse::<HostId>().ok())
        {
            self.hosts.remove_codespace(&host);
            self.relay.disconnect_host(&host);
        }
    }

    fn begin_delete(&self, id: &str) -> bool {
        self.deleting
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id.to_owned())
    }

    fn end_delete(&self, id: &str) {
        self.deleting
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
    }

    async fn close_instance(self: Arc<Self>, row: CodespaceRow) {
        let id = row.id.clone();
        if !self.begin_delete(&id) {
            self.revoke_codespace(&row);
            return;
        }
        self.collect_notes(&row).await;
        self.revoke_codespace(&row);
        self.clone().delete_instance_once(row).await;
        self.end_delete(&id);
    }

    async fn delete_instance(self: Arc<Self>, row: CodespaceRow) {
        let id = row.id.clone();
        if !self.begin_delete(&id) {
            return;
        }
        self.clone().delete_instance_once(row).await;
        self.end_delete(&id);
    }

    async fn delete_instance_once(self: Arc<Self>, row: CodespaceRow) {
        let row = match self.store.codespace(&row.id) {
            Ok(Some(stored)) if stored.host == row.host => stored,
            _ => row,
        };
        let call = HostCall::DeleteInstance {
            codespace: row.id.clone(),
            instance: row.instance.clone(),
        };
        let result = match self.archive_before_delete(&row).await {
            Ok(()) => self.call_host(row.host, call, DELETE_TIMEOUT).await,
            Err(err) => Err(err),
        };
        let id = &row.id;
        let update = match result {
            Ok(_) => self.update_codespace(id, |row| {
                if row.state == CodespaceState::Closing {
                    row.state = CodespaceState::Closed;
                    row.error = None;
                    row.step = None;
                    true
                } else {
                    false
                }
            }),
            Err(err) => {
                tracing::warn!(codespace = %id, error = %err, "cannot delete the instance yet");
                self.update_codespace(id, |row| {
                    row.error = Some(format!(
                        "the instance is not deleted yet: {}; the oracle tries again when the host reports",
                        err.message
                    ));
                    row.state == CodespaceState::Closing
                })
            }
        };
        if let Err(err) = update {
            tracing::error!(codespace = %id, error = %err, "cannot save the state of a codespace");
        }
        self.host_changed(row.host);
    }

    pub fn host_report(&self, host: u64, report: &HostReport) -> Result<(), OracleError> {
        let mut report = report.clone();
        if !report
            .connection_types
            .iter()
            .any(|kind| kind == CONNECTION_RELAY)
        {
            report.connection_types.insert(0, CONNECTION_RELAY.into());
        }
        self.store.set_host_report(host, &report)?;
        self.host_changed(host);
        Ok(())
    }

    pub fn host_instances(
        self: &Arc<Self>,
        host: u64,
        instances: Vec<InstanceReport>,
    ) -> Result<(), OracleError> {
        let me = self.identity.host_id().to_string();
        let reported: HashMap<String, InstanceReport> = instances
            .into_iter()
            .filter(|instance| instance.oracle == me)
            .map(|instance| (instance.codespace.clone(), instance))
            .collect();
        let rows: HashMap<String, CodespaceRow> = self
            .store
            .host_codespaces(host)?
            .into_iter()
            .map(|row| (row.id.clone(), row))
            .collect();
        for (id, instance) in &reported {
            let orphan = rows.get(id).is_none_or(|row| {
                matches!(row.state, CodespaceState::Closing | CodespaceState::Closed)
            });
            if orphan {
                tracing::info!(codespace = %id, instance = %instance.instance, "deleting an instance that has no open codespace");
                let row = rows.get(id).cloned().unwrap_or_else(|| CodespaceRow {
                    id: id.clone(),
                    workspace: 0,
                    workspace_name: String::new(),
                    host,
                    host_name: String::new(),
                    preset: None,
                    preset_name: None,
                    peer: None,
                    state: CodespaceState::Closed,
                    cpus: 0,
                    memory_mib: 0,
                    instance: instance.instance.clone(),
                    branch: String::new(),
                    base_branch: None,
                    repositories: Vec::new(),
                    client_version: None,
                    agent: None,
                    step: None,
                    error: None,
                    first_message: None,
                    created_at: 0,
                    updated_at: 0,
                    stopped_at: None,
                    active: None,
                    active_at: None,
                    metrics: None,
                    archive: None,
                });
                tokio::spawn(self.clone().delete_instance(row));
            }
        }
        let now = now_unix();
        for row in rows.values() {
            let settled = now.saturating_sub(row.updated_at) >= LOST_GRACE_SECS;
            if let Some(instance) = reported.get(&row.id) {
                if settled && !self.in_transition(&row.id) {
                    self.instance_running(row, instance.running);
                }
                continue;
            }
            let result = match row.state {
                CodespaceState::Starting | CodespaceState::Ready | CodespaceState::Stopped
                    if settled && !self.in_transition(&row.id) =>
                {
                    tracing::warn!(codespace = %row.id, "the host does not have the instance of a codespace");
                    self.update_codespace(&row.id, |row| {
                        let open = matches!(
                            row.state,
                            CodespaceState::Starting
                                | CodespaceState::Ready
                                | CodespaceState::Stopped
                        );
                        if open {
                            row.state = CodespaceState::Lost;
                            row.error = Some("the host does not have the instance".into());
                            row.active = None;
                        }
                        open
                    })
                }
                CodespaceState::Closing => self.update_codespace(&row.id, |row| {
                    let closing = row.state == CodespaceState::Closing;
                    if closing {
                        row.state = CodespaceState::Closed;
                        row.error = None;
                        row.step = None;
                    }
                    closing
                }),
                _ => Ok(None),
            };
            if let Err(err) = result {
                tracing::error!(codespace = %row.id, error = %err, "cannot save the state of a codespace");
            }
        }
        Ok(())
    }

    pub fn instance_progress(&self, host: u64, id: &str, step: &str) -> Result<(), OracleError> {
        let row = self
            .store
            .codespace(id)?
            .filter(|row| row.host == host)
            .ok_or_else(|| not_found(format!("this host has no codespace {id}")))?;
        self.progress(&row, step)
    }

    fn progress(&self, row: &CodespaceRow, step: &str) -> Result<(), OracleError> {
        let step: String = step.chars().take(200).collect();
        self.update_codespace(&row.id, |row| {
            row.step = Some(step.clone());
            row.state.is_open()
        })?;
        self.emit(Event::CodespaceProgress {
            id: row.id.clone(),
            step,
        });
        Ok(())
    }

    pub fn codespace_of_peer(&self, peer: u64) -> Result<CodespaceRow, OracleError> {
        self.store
            .codespace_by_peer(peer)?
            .ok_or_else(|| forbidden("this peer has no codespace"))
    }

    pub fn bundle(&self, peer: u64) -> Result<Bundle, OracleError> {
        let row = self.codespace_of_peer(peer)?;
        let workspace = self
            .store
            .workspaces()?
            .into_iter()
            .find(|workspace| workspace.id == row.workspace)
            .ok_or_else(|| not_found("the workspace of the codespace is gone"))?;
        let repositories = if row.repositories.is_empty() {
            super::git::with_base_branches(
                &workspace.repositories,
                row.base_branch.as_deref(),
                &BTreeMap::new(),
            )?
        } else {
            row.repositories.clone()
        };
        let git = self.git_setup(row.workspace, &repositories)?;
        let agent = self.agent_bundle(row.preset, row.workspace)?;
        let notes = self.shared_notes(workspace.id)?;
        let workspace_name = workspace.name.clone();
        Ok(Bundle {
            codespace: row.id.clone(),
            workspace: workspace_name,
            branch: row.branch.clone(),
            repositories,
            devices: self.device_keys()?,
            relay_url: self.url.clone(),
            preset: row.preset_name.clone(),
            git,
            agent,
            notes: Some(notes.text).filter(|text| !text.is_empty()),
            notes_revision: Some(notes.revision),
        })
    }

    pub fn device_keys(&self) -> Result<Vec<DeviceKey>, OracleError> {
        Ok(self
            .store
            .peers(Some(Role::Device))?
            .into_iter()
            .map(|peer| DeviceKey {
                label: peer.label,
                pubkey: loom_crypto::encode_key(&peer.pubkey),
                push_token: peer.push_token,
            })
            .collect())
    }

    pub fn codespace_agent(&self, peer: u64, address: &AgentAddress) -> Result<(), OracleError> {
        let row = self.codespace_of_peer(peer)?;
        let host: HostId = address
            .host_id
            .parse()
            .map_err(|_| bad_request("the host ID of the agent is not 64 hex characters"))?;
        if decode_key(&address.host_key).is_none() {
            return Err(bad_request("the host key of the agent is not a key"));
        }
        if address
            .instance
            .as_ref()
            .is_some_and(|i| i.is_empty() || i.len() > 128)
        {
            return Err(bad_request("the instance ID of the agent is not valid"));
        }
        if !matches!(
            row.state,
            CodespaceState::Provisioning | CodespaceState::Starting | CodespaceState::Ready
        ) {
            return Err(conflict(format!("the codespace is {}", row.state)));
        }
        if let Some(old) = row
            .agent
            .as_ref()
            .and_then(|agent| agent.host_id.parse::<HostId>().ok())
            && old != host
        {
            self.hosts.remove_codespace(&old);
            self.relay.disconnect_host(&old);
        }
        self.hosts.insert_codespace(host);
        let address = address.clone();
        self.update_codespace(&row.id, |row| {
            row.agent = Some(address);
            if row.state == CodespaceState::Provisioning {
                row.state = CodespaceState::Starting;
            }
            true
        })?;
        Ok(())
    }

    pub fn codespace_progress(&self, peer: u64, step: &str) -> Result<(), OracleError> {
        let row = self.codespace_of_peer(peer)?;
        self.progress(&row, step)
    }

    pub fn codespace_ready(&self, peer: u64) -> Result<(), OracleError> {
        let row = self.codespace_of_peer(peer)?;
        let mut refused = None;
        self.update_codespace(&row.id, |row| match row.state {
            CodespaceState::Provisioning
            | CodespaceState::Starting
            | CodespaceState::Lost
            | CodespaceState::Failed => {
                row.state = CodespaceState::Ready;
                row.error = None;
                row.step = None;
                row.stopped_at = None;
                row.active_at = Some(now_unix());
                true
            }
            CodespaceState::Ready => {
                let changed = row.step.is_some() || row.error.is_some();
                row.step = None;
                row.error = None;
                changed
            }
            other => {
                refused = Some(other);
                false
            }
        })?;
        if let Some(state) = refused {
            return Err(conflict(format!("the codespace is {state}")));
        }
        tracing::info!(codespace = %row.id, "a codespace is ready");
        Ok(())
    }

    pub fn codespace_failed(&self, peer: u64, error: &str) -> Result<(), OracleError> {
        let row = self.codespace_of_peer(peer)?;
        let error: String = error.chars().take(2000).collect();
        tracing::warn!(codespace = %row.id, %error, "a codespace failed");
        self.update_codespace(&row.id, |row| {
            let open = matches!(
                row.state,
                CodespaceState::Provisioning | CodespaceState::Starting | CodespaceState::Ready
            );
            if open {
                row.state = CodespaceState::Failed;
                row.error = Some(error);
            }
            open
        })?;
        Ok(())
    }

    pub(super) fn check_codespace_pairing(&self, target: Option<&str>) -> Result<String, String> {
        let Some(id) = target else {
            return Err("the pairing code has no codespace".into());
        };
        match self.store.codespace(id) {
            Ok(Some(row))
                if matches!(
                    row.state,
                    CodespaceState::Provisioning | CodespaceState::Starting
                ) =>
            {
                Ok(row.id)
            }
            Ok(_) => Err(format!("the codespace {id} does not wait for its agent")),
            Err(err) => {
                tracing::error!(error = %err, "cannot read a codespace");
                Err("the oracle cannot read the codespace".into())
            }
        }
    }

    pub(super) fn codespace_paired(&self, id: &str, peer: u64) {
        let result = self.update_codespace(id, |row| {
            row.peer = Some(peer);
            true
        });
        if let Err(err) = result {
            tracing::error!(codespace = %id, error = %err, "cannot link a codespace to its agent");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codespace_ids_start_with_a_letter() {
        for _ in 0..100 {
            let id = new_codespace_id();
            assert_eq!(id.len(), 8);
            assert!(valid_name(&id), "{id}");
        }
    }

    #[test]
    fn branches_follow_the_rules_of_git() {
        for name in ["main", "release/1.2", "feature-x_y"] {
            assert!(valid_branch(name), "{name}");
        }
        for name in [
            "", "-x", "a..b", "a b", "a:b", "x.lock", "a/", "/a", "a//b", "a@{1",
        ] {
            assert!(!valid_branch(name), "{name}");
        }
    }

    #[test]
    fn environments_are_checked() {
        let mut environment = Environment::default();
        assert!(validate_environment(&environment).is_ok());
        environment
            .variables
            .insert("HTTP_PROXY".into(), "http://proxy:3128".into());
        environment.base_image = Some("images:debian/13".into());
        assert!(validate_environment(&environment).is_ok());
        environment.variables.insert("1X".into(), "y".into());
        assert!(validate_environment(&environment).is_err());
        environment.variables.remove("1X");
        let mut host_env = HostEnvironment::default();
        assert!(validate_host_environment(&host_env).is_ok());
        host_env.ca_certificates.push("not a certificate".into());
        assert!(validate_host_environment(&host_env).is_err());
        host_env.ca_certificates.clear();
        host_env.docker.registry_mirrors.push("mirror.local".into());
        assert!(validate_host_environment(&host_env).is_err());
    }
}
