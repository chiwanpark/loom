use std::collections::{BTreeMap, HashSet};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use loom_agent_core::SharedNotes;
use loom_client::oracle_proto::SharedNotes as OracleText;
use loom_client::oracle_proto::{
    AgentAddress, Bootstrap, Bundle, DeviceKey, Event, GitSetup, PresetBundle, WORKSPACES_ROOT,
};
use loom_client::{ClientIdentity, OracleClient, OracleEndpoint, OracleEvents, pair_oracle};
use loom_config::{AgentConfig, Dirs, ManagedSettings};
use loom_crypto::{AuthorizedClients, HostIdentity, decode_key, encode_key};
use loom_llm::CredentialStore;
use loom_telemetry::Pricing;
use loom_transport::{AccessToken, LinkState};
use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, oneshot, watch};

use crate::codespace_agent::{
    OracleArchive, OracleCredentials, PresetPaths, SECRET_FILES_LIST, SECRETS_FILE, first_wait,
    report_activity, report_sessions, start_first_message, write_preset,
};
use crate::codespace_antigravity::AntigravityFiles;
use crate::codespace_git::{GitPaths, apply, serve_credentials};
use crate::codespace_notes::{OracleNotes, local_directory, save_for_oracle};
use crate::codespace_repos::{CodespaceRepositories, repository_paths};
use crate::codespace_setup::{
    STARTUP_TIMEOUT, SetupProgress, StartupContext, plan_startup, run_startup,
};
use crate::codespace_usage::{LAST_SEND, UsageLog, report_usage};
use crate::serve::{ServeOptions, Started, serve};

pub const BOOTSTRAP_FILE: &str = "bootstrap.json";
pub const MANAGED_FILE: &str = "managed.json";
pub const ORACLE_IDENTITY_FILE: &str = "oracle_identity.json";
pub const DEFAULT_WORKSPACES_ROOT: &str = "/workspaces";
const CLIENT_NAME: &str = "loom-agent";
const MAX_BACKOFF: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManagedState {
    pub url: String,
    pub host_id: String,
    pub host_key: String,
    pub codespace: String,
    pub workspaces_root: PathBuf,
}

impl ManagedState {
    pub fn load(data_dir: &Path) -> anyhow::Result<Option<Self>> {
        let path = data_dir.join(MANAGED_FILE);
        match std::fs::read(&path) {
            Ok(bytes) => {
                Ok(Some(serde_json::from_slice(&bytes).with_context(|| {
                    format!("cannot parse {}", path.display())
                })?))
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err).with_context(|| format!("cannot read {}", path.display())),
        }
    }

    pub fn save(&self, data_dir: &Path) -> anyhow::Result<()> {
        let path = data_dir.join(MANAGED_FILE);
        let partial = data_dir.join(format!("{MANAGED_FILE}.partial"));
        let write = || -> std::io::Result<()> {
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&partial)?;
            file.write_all(&serde_json::to_vec_pretty(self)?)?;
            file.sync_all()?;
            std::fs::rename(&partial, &path)
        };
        write().with_context(|| format!("cannot write {}", path.display()))
    }

    fn endpoint(&self, access: Option<AccessToken>) -> anyhow::Result<OracleEndpoint> {
        Ok(OracleEndpoint::from_parts(
            &self.url,
            &self.host_id,
            &self.host_key,
            access,
        )?)
    }
}

pub struct ManagedOptions {
    pub bootstrap: Option<PathBuf>,
    pub config_path: PathBuf,
    pub config: AgentConfig,
    pub dirs: Dirs,
}

pub fn default_bootstrap(dirs: &Dirs) -> PathBuf {
    dirs.config_dir().join(BOOTSTRAP_FILE)
}

fn access_token(config: &AgentConfig) -> anyhow::Result<Option<AccessToken>> {
    match &config.relay.cloudflare_access {
        Some(access) => Ok(Some(
            AccessToken::from_env(&access.client_id_env, &access.client_secret_env)
                .map_err(anyhow::Error::msg)?,
        )),
        None => Ok(None),
    }
}

async fn take_bootstrap(
    path: &Path,
    identity: &ClientIdentity,
    access: Option<AccessToken>,
    data_dir: &Path,
) -> anyhow::Result<ManagedState> {
    let bytes = std::fs::read(path).with_context(|| {
        format!(
            "this codespace agent has no state and no bootstrap file {}",
            path.display()
        )
    })?;
    let bootstrap: Bootstrap = serde_json::from_slice(&bytes)
        .with_context(|| format!("cannot parse {}", path.display()))?;
    let endpoint = pair_oracle(&bootstrap.link, identity, &bootstrap.codespace, access)
        .await
        .context("cannot pair with the oracle")?;
    let state = ManagedState {
        url: endpoint.url.clone(),
        host_id: endpoint.host.to_string(),
        host_key: endpoint.host_key_text(),
        codespace: bootstrap.codespace,
        workspaces_root: bootstrap
            .workspaces_root
            .unwrap_or_else(|| PathBuf::from(DEFAULT_WORKSPACES_ROOT)),
    };
    plan_startup(data_dir)?;
    state.save(data_dir)?;
    if let Err(err) = std::fs::remove_file(path) {
        tracing::warn!(error = %err, path = %path.display(), "cannot delete the bootstrap file");
    }
    tracing::info!(codespace = %state.codespace, oracle = %state.url, "paired with the oracle");
    Ok(state)
}

async fn connect(
    endpoint: &OracleEndpoint,
    identity: &ClientIdentity,
) -> (OracleClient, OracleEvents) {
    let mut backoff = Duration::from_secs(1);
    loop {
        match OracleClient::connect(endpoint, identity, CLIENT_NAME).await {
            Ok(connected) => return connected,
            Err(err) => {
                tracing::warn!(error = %err, oracle = %endpoint.url, "cannot connect to the oracle")
            }
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(MAX_BACKOFF);
    }
}

pub fn sync_devices(data_dir: &Path, devices: &[DeviceKey]) -> anyhow::Result<bool> {
    let clients = AuthorizedClients::in_dir(data_dir);
    let tokens: Vec<([u8; 32], &str)> = devices
        .iter()
        .filter_map(|device| Some((decode_key(&device.pubkey)?, device.push_token.as_deref()?)))
        .collect();
    let wanted: Vec<([u8; 32], &str)> = devices
        .iter()
        .filter_map(|device| Some((decode_key(&device.pubkey)?, device.label.as_str())))
        .collect();
    let current = clients.list()?;
    let keep: HashSet<([u8; 32], &str)> = wanted.iter().copied().collect();
    let mut changed = false;
    for client in &current {
        if !keep.contains(&(client.pubkey, client.label.as_str())) {
            clients.revoke(&client.label)?;
            changed = true;
        }
    }
    let present: HashSet<([u8; 32], &str)> = current
        .iter()
        .map(|client| (client.pubkey, client.label.as_str()))
        .collect();
    for (pubkey, label) in wanted {
        if !present.contains(&(pubkey, label)) {
            clients.authorize(pubkey, label)?;
            changed = true;
        }
    }
    let current = clients.list()?;
    for (pubkey, token) in tokens {
        let Some(client) = current.iter().find(|c| c.pubkey == pubkey) else {
            continue;
        };
        if client.push_token.as_deref() != Some(token) {
            clients.set_push_token(&pubkey, Some(token))?;
            changed = true;
        }
    }
    Ok(changed)
}

struct Link {
    endpoint: OracleEndpoint,
    identity: ClientIdentity,
    data_dir: PathBuf,
    address: AgentAddress,
    git: GitPaths,
    clients: watch::Sender<OracleClient>,
    setup: watch::Sender<GitSetup>,
    paths: PresetPaths,
    preset: Option<String>,
    environment: String,
    agent_setup: PresetBundle,
    shared: Option<(Arc<OracleNotes>, BTreeMap<String, OracleText>)>,
    codespace: String,
    wake: Arc<Notify>,
    usage: Arc<UsageLog>,
}

impl Link {
    async fn refresh(&mut self, client: &OracleClient) {
        let bundle = match client.bundle().await {
            Ok(bundle) => bundle,
            Err(err) => {
                tracing::warn!(error = %err, "cannot read the bundle from the oracle");
                return;
            }
        };
        if bundle.environment != self.environment {
            tracing::info!(environment = %bundle.environment, "the environment has a new name");
            self.environment = bundle.environment.clone();
        }
        match sync_devices(&self.data_dir, &bundle.devices) {
            Ok(true) => tracing::info!(devices = bundle.devices.len(), "updated the devices"),
            Ok(false) => {}
            Err(err) => tracing::error!(error = %err, "cannot write the devices"),
        }
        if bundle.git != *self.setup.borrow() {
            match apply(&self.git, &bundle.git).await {
                Ok(()) => {
                    tracing::info!("updated the Git setup");
                    self.setup.send_replace(bundle.git);
                }
                Err(err) => {
                    tracing::error!(error = %format!("{err:#}"), "cannot update the Git setup")
                }
            }
        }
        if bundle.agent != self.agent_setup {
            match write_preset(&self.paths, &bundle.agent) {
                Ok(()) => {
                    tracing::info!(preset = %bundle.agent.name, "updated the agent configuration");
                    self.agent_setup = bundle.agent;
                }
                Err(err) => {
                    tracing::error!(error = %format!("{err:#}"), "cannot write the agent configuration")
                }
            }
        }
    }

    fn concerns(&self, event: &Event) -> bool {
        match event {
            Event::DeviceKeysChanged | Event::EventsLost => true,
            Event::GitChanged { environments } => {
                environments.is_empty() || environments.contains(&self.environment)
            }
            Event::ConfigChanged {
                presets,
                environments,
            } => {
                (presets.is_empty() && environments.is_empty())
                    || environments.contains(&self.environment)
                    || self
                        .preset
                        .as_ref()
                        .is_some_and(|preset| presets.contains(preset))
            }
            _ => false,
        }
    }

    async fn run(
        mut self,
        mut client: OracleClient,
        mut events: OracleEvents,
        started: oneshot::Receiver<Started>,
    ) {
        let Ok(started) = started.await else {
            return;
        };
        self.address.instance = Some(started.instance.0.clone());
        let agent = started.agent.clone();
        if let Some((shared, latest)) = self.shared.take() {
            shared.start(&agent, &latest);
        }
        if let Some(mut relay) = started.relay
            && relay
                .wait_for(|s| *s == LinkState::Registered)
                .await
                .is_err()
        {
            return;
        }
        let reporters = [
            tokio::spawn(report_sessions(agent.clone(), self.clients.subscribe())),
            tokio::spawn(report_activity(agent.clone(), self.clients.subscribe())),
        ];
        let _reporters = AbortOnDrop(reporters.into_iter().collect());
        let mut first = true;
        loop {
            let reported = async {
                client.codespace_agent(self.address.clone()).await?;
                client.codespace_ready().await
            };
            match reported.await {
                Ok(()) => tracing::info!("told the oracle that the codespace is ready"),
                Err(err) => tracing::warn!(error = %err, "cannot report to the oracle"),
            }
            if first {
                first = false;
                start_first_message(&agent, &client).await;
            }
            while let Some(event) = events.recv().await {
                if let Event::CodespaceNotesWanted { codespace } = &event {
                    if *codespace == self.codespace {
                        tokio::spawn(save_for_oracle(
                            agent.clone(),
                            client.clone(),
                            self.usage.clone(),
                        ));
                    }
                    continue;
                }
                if self.concerns(&event) {
                    self.refresh(&client).await;
                    if matches!(event, Event::ConfigChanged { .. } | Event::EventsLost) {
                        self.wake.notify_one();
                    }
                }
            }
            tracing::warn!("lost the connection to the oracle");
            tokio::time::sleep(Duration::from_secs(1)).await;
            (client, events) = connect(&self.endpoint, &self.identity).await;
            if let Err(err) = client.subscribe().await {
                tracing::warn!(error = %err, "cannot subscribe to the oracle");
            }
            self.clients.send_replace(client.clone());
            self.refresh(&client).await;
            self.wake.notify_one();
        }
    }
}

struct AbortOnDrop(Vec<tokio::task::JoinHandle<()>>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        for task in &self.0 {
            task.abort();
        }
    }
}

struct OracleProgress<'a>(&'a OracleClient);

#[async_trait::async_trait]
impl SetupProgress for OracleProgress<'_> {
    async fn step(&mut self, step: &str) {
        if let Err(err) = self.0.codespace_progress(step).await {
            tracing::debug!(error = %err, "cannot report the setup progress");
        }
    }
}

fn legacy_notes_directory(root: &Path, repositories: &[PathBuf]) -> String {
    let [one] = repositories else {
        return WORKSPACES_ROOT.to_owned();
    };
    match one.strip_prefix(root) {
        Ok(relative) if !relative.as_os_str().is_empty() => {
            format!("{WORKSPACES_ROOT}/{}", relative.display())
        }
        _ => WORKSPACES_ROOT.to_owned(),
    }
}

async fn startup(root: &Path, bundle: &Bundle, data_dir: &Path, client: &OracleClient) {
    let mut env: BTreeMap<String, String> = std::env::vars().collect();
    for (name, value) in &bundle.agent.secrets {
        env.insert(name.clone(), value.expose().to_owned());
    }
    let context = StartupContext {
        data_dir,
        cwd: root,
        env,
        timeout: STARTUP_TIMEOUT,
    };
    let script = bundle.startup_script.as_deref();
    if let Err(err) = run_startup(script, context, &mut OracleProgress(client)).await {
        tracing::warn!(error = %format!("{err:#}"), "cannot run the startup script");
    }
}

pub async fn serve_managed(options: ManagedOptions) -> anyhow::Result<i32> {
    let ManagedOptions {
        bootstrap,
        config_path,
        config,
        dirs,
    } = options;
    let data_dir = loom_agent_core::data_dir(&config, &dirs);
    std::fs::create_dir_all(&data_dir)
        .with_context(|| format!("cannot make {}", data_dir.display()))?;
    let identity = ClientIdentity::load_or_create(&data_dir.join(ORACLE_IDENTITY_FILE))
        .context("cannot load the key for the oracle")?;
    let access = access_token(&config)?;
    let state = match ManagedState::load(&data_dir)? {
        Some(state) => state,
        None => {
            let path = bootstrap.unwrap_or_else(|| default_bootstrap(&dirs));
            take_bootstrap(&path, &identity, access.clone(), &data_dir).await?
        }
    };
    let endpoint = state.endpoint(access)?;
    let host = HostIdentity::load_or_create(&data_dir).context("cannot load the host keys")?;
    let address = AgentAddress {
        host_id: host.host_id().to_string(),
        host_key: encode_key(&host.static_public()),
        instance: None,
        version: Some(loom_version::VERSION.to_owned()),
        notes_sync: true,
    };
    let (client, events) = connect(&endpoint, &identity).await;
    client
        .codespace_agent(address.clone())
        .await
        .context("the oracle refused the keys of this agent")?;
    client.subscribe().await?;
    let bundle = client.bundle().await.context("cannot get the bundle")?;
    sync_devices(&data_dir, &bundle.devices)?;
    let git = GitPaths::new(&data_dir, &dirs.config_home)?;
    let (clients, client_watch) = watch::channel(client.clone());
    let helper = serve_credentials(&git, client_watch.clone())?;
    let root = state.workspaces_root.clone();
    let prepared = async {
        std::fs::create_dir_all(&root)
            .with_context(|| format!("cannot make {}", root.display()))?;
        apply(&git, &bundle.git).await.context("cannot set up Git")
    };
    if let Err(err) = prepared.await {
        let message = format!("{err:#}");
        tracing::error!(error = %message, "cannot prepare the codespace");
        client.codespace_failed(&message).await?;
        helper.abort();
        return Ok(0);
    }
    let paths = PresetPaths {
        config: config_path.clone(),
        agents_md: dirs.system_agents_md(),
        skills: dirs.config_dir().join("skills"),
        env_file: data_dir.join(SECRETS_FILE),
        secret_files: data_dir.join(SECRET_FILES_LIST),
        home: dirs.home.clone(),
    };
    let written = write_preset(&paths, &bundle.agent);
    if written.is_ok() {
        startup(&root, &bundle, &data_dir, &client).await;
    }
    let _ = client.codespace_progress("agent").await;
    let settings = ManagedSettings {
        relay_url: bundle.relay_url.clone(),
        allowed_roots: vec![root.clone()],
        workspace: root.clone(),
        env_file: paths.env_file.clone(),
    };
    let config = match written.and_then(|()| Ok(managed_config(&config_path, &dirs, &settings)?)) {
        Ok(config) => config,
        Err(err) => {
            let message = format!(
                "the preset {} does not work here: {err:#}",
                bundle.agent.name
            );
            tracing::error!(error = %message, "cannot set up the agent");
            client.codespace_failed(&message).await?;
            helper.abort();
            return Ok(0);
        }
    };
    let loader: loom_agent_core::ConfigLoader =
        Arc::new(move |path: &Path, dirs: &Dirs| managed_config(path, dirs, &settings));
    let credentials = OracleCredentials::new(
        client_watch.clone(),
        Some(AntigravityFiles::new(&dirs.home, &data_dir)),
    );
    let archive = OracleArchive::new(client_watch.clone());
    let fetched = credentials.fetch().await;
    if let Err(err) = &fetched {
        tracing::warn!(error = %format!("{err:#}"), "cannot get the model credentials");
    }
    let wake = Arc::new(Notify::new());
    let refresher = tokio::spawn(
        credentials
            .clone()
            .keep_fresh(first_wait(&fetched), wake.clone()),
    );
    let (setup, setup_watch) = watch::channel(bundle.git.clone());
    let repository_dirs = repository_paths(&root);
    let legacy_notes = legacy_notes_directory(&root, &repository_dirs);
    let canonical_root = root.canonicalize().unwrap_or_else(|_| root.clone());
    let shared = Some((
        OracleNotes::load(
            client_watch.clone(),
            &canonical_root,
            &data_dir,
            &legacy_notes,
        ),
        bundle.notes.clone(),
    ));
    let legacy_notes_directory = local_directory(&canonical_root, &legacy_notes);
    let usage = UsageLog::load(
        &data_dir,
        Pricing::new(config.telemetry.model_costs.clone()),
    );
    let usage_clients = client_watch.clone();
    let usage_reporter = tokio::spawn(report_usage(usage.clone(), client_watch.clone()));
    let repositories =
        CodespaceRepositories::new(root.clone(), setup_watch, client_watch, &git.dir)?;
    let (ready, started) = oneshot::channel();
    let link = Link {
        endpoint,
        identity,
        data_dir,
        address,
        git,
        clients,
        setup,
        paths,
        preset: bundle.preset.clone(),
        environment: bundle.environment.clone(),
        agent_setup: bundle.agent.clone(),
        shared: shared.clone(),
        codespace: bundle.codespace.clone(),
        wake,
        usage: usage.clone(),
    };
    let shared_notes = shared.map(|(notes, _)| notes as Arc<dyn SharedNotes>);
    let task = tokio::spawn(link.run(client, events, started));
    let served = serve(ServeOptions {
        workspace: Some(root),
        config_path,
        config,
        dirs,
        ready: Some(ready),
        repositories: Some(Arc::new(repositories)),
        archive: Some(archive),
        credentials: Some(CredentialStore::from_source(credentials)),
        config_loader: Some(loader),
        repository_dirs,
        shared_notes,
        legacy_notes_directory,
        observer: Some(usage.clone()),
    })
    .await;
    usage_reporter.abort();
    let client = usage_clients.borrow().clone();
    usage.send(&client, LAST_SEND).await;
    task.abort();
    refresher.abort();
    helper.abort();
    served
}

fn managed_config(
    path: &Path,
    dirs: &Dirs,
    settings: &ManagedSettings,
) -> Result<AgentConfig, loom_config::ConfigError> {
    let mut config = AgentConfig::load_preset(path, dirs, settings)?;
    loom_llm::limit_to_accounts(&mut config.llm);
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(byte: u8) -> [u8; 32] {
        [byte; 32]
    }

    fn device(label: &str, byte: u8) -> DeviceKey {
        DeviceKey {
            label: label.into(),
            pubkey: encode_key(&key(byte)),
            push_token: None,
        }
    }

    #[test]
    fn the_devices_of_the_oracle_become_the_authorized_clients() {
        let dir = tempfile::tempdir().unwrap();
        let clients = AuthorizedClients::in_dir(dir.path());
        clients.authorize(key(9), "old").unwrap();
        assert!(sync_devices(dir.path(), &[device("laptop", 1), device("phone", 2)]).unwrap());
        clients.set_push_token(&key(2), Some("token")).unwrap();
        assert!(!sync_devices(dir.path(), &[device("laptop", 1), device("phone", 2)]).unwrap());
        let list = clients.list().unwrap();
        assert_eq!(list.len(), 2);
        assert!(
            list.iter()
                .any(|c| c.label == "phone" && c.push_token.is_some())
        );
        assert!(sync_devices(dir.path(), &[device("phone", 2)]).unwrap());
        let list = clients.list().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].pubkey, key(2));

        let mut phone = device("phone", 2);
        phone.push_token = Some("fresh".into());
        let mut laptop = device("laptop", 1);
        laptop.push_token = Some("fresh".into());
        assert!(sync_devices(dir.path(), &[phone.clone()]).unwrap());
        assert!(!sync_devices(dir.path(), &[phone]).unwrap());
        assert_eq!(
            clients.list().unwrap()[0].push_token.as_deref(),
            Some("fresh")
        );
        assert!(sync_devices(dir.path(), &[device("phone", 2), laptop]).unwrap());
        let list = clients.list().unwrap();
        assert_eq!(list.iter().filter(|c| c.push_token.is_some()).count(), 1);
    }

    #[test]
    fn the_state_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        assert!(ManagedState::load(dir.path()).unwrap().is_none());
        let state = ManagedState {
            url: "wss://oracle.example.com".into(),
            host_id: "ab".repeat(32),
            host_key: encode_key(&key(3)),
            codespace: "c1".into(),
            workspaces_root: "/workspaces".into(),
        };
        state.save(dir.path()).unwrap();
        assert_eq!(ManagedState::load(dir.path()).unwrap(), Some(state));
    }

    #[test]
    fn the_notes_belong_to_the_only_repository_or_to_the_workspaces() {
        let root = Path::new("/tmp/root");
        assert_eq!(legacy_notes_directory(root, &[]), "/workspaces");
        assert_eq!(
            legacy_notes_directory(root, &[root.join("server")]),
            "/workspaces/server"
        );
        assert_eq!(
            legacy_notes_directory(root, &[root.join("acme/lib")]),
            "/workspaces/acme/lib"
        );
        assert_eq!(
            legacy_notes_directory(root, &[root.join("a"), root.join("b")]),
            "/workspaces"
        );
        assert_eq!(
            legacy_notes_directory(root, &[root.to_path_buf()]),
            "/workspaces"
        );
    }
}
