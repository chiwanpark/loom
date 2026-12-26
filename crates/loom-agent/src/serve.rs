use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Context;
use loom_agent_core::{
    Agent, AgentOptions, ConfigLoader, Observers, Repositories, SessionArchive, SessionObserver,
    SharedNotes, TelemetryReport, watch_config,
};
use loom_config::{AgentConfig, Dirs};
use loom_crypto::HostIdentity;
use loom_llm::{Auth, CredentialStore, ProviderId};
use loom_proto::{AgentInfo, InstanceId, TelemetryStatus};
use loom_telemetry::{AgentIdentity, Telemetry, UserIdentity};
use loom_transport::{AgentEntry, LinkState, Registry, RegistryError, UnixFrameListener};
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::{oneshot, watch};
use tokio_util::sync::CancellationToken;

use crate::push::PushObserver;
use crate::relay::{LocalHostKeys, relay_endpoint, start_relay, wait_registered};
use crate::server::{ServerContext, run_listener};
use crate::workspace::resolve_workspace;

pub const EXIT_ALREADY_RUNNING: i32 = 3;

pub struct ServeOptions {
    pub workspace: Option<PathBuf>,
    pub config_path: PathBuf,
    pub config: AgentConfig,
    pub dirs: Dirs,
    pub ready: Option<oneshot::Sender<Started>>,
    pub repositories: Option<Arc<dyn Repositories>>,
    pub archive: Option<Arc<dyn SessionArchive>>,
    pub credentials: Option<CredentialStore>,
    pub config_loader: Option<ConfigLoader>,
    pub repository_dirs: Vec<PathBuf>,
    pub shared_notes: Option<Arc<dyn SharedNotes>>,
    pub legacy_notes_directory: Option<PathBuf>,
    pub observer: Option<Arc<dyn SessionObserver>>,
}

pub struct Started {
    pub instance: InstanceId,
    pub relay: Option<watch::Receiver<LinkState>>,
    pub agent: Agent,
}

pub fn new_instance_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default()
}

pub async fn serve(options: ServeOptions) -> anyhow::Result<i32> {
    let ServeOptions {
        workspace,
        config_path,
        config,
        dirs,
        ready,
        repositories,
        archive,
        credentials,
        config_loader,
        repository_dirs,
        shared_notes,
        legacy_notes_directory,
        observer,
    } = options;
    let workspace = resolve_workspace(workspace.as_deref(), &config, &dirs)?;
    let instance = new_instance_id();
    let registry = Registry::new(config.runtime_dir(&dirs));
    let mut registration = match registry.claim(&instance, &workspace) {
        Ok(registration) => registration,
        Err(RegistryError::AlreadyRunning(path)) => {
            eprintln!("an agent is already running for {}", path.display());
            return Ok(EXIT_ALREADY_RUNNING);
        }
        Err(err) => return Err(err).context("could not register the agent"),
    };

    let data_dir = loom_agent_core::data_dir(&config, &dirs);
    let relay_endpoint = match relay_endpoint(&config) {
        Ok(endpoint) => endpoint,
        Err(err) => {
            tracing::error!(error = %err, "the relay is disabled");
            None
        }
    };
    let identity = Arc::new(
        HostIdentity::load_or_create(&data_dir).context("could not load the host identity")?,
    );
    let host_keys = Arc::new(LocalHostKeys::new(identity, &data_dir));
    let store = credentials
        .clone()
        .unwrap_or_else(|| CredentialStore::in_dir(&data_dir));
    let user = telemetry_user(&config, store).await;
    let (telemetry, report) = start_telemetry(&config, &instance, &workspace, user);
    let mut options = AgentOptions::new(&workspace, config, dirs.clone());
    options.config_path = Some(config_path.clone());
    options.credentials = credentials;
    options.config_loader = config_loader;
    options.repository_dirs = repository_dirs;
    options.shared_notes = shared_notes;
    options.legacy_notes_directory = legacy_notes_directory;
    // Notifications go through the relay, so only an agent with one sends them.
    let (push_observer, push_events) = match relay_endpoint {
        Some(_) => {
            let (observer, events) = PushObserver::new();
            (Some(observer as Arc<dyn SessionObserver>), Some(events))
        }
        None => (None, None),
    };
    let observers: Vec<Arc<dyn SessionObserver>> = telemetry
        .as_ref()
        .map(Telemetry::observer)
        .into_iter()
        .chain(push_observer)
        .chain(observer)
        .collect();
    options.observer = (!observers.is_empty()).then(|| Arc::new(Observers(observers)) as _);
    options.telemetry = report;
    let agent = Agent::new(options).context("could not start the agent")?;
    let _watcher = start_watcher(&agent, &config_path, &dirs);
    let log_follower = crate::logging::follow_config(&agent);

    let socket = registry.socket_path(&instance);
    let listener = UnixFrameListener::bind(&socket)
        .with_context(|| format!("could not listen on {}", socket.display()))?;
    let started_at = now_unix();
    let pid = std::process::id();
    let version = loom_version::VERSION.to_owned();
    let entry = AgentEntry {
        instance: instance.clone(),
        pid,
        workspace: workspace.clone(),
        socket: socket.clone(),
        started_at,
        version: version.clone(),
    };

    let info = AgentInfo {
        instance: InstanceId(instance.clone()),
        workspace: workspace.clone(),
        pid,
        started_at,
        version,
        default_model: None,
    };
    let shutdown = CancellationToken::new();
    let ctx = ServerContext {
        agent: agent.clone(),
        info,
        repositories,
        archive,
    };
    let mut relay_state = None;
    if let Some(endpoint) = relay_endpoint {
        let url = endpoint.url.clone();
        let mut handle = start_relay(
            ctx.clone(),
            endpoint,
            host_keys,
            &data_dir,
            push_events,
            shutdown.clone(),
        );
        relay_state = Some(handle.state.clone());
        if !wait_registered(&mut handle).await {
            tracing::warn!(relay = %url, "not registered with the relay yet; continuing in the background");
        }
    }
    let mut term = signal(SignalKind::terminate())?;
    let mut int = signal(SignalKind::interrupt())?;
    registration.publish(entry)?;
    tracing::info!(%instance, workspace = %workspace.display(), socket = %socket.display(), "agent ready");
    if let Some(ready) = ready {
        let _ = ready.send(Started {
            instance: InstanceId(instance.clone()),
            relay: relay_state,
            agent,
        });
    }
    let signals = shutdown.clone();
    tokio::spawn(async move {
        tokio::select! {
            _ = term.recv() => tracing::info!("received SIGTERM"),
            _ = int.recv() => tracing::info!("received SIGINT"),
        }
        signals.cancel();
    });
    run_listener(ctx, listener, shutdown).await;
    drop(registration);
    log_follower.abort();
    if let Some(telemetry) = telemetry {
        // Flushing blocks while the exporters send what is left.
        let _ = tokio::task::spawn_blocking(move || telemetry.shutdown()).await;
    }
    tracing::info!("agent stopped");
    Ok(0)
}

/// The running exporter, if any, and what clients are told about it.
fn start_telemetry(
    config: &AgentConfig,
    instance: &str,
    workspace: &Path,
    user: UserIdentity,
) -> (Option<Telemetry>, Option<TelemetryReport>) {
    let identity = AgentIdentity {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        instance: instance.to_owned(),
        workspace: workspace.to_path_buf(),
        user,
    };
    match Telemetry::start(&config.telemetry, &identity) {
        Ok(Some(telemetry)) => {
            tracing::info!(
                endpoint = config
                    .telemetry
                    .endpoint
                    .as_deref()
                    .unwrap_or("from the environment"),
                user = identity.user.email.as_deref().unwrap_or("unknown"),
                "exporting telemetry"
            );
            let report = telemetry.reporter();
            (Some(telemetry), Some(report))
        }
        Ok(None) => (None, None),
        Err(err) => {
            tracing::error!(error = %err, "telemetry is disabled");
            let error = err.to_string();
            let report: TelemetryReport = Arc::new(move || TelemetryStatus::Failed {
                error: error.clone(),
            });
            (None, Some(report))
        }
    }
}

/// Who uses the agent, for telemetry. Each value comes from the
/// configuration, else from the Anthropic sign-in; the email comes last
/// from `git config --global user.email`. The agent reads them when it
/// starts.
async fn telemetry_user(config: &AgentConfig, store: CredentialStore) -> UserIdentity {
    let telemetry = &config.telemetry;
    let mut user = UserIdentity {
        email: telemetry.user_email.clone(),
        account_uuid: telemetry.account_uuid.clone(),
        organization_id: telemetry.organization_id.clone(),
    };
    if !telemetry.enabled {
        return user;
    }
    let auth = Auth::new(store, loom_llm::http_client());
    match auth.account_identity(&ProviderId::from("anthropic")).await {
        Ok(Some(account)) => {
            user.email = user.email.or(account.email);
            user.account_uuid = user.account_uuid.or(account.account_uuid);
            user.organization_id = user.organization_id.or(account.organization_uuid);
        }
        Ok(None) => {}
        Err(err) => tracing::warn!(error = %err, "could not read the Anthropic sign-in"),
    }
    if user.email.is_none() {
        user.email = git_user_email().await;
    }
    user
}

/// `git config --global user.email`, if git is there and has one.
async fn git_user_email() -> Option<String> {
    let output = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        tokio::process::Command::new("git")
            .args(["config", "--global", "--get", "user.email"])
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    let email = String::from_utf8(output.stdout).ok()?.trim().to_owned();
    (output.status.success() && !email.is_empty()).then_some(email)
}

fn start_watcher(
    agent: &Agent,
    config_path: &Path,
    dirs: &Dirs,
) -> Option<loom_agent_core::ConfigWatcher> {
    if let Some(parent) = config_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    match watch_config(agent.clone(), config_path.to_path_buf(), dirs.clone()) {
        Ok(watcher) => Some(watcher),
        Err(err) => {
            tracing::warn!(error = %err, path = %config_path.display(), "config hot-reload is disabled");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[tokio::test]
    async fn the_telemetry_user_comes_from_the_config_then_the_anthropic_sign_in() {
        let dir = tempfile::tempdir().unwrap();
        let store = CredentialStore::in_dir(dir.path());
        let guard = store.lock().await.unwrap();
        let mut credentials = guard.load().await.unwrap();
        credentials.set_section(
            "anthropic",
            Some(json!({
                "access_token": "access", "refresh_token": "refresh", "expires_at": 0,
                "account_id": "account-1", "label": "me@example.com",
                "organization_id": "org-1",
            })),
        );
        guard.save(credentials).await.unwrap();
        drop(guard);

        let mut config = AgentConfig::default();
        config.telemetry.enabled = true;
        config.telemetry.user_email = Some("set@example.com".into());
        assert_eq!(
            telemetry_user(&config, CredentialStore::in_dir(dir.path())).await,
            UserIdentity {
                email: Some("set@example.com".into()),
                account_uuid: Some("account-1".into()),
                organization_id: Some("org-1".into()),
            }
        );

        // Without telemetry, the agent does not look at the sign-in.
        config.telemetry.enabled = false;
        let user = telemetry_user(&config, CredentialStore::in_dir(dir.path())).await;
        assert_eq!(user.account_uuid, None);
    }
}
