use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context, bail};
use loom_client::oracle_proto::{
    CONNECTION_RELAY, CreateInstance, ErrorCode, HostCall, HostCheck, HostCheckStatus, HostChecks,
    HostReport, Instances, OracleError, UpdateResult, VolumeUsages,
};
use loom_client::{
    AccessToken, ClientIdentity, OracleCalls, OracleClient, OracleEndpoint, pair_oracle,
};
use loom_config::HostConfig;
use loom_update::{Package, Updater, Version};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::agents::AgentSource;
use crate::driver::{CheckStatus, Driver, Progress};

pub const ORACLE_FILE: &str = "oracle.json";
pub const IDENTITY_FILE: &str = "identity.json";
pub const CLIENT_NAME: &str = "loom-host";
const MAX_BACKOFF: Duration = Duration::from_secs(30);
const RESTART_DELAY: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinedOracle {
    pub url: String,
    pub host_id: String,
    pub host_key: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_id_env: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_secret_env: Option<String>,
}

impl JoinedOracle {
    pub fn load(data_dir: &Path) -> anyhow::Result<Self> {
        let path = data_dir.join(ORACLE_FILE);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                bail!("this host has not joined an oracle; run `loom-host join <link>` first")
            }
            Err(err) => return Err(err).with_context(|| format!("cannot read {}", path.display())),
        };
        serde_json::from_slice(&bytes).with_context(|| format!("cannot parse {}", path.display()))
    }

    fn save(&self, data_dir: &Path) -> anyhow::Result<()> {
        let path = data_dir.join(ORACLE_FILE);
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&path)
            .with_context(|| format!("cannot write {}", path.display()))?;
        file.write_all(&serde_json::to_vec_pretty(self)?)?;
        Ok(())
    }

    pub fn access(&self) -> anyhow::Result<Option<AccessToken>> {
        match (&self.access_id_env, &self.access_secret_env) {
            (Some(id), Some(secret)) => AccessToken::from_env(id, secret)
                .map(Some)
                .map_err(anyhow::Error::msg),
            _ => Ok(None),
        }
    }

    pub fn endpoint(&self) -> anyhow::Result<OracleEndpoint> {
        Ok(OracleEndpoint::from_parts(
            &self.url,
            &self.host_id,
            &self.host_key,
            self.access()?,
        )?)
    }
}

pub fn identity(data_dir: &Path) -> anyhow::Result<ClientIdentity> {
    let path = data_dir.join(IDENTITY_FILE);
    ClientIdentity::load_or_create(&path)
        .with_context(|| format!("cannot read the key {}", path.display()))
}

pub struct JoinOptions {
    pub link: String,
    pub name: String,
    pub access_id_env: Option<String>,
    pub access_secret_env: Option<String>,
    pub force: bool,
}

pub async fn join(data_dir: &Path, options: JoinOptions) -> anyhow::Result<JoinedOracle> {
    if data_dir.join(ORACLE_FILE).exists() && !options.force {
        bail!(
            "this host has joined an oracle already; pass --force to join again ({})",
            data_dir.join(ORACLE_FILE).display()
        );
    }
    std::fs::create_dir_all(data_dir)
        .with_context(|| format!("cannot make {}", data_dir.display()))?;
    let mut joined = JoinedOracle {
        url: String::new(),
        host_id: String::new(),
        host_key: String::new(),
        name: options.name,
        access_id_env: options.access_id_env,
        access_secret_env: options.access_secret_env,
    };
    let identity = identity(data_dir)?;
    let endpoint = pair_oracle(&options.link, &identity, &joined.name, joined.access()?)
        .await
        .context("cannot pair with the oracle")?;
    joined.url = endpoint.url.clone();
    joined.host_id = endpoint.host.to_string();
    joined.host_key = endpoint.host_key_text();
    joined.save(data_dir)?;
    Ok(joined)
}

#[derive(Clone)]
pub struct Host {
    pub config: HostConfig,
    pub oracle: JoinedOracle,
    pub identity: Arc<ClientIdentity>,
    pub driver: Arc<dyn Driver>,
    pub agents: Arc<dyn AgentSource>,
    pub http: loom_github::Http,
    pub archive_dir: PathBuf,
    pub updates: Updates,
}

#[derive(Debug, Clone, Default)]
pub struct Updates {
    pub releases: Option<String>,
    pub dir: Option<PathBuf>,
}

fn internal(err: anyhow::Error) -> OracleError {
    OracleError::new(ErrorCode::Internal, format!("{err:#}"))
}

fn to_value(value: impl Serialize) -> Result<Value, OracleError> {
    serde_json::to_value(value)
        .map_err(|err| OracleError::new(ErrorCode::Internal, err.to_string()))
}

async fn checks(driver: &dyn Driver, oracle: &str, docker: bool) -> Vec<HostCheck> {
    driver
        .check(Some(oracle), docker)
        .await
        .into_iter()
        .map(|item| HostCheck {
            detail: item.detail(),
            name: item.name,
            status: match item.status {
                CheckStatus::Ok => HostCheckStatus::Ok,
                CheckStatus::Warning => HostCheckStatus::Warning,
                CheckStatus::Failed => HostCheckStatus::Failed,
            },
            summary: Some(item.summary),
            notes: item.notes,
        })
        .collect()
}

impl Host {
    async fn report(&self) -> anyhow::Result<HostReport> {
        let report = self.driver.report().await?;
        Ok(HostReport {
            version: loom_version::VERSION.to_owned(),
            driver: report.driver,
            cpus: report.cpus,
            memory_mib: report.memory_mib,
            architecture: report.architecture,
            storage_driver: report.storage_driver,
            incus_version: report.incus_version,
            max_codespaces: self.config.rules.max_codespaces,
            connection_types: vec![CONNECTION_RELAY.to_owned()],
            checks: checks(self.driver.as_ref(), &self.oracle.host_id, false).await,
        })
    }

    async fn send_instances(&self, client: &OracleClient) {
        match self.driver.list(&self.oracle.host_id).await {
            Ok(instances) => {
                if let Err(err) = client.host_instances(instances).await {
                    tracing::warn!(error = %err, "cannot send the instances");
                }
            }
            Err(err) => tracing::warn!(error = %format!("{err:#}"), "cannot list the instances"),
        }
    }

    async fn create(
        &self,
        client: &OracleClient,
        request: &CreateInstance,
    ) -> Result<Value, OracleError> {
        if let Some(max) = self.config.rules.max_codespaces {
            let count = self
                .driver
                .list(&self.oracle.host_id)
                .await
                .map_err(internal)?
                .len();
            if count >= max as usize {
                return Err(OracleError::new(
                    ErrorCode::Conflict,
                    format!("the host has its maximum of {max} codespaces"),
                ));
            }
        }
        let architecture = match self.driver.report().await {
            Ok(report) => report.architecture,
            Err(err) => return Err(internal(err)),
        };
        let agent = self
            .agents
            .agent(request.agent_version.as_deref(), architecture.as_deref())
            .await
            .map_err(internal)?;
        let (tx, mut rx) = mpsc::unbounded_channel::<String>();
        let progress_client = client.clone();
        let codespace = request.codespace.clone();
        let forward = tokio::spawn(async move {
            while let Some(step) = rx.recv().await {
                if let Err(err) = progress_client.instance_progress(&codespace, &step).await {
                    tracing::debug!(error = %err, "cannot send a step");
                }
            }
        });
        let result = self
            .driver
            .create(request, &self.oracle.host_id, &agent, &Progress::new(tx))
            .await;
        let _ = forward.await;
        match result {
            Ok(()) => {
                tracing::info!(codespace = %request.codespace, instance = %request.instance, "created a codespace instance");
                Ok(Value::Object(Default::default()))
            }
            Err(err) => {
                tracing::warn!(codespace = %request.codespace, error = %format!("{err:#}"), "cannot create a codespace instance");
                if let Err(cleanup) = self
                    .driver
                    .delete(&self.oracle.host_id, &request.instance)
                    .await
                {
                    tracing::warn!(error = %format!("{cleanup:#}"), "cannot remove the failed instance");
                }
                Err(internal(err))
            }
        }
    }

    async fn update(&self, version: &str) -> Result<Value, OracleError> {
        let target = Version::parse(version).map_err(|_| {
            OracleError::new(
                ErrorCode::BadRequest,
                format!("{version:?} is not a version"),
            )
        })?;
        let current = loom_update::current_version();
        if target <= current {
            return Err(OracleError::new(
                ErrorCode::Conflict,
                format!("loom-host has version {current}; it updates only to a newer version"),
            ));
        }
        let updater = match &self.updates.releases {
            Some(url) => Updater::with_releases_url(url.clone()),
            None => Updater::new(),
        };
        let dir = match &self.updates.dir {
            Some(dir) => dir.clone(),
            None => loom_update::install_dir().map_err(|err| internal(err.into()))?,
        };
        let failed = |err: loom_update::UpdateError| {
            let code = match err {
                loom_update::UpdateError::Download { .. }
                | loom_update::UpdateError::Release(_) => ErrorCode::Unavailable,
                _ => ErrorCode::Internal,
            };
            OracleError::new(code, format!("cannot update loom-host: {err}"))
        };
        let bundled = self.config.agent.path.as_ref().is_some_and(|path| {
            path.parent() == Some(dir.as_path())
                && path.file_name().is_some_and(|name| name == "loom-agent")
        });
        tracing::info!(%target, dir = %dir.display(), bundled, "updating loom-host");
        if bundled {
            updater
                .install_version(Package::Agent, &target, &dir)
                .await
                .map_err(failed)?;
        }
        updater
            .install_version(Package::Host, &target, &dir)
            .await
            .map_err(failed)?;
        tracing::info!(%target, "updated loom-host; restarting");
        to_value(UpdateResult {
            version: target.to_string(),
        })
    }

    async fn update_agent(&self, instance: &str, version: &str) -> Result<Value, OracleError> {
        let architecture = self.driver.report().await.map_err(internal)?.architecture;
        let agent = self
            .agents
            .release(version, architecture.as_deref())
            .await
            .map_err(internal)?;
        tracing::info!(%instance, %version, "updating the agent of a codespace");
        self.driver
            .update_agent(&self.oracle.host_id, instance, &agent)
            .await
            .map_err(internal)?;
        tracing::info!(%instance, %version, "updated the agent of a codespace");
        to_value(UpdateResult {
            version: version.to_owned(),
        })
    }

    async fn handle(&self, client: &OracleClient, call: HostCall) -> Result<Value, OracleError> {
        match call {
            HostCall::CreateInstance(request) => self.create(client, &request).await,
            HostCall::DeleteInstance {
                codespace,
                instance,
            } => {
                self.driver
                    .delete(&self.oracle.host_id, &instance)
                    .await
                    .map_err(internal)?;
                crate::archive::remove(&self.archive_dir, &codespace);
                tracing::info!(%instance, "deleted a codespace instance");
                Ok(Value::Object(Default::default()))
            }
            HostCall::StopInstance { instance, .. } => {
                tracing::info!(%instance, "stopping a codespace instance");
                self.driver
                    .stop(&self.oracle.host_id, &instance)
                    .await
                    .map_err(internal)?;
                tracing::info!(%instance, "stopped a codespace instance");
                Ok(Value::Object(Default::default()))
            }
            HostCall::StartInstance { instance, .. } => {
                tracing::info!(%instance, "starting a codespace instance");
                self.driver
                    .start(&self.oracle.host_id, &instance)
                    .await
                    .map_err(internal)?;
                Ok(Value::Object(Default::default()))
            }
            HostCall::ListInstances => {
                let instances = self
                    .driver
                    .list(&self.oracle.host_id)
                    .await
                    .map_err(internal)?;
                to_value(Instances { instances })
            }
            HostCall::CheckEnvironment(check) => {
                let mut result = crate::providers::check(&self.http, &check).await;
                result.volumes = true;
                result.directories = crate::volumes::check_directories(
                    &self.config.rules,
                    self.driver.local(),
                    &check.directories,
                );
                to_value(result)
            }
            HostCall::ProviderRequest(request) => {
                crate::providers::request(&self.http, &request).await
            }
            HostCall::DeleteVolume { volume } => {
                self.driver
                    .delete_volume(&self.oracle.host_id, &volume)
                    .await
                    .map_err(|err| {
                        let message = format!("{err:#}");
                        let code = if message.contains("in use") {
                            ErrorCode::Conflict
                        } else {
                            ErrorCode::Internal
                        };
                        OracleError::new(code, message)
                    })?;
                tracing::info!(%volume, "deleted a volume");
                Ok(Value::Object(Default::default()))
            }
            HostCall::PrebuildImage(request) => {
                let result = self
                    .driver
                    .prebuild_image(
                        &self.oracle.host_id,
                        &request.environment,
                        request.environment_name.as_deref(),
                        &request.keep_environments,
                    )
                    .await
                    .map_err(internal)?;
                to_value(result)
            }
            HostCall::Check { docker } => {
                tracing::info!(docker, "checking the host for the oracle");
                to_value(HostChecks {
                    checks: checks(self.driver.as_ref(), &self.oracle.host_id, docker).await,
                })
            }
            HostCall::VolumeUsage { volumes } => to_value(VolumeUsages {
                volumes: self
                    .driver
                    .volume_usage(&self.oracle.host_id, &volumes)
                    .await,
            }),
            HostCall::ArchiveFiles {
                codespace,
                instance,
                max_size,
            } => to_value(
                crate::archive::files(
                    self.driver.as_ref(),
                    &self.oracle.host_id,
                    &self.archive_dir,
                    &codespace,
                    &instance,
                    max_size,
                )
                .await?,
            ),
            HostCall::ArchiveChunk {
                codespace,
                name,
                offset,
            } => to_value(crate::archive::chunk(
                &self.archive_dir,
                &codespace,
                &name,
                offset,
            )?),
            HostCall::Update { version } => self.update(&version).await,
            HostCall::UpdateAgent {
                instance, version, ..
            } => self.update_agent(&instance, &version).await,
            HostCall::Unknown => Err(OracleError::new(
                ErrorCode::UnknownCommand,
                "this host does not know the call; update loom-host",
            )),
        }
    }

    async fn session(
        &self,
        client: OracleClient,
        mut calls: OracleCalls,
        shutdown: &CancellationToken,
        restart: &Arc<AtomicBool>,
    ) {
        match self.report().await {
            Ok(report) => {
                if let Err(err) = client.host_report(report).await {
                    tracing::warn!(error = %err, "cannot send the report");
                }
            }
            Err(err) => tracing::error!(error = %format!("{err:#}"), "cannot make the report"),
        }
        self.send_instances(&client).await;
        let mut interval = tokio::time::interval(self.config.report_interval.as_duration());
        interval.tick().await;
        loop {
            tokio::select! {
                _ = shutdown.cancelled() => return,
                call = calls.recv() => {
                    let Some((id, call)) = call else { return };
                    let update = matches!(call, HostCall::Update { .. });
                    let host = self.clone();
                    let client = client.clone();
                    let shutdown = shutdown.clone();
                    let restart = restart.clone();
                    tokio::spawn(async move {
                        let result = host.handle(&client, call).await;
                        let updated = update && result.is_ok();
                        if let Err(err) = client.reply(id, result).await {
                            tracing::warn!(error = %err, "cannot reply to the oracle");
                        }
                        if updated {
                            restart.store(true, Ordering::SeqCst);
                            tokio::time::sleep(RESTART_DELAY).await;
                            shutdown.cancel();
                        }
                    });
                }
                _ = interval.tick() => {
                    let host = self.clone();
                    let client = client.clone();
                    tokio::spawn(async move { host.send_instances(&client).await });
                }
            }
        }
    }

    pub async fn run(self, shutdown: CancellationToken) -> anyhow::Result<bool> {
        let endpoint = self.oracle.endpoint()?;
        let restart = Arc::new(AtomicBool::new(false));
        let mut backoff = Duration::from_secs(1);
        while !shutdown.is_cancelled() {
            match OracleClient::connect_with_calls(&endpoint, &self.identity, CLIENT_NAME).await {
                Ok((client, _events, calls)) => {
                    tracing::info!(oracle = %endpoint.url, "connected to the oracle");
                    backoff = Duration::from_secs(1);
                    self.session(client, calls, &shutdown, &restart).await;
                    if shutdown.is_cancelled() {
                        break;
                    }
                    tracing::warn!(oracle = %endpoint.url, "lost the connection to the oracle");
                }
                Err(err) => {
                    tracing::warn!(oracle = %endpoint.url, error = %err, "cannot connect to the oracle")
                }
            }
            tokio::select! {
                _ = shutdown.cancelled() => break,
                _ = tokio::time::sleep(backoff) => {}
            }
            backoff = (backoff * 2).min(MAX_BACKOFF);
        }
        Ok(restart.load(Ordering::SeqCst))
    }
}

#[cfg(test)]
mod tests {
    use sha2::Digest;
    use wiremock::matchers::path;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;
    use crate::{AgentCache, ProcessDriver};

    fn release_archive(name: &str, version: &str, target: &str) -> (String, Vec<u8>) {
        let stem = format!("{name}-{version}-{target}");
        let script = format!("#!/bin/sh\necho '{name} {version}'\n");
        let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::fast(),
        ));
        let mut header = tar::Header::new_gnu();
        header.set_size(script.len() as u64);
        header.set_mode(0o755);
        header.set_cksum();
        tar.append_data(&mut header, format!("{stem}/{name}"), script.as_bytes())
            .unwrap();
        (
            format!("{stem}.tar.gz"),
            tar.into_inner().unwrap().finish().unwrap(),
        )
    }

    async fn serve_release(server: &MockServer, version: &str, target: &str) {
        let mut sums = String::new();
        for name in ["loom-host", "loom-agent"] {
            let (file, data) = release_archive(name, version, target);
            let hash: String = sha2::Sha256::digest(&data)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            sums.push_str(&format!("{hash}  {file}\n"));
            Mock::given(path(format!("/download/v{version}/{file}")))
                .respond_with(ResponseTemplate::new(200).set_body_bytes(data))
                .mount(server)
                .await;
        }
        Mock::given(path(format!("/download/v{version}/SHA256SUMS")))
            .respond_with(ResponseTemplate::new(200).set_body_string(sums))
            .mount(server)
            .await;
    }

    fn host(dir: &Path, releases: String, agent: Option<PathBuf>) -> Host {
        let mut config = HostConfig::default();
        config.agent.path = agent.clone();
        Host {
            config,
            oracle: JoinedOracle {
                url: "ws://127.0.0.1:9".into(),
                host_id: "h".into(),
                host_key: "k".into(),
                name: "box".into(),
                access_id_env: None,
                access_secret_env: None,
            },
            identity: Arc::new(ClientIdentity::generate().unwrap()),
            driver: Arc::new(ProcessDriver::new(dir.join("cs"), Default::default())),
            agents: Arc::new(AgentCache::new(agent, dir.join("agents"))),
            http: loom_github::Http::new().unwrap(),
            archive_dir: dir.join("archive"),
            updates: Updates {
                releases: Some(releases),
                dir: Some(dir.join("bin")),
            },
        }
    }

    #[tokio::test]
    async fn an_update_replaces_loom_host_and_the_agent_next_to_it() {
        let Ok(target) = Package::Host.target() else {
            return;
        };
        let server = MockServer::start().await;
        serve_release(&server, "99.0.0", target).await;
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();

        let bundled = host(dir.path(), server.uri(), Some(bin.join("loom-agent")));
        let err = bundled.update("0.0.1").await.unwrap_err();
        assert_eq!(err.code, ErrorCode::Conflict);
        let err = bundled.update("98.0.0").await.unwrap_err();
        assert_eq!(err.code, ErrorCode::Unavailable);
        let result = bundled.update("99.0.0").await.unwrap();
        assert_eq!(result["version"], "99.0.0");
        for name in ["loom-host", "loom-agent"] {
            let text = std::fs::read_to_string(bin.join(name)).unwrap();
            assert!(text.contains(&format!("{name} 99.0.0")), "{name}: {text}");
        }

        std::fs::remove_file(bin.join("loom-agent")).unwrap();
        let elsewhere = host(
            dir.path(),
            server.uri(),
            Some(dir.path().join("loom-agent")),
        );
        elsewhere.update("99.0.0").await.unwrap();
        assert!(bin.join("loom-host").exists());
        assert!(!bin.join("loom-agent").exists());
    }
}
