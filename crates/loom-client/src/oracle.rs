use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use bytes::Bytes;
use loom_crypto::{ClientIdentity, PairingUri, decode_key, encode_key};
use loom_oracle_proto::{
    AgentAddress, ArchivePage, ArchivedSession, ArchivedSessionPart, ArchivedSessions, AuditLog,
    Branches, Bundle, ClientHello, ClientMessage, Codespace, CodespaceConnection,
    CodespaceConnections, CodespaceMetrics, CodespaceResult, CodespaceSession, Codespaces, Command,
    Device, DeviceResult, Devices, Empty, Environment, EnvironmentResult, Environments, Event,
    Feature, FeatureResult, Features, FirstMessage, FirstMessageResult, GitCredential,
    GitCredentialInput, GitCredentialResult, GitCredentials, GitProvider, GitProviderInput,
    GitProviderResult, GitProviders, GitTokenResult, Host, HostCall, HostEnvironment, HostLimits,
    HostReport, HostResult, Hosts, InstanceReport, ModelAccount, ModelAccountResult, ModelAccounts,
    ModelCredentials, ModelLogin, ModelLoginInput, ModelLoginMethod, Models, NamedEnvironment,
    NamedFeature, ORACLE_INSTANCE, OracleError, OracleInfo, PROTOCOL_VERSION, Pairing, PairingLink,
    Pairings, PrebuildResult, Preset, PresetDetail, PresetResult, Presets, Reply, Repository,
    RepositorySearch, Request, SavedNotes, Secret, SecretInfo, SecretResult, Secrets, ServerHello,
    ServerMessage, SessionSummary, Sessions, SharedNotes, Skill, SkillDetail, SkillFile,
    SkillResult, Skills, UpdateResult, Volume, VolumeInput, VolumeResult, VolumeUsage,
    VolumeUsages, Volumes, Workspace, WorkspaceAccess, WorkspaceDefaults, WorkspaceNotes,
    WorkspaceResult, WorkspaceVolume, Workspaces, encode, parse_server_message,
};
use loom_proto::relay::{AgentId, HostId};
use loom_proto::{InstanceId, SequencedEvent};
use loom_transport::{AccessToken, FrameReceiver, FrameSender, FrameStream, RelayEndpoint};
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::{mpsc, oneshot};

use crate::error::{ClientError, Result};

const HELLO_TIMEOUT: Duration = Duration::from_secs(30);
const WRITE_QUEUE: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchivedSessionData {
    pub session: ArchivedSession,
    pub state: Vec<u8>,
    pub tasks: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OracleEndpoint {
    pub url: String,
    pub host: HostId,
    pub host_key: [u8; 32],
    pub access: Option<AccessToken>,
}

impl OracleEndpoint {
    pub fn from_parts(
        url: &str,
        host_id: &str,
        host_key: &str,
        access: Option<AccessToken>,
    ) -> Result<Self> {
        let host = host_id
            .parse()
            .map_err(|_| ClientError::Protocol(format!("invalid host ID {host_id:?}")))?;
        let host_key =
            decode_key(host_key).ok_or_else(|| ClientError::Protocol("invalid host key".into()))?;
        Ok(Self {
            url: url.to_owned(),
            host,
            host_key,
            access,
        })
    }

    pub fn host_key_text(&self) -> String {
        encode_key(&self.host_key)
    }

    fn endpoint(&self) -> RelayEndpoint {
        RelayEndpoint {
            url: self.url.clone(),
            access: self.access.clone(),
        }
    }

    pub fn agent(&self) -> AgentId {
        AgentId {
            host: self.host,
            instance: InstanceId(ORACLE_INSTANCE.into()),
        }
    }

    pub async fn connect_stream(&self, identity: &ClientIdentity) -> Result<FrameStream> {
        Ok(
            loom_transport::connect_relay(&self.endpoint(), self.agent(), identity, &self.host_key)
                .await?,
        )
    }

    pub fn codespace_relay(&self, address: &AgentAddress) -> Result<crate::relay::RelayHost> {
        crate::relay::RelayHost::from_parts(
            &self.url,
            &address.host_id,
            &address.host_key,
            self.access.clone(),
        )
    }

    pub async fn connect_codespace(
        &self,
        address: &AgentAddress,
        identity: &ClientIdentity,
    ) -> Result<FrameStream> {
        let relay = self.codespace_relay(address)?;
        let instance = address.instance.clone().map(InstanceId);
        relay.connect(instance.as_ref(), identity).await
    }
}

pub async fn pair_oracle(
    link: &str,
    identity: &ClientIdentity,
    label: &str,
    access: Option<AccessToken>,
) -> Result<OracleEndpoint> {
    let uri: PairingUri = link.trim().parse()?;
    if uri.instance.0 != ORACLE_INSTANCE {
        return Err(ClientError::Protocol(
            "this link pairs with an agent, not with an oracle".into(),
        ));
    }
    let endpoint = OracleEndpoint {
        url: uri.relay_url.clone(),
        host: uri.host,
        host_key: uri.host_static,
        access,
    };
    loom_transport::pair_relay(&endpoint.endpoint(), &uri, identity, label).await?;
    Ok(endpoint)
}

type Pending = Arc<Mutex<Option<HashMap<u64, oneshot::Sender<Result<Value>>>>>>;

#[derive(Clone)]
pub struct OracleClient {
    hello: Arc<ServerHello>,
    writer: mpsc::Sender<Vec<u8>>,
    pending: Pending,
    next_id: Arc<AtomicU64>,
}

pub struct OracleEvents {
    rx: mpsc::UnboundedReceiver<Event>,
}

impl OracleEvents {
    pub async fn recv(&mut self) -> Option<Event> {
        self.rx.recv().await
    }

    pub fn try_recv(&mut self) -> Option<Event> {
        self.rx.try_recv().ok()
    }
}

pub struct OracleCalls {
    rx: mpsc::UnboundedReceiver<(u64, HostCall)>,
}

impl OracleCalls {
    pub async fn recv(&mut self) -> Option<(u64, HostCall)> {
        self.rx.recv().await
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewCodespace {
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

fn done(result: Result<Empty>) -> Result<()> {
    result.map(|_| ())
}

fn protocol(err: serde_json::Error) -> ClientError {
    ClientError::Protocol(err.to_string())
}

async fn send_message(sender: &mut FrameSender, message: &ClientMessage) -> Result<()> {
    sender
        .send(Bytes::from(encode(message).map_err(protocol)?))
        .await?;
    Ok(())
}

async fn recv_message(receiver: &mut FrameReceiver) -> Result<Option<ServerMessage>> {
    loop {
        let Some(frame) = receiver.recv().await? else {
            return Ok(None);
        };
        if let Some(message) = parse_server_message(&frame).map_err(protocol)? {
            return Ok(Some(message));
        }
    }
}

impl OracleClient {
    pub async fn connect(
        endpoint: &OracleEndpoint,
        identity: &ClientIdentity,
        client_name: &str,
    ) -> Result<(Self, OracleEvents)> {
        let stream = endpoint.connect_stream(identity).await?;
        Self::over(stream, client_name).await
    }

    pub async fn over(stream: FrameStream, client_name: &str) -> Result<(Self, OracleEvents)> {
        let (client, events, _) = Self::open(stream, client_name, false).await?;
        Ok((client, events))
    }

    pub async fn connect_with_calls(
        endpoint: &OracleEndpoint,
        identity: &ClientIdentity,
        client_name: &str,
    ) -> Result<(Self, OracleEvents, OracleCalls)> {
        let stream = endpoint.connect_stream(identity).await?;
        Self::over_with_calls(stream, client_name).await
    }

    pub async fn over_with_calls(
        stream: FrameStream,
        client_name: &str,
    ) -> Result<(Self, OracleEvents, OracleCalls)> {
        let (client, events, calls) = Self::open(stream, client_name, true).await?;
        let calls = calls.ok_or(ClientError::Closed)?;
        Ok((client, events, calls))
    }

    async fn open(
        stream: FrameStream,
        client_name: &str,
        with_calls: bool,
    ) -> Result<(Self, OracleEvents, Option<OracleCalls>)> {
        let (mut sender, mut receiver, _) = stream.split();
        let handshake = async {
            send_message(
                &mut sender,
                &ClientMessage::Hello(ClientHello {
                    version: PROTOCOL_VERSION,
                    client: client_name.to_owned(),
                }),
            )
            .await?;
            loop {
                match recv_message(&mut receiver).await? {
                    Some(ServerMessage::Hello(hello)) => return Ok(hello),
                    Some(ServerMessage::Rejected(err)) => return Err(ClientError::Oracle(err)),
                    Some(_) => continue,
                    None => return Err(ClientError::Closed),
                }
            }
        };
        let hello = tokio::time::timeout(HELLO_TIMEOUT, handshake)
            .await
            .map_err(|_| ClientError::Protocol("the oracle did not say hello in time".into()))??;

        let (writer, mut queued) = mpsc::channel::<Vec<u8>>(WRITE_QUEUE);
        tokio::spawn(async move {
            while let Some(bytes) = queued.recv().await {
                if sender.send(Bytes::from(bytes)).await.is_err() {
                    break;
                }
            }
            let _ = sender.close().await;
        });
        let pending: Pending = Arc::new(Mutex::new(Some(HashMap::new())));
        let (events, rx) = mpsc::unbounded_channel();
        let (calls, calls_rx) = if with_calls {
            let (tx, rx) = mpsc::unbounded_channel();
            (Some(tx), Some(OracleCalls { rx }))
        } else {
            (None, None)
        };
        let reader_pending = pending.clone();
        tokio::spawn(async move {
            loop {
                match recv_message(&mut receiver).await {
                    Ok(Some(ServerMessage::Response(response))) => {
                        let waiter = reader_pending
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .as_mut()
                            .and_then(|pending| pending.remove(&response.id));
                        if let Some(waiter) = waiter {
                            let result = match response.error {
                                Some(err) => Err(ClientError::Oracle(err)),
                                None => Ok(response
                                    .result
                                    .unwrap_or_else(|| Value::Object(Default::default()))),
                            };
                            let _ = waiter.send(result);
                        }
                    }
                    Ok(Some(ServerMessage::Event { event })) => {
                        let _ = events.send(*event);
                    }
                    Ok(Some(ServerMessage::Call { id, call })) => {
                        if let Some(calls) = &calls {
                            let _ = calls.send((id, call));
                        }
                    }
                    Ok(Some(_)) => {}
                    Ok(None) => break,
                    Err(err) => {
                        tracing::debug!(error = %err, "the oracle connection failed");
                        break;
                    }
                }
            }
            reader_pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take();
        });
        Ok((
            Self {
                hello: Arc::new(hello),
                writer,
                pending,
                next_id: Arc::new(AtomicU64::new(1)),
            },
            OracleEvents { rx },
            calls_rx,
        ))
    }

    pub fn hello(&self) -> &ServerHello {
        &self.hello
    }

    pub fn is_closed(&self) -> bool {
        self.writer.is_closed()
            || self
                .pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_none()
    }

    pub async fn reply(
        &self,
        id: u64,
        result: std::result::Result<Value, OracleError>,
    ) -> Result<()> {
        let (result, error) = match result {
            Ok(value) => (Some(value), None),
            Err(error) => (None, Some(error)),
        };
        let bytes = encode(&ClientMessage::Reply(Reply { id, result, error })).map_err(protocol)?;
        self.writer
            .send(bytes)
            .await
            .map_err(|_| ClientError::Closed)
    }

    pub async fn call<T: DeserializeOwned>(&self, command: Command) -> Result<T> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        {
            let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            let Some(pending) = pending.as_mut() else {
                return Err(ClientError::Closed);
            };
            pending.insert(id, tx);
        }
        let bytes = encode(&ClientMessage::Request(Request { id, command })).map_err(protocol)?;
        if self.writer.send(bytes).await.is_err() {
            return Err(ClientError::Closed);
        }
        let value = rx.await.map_err(|_| ClientError::Closed)??;
        serde_json::from_value(value).map_err(protocol)
    }

    pub async fn info(&self) -> Result<OracleInfo> {
        self.call(Command::OracleInfo).await
    }

    pub async fn subscribe(&self) -> Result<()> {
        self.call::<Empty>(Command::Subscribe).await.map(|_| ())
    }

    pub async fn unsubscribe(&self) -> Result<()> {
        self.call::<Empty>(Command::Unsubscribe).await.map(|_| ())
    }

    pub async fn devices(&self) -> Result<Vec<Device>> {
        Ok(self.call::<Devices>(Command::ListDevices).await?.devices)
    }

    pub async fn rename_device(&self, id: u64, label: &str) -> Result<Device> {
        let label = label.to_owned();
        Ok(self
            .call::<DeviceResult>(Command::RenameDevice { id, label })
            .await?
            .device)
    }

    pub async fn revoke_device(&self, id: u64) -> Result<()> {
        self.call::<Empty>(Command::RevokeDevice { id })
            .await
            .map(|_| ())
    }

    pub async fn set_push_token(&self, token: Option<&str>) -> Result<()> {
        let token = token.map(str::to_owned);
        self.call::<Empty>(Command::SetPushToken { token })
            .await
            .map(|_| ())
    }

    pub async fn create_device_pairing(&self, ttl: Option<Duration>) -> Result<PairingLink> {
        let ttl_secs = ttl.map(|ttl| ttl.as_secs());
        self.call(Command::CreateDevicePairing { ttl_secs }).await
    }

    pub async fn pairings(&self) -> Result<Vec<Pairing>> {
        Ok(self.call::<Pairings>(Command::ListPairings).await?.pairings)
    }

    pub async fn cancel_pairing(&self, id: &str) -> Result<()> {
        let id = id.to_owned();
        self.call::<Empty>(Command::CancelPairing { id })
            .await
            .map(|_| ())
    }

    pub async fn create_host_pairing(&self, ttl: Option<Duration>) -> Result<PairingLink> {
        let ttl_secs = ttl.map(|ttl| ttl.as_secs());
        self.call(Command::CreateHostPairing { ttl_secs }).await
    }

    pub async fn hosts(&self) -> Result<Vec<Host>> {
        Ok(self.call::<Hosts>(Command::ListHosts).await?.hosts)
    }

    pub async fn remove_host(&self, name: &str) -> Result<()> {
        let name = name.to_owned();
        done(self.call(Command::RemoveHost { name }).await)
    }

    pub async fn set_host_environment(
        &self,
        name: &str,
        environment: HostEnvironment,
    ) -> Result<Host> {
        let name = name.to_owned();
        Ok(self
            .call::<HostResult>(Command::SetHostEnvironment { name, environment })
            .await?
            .host)
    }

    pub async fn environments(&self) -> Result<Vec<NamedEnvironment>> {
        Ok(self
            .call::<Environments>(Command::ListEnvironments)
            .await?
            .environments)
    }

    pub async fn set_environment(
        &self,
        name: &str,
        environment: Environment,
    ) -> Result<NamedEnvironment> {
        let name = name.to_owned();
        Ok(self
            .call::<EnvironmentResult>(Command::SetEnvironment { name, environment })
            .await?
            .environment)
    }

    pub async fn delete_environment(&self, name: &str) -> Result<()> {
        let name = name.to_owned();
        done(self.call(Command::DeleteEnvironment { name }).await)
    }

    pub async fn set_default_environment(
        &self,
        name: Option<&str>,
    ) -> Result<Vec<NamedEnvironment>> {
        let name = name.map(str::to_owned);
        Ok(self
            .call::<Environments>(Command::SetDefaultEnvironment { name })
            .await?
            .environments)
    }

    pub async fn features(&self) -> Result<Vec<NamedFeature>> {
        Ok(self.call::<Features>(Command::ListFeatures).await?.features)
    }

    pub async fn set_feature(&self, name: &str, feature: Feature) -> Result<NamedFeature> {
        let name = name.to_owned();
        Ok(self
            .call::<FeatureResult>(Command::SetFeature { name, feature })
            .await?
            .feature)
    }

    pub async fn delete_feature(&self, name: &str) -> Result<()> {
        let name = name.to_owned();
        done(self.call(Command::DeleteFeature { name }).await)
    }

    pub async fn prebuild_environment(
        &self,
        host: &str,
        environment: Option<&str>,
    ) -> Result<PrebuildResult> {
        self.call(Command::PrebuildEnvironment {
            host: host.to_owned(),
            environment: environment.map(str::to_owned),
        })
        .await
    }

    pub async fn set_host_ssh(&self, name: &str, destination: Option<&str>) -> Result<Host> {
        let name = name.to_owned();
        let destination = destination.map(str::to_owned);
        Ok(self
            .call::<HostResult>(Command::SetHostSsh { name, destination })
            .await?
            .host)
    }

    pub async fn set_host_limits(&self, name: &str, limits: HostLimits) -> Result<Host> {
        let name = name.to_owned();
        Ok(self
            .call::<HostResult>(Command::SetHostLimits { name, limits })
            .await?
            .host)
    }

    pub async fn check_host(&self, name: &str, docker: bool) -> Result<Host> {
        let name = name.to_owned();
        Ok(self
            .call::<HostResult>(Command::CheckHost { name, docker })
            .await?
            .host)
    }

    pub async fn host_volumes(&self, name: &str) -> Result<Vec<VolumeUsage>> {
        let name = name.to_owned();
        Ok(self
            .call::<VolumeUsages>(Command::HostVolumes { name })
            .await?
            .volumes)
    }

    pub async fn update_oracle(&self, version: &str) -> Result<String> {
        let version = version.to_owned();
        Ok(self
            .call::<UpdateResult>(Command::UpdateOracle { version })
            .await?
            .version)
    }

    pub async fn update_host(&self, name: &str, version: &str) -> Result<String> {
        let (name, version) = (name.to_owned(), version.to_owned());
        Ok(self
            .call::<UpdateResult>(Command::UpdateHost { name, version })
            .await?
            .version)
    }

    pub async fn update_codespace_agent(&self, id: &str, version: &str) -> Result<String> {
        let (id, version) = (id.to_owned(), version.to_owned());
        Ok(self
            .call::<UpdateResult>(Command::UpdateCodespaceAgent { id, version })
            .await?
            .version)
    }

    pub async fn workspaces(&self) -> Result<Vec<Workspace>> {
        Ok(self
            .call::<Workspaces>(Command::ListWorkspaces)
            .await?
            .workspaces)
    }

    pub async fn create_workspace(
        &self,
        name: &str,
        host: &str,
        repositories: Vec<Repository>,
    ) -> Result<Workspace> {
        self.create_workspace_with(
            name,
            host,
            repositories,
            Vec::new(),
            WorkspaceDefaults::default(),
        )
        .await
    }

    pub async fn create_workspace_with_volumes(
        &self,
        name: &str,
        host: &str,
        repositories: Vec<Repository>,
        volumes: Vec<WorkspaceVolume>,
    ) -> Result<Workspace> {
        self.create_workspace_with(
            name,
            host,
            repositories,
            volumes,
            WorkspaceDefaults::default(),
        )
        .await
    }

    pub async fn create_workspace_with(
        &self,
        name: &str,
        host: &str,
        repositories: Vec<Repository>,
        volumes: Vec<WorkspaceVolume>,
        defaults: WorkspaceDefaults,
    ) -> Result<Workspace> {
        self.create_workspace_in(name, host, None, repositories, volumes, defaults)
            .await
    }

    pub async fn create_workspace_in(
        &self,
        name: &str,
        host: &str,
        environment: Option<&str>,
        repositories: Vec<Repository>,
        volumes: Vec<WorkspaceVolume>,
        defaults: WorkspaceDefaults,
    ) -> Result<Workspace> {
        Ok(self
            .create_workspace_with_access(
                name,
                host,
                environment,
                repositories,
                volumes,
                defaults,
                WorkspaceAccess::default(),
            )
            .await?
            .workspace)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create_workspace_with_access(
        &self,
        name: &str,
        host: &str,
        environment: Option<&str>,
        repositories: Vec<Repository>,
        volumes: Vec<WorkspaceVolume>,
        defaults: WorkspaceDefaults,
        access: WorkspaceAccess,
    ) -> Result<WorkspaceResult> {
        let (name, host) = (name.to_owned(), host.to_owned());
        self.call(Command::CreateWorkspace {
            name,
            host,
            environment: environment.map(str::to_owned),
            repositories,
            volumes,
            defaults,
            access,
        })
        .await
    }

    pub async fn update_workspace(
        &self,
        name: &str,
        host: Option<&str>,
        repositories: Option<Vec<Repository>>,
        volumes: Option<Vec<WorkspaceVolume>>,
    ) -> Result<Workspace> {
        self.update_workspace_with(name, host, repositories, volumes, None)
            .await
    }

    pub async fn update_workspace_with(
        &self,
        name: &str,
        host: Option<&str>,
        repositories: Option<Vec<Repository>>,
        volumes: Option<Vec<WorkspaceVolume>>,
        defaults: Option<WorkspaceDefaults>,
    ) -> Result<Workspace> {
        self.update_workspace_in(name, host, None, repositories, volumes, defaults)
            .await
    }

    pub async fn update_workspace_in(
        &self,
        name: &str,
        host: Option<&str>,
        environment: Option<Option<&str>>,
        repositories: Option<Vec<Repository>>,
        volumes: Option<Vec<WorkspaceVolume>>,
        defaults: Option<WorkspaceDefaults>,
    ) -> Result<Workspace> {
        Ok(self
            .update_workspace_with_access(
                name,
                host,
                environment,
                repositories,
                volumes,
                defaults,
                None,
            )
            .await?
            .workspace)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn update_workspace_with_access(
        &self,
        name: &str,
        host: Option<&str>,
        environment: Option<Option<&str>>,
        repositories: Option<Vec<Repository>>,
        volumes: Option<Vec<WorkspaceVolume>>,
        defaults: Option<WorkspaceDefaults>,
        access: Option<WorkspaceAccess>,
    ) -> Result<WorkspaceResult> {
        self.call(Command::UpdateWorkspace {
            name: name.to_owned(),
            host: host.map(str::to_owned),
            environment: environment.map(|e| e.unwrap_or_default().to_owned()),
            repositories,
            volumes,
            defaults,
            access,
        })
        .await
    }

    pub async fn delete_workspace(&self, name: &str) -> Result<()> {
        let name = name.to_owned();
        done(self.call(Command::DeleteWorkspace { name }).await)
    }

    pub async fn codespaces(&self) -> Result<Vec<Codespace>> {
        Ok(self
            .call::<Codespaces>(Command::ListCodespaces)
            .await?
            .codespaces)
    }

    pub async fn create_codespace(&self, new: NewCodespace) -> Result<Codespace> {
        Ok(self.create_codespace_with_warnings(new).await?.codespace)
    }

    pub async fn create_codespace_with_warnings(
        &self,
        new: NewCodespace,
    ) -> Result<CodespaceResult> {
        self.call::<CodespaceResult>(Command::CreateCodespace {
            workspace: new.workspace,
            preset: new.preset,
            cpus: new.cpus,
            memory_mib: new.memory_mib,
            base_branch: new.base_branch,
            base_branches: new.base_branches,
            branch: new.branch,
            branches: new.branches,
            skip_repositories: new.skip_repositories,
            client_version: new.client_version,
            first_message: new.first_message,
        })
        .await
    }

    pub async fn close_codespace(&self, id: &str) -> Result<Codespace> {
        let id = id.to_owned();
        Ok(self
            .call::<CodespaceResult>(Command::CloseCodespace { id })
            .await?
            .codespace)
    }

    pub async fn stop_codespace(&self, id: &str) -> Result<Codespace> {
        let id = id.to_owned();
        Ok(self
            .call::<CodespaceResult>(Command::StopCodespace { id })
            .await?
            .codespace)
    }

    pub async fn resume_codespace(&self, id: &str) -> Result<Codespace> {
        let id = id.to_owned();
        Ok(self
            .call::<CodespaceResult>(Command::ResumeCodespace { id })
            .await?
            .codespace)
    }

    pub async fn codespace_connections(
        &self,
        id: &str,
        types: &[&str],
    ) -> Result<Vec<CodespaceConnection>> {
        let id = id.to_owned();
        let types = types.iter().map(|t| (*t).to_owned()).collect();
        Ok(self
            .call::<CodespaceConnections>(Command::CodespaceConnections { id, types })
            .await?
            .connections)
    }

    pub async fn audit(&self, limit: Option<u32>, before: Option<u64>) -> Result<AuditLog> {
        self.call(Command::ListAudit { limit, before }).await
    }

    pub async fn archive_page(
        &self,
        codespace: &str,
        session: &str,
        after: Option<u64>,
    ) -> Result<ArchivePage> {
        self.call(Command::ArchiveEvents {
            codespace: codespace.to_owned(),
            session: session.to_owned(),
            after,
        })
        .await
    }

    pub async fn archived_events(
        &self,
        codespace: &str,
        session: &str,
    ) -> Result<Vec<SequencedEvent>> {
        let mut events = Vec::new();
        let mut after = None;
        loop {
            let page = self.archive_page(codespace, session, after).await?;
            for data in &page.events {
                let bytes = STANDARD
                    .decode(data)
                    .map_err(|err| ClientError::Protocol(format!("bad archived event: {err}")))?;
                match loom_proto::decode::<SequencedEvent>(&bytes) {
                    Ok(event) => events.push(event),
                    Err(err) => tracing::debug!(error = %err, "skipping an archived event"),
                }
            }
            if !page.more || page.last.is_none() || page.last == after {
                return Ok(events);
            }
            after = page.last;
        }
    }

    pub async fn archived_sessions(&self) -> Result<Vec<ArchivedSession>> {
        Ok(self
            .call::<ArchivedSessions>(Command::ListArchivedSessions)
            .await?
            .sessions)
    }

    pub async fn archived_session_part(
        &self,
        codespace: &str,
        session: &str,
        offset: u64,
    ) -> Result<ArchivedSessionPart> {
        self.call(Command::GetArchivedSession {
            codespace: codespace.to_owned(),
            session: session.to_owned(),
            offset,
        })
        .await
    }

    pub async fn archived_session(
        &self,
        codespace: &str,
        session: &str,
    ) -> Result<ArchivedSessionData> {
        let mut state = Vec::new();
        loop {
            let part = self
                .archived_session_part(codespace, session, state.len() as u64)
                .await?;
            let bytes = STANDARD
                .decode(&part.state)
                .map_err(|err| ClientError::Protocol(format!("bad archived session: {err}")))?;
            let done = bytes.is_empty() || state.len() + bytes.len() >= part.size as usize;
            state.extend(bytes);
            if done {
                if state.len() as u64 != part.size {
                    return Err(ClientError::Protocol(
                        "the archived session changed while it was read".into(),
                    ));
                }
                return Ok(ArchivedSessionData {
                    session: part.session,
                    state,
                    tasks: part.tasks,
                });
            }
        }
    }

    pub async fn mark_session_resumed(&self, codespace: &str, session: &str) -> Result<()> {
        done(
            self.call(Command::MarkSessionResumed {
                codespace: codespace.to_owned(),
                session: session.to_owned(),
            })
            .await,
        )
    }

    pub async fn codespace_activity(
        &self,
        active: bool,
        metrics: Option<CodespaceMetrics>,
    ) -> Result<()> {
        done(
            self.call(Command::CodespaceActivity { active, metrics })
                .await,
        )
    }

    pub async fn git_providers(&self) -> Result<Vec<GitProvider>> {
        Ok(self
            .call::<GitProviders>(Command::ListGitProviders)
            .await?
            .providers)
    }

    pub async fn set_git_provider(&self, input: GitProviderInput) -> Result<GitProvider> {
        Ok(self
            .call::<GitProviderResult>(Command::SetGitProvider(input))
            .await?
            .provider)
    }

    pub async fn delete_git_provider(&self, name: &str) -> Result<()> {
        let name = name.to_owned();
        done(self.call(Command::DeleteGitProvider { name }).await)
    }

    pub async fn git_credentials(&self) -> Result<Vec<GitCredential>> {
        Ok(self
            .call::<GitCredentials>(Command::ListGitCredentials)
            .await?
            .credentials)
    }

    pub async fn set_git_credential(&self, input: GitCredentialInput) -> Result<GitCredential> {
        Ok(self
            .call::<GitCredentialResult>(Command::SetGitCredential(input))
            .await?
            .credential)
    }

    pub async fn check_git_credential(&self, name: &str) -> Result<GitCredential> {
        let name = name.to_owned();
        Ok(self
            .call::<GitCredentialResult>(Command::CheckGitCredential { name })
            .await?
            .credential)
    }

    pub async fn delete_git_credential(&self, name: &str) -> Result<()> {
        let name = name.to_owned();
        done(self.call(Command::DeleteGitCredential { name }).await)
    }

    pub async fn presets(&self) -> Result<Vec<Preset>> {
        Ok(self.call::<Presets>(Command::ListPresets).await?.presets)
    }

    pub async fn set_preset(&self, name: &str, yaml: &str) -> Result<Preset> {
        self.set_full_preset(name, yaml, None, None).await
    }

    pub async fn set_full_preset(
        &self,
        name: &str,
        yaml: &str,
        agents_md: Option<&str>,
        skills: Option<Vec<String>>,
    ) -> Result<Preset> {
        let (name, yaml) = (name.to_owned(), yaml.to_owned());
        let agents_md = agents_md.map(str::to_owned);
        Ok(self
            .call::<PresetResult>(Command::SetPreset {
                name,
                yaml,
                agents_md,
                files: None,
                skills,
            })
            .await?
            .preset)
    }

    pub async fn preset(&self, name: &str) -> Result<PresetDetail> {
        let name = name.to_owned();
        self.call(Command::GetPreset { name }).await
    }

    pub async fn delete_preset(&self, name: &str) -> Result<()> {
        let name = name.to_owned();
        done(self.call(Command::DeletePreset { name }).await)
    }

    pub async fn skills(&self) -> Result<Vec<Skill>> {
        Ok(self.call::<Skills>(Command::ListSkills).await?.skills)
    }

    pub async fn skill(&self, name: &str) -> Result<SkillDetail> {
        let name = name.to_owned();
        self.call(Command::GetSkill { name }).await
    }

    pub async fn set_skill(&self, name: &str, files: Vec<SkillFile>) -> Result<Skill> {
        let name = name.to_owned();
        Ok(self
            .call::<SkillResult>(Command::SetSkill { name, files })
            .await?
            .skill)
    }

    pub async fn delete_skill(&self, name: &str) -> Result<()> {
        let name = name.to_owned();
        done(self.call(Command::DeleteSkill { name }).await)
    }

    pub async fn model_accounts(&self) -> Result<Vec<ModelAccount>> {
        Ok(self
            .call::<ModelAccounts>(Command::ListModelAccounts)
            .await?
            .accounts)
    }

    pub async fn start_model_login(
        &self,
        account: &str,
        provider: &str,
        method: ModelLoginMethod,
    ) -> Result<ModelLogin> {
        let (account, provider) = (account.to_owned(), provider.to_owned());
        self.call(Command::StartModelLogin {
            account,
            provider,
            method,
        })
        .await
    }

    pub async fn complete_model_login(
        &self,
        login: &str,
        input: ModelLoginInput,
    ) -> Result<ModelAccount> {
        let login = login.to_owned();
        Ok(self
            .call::<ModelAccountResult>(Command::CompleteModelLogin { login, input })
            .await?
            .account)
    }

    pub async fn cancel_model_login(&self, login: &str) -> Result<()> {
        let login = login.to_owned();
        done(self.call(Command::CancelModelLogin { login }).await)
    }

    pub async fn set_model_api_key(
        &self,
        account: &str,
        provider: &str,
        api_key: &str,
    ) -> Result<ModelAccount> {
        let (account, provider) = (account.to_owned(), provider.to_owned());
        Ok(self
            .call::<ModelAccountResult>(Command::SetModelApiKey {
                account,
                provider,
                api_key: Secret::new(api_key),
            })
            .await?
            .account)
    }

    pub async fn delete_model_account(&self, name: &str) -> Result<()> {
        let name = name.to_owned();
        done(self.call(Command::DeleteModelAccount { name }).await)
    }

    pub async fn models(&self, preset: &str) -> Result<Models> {
        let preset = preset.to_owned();
        self.call(Command::ListModels { preset }).await
    }

    pub async fn secrets(&self) -> Result<Vec<SecretInfo>> {
        Ok(self.call::<Secrets>(Command::ListSecrets).await?.secrets)
    }

    pub async fn set_secret(&self, name: &str, value: &str) -> Result<SecretInfo> {
        let name = name.to_owned();
        Ok(self
            .call::<SecretResult>(Command::SetSecret {
                name,
                value: Secret::new(value),
            })
            .await?
            .secret)
    }

    pub async fn delete_secret(&self, name: &str) -> Result<()> {
        let name = name.to_owned();
        done(self.call(Command::DeleteSecret { name }).await)
    }

    pub async fn workspace_notes(&self, workspace: &str) -> Result<WorkspaceNotes> {
        let workspace = workspace.to_owned();
        self.call(Command::GetWorkspaceNotes { workspace }).await
    }

    pub async fn set_workspace_notes(&self, workspace: &str, text: &str) -> Result<WorkspaceNotes> {
        let (workspace, text) = (workspace.to_owned(), text.to_owned());
        self.call(Command::SetWorkspaceNotes { workspace, text })
            .await
    }

    pub async fn sessions(&self, codespace: Option<&str>) -> Result<Vec<CodespaceSession>> {
        let codespace = codespace.map(str::to_owned);
        Ok(self
            .call::<Sessions>(Command::ListSessions { codespace })
            .await?
            .sessions)
    }

    pub async fn model_credentials(&self) -> Result<ModelCredentials> {
        self.call(Command::ModelCredentials).await
    }

    pub async fn codespace_notes(&self, text: &str) -> Result<()> {
        let text = text.to_owned();
        done(
            self.call(Command::CodespaceNotes { text, base: None })
                .await,
        )
    }

    pub async fn save_codespace_notes(&self, text: &str, base: u64) -> Result<SavedNotes> {
        let text = text.to_owned();
        self.call(Command::CodespaceNotes {
            text,
            base: Some(base),
        })
        .await
    }

    pub async fn codespace_latest_notes(&self) -> Result<SharedNotes> {
        self.call(Command::CodespaceLatestNotes).await
    }

    pub async fn codespace_notes_done(&self) -> Result<()> {
        done(self.call(Command::CodespaceNotesDone).await)
    }

    pub async fn session_summaries(
        &self,
        sessions: Vec<SessionSummary>,
        removed: Vec<String>,
        full: bool,
    ) -> Result<()> {
        done(
            self.call(Command::SessionSummaries {
                sessions,
                removed,
                full,
            })
            .await,
        )
    }

    pub async fn take_first_message(&self) -> Result<Option<FirstMessage>> {
        Ok(self
            .call::<FirstMessageResult>(Command::TakeFirstMessage)
            .await?
            .message)
    }

    pub async fn search_repositories(
        &self,
        provider: &str,
        query: &str,
    ) -> Result<RepositorySearch> {
        let (provider, query) = (provider.to_owned(), query.to_owned());
        self.call(Command::SearchRepositories { provider, query })
            .await
    }

    pub async fn branches(
        &self,
        provider: &str,
        owner: &str,
        repository: &str,
    ) -> Result<Branches> {
        self.call(Command::ListBranches {
            provider: provider.to_owned(),
            owner: owner.to_owned(),
            repository: repository.to_owned(),
        })
        .await
    }

    pub async fn git_credential(&self, url: &str) -> Result<GitTokenResult> {
        let url = url.to_owned();
        self.call(Command::GitCredential { url }).await
    }

    pub async fn volumes(&self) -> Result<Vec<Volume>> {
        Ok(self.call::<Volumes>(Command::ListVolumes).await?.volumes)
    }

    pub async fn create_volume(&self, input: VolumeInput) -> Result<Volume> {
        Ok(self
            .call::<VolumeResult>(Command::CreateVolume(input))
            .await?
            .volume)
    }

    pub async fn delete_volume(&self, host: &str, name: &str) -> Result<()> {
        let (host, name) = (host.to_owned(), name.to_owned());
        done(self.call(Command::DeleteVolume { host, name }).await)
    }

    pub async fn host_report(&self, report: HostReport) -> Result<()> {
        done(self.call(Command::HostReport { report }).await)
    }

    pub async fn host_instances(&self, instances: Vec<InstanceReport>) -> Result<()> {
        done(self.call(Command::HostInstances { instances }).await)
    }

    pub async fn instance_progress(&self, codespace: &str, step: &str) -> Result<()> {
        let (codespace, step) = (codespace.to_owned(), step.to_owned());
        done(
            self.call(Command::InstanceProgress { codespace, step })
                .await,
        )
    }

    pub async fn bundle(&self) -> Result<Bundle> {
        self.call(Command::CodespaceBundle).await
    }

    pub async fn codespace_agent(&self, address: AgentAddress) -> Result<()> {
        done(self.call(Command::CodespaceAgent { address }).await)
    }

    pub async fn codespace_progress(&self, step: &str) -> Result<()> {
        let step = step.to_owned();
        done(self.call(Command::CodespaceProgress { step }).await)
    }

    pub async fn codespace_ready(&self) -> Result<()> {
        done(self.call(Command::CodespaceReady).await)
    }

    pub async fn codespace_failed(&self, error: &str) -> Result<()> {
        let error = error.to_owned();
        done(self.call(Command::CodespaceFailed { error }).await)
    }
}
