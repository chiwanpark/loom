use std::collections::{BTreeMap, HashSet};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, bail};
use loom_agent_core::{SharedNotes, SharedText};
use loom_client::oracle_proto::{
    AgentAddress, Bootstrap, Bundle, DeviceKey, Event, GitSetup, PresetBundle,
    repository_directory, valid_directory,
};
use loom_client::{ClientIdentity, OracleClient, OracleEndpoint, OracleEvents, pair_oracle};
use loom_config::{AgentConfig, Dirs, ManagedSettings};
use loom_crypto::{AuthorizedClients, HostIdentity, decode_key, encode_key};
use loom_llm::CredentialStore;
use loom_transport::{AccessToken, LinkState};
use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, oneshot, watch};

use crate::codespace_agent::{
    OracleArchive, OracleCredentials, PresetPaths, SECRET_FILES_LIST, SECRETS_FILE, first_wait,
    report_activity, report_sessions, start_first_message, write_preset,
};
use crate::codespace_git::{
    GitPaths, ManagedClone, apply_all, git_output_within, serve_credentials,
};
use crate::codespace_notes::{OracleNotes, save_for_oracle};
use crate::codespace_repos::{CodespaceRepositories, RepositoryClone};
use crate::codespace_setup::{SETUP_TIMEOUT, SetupClone, SetupContext, SetupProgress, run_setup};
use crate::serve::{ServeOptions, Started, serve};

pub const BOOTSTRAP_FILE: &str = "bootstrap.json";
pub const MANAGED_FILE: &str = "managed.json";
pub const ORACLE_IDENTITY_FILE: &str = "oracle_identity.json";
pub const DEFAULT_WORKSPACES_ROOT: &str = "/workspaces";
const CLIENT_NAME: &str = "loom-agent";
const MAX_BACKOFF: Duration = Duration::from_secs(30);
const GIT_TIMEOUT: Duration = Duration::from_secs(30 * 60);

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

async fn git(args: &[&str], dir: Option<&Path>) -> anyhow::Result<()> {
    let mut command = tokio::process::Command::new("git");
    command
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    if let Some(dir) = dir {
        command.current_dir(dir);
    }
    let output = tokio::time::timeout(GIT_TIMEOUT, command.output())
        .await
        .map_err(|_| anyhow::anyhow!("git {} took too long", args[0]))?
        .context("cannot run git")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("git {} failed: {}", args[0], stderr.trim());
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedClone {
    pub clone: ManagedClone,
    pub url: String,
    pub base_branch: Option<String>,
    pub branch: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    pub root: PathBuf,
    pub clones: Vec<PlannedClone>,
}

impl Layout {
    pub fn managed(&self) -> Vec<ManagedClone> {
        self.clones.iter().map(|c| c.clone.clone()).collect()
    }

    pub fn repositories(&self) -> Vec<RepositoryClone> {
        self.clones
            .iter()
            .map(|c| RepositoryClone {
                directory: c
                    .clone
                    .path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                path: c.clone.path.clone(),
                url: c.url.clone(),
                provider: c.clone.provider.clone(),
                base_branch: c.base_branch.clone(),
            })
            .collect()
    }
}

pub fn layout(workspaces_root: &Path, bundle: &Bundle) -> anyhow::Result<Layout> {
    if bundle.repositories.is_empty() {
        bail!("the workspace has no repository");
    }
    let mut directories: Vec<String> = Vec::new();
    for repository in &bundle.repositories {
        let directory = repository
            .directory
            .clone()
            .or_else(|| repository_directory(&repository.url))
            .filter(|directory| valid_directory(directory))
            .with_context(|| format!("{} has no valid directory name", repository.url))?;
        if directories.contains(&directory) {
            bail!("two repositories have the directory {directory}");
        }
        directories.push(directory);
    }
    let nested = Some(workspaces_root.join(&bundle.workspace)).filter(|nested| {
        directories.len() > 1
            && valid_directory(&bundle.workspace)
            && directories
                .iter()
                .any(|d| nested.join(d).join(".git").exists())
    });
    let parent = nested.as_deref().unwrap_or(workspaces_root);
    let clones: Vec<PlannedClone> = bundle
        .repositories
        .iter()
        .zip(&directories)
        .map(|(repository, directory)| PlannedClone {
            clone: ManagedClone {
                path: parent.join(directory),
                provider: repository.provider.clone(),
            },
            url: repository.url.clone(),
            base_branch: repository.base_branch.clone(),
            branch: repository
                .branch
                .clone()
                .unwrap_or_else(|| bundle.branch.clone()),
        })
        .collect();
    let root = match clones.as_slice() {
        [one] => one.clone.path.clone(),
        _ => parent.to_path_buf(),
    };
    Ok(Layout { root, clones })
}

async fn has_branches(url: &str) -> anyhow::Result<bool> {
    let output = git_output_within(&["ls-remote", "--heads", "--", url], None, GIT_TIMEOUT).await?;
    if !output.status.success() {
        bail!(
            "git ls-remote failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(!output.stdout.is_empty())
}

async fn clone_into(url: &str, base_branch: Option<&str>, partial: &Path) -> anyhow::Result<()> {
    let partial_text = partial.to_string_lossy().into_owned();
    let mut args = vec!["clone", "--quiet"];
    if let Some(branch) = base_branch {
        args.extend(["--branch", branch]);
    }
    args.extend(["--", url, &partial_text]);
    let Err(err) = git(&args, None).await else {
        return Ok(());
    };
    if base_branch.is_none() || has_branches(url).await.unwrap_or(true) {
        return Err(err);
    }
    if partial.exists() {
        std::fs::remove_dir_all(partial)
            .with_context(|| format!("cannot remove {}", partial.display()))?;
    }
    git(&["clone", "--quiet", "--", url, &partial_text], None).await
}

async fn prepare_clone(planned: &PlannedClone) -> anyhow::Result<()> {
    let path = &planned.clone.path;
    if path.join(".git").exists() {
        return Ok(());
    }
    if path.exists() {
        bail!("{} is there already, but it is not a clone", path.display());
    }
    let parent = path.parent().context("a clone has no parent directory")?;
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .context("a clone has no directory name")?;
    std::fs::create_dir_all(parent).with_context(|| format!("cannot make {}", parent.display()))?;
    let partial = parent.join(format!(".{name}.partial"));
    if partial.exists() {
        std::fs::remove_dir_all(&partial)
            .with_context(|| format!("cannot remove {}", partial.display()))?;
    }
    clone_into(&planned.url, planned.base_branch.as_deref(), &partial)
        .await
        .with_context(|| format!("cannot clone {}", planned.url))?;
    git(
        &["switch", "--quiet", "-C", &planned.branch],
        Some(&partial),
    )
    .await?;
    git(
        &["config", "--local", "push.autoSetupRemote", "true"],
        Some(&partial),
    )
    .await?;
    std::fs::rename(&partial, path)
        .with_context(|| format!("cannot move the clone to {}", path.display()))?;
    Ok(())
}

pub async fn prepare_clones(layout: &Layout) -> anyhow::Result<()> {
    for planned in &layout.clones {
        prepare_clone(planned).await?;
    }
    Ok(())
}

struct Link {
    endpoint: OracleEndpoint,
    identity: ClientIdentity,
    data_dir: PathBuf,
    address: AgentAddress,
    git: GitPaths,
    clones: Vec<ManagedClone>,
    clients: watch::Sender<OracleClient>,
    setup: watch::Sender<GitSetup>,
    paths: PresetPaths,
    preset: Option<String>,
    workspace: String,
    agent_setup: PresetBundle,
    notes: Option<String>,
    shared: Option<(Arc<OracleNotes>, SharedText)>,
    codespace: String,
    wake: Arc<Notify>,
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
        match sync_devices(&self.data_dir, &bundle.devices) {
            Ok(true) => tracing::info!(devices = bundle.devices.len(), "updated the devices"),
            Ok(false) => {}
            Err(err) => tracing::error!(error = %err, "cannot write the devices"),
        }
        if bundle.git != *self.setup.borrow() {
            match apply_all(&self.git, &bundle.git, &self.clones).await {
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
            Event::GitChanged { workspaces } => {
                workspaces.is_empty() || workspaces.contains(&self.workspace)
            }
            Event::ConfigChanged {
                presets,
                workspaces,
            } => {
                (presets.is_empty() && workspaces.is_empty())
                    || workspaces.contains(&self.workspace)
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
            shared.start(&agent, latest);
        } else if agent.notes().trim().is_empty()
            && let Some(notes) = self.notes.take().filter(|notes| !notes.trim().is_empty())
            && let Err(err) = agent.set_notes(notes)
        {
            tracing::warn!(error = %err, "cannot write the notes of the workspace");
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
                        tokio::spawn(save_for_oracle(agent.clone(), client.clone()));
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

async fn setup_repositories(
    layout: &Layout,
    bundle: &Bundle,
    data_dir: &Path,
    client: &OracleClient,
) {
    let clones: Vec<SetupClone> = layout
        .repositories()
        .into_iter()
        .map(|repository| SetupClone {
            directory: repository.directory,
            path: repository.path,
        })
        .collect();
    let mut env: BTreeMap<String, String> = std::env::vars().collect();
    for (name, value) in &bundle.agent.secrets {
        env.insert(name.clone(), value.expose().to_owned());
    }
    let context = SetupContext {
        data_dir,
        env,
        timeout: SETUP_TIMEOUT,
    };
    if let Err(err) = run_setup(&clones, context, &mut OracleProgress(client)).await {
        tracing::warn!(error = %format!("{err:#}"), "cannot run the setup of the repositories");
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
    let layout = match layout(&state.workspaces_root, &bundle) {
        Ok(layout) => layout,
        Err(err) => {
            let message = format!("{err:#}");
            tracing::error!(error = %message, "cannot plan the clones");
            client.codespace_failed(&message).await?;
            return Ok(0);
        }
    };
    let clones = layout.managed();
    let _ = client.codespace_progress("clone").await;
    let prepared = async {
        crate::codespace_git::apply(&git, &bundle.git)
            .await
            .context("cannot set up Git")?;
        prepare_clones(&layout).await?;
        apply_all(&git, &bundle.git, &clones)
            .await
            .context("cannot set up Git")
    };
    if let Err(err) = prepared.await {
        let message = format!("{err:#}");
        tracing::error!(error = %message, "cannot prepare the workspace");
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
        setup_repositories(&layout, &bundle, &data_dir, &client).await;
    }
    let workspace = layout.root.clone();
    let _ = client.codespace_progress("agent").await;
    std::fs::create_dir_all(&workspace)
        .with_context(|| format!("cannot make {}", workspace.display()))?;
    let settings = ManagedSettings {
        relay_url: bundle.relay_url.clone(),
        allowed_roots: vec![state.workspaces_root.clone()],
        workspace: workspace.clone(),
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
    let credentials = OracleCredentials::new(client_watch.clone());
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
    let repository_dirs = layout.repositories().into_iter().map(|r| r.path).collect();
    let shared = bundle.notes_revision.map(|revision| {
        let latest = SharedText {
            text: bundle.notes.clone().unwrap_or_default(),
            revision,
        };
        (OracleNotes::load(client_watch.clone(), &data_dir), latest)
    });
    let repositories =
        CodespaceRepositories::new(layout.repositories(), setup_watch, client_watch, &git.dir)?;
    let (ready, started) = oneshot::channel();
    let link = Link {
        endpoint,
        identity,
        data_dir,
        address,
        git,
        clones,
        clients,
        setup,
        paths,
        preset: bundle.preset.clone(),
        workspace: bundle.workspace.clone(),
        agent_setup: bundle.agent.clone(),
        notes: bundle.notes.clone(),
        shared: shared.clone(),
        codespace: bundle.codespace.clone(),
        wake,
    };
    let shared_notes = shared.map(|(notes, _)| notes as Arc<dyn SharedNotes>);
    let task = tokio::spawn(link.run(client, events, started));
    let served = serve(ServeOptions {
        workspace: Some(workspace),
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
    })
    .await;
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
    use loom_client::oracle_proto::Repository;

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

    async fn run(dir: &Path, args: &[&str]) {
        let status = tokio::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.com")
            .status()
            .await
            .unwrap();
        assert!(status.success(), "git {args:?}");
    }

    #[tokio::test]
    async fn each_repository_is_a_clone_on_the_branch_of_the_codespace() {
        let dir = tempfile::tempdir().unwrap();
        let origin = dir.path().join("origin");
        std::fs::create_dir_all(&origin).unwrap();
        run(&origin, &["init", "--quiet", "-b", "main"]).await;
        std::fs::write(origin.join("README.md"), "hi\n").unwrap();
        run(&origin, &["add", "README.md"]).await;
        run(&origin, &["commit", "--quiet", "-m", "first"]).await;
        let root = dir.path().join("workspaces");
        let mut bundle = Bundle {
            codespace: "c1".into(),
            workspace: "acme".into(),
            branch: "loom/c1".into(),
            repositories: vec![Repository {
                url: origin.to_string_lossy().into_owned(),
                provider: None,
                directory: Some("server".into()),
                base_branch: Some("main".into()),
                branch: None,
            }],
            devices: Vec::new(),
            relay_url: "ws://127.0.0.1:1".into(),
            preset: None,
            git: Default::default(),
            agent: Default::default(),
            notes: None,
            notes_revision: None,
        };
        let single = layout(&root, &bundle).unwrap();
        assert_eq!(single.root, root.join("server"));
        prepare_clones(&single).await.unwrap();
        let path = &single.root;
        assert!(path.join("README.md").exists());
        let head = std::fs::read_to_string(path.join(".git/HEAD")).unwrap();
        assert_eq!(head.trim(), "ref: refs/heads/loom/c1");
        prepare_clones(&single).await.unwrap();

        let mut second = bundle.repositories[0].clone();
        second.directory = Some("client".into());
        second.provider = Some("ghe".into());
        second.branch = Some("feature/client".into());
        bundle.repositories.push(second);
        let double = layout(&root, &bundle).unwrap();
        assert_eq!(double.root, root);
        assert_eq!(
            double.managed(),
            vec![
                ManagedClone {
                    path: root.join("server"),
                    provider: None,
                },
                ManagedClone {
                    path: root.join("client"),
                    provider: Some("ghe".into()),
                },
            ]
        );
        prepare_clones(&double).await.unwrap();
        assert!(root.join("client/README.md").exists());
        let head = std::fs::read_to_string(root.join("client/.git/HEAD")).unwrap();
        assert_eq!(head.trim(), "ref: refs/heads/feature/client");
        let mut named = bundle.clone();
        named.workspace = "server".into();
        assert_eq!(layout(&root, &named).unwrap(), double);
        let mut same = bundle.clone();
        same.repositories[1].directory = Some("server".into());
        assert!(layout(&root, &same).is_err());

        let old = dir.path().join("old");
        std::fs::create_dir_all(old.join("acme/client/.git")).unwrap();
        let nested = layout(&old, &bundle).unwrap();
        assert_eq!(nested.root, old.join("acme"));
        assert_eq!(
            nested.clones[0].clone.path,
            old.join("acme/server"),
            "the clones of an earlier version stay in the directory of the workspace"
        );

        let mut missing = bundle.clone();
        missing.repositories.truncate(1);
        missing.repositories[0].directory = Some("other".into());
        missing.repositories[0].url = dir.path().join("nothing").to_string_lossy().into_owned();
        let planned = layout(&root, &missing).unwrap();
        let err = prepare_clones(&planned).await.unwrap_err();
        assert!(format!("{err:#}").contains("git clone failed"), "{err:#}");
        assert!(!root.join("other").exists());
    }

    #[tokio::test]
    async fn an_empty_repository_is_a_clone_on_the_branch_of_the_codespace() {
        let dir = tempfile::tempdir().unwrap();
        let origin = dir.path().join("origin.git");
        std::fs::create_dir_all(&origin).unwrap();
        run(&origin, &["init", "--quiet", "--bare", "-b", "main"]).await;
        let root = dir.path().join("workspaces");
        let bundle = Bundle {
            codespace: "c1".into(),
            workspace: "acme".into(),
            branch: "loom/c1".into(),
            repositories: vec![Repository {
                url: origin.to_string_lossy().into_owned(),
                provider: None,
                directory: Some("server".into()),
                base_branch: Some("main".into()),
                branch: None,
            }],
            devices: Vec::new(),
            relay_url: "ws://127.0.0.1:1".into(),
            preset: None,
            git: Default::default(),
            agent: Default::default(),
            notes: None,
            notes_revision: None,
        };
        let planned = layout(&root, &bundle).unwrap();
        prepare_clones(&planned).await.unwrap();
        let head = std::fs::read_to_string(root.join("server/.git/HEAD")).unwrap();
        assert_eq!(head.trim(), "ref: refs/heads/loom/c1");

        let mut other = bundle.clone();
        other.repositories[0].directory = Some("other".into());
        other.repositories[0].base_branch = Some("trunk".into());
        std::fs::write(root.join("server/README.md"), "hi\n").unwrap();
        run(&root.join("server"), &["add", "README.md"]).await;
        run(&root.join("server"), &["commit", "--quiet", "-m", "first"]).await;
        run(
            &root.join("server"),
            &["push", "--quiet", "origin", "loom/c1"],
        )
        .await;
        let planned = layout(&root, &other).unwrap();
        let err = prepare_clones(&planned).await.unwrap_err();
        assert!(format!("{err:#}").contains("git clone failed"), "{err:#}");
        assert!(!root.join("other").exists());
    }
}
