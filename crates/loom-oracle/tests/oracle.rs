use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use bytes::Bytes;
use loom_client::oracle_proto::{
    AgentAddress, ArchiveFile, Codespace, CodespaceConnection, CodespaceMetrics, CodespaceState,
    Environment, EnvironmentDefaults, ErrorCode, Event, Feature, HostCall, HostEnvironment,
    HostLimits, HostReport, Image, InstanceReport, OracleError, Role, SavedNotes, SessionSummary,
    SharedNotes, UsageRecord, UsageTotals, ssh_command,
};
use loom_client::{
    ClientError, ClientIdentity, NewCodespace, OracleCalls, OracleClient, OracleEndpoint,
    OracleEvents, pair_oracle,
};
use loom_config::{Dirs, OracleConfig};
use loom_crypto::{FileResponder, HostIdentity};
use loom_oracle::Oracle;
use loom_proto::{InstanceId, SequencedEvent, SessionEvent};
use loom_transport::{
    AgentLinkOptions, IncomingChannel, LinkState, RelayEndpoint, spawn_agent_link,
};
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

const WAIT: Duration = Duration::from_secs(10);

struct TestOracle {
    dir: tempfile::TempDir,
    config: OracleConfig,
    oracle: Arc<Oracle>,
    url: String,
    shutdown: CancellationToken,
}

fn dirs_in(root: &std::path::Path) -> Dirs {
    let home = root.join("home");
    Dirs {
        config_home: home.join(".config"),
        data_home: home.join(".local/share"),
        state_home: home.join(".local/state"),
        runtime_dir: None,
        home,
    }
}

async fn start_oracle_in(dir: tempfile::TempDir) -> TestOracle {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let config = OracleConfig {
        url: Some(format!("ws://{addr}")),
        listen: addr.to_string(),
        ..Default::default()
    };
    let oracle = Oracle::open(&config, &dirs_in(dir.path())).unwrap();
    let shutdown = CancellationToken::new();
    tokio::spawn(loom_oracle::serve(
        oracle.clone(),
        listener,
        shutdown.clone(),
    ));
    for _ in 0..200 {
        if oracle.relay().online_agents() == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(oracle.relay().online_agents(), 1);
    TestOracle {
        dir,
        config,
        url: format!("ws://{addr}"),
        oracle,
        shutdown,
    }
}

async fn start_oracle() -> TestOracle {
    start_oracle_in(tempfile::tempdir().unwrap()).await
}

impl TestOracle {
    fn dirs(&self) -> Dirs {
        dirs_in(self.dir.path())
    }

    fn link(&self, role: Role) -> String {
        self.oracle
            .create_pairing(role, Duration::from_secs(60), None)
            .unwrap()
            .link
    }

    async fn pair(&self, role: Role, label: &str) -> (ClientIdentity, OracleEndpoint) {
        let identity = ClientIdentity::generate().unwrap();
        let endpoint = pair_oracle(&self.link(role), &identity, label, None)
            .await
            .unwrap();
        (identity, endpoint)
    }

    async fn device(&self, label: &str) -> (OracleClient, OracleEvents) {
        let (identity, endpoint) = self.pair(Role::Device, label).await;
        OracleClient::connect(&endpoint, &identity, "test")
            .await
            .unwrap()
    }
}

async fn next_event(events: &mut OracleEvents, check: impl Fn(&Event) -> bool) -> Event {
    loop {
        let event = tokio::time::timeout(WAIT, events.recv())
            .await
            .expect("timed out waiting for an event")
            .expect("the events ended");
        if check(&event) {
            return event;
        }
    }
}

fn code(err: ClientError) -> ErrorCode {
    match err {
        ClientError::Oracle(err) => err.code,
        other => panic!("expected an oracle error, got {other:?}"),
    }
}

fn on_host(host: &str) -> Environment {
    Environment {
        host: host.into(),
        ..Default::default()
    }
}

fn new_codespace(environment: &str, name: &str) -> NewCodespace {
    NewCodespace {
        environment: environment.into(),
        name: name.into(),
        preset: Some("dev".into()),
        ..Default::default()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn devices_pair_and_use_the_control_service() {
    let oracle = start_oracle().await;
    let link = oracle.link(Role::Device);
    assert!(link.starts_with("loom+ws://127.0.0.1:"), "{link}");
    let laptop_key = ClientIdentity::generate().unwrap();
    let endpoint = pair_oracle(&link, &laptop_key, "laptop", None)
        .await
        .unwrap();
    assert_eq!(endpoint.host, oracle.oracle.identity().host_id());
    assert_eq!(endpoint.url, oracle.url);
    let again = pair_oracle(&link, &ClientIdentity::generate().unwrap(), "other", None)
        .await
        .unwrap_err();
    assert!(again.to_string().contains("unknown or expired"), "{again}");

    let (laptop, mut events) = OracleClient::connect(&endpoint, &laptop_key, "test")
        .await
        .unwrap();
    let hello = laptop.hello().clone();
    assert_eq!(hello.peer.role, Role::Device);
    assert_eq!(hello.peer.label, "laptop");
    assert_eq!(
        hello.oracle.host_id,
        oracle.oracle.identity().host_id().to_string()
    );
    assert_eq!(laptop.info().await.unwrap(), hello.oracle);
    let devices = laptop.devices().await.unwrap();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].id, hello.peer.id);
    assert!(devices[0].connected);
    assert!(devices[0].last_seen.is_some());

    laptop.subscribe().await.unwrap();
    let pairing = laptop
        .create_device_pairing(Some(Duration::from_secs(120)))
        .await
        .unwrap();
    assert_eq!(pairing.pairing.role, Role::Device);
    assert_eq!(pairing.pairing.created_by, Some(hello.peer.id));
    assert_eq!(pairing.pairing.expires_at - pairing.pairing.created_at, 120);
    let phone_key = ClientIdentity::generate().unwrap();
    let phone_endpoint = pair_oracle(&pairing.link, &phone_key, "phone", None)
        .await
        .unwrap();
    let id = pairing.pairing.id.clone();
    next_event(
        &mut events,
        |e| matches!(e, Event::PairingRemoved { id: i, used: true } if *i == id),
    )
    .await;
    let Event::DeviceChanged { device: phone } = next_event(
        &mut events,
        |e| matches!(e, Event::DeviceChanged { device } if device.label == "phone"),
    )
    .await
    else {
        unreachable!()
    };

    let (phone_client, _phone_events) = OracleClient::connect(&phone_endpoint, &phone_key, "test")
        .await
        .unwrap();
    next_event(&mut events, |e| {
        matches!(e, Event::DeviceChanged { device } if device.id == phone.id && device.connected)
    })
    .await;
    phone_client.set_push_token(Some("token-1")).await.unwrap();
    let keys = oracle.oracle.device_keys().unwrap();
    assert!(
        keys.iter()
            .any(|d| d.label == "phone" && d.push_token.as_deref() == Some("token-1")),
        "{keys:?}"
    );
    assert!(
        keys.iter()
            .any(|d| d.label == "laptop" && d.push_token.is_none())
    );
    let renamed = laptop.rename_device(phone.id, "pixel").await.unwrap();
    assert_eq!(renamed.label, "pixel");
    assert!(renamed.push);
    assert_eq!(
        code(laptop.rename_device(phone.id, "laptop").await.unwrap_err()),
        ErrorCode::Conflict
    );
    assert_eq!(
        code(
            laptop
                .rename_device(phone.id, "bad label")
                .await
                .unwrap_err()
        ),
        ErrorCode::BadRequest
    );
    assert_eq!(
        code(phone_client.set_push_token(Some("")).await.unwrap_err()),
        ErrorCode::BadRequest
    );

    laptop.revoke_device(phone.id).await.unwrap();
    next_event(
        &mut events,
        |e| matches!(e, Event::DeviceRemoved { id } if *id == phone.id),
    )
    .await;
    let closed = tokio::time::timeout(WAIT, async {
        loop {
            match phone_client.devices().await {
                Err(ClientError::Closed) => return,
                _ => tokio::time::sleep(Duration::from_millis(20)).await,
            }
        }
    })
    .await;
    assert!(closed.is_ok(), "the revoked device kept its connection");
    let refused = OracleClient::connect(&phone_endpoint, &phone_key, "test")
        .await
        .err()
        .unwrap();
    assert!(refused.to_string().contains("not paired"), "{refused}");
    assert_eq!(
        code(laptop.revoke_device(phone.id).await.unwrap_err()),
        ErrorCode::NotFound
    );

    let pending = laptop.create_device_pairing(None).await.unwrap();
    assert_eq!(pending.pairing.expires_at - pending.pairing.created_at, 600);
    assert_eq!(
        laptop.pairings().await.unwrap(),
        vec![pending.pairing.clone()]
    );
    laptop.cancel_pairing(&pending.pairing.id).await.unwrap();
    assert!(laptop.pairings().await.unwrap().is_empty());
    assert_eq!(
        code(
            laptop
                .cancel_pairing(&pending.pairing.id)
                .await
                .unwrap_err()
        ),
        ErrorCode::NotFound
    );
    let refused = pair_oracle(
        &pending.link,
        &ClientIdentity::generate().unwrap(),
        "x",
        None,
    )
    .await
    .unwrap_err();
    assert!(
        refused.to_string().contains("unknown or expired"),
        "{refused}"
    );
    assert_eq!(
        code(
            laptop
                .create_device_pairing(Some(Duration::from_secs(30 * 24 * 3600)))
                .await
                .unwrap_err()
        ),
        ErrorCode::BadRequest
    );

    let actions: Vec<String> = oracle
        .oracle
        .store()
        .audit_log(100)
        .unwrap()
        .into_iter()
        .map(|row| row.action)
        .collect();
    for action in [
        "peer_paired",
        "pairing_created",
        "device_renamed",
        "device_revoked",
        "pairing_cancelled",
    ] {
        assert!(
            actions.iter().any(|a| a == action),
            "{action} in {actions:?}"
        );
    }
    oracle.shutdown.cancel();
}

#[tokio::test(flavor = "multi_thread")]
async fn hosts_and_codespaces_cannot_use_device_operations() {
    let oracle = start_oracle().await;
    let (identity, endpoint) = oracle.pair(Role::Host, "office-1").await;
    let (client, _events) = OracleClient::connect(&endpoint, &identity, "test")
        .await
        .unwrap();
    assert_eq!(client.hello().peer.role, Role::Host);
    assert_eq!(client.hello().peer.label, "office-1");
    client.info().await.unwrap();
    for err in [
        client.devices().await.unwrap_err(),
        client.subscribe().await.unwrap_err(),
        client.create_device_pairing(None).await.unwrap_err(),
        client.codespaces().await.unwrap_err(),
        client.usage(0, 0).await.unwrap_err(),
        client.report_usage(Vec::new()).await.unwrap_err(),
    ] {
        assert_eq!(code(err), ErrorCode::Forbidden);
    }
    let identity = ClientIdentity::generate().unwrap();
    let no_codespace = oracle.link(Role::Codespace);
    assert!(
        pair_oracle(&no_codespace, &identity, "cs-1", None)
            .await
            .is_err()
    );
    let (laptop, _events) = oracle.device("laptop").await;
    assert_eq!(laptop.devices().await.unwrap().len(), 1);
    oracle.shutdown.cancel();
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_and_malformed_requests_get_errors() {
    let oracle = start_oracle().await;
    let (identity, endpoint) = oracle.pair(Role::Device, "laptop").await;
    let mut stream = endpoint.connect_stream(&identity).await.unwrap();
    stream
        .send(Bytes::from_static(
            br#"{"type":"request","id":1,"command":{"type":"oracle_info"}}"#,
        ))
        .await
        .unwrap();
    let reply: serde_json::Value =
        serde_json::from_slice(&stream.recv().await.unwrap().unwrap()).unwrap();
    assert_eq!(reply["type"], "rejected");

    let mut stream = endpoint.connect_stream(&identity).await.unwrap();
    for message in [
        r#"{"type":"hello","version":99,"client":"future","features":["x"]}"#,
        r#"{"type":"request","id":2,"command":{"type":"make_coffee"}}"#,
        r#"{"type":"request","id":3,"command":{"type":"revoke_device"}}"#,
        r#"{"type":"request","id":4,"command":{"type":"list_devices","since":1}}"#,
    ] {
        stream.send(Bytes::from(message)).await.unwrap();
    }
    let mut replies = Vec::new();
    for _ in 0..4 {
        let frame = stream.recv().await.unwrap().unwrap();
        replies.push(serde_json::from_slice::<serde_json::Value>(&frame).unwrap());
    }
    assert_eq!(replies[0]["type"], "hello");
    assert_eq!(replies[0]["peer"]["role"], "device");
    assert_eq!(replies[1]["id"], 2);
    assert_eq!(replies[1]["error"]["code"], "unknown_command");
    assert_eq!(replies[2]["id"], 3);
    assert_eq!(replies[2]["error"]["code"], "bad_request");
    assert_eq!(replies[3]["id"], 4);
    assert_eq!(replies[3]["result"]["devices"][0]["label"], "laptop");
    oracle.shutdown.cancel();
}

struct TestAgent {
    _dir: tempfile::TempDir,
    host: Arc<HostIdentity>,
    state: watch::Receiver<LinkState>,
    shutdown: CancellationToken,
}

fn start_agent(url: &str, name: &str) -> TestAgent {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().to_path_buf();
    let host = Arc::new(HostIdentity::load_or_create(&data).unwrap());
    let instance = InstanceId(name.into());
    let (tx, mut rx) = mpsc::channel::<IncomingChannel>(8);
    let shutdown = CancellationToken::new();
    let (_task, state) = spawn_agent_link(
        AgentLinkOptions {
            endpoint: RelayEndpoint::new(url),
            instance,
            host: host.clone(),
            responder: Arc::new(FileResponder::in_dir(&data)),
            push: None,
        },
        tx,
        shutdown.clone(),
    );
    tokio::spawn(async move {
        while let Some(incoming) = rx.recv().await {
            tokio::spawn(async move {
                let mut stream = incoming.stream;
                let label = incoming.peer.label.clone();
                while let Ok(Some(frame)) = stream.recv().await {
                    let mut reply = label.as_bytes().to_vec();
                    reply.push(b':');
                    reply.extend_from_slice(&frame);
                    if stream.send(Bytes::from(reply)).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    TestAgent {
        _dir: dir,
        host,
        state,
        shutdown,
    }
}

async fn wait_state(
    state: &mut watch::Receiver<LinkState>,
    check: impl Fn(&LinkState) -> bool,
) -> LinkState {
    tokio::time::timeout(WAIT, state.wait_for(|s| check(s)))
        .await
        .expect("timed out waiting for the link")
        .unwrap()
        .clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_relay_of_the_oracle_lets_in_only_the_agents_of_codespaces() {
    let oracle = start_oracle().await;
    let mut agent = start_agent(&oracle.url, "inst-1");
    let state = wait_state(&mut agent.state, |s| {
        matches!(s, LinkState::Disconnected(_))
    })
    .await;
    assert!(
        matches!(&state, LinkState::Disconnected(m) if m.contains("not a codespace of the oracle")),
        "{state:?}"
    );
    agent.shutdown.cancel();
    oracle.shutdown.cancel();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_store_keeps_peers_and_needs_its_master_key() {
    let oracle = start_oracle().await;
    let (identity, endpoint) = oracle.pair(Role::Device, "laptop").await;
    oracle.shutdown.cancel();
    let TestOracle {
        dir,
        config,
        oracle: old,
        ..
    } = oracle;
    let host = old.identity().host_id();
    drop(old);

    let dirs = dirs_in(dir.path());
    let key = config.master_key_path(&dirs);
    let saved = std::fs::read(&key).unwrap();
    std::fs::write(&key, format!("{}\n", loom_crypto::encode_key(&[7; 32]))).unwrap();
    let err = Oracle::open(&config, &dirs).err().unwrap();
    assert!(format!("{err:#}").contains("does not match"), "{err:#}");
    std::fs::remove_file(&key).unwrap();
    let err = Oracle::open(&config, &dirs).err().unwrap();
    assert!(format!("{err:#}").contains("is missing"), "{err:#}");
    std::fs::write(&key, saved).unwrap();

    let restarted = start_oracle_in(dir).await;
    assert_eq!(restarted.oracle.identity().host_id(), host);
    let (client, _events) = OracleClient::connect(
        &OracleEndpoint {
            url: restarted.url.clone(),
            ..endpoint
        },
        &identity,
        "test",
    )
    .await
    .unwrap();
    assert_eq!(client.hello().peer.label, "laptop");
    assert_eq!(
        restarted.config.data_dir(&restarted.dirs()),
        dirs.data_home.join("loom/oracle")
    );
    restarted.shutdown.cancel();
}

async fn next_call(calls: &mut OracleCalls) -> (u64, HostCall) {
    tokio::time::timeout(WAIT, calls.recv())
        .await
        .expect("timed out waiting for a call")
        .expect("the calls ended")
}

async fn wait_codespace(
    client: &OracleClient,
    id: &str,
    check: impl Fn(&Codespace) -> bool,
) -> Codespace {
    for _ in 0..500 {
        let codespaces = client.codespaces().await.unwrap();
        if let Some(codespace) = codespaces.into_iter().find(|c| c.id == id)
            && check(&codespace)
        {
            return codespace;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the codespace {id} did not reach the state");
}

#[tokio::test(flavor = "multi_thread")]
async fn hosts_make_codespaces_whose_agents_report_to_the_oracle() {
    let oracle = start_oracle().await;
    let (laptop, mut events) = oracle.device("laptop").await;
    laptop.subscribe().await.unwrap();

    let link = laptop.create_host_pairing(None).await.unwrap();
    assert_eq!(link.pairing.role, Role::Host);
    let host_key = ClientIdentity::generate().unwrap();
    let endpoint = pair_oracle(&link.link, &host_key, "box", None)
        .await
        .unwrap();
    let (host, _host_events, mut calls) =
        OracleClient::connect_with_calls(&endpoint, &host_key, "test-host")
            .await
            .unwrap();
    assert_eq!(host.hello().peer.role, Role::Host);
    host.host_report(HostReport {
        version: "test".into(),
        driver: "process".into(),
        cpus: 4,
        memory_mib: 8192,
        max_codespaces: Some(1),
        ..Default::default()
    })
    .await
    .unwrap();
    host.host_instances(Vec::new()).await.unwrap();
    let hosts = laptop.hosts().await.unwrap();
    assert_eq!(hosts.len(), 1);
    assert!(hosts[0].connected);
    let report = hosts[0].report.clone().unwrap();
    assert_eq!(report.cpus, 4);
    assert_eq!(report.connection_types, vec!["relay".to_owned()]);

    for (name, host_name) in [("Bad", "box"), ("acme", "nobox")] {
        assert!(
            laptop
                .set_environment(name, on_host(host_name))
                .await
                .is_err()
        );
    }
    let environment = laptop
        .set_environment("acme", on_host("box"))
        .await
        .unwrap();
    assert_eq!(environment.environment.host, "box");
    assert_eq!(
        code(laptop.remove_host("box").await.unwrap_err()),
        ErrorCode::Conflict
    );
    laptop.set_preset("dev", "{}").await.unwrap();

    let too_big = NewCodespace {
        cpus: Some(8),
        ..new_codespace("acme", "main")
    };
    assert_eq!(
        code(laptop.create_codespace(too_big).await.unwrap_err()),
        ErrorCode::BadRequest
    );
    let created = laptop
        .create_codespace(NewCodespace {
            client_version: Some("0.5.0".into()),
            ..new_codespace("acme", "main")
        })
        .await
        .unwrap();
    assert_eq!(created.state, CodespaceState::Provisioning);
    assert_eq!((created.cpus, created.memory_mib), (2, 4096));
    assert_eq!(created.name, "main");
    assert_eq!(created.environment, "acme");
    assert_eq!(
        code(
            laptop
                .create_codespace(new_codespace("acme", "main"))
                .await
                .unwrap_err()
        ),
        ErrorCode::Conflict
    );

    let (call_id, call) = next_call(&mut calls).await;
    let HostCall::CreateInstance(create) = call else {
        panic!("expected a create call, got {call:?}");
    };
    assert_eq!(create.codespace, created.id);
    assert_eq!(create.instance, created.instance);
    assert_eq!(create.environment_name.as_deref(), Some("acme"));
    assert_eq!(create.agent_version.as_deref(), Some("0.5.0"));
    host.instance_progress(&created.id, "image").await.unwrap();
    host.reply(call_id, Ok(serde_json::json!({})))
        .await
        .unwrap();
    wait_codespace(&laptop, &created.id, |c| {
        c.state == CodespaceState::Starting
    })
    .await;

    let agent_key = ClientIdentity::generate().unwrap();
    let agent_endpoint = pair_oracle(&create.bootstrap.link, &agent_key, "agent", None)
        .await
        .unwrap();
    let (agent, _agent_events) = OracleClient::connect(&agent_endpoint, &agent_key, "test-agent")
        .await
        .unwrap();
    assert_eq!(agent.hello().peer.role, Role::Codespace);
    assert_eq!(agent.hello().peer.label, created.id);
    assert_eq!(
        code(agent.devices().await.unwrap_err()),
        ErrorCode::Forbidden
    );
    let bundle = agent.bundle().await.unwrap();
    assert_eq!(bundle.codespace, created.id);
    assert_eq!(bundle.name, created.name);
    assert_eq!(bundle.environment, "acme");
    assert_eq!(bundle.relay_url, oracle.url);
    assert_eq!(bundle.devices.len(), 1);
    assert_eq!(bundle.devices[0].label, "laptop");

    let mut relay_agent = start_agent(&oracle.url, "codespace");
    agent
        .codespace_agent(AgentAddress {
            host_id: relay_agent.host.host_id().to_string(),
            host_key: loom_crypto::encode_key(&relay_agent.host.static_public()),
            instance: Some("codespace".into()),
            version: Some("0.1.0".into()),
            notes_sync: false,
        })
        .await
        .unwrap();
    wait_state(&mut relay_agent.state, |s| *s == LinkState::Registered).await;
    agent.codespace_progress("clone").await.unwrap();
    next_event(
        &mut events,
        |e| matches!(e, Event::CodespaceProgress { step, .. } if step == "clone"),
    )
    .await;
    agent.codespace_ready().await.unwrap();
    let ready = wait_codespace(&laptop, &created.id, |c| c.state == CodespaceState::Ready).await;
    assert_eq!(
        ready.agent.unwrap().host_id,
        relay_agent.host.host_id().to_string()
    );
    assert_eq!(ready.step, None);
    agent.codespace_progress("clone").await.unwrap();
    agent.codespace_ready().await.unwrap();
    wait_codespace(&laptop, &created.id, |c| {
        c.state == CodespaceState::Ready && c.step.is_none()
    })
    .await;

    let closing = laptop.close_codespace(&created.id).await.unwrap();
    assert_eq!(closing.state, CodespaceState::Closing);
    reply_ok(
        &host,
        &mut calls,
        HostCall::StopInstance {
            codespace: created.id.clone(),
            instance: created.instance.clone(),
        },
    )
    .await;
    let (call_id, call) = next_call(&mut calls).await;
    assert_eq!(
        call,
        HostCall::ArchiveFiles {
            codespace: created.id.clone(),
            instance: created.instance.clone(),
            max_size: Some(1 << 30),
        }
    );
    host.reply(call_id, Ok(serde_json::json!({"files": []})))
        .await
        .unwrap();
    let (call_id, call) = next_call(&mut calls).await;
    assert_eq!(
        call,
        HostCall::DeleteInstance {
            codespace: created.id.clone(),
            instance: created.instance.clone(),
        }
    );
    assert!(agent.bundle().await.is_err());
    host.reply(call_id, Ok(serde_json::json!({})))
        .await
        .unwrap();
    let closed = wait_codespace(&laptop, &created.id, |c| c.state == CodespaceState::Closed).await;
    assert_eq!(closed.archive, None);

    host.host_instances(vec![InstanceReport {
        codespace: "orphan1".into(),
        instance: "loom-orphan1".into(),
        oracle: oracle.oracle.identity().host_id().to_string(),
        running: true,
    }])
    .await
    .unwrap();
    let (_, call) = next_call(&mut calls).await;
    assert!(
        matches!(&call, HostCall::DeleteInstance { codespace, .. } if codespace == "orphan1"),
        "{call:?}"
    );
    laptop.delete_environment("acme").await.unwrap();
    next_event(
        &mut events,
        |e| matches!(e, Event::CodespaceRemoved { id } if *id == created.id),
    )
    .await;
    laptop.remove_host("box").await.unwrap();
    oracle.shutdown.cancel();
}

#[tokio::test(flavor = "multi_thread")]
async fn codespace_names_are_unique_among_the_open_codespaces_of_an_environment() {
    let oracle = start_oracle().await;
    let (laptop, _events) = oracle.device("laptop").await;
    let link = laptop.create_host_pairing(None).await.unwrap();
    let host_key = ClientIdentity::generate().unwrap();
    let endpoint = pair_oracle(&link.link, &host_key, "box", None)
        .await
        .unwrap();
    let (host, _host_events, _calls) =
        OracleClient::connect_with_calls(&endpoint, &host_key, "test-host")
            .await
            .unwrap();
    host.host_report(HostReport {
        version: "test".into(),
        driver: "process".into(),
        cpus: 4,
        memory_mib: 8192,
        ..Default::default()
    })
    .await
    .unwrap();
    host.host_instances(Vec::new()).await.unwrap();
    for name in ["acme", "beta"] {
        laptop.set_environment(name, on_host("box")).await.unwrap();
    }
    laptop.set_preset("dev", "{}").await.unwrap();
    let new = |environment: &str, name: &str| NewCodespace {
        cpus: Some(1),
        memory_mib: Some(512),
        ..new_codespace(environment, name)
    };

    for bad in ["", "Login", "-x", "a b", "topic/", "1st"] {
        assert_eq!(
            code(laptop.create_codespace(new("acme", bad)).await.unwrap_err()),
            ErrorCode::BadRequest,
            "{bad:?}"
        );
    }
    let named = laptop.create_codespace(new("acme", "login")).await.unwrap();
    assert_eq!(named.title(), "acme / login");
    assert_eq!(
        code(
            laptop
                .create_codespace(new("acme", "login"))
                .await
                .unwrap_err()
        ),
        ErrorCode::Conflict
    );
    let other = laptop.create_codespace(new("beta", "login")).await.unwrap();
    assert_eq!(other.title(), "beta / login");
    oracle.shutdown.cancel();
}

#[tokio::test(flavor = "multi_thread")]
async fn open_codespaces_get_new_names() {
    let oracle = start_oracle().await;
    let (laptop, mut events) = oracle.device("laptop").await;
    laptop.subscribe().await.unwrap();
    let link = laptop.create_host_pairing(None).await.unwrap();
    let host_key = ClientIdentity::generate().unwrap();
    let endpoint = pair_oracle(&link.link, &host_key, "box", None)
        .await
        .unwrap();
    let (host, _host_events, mut calls) =
        OracleClient::connect_with_calls(&endpoint, &host_key, "test-host")
            .await
            .unwrap();
    host.host_report(HostReport {
        version: "test".into(),
        driver: "process".into(),
        cpus: 4,
        memory_mib: 8192,
        ..Default::default()
    })
    .await
    .unwrap();
    host.host_instances(Vec::new()).await.unwrap();
    for name in ["acme", "beta"] {
        laptop.set_environment(name, on_host("box")).await.unwrap();
    }
    laptop.set_preset("dev", "{}").await.unwrap();
    let login = laptop
        .create_codespace(new_codespace("acme", "login"))
        .await
        .unwrap();
    let (call_id, _) = next_call(&mut calls).await;
    host.reply(call_id, Ok(serde_json::json!({})))
        .await
        .unwrap();
    let running = wait_codespace(&laptop, &login.id, |c| c.state == CodespaceState::Starting).await;
    laptop
        .create_codespace(new_codespace("acme", "search"))
        .await
        .unwrap();
    laptop
        .create_codespace(new_codespace("beta", "sign-in"))
        .await
        .unwrap();

    for bad in ["", "Login", "a b"] {
        assert_eq!(
            code(laptop.rename_codespace(&login.id, bad).await.unwrap_err()),
            ErrorCode::BadRequest,
            "{bad:?}"
        );
    }
    for (id, name, expected) in [
        (login.id.as_str(), "search", ErrorCode::Conflict),
        ("missing", "sign-in", ErrorCode::NotFound),
    ] {
        assert_eq!(
            code(laptop.rename_codespace(id, name).await.unwrap_err()),
            expected
        );
    }

    let renamed = laptop.rename_codespace(&login.id, "sign-in").await.unwrap();
    assert_eq!(renamed.title(), "acme / sign-in");
    assert_eq!(renamed.id, login.id);
    assert_eq!(renamed.instance, login.instance);
    assert_eq!(renamed.state, CodespaceState::Starting);
    assert_eq!(renamed.updated_at, running.updated_at);
    next_event(&mut events, |e| {
        matches!(e, Event::CodespaceChanged { codespace }
            if codespace.id == login.id && codespace.name == "sign-in")
    })
    .await;
    let same = laptop.rename_codespace(&login.id, "sign-in").await.unwrap();
    assert_eq!(same, renamed);
    let audit = laptop.audit(None, None).await.unwrap();
    let renames: Vec<&str> = audit
        .entries
        .iter()
        .filter(|entry| entry.action == "codespace_renamed")
        .map(|entry| entry.detail.as_str())
        .collect();
    assert_eq!(
        renames,
        [format!(
            "codespace {} of environment acme from login to sign-in",
            login.id
        )]
    );

    laptop
        .create_codespace(new_codespace("acme", "login"))
        .await
        .unwrap();
    laptop.close_codespace(&login.id).await.unwrap();
    assert_eq!(
        code(
            laptop
                .rename_codespace(&login.id, "again")
                .await
                .unwrap_err()
        ),
        ErrorCode::Conflict
    );
    oracle.shutdown.cancel();
}

#[tokio::test(flavor = "multi_thread")]
async fn codespaces_take_the_defaults_of_their_environment() {
    let oracle = start_oracle().await;
    let (laptop, _events) = oracle.device("laptop").await;
    let link = laptop.create_host_pairing(None).await.unwrap();
    let host_key = ClientIdentity::generate().unwrap();
    let endpoint = pair_oracle(&link.link, &host_key, "box", None)
        .await
        .unwrap();
    let (host, _host_events, _calls) =
        OracleClient::connect_with_calls(&endpoint, &host_key, "test-host")
            .await
            .unwrap();
    host.host_report(HostReport {
        version: "test".into(),
        driver: "process".into(),
        cpus: 4,
        memory_mib: 8192,
        ..Default::default()
    })
    .await
    .unwrap();
    host.host_instances(Vec::new()).await.unwrap();
    laptop.set_preset("dev", "{}").await.unwrap();
    laptop.set_preset("other", "{}").await.unwrap();
    let defaults = EnvironmentDefaults {
        preset: Some("dev".into()),
        cpus: Some(3),
        memory_mib: Some(2048),
    };
    let with_defaults = |host: &str, defaults: EnvironmentDefaults| Environment {
        defaults,
        ..on_host(host)
    };
    for (bad, expected) in [
        (
            EnvironmentDefaults {
                preset: Some("missing".into()),
                ..EnvironmentDefaults::default()
            },
            ErrorCode::NotFound,
        ),
        (
            EnvironmentDefaults {
                cpus: Some(8),
                ..EnvironmentDefaults::default()
            },
            ErrorCode::BadRequest,
        ),
        (
            EnvironmentDefaults {
                memory_mib: Some(128),
                ..EnvironmentDefaults::default()
            },
            ErrorCode::BadRequest,
        ),
    ] {
        let err = laptop
            .set_environment("acme", with_defaults("box", bad))
            .await
            .unwrap_err();
        assert_eq!(code(err), expected);
    }
    let environment = laptop
        .set_environment("acme", with_defaults("box", defaults.clone()))
        .await
        .unwrap();
    assert_eq!(environment.environment.defaults, defaults);
    assert_eq!(
        laptop.environments().await.unwrap()[0].environment.defaults,
        defaults
    );
    assert_eq!(
        code(laptop.delete_preset("dev").await.unwrap_err()),
        ErrorCode::Conflict
    );

    let taken = laptop
        .create_codespace(NewCodespace {
            preset: None,
            ..new_codespace("acme", "taken")
        })
        .await
        .unwrap();
    assert_eq!(taken.preset.as_deref(), Some("dev"));
    assert_eq!((taken.cpus, taken.memory_mib), (3, 2048));
    let chosen = laptop
        .create_codespace(NewCodespace {
            preset: Some("other".into()),
            cpus: Some(1),
            ..new_codespace("acme", "chosen")
        })
        .await
        .unwrap();
    assert_eq!(chosen.preset.as_deref(), Some("other"));
    assert_eq!((chosen.cpus, chosen.memory_mib), (1, 2048));

    let link = laptop.create_host_pairing(None).await.unwrap();
    let small_key = ClientIdentity::generate().unwrap();
    let endpoint = pair_oracle(&link.link, &small_key, "small", None)
        .await
        .unwrap();
    let (small, _small_events, _small_calls) =
        OracleClient::connect_with_calls(&endpoint, &small_key, "test-host")
            .await
            .unwrap();
    small
        .host_report(HostReport {
            version: "test".into(),
            driver: "process".into(),
            cpus: 2,
            memory_mib: 8192,
            ..Default::default()
        })
        .await
        .unwrap();
    let err = laptop
        .set_environment("beta", with_defaults("small", defaults.clone()))
        .await
        .unwrap_err();
    assert_eq!(code(err), ErrorCode::BadRequest);
    let err = laptop
        .set_environment(
            "acme",
            with_defaults("small", EnvironmentDefaults::default()),
        )
        .await
        .unwrap_err();
    assert_eq!(code(err), ErrorCode::Conflict);
    let cleared = laptop
        .set_environment("acme", with_defaults("box", EnvironmentDefaults::default()))
        .await
        .unwrap();
    assert!(cleared.environment.defaults.is_empty());
    let err = laptop
        .create_codespace(NewCodespace {
            preset: None,
            ..new_codespace("acme", "plain")
        })
        .await
        .unwrap_err();
    assert_eq!(code(err), ErrorCode::BadRequest);
    let plain = laptop
        .create_codespace(new_codespace("acme", "plain"))
        .await
        .unwrap();
    assert_eq!(plain.preset.as_deref(), Some("dev"));
    assert_eq!((plain.cpus, plain.memory_mib), (2, 4096));
    oracle.shutdown.cancel();
}

async fn reply_ok(host: &OracleClient, calls: &mut OracleCalls, expected: HostCall) {
    let (call_id, call) = next_call(calls).await;
    assert_eq!(call, expected);
    host.reply(call_id, Ok(serde_json::json!({})))
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn codespaces_stop_when_idle_resume_and_expire() {
    let oracle = start_oracle().await;
    let (laptop, _events) = oracle.device("laptop").await;
    let link = laptop.create_host_pairing(None).await.unwrap();
    let host_key = ClientIdentity::generate().unwrap();
    let endpoint = pair_oracle(&link.link, &host_key, "box", None)
        .await
        .unwrap();
    let (host, _host_events, mut calls) =
        OracleClient::connect_with_calls(&endpoint, &host_key, "test-host")
            .await
            .unwrap();
    host.host_report(HostReport {
        version: "test".into(),
        driver: "process".into(),
        cpus: 4,
        memory_mib: 8192,
        ..Default::default()
    })
    .await
    .unwrap();
    host.host_instances(Vec::new()).await.unwrap();
    let bad = HostLimits {
        idle_stop_secs: Some(5),
        ..Default::default()
    };
    assert_eq!(
        code(laptop.set_host_limits("box", bad).await.unwrap_err()),
        ErrorCode::BadRequest
    );
    let limits = HostLimits {
        max_codespaces: Some(2),
        max_running: Some(1),
        idle_stop_secs: Some(600),
        retention_secs: Some(7200),
    };
    let updated = laptop.set_host_limits("box", limits).await.unwrap();
    assert_eq!(updated.limits, limits);
    laptop.set_preset("dev", "{}").await.unwrap();
    laptop
        .set_environment("acme", on_host("box"))
        .await
        .unwrap();

    let created = laptop
        .create_codespace(new_codespace("acme", "main"))
        .await
        .unwrap();
    let (call_id, call) = next_call(&mut calls).await;
    let HostCall::CreateInstance(create) = call else {
        panic!("expected a create call, got {call:?}");
    };
    host.reply(call_id, Ok(serde_json::json!({})))
        .await
        .unwrap();
    let agent_key = ClientIdentity::generate().unwrap();
    let agent_endpoint = pair_oracle(&create.bootstrap.link, &agent_key, "agent", None)
        .await
        .unwrap();
    let (agent, _agent_events) = OracleClient::connect(&agent_endpoint, &agent_key, "test-agent")
        .await
        .unwrap();
    agent.codespace_ready().await.unwrap();
    wait_codespace(&laptop, &created.id, |c| c.state == CodespaceState::Ready).await;
    assert_eq!(
        code(
            laptop
                .create_codespace(new_codespace("acme", "other"))
                .await
                .unwrap_err()
        ),
        ErrorCode::Conflict
    );

    let metrics = CodespaceMetrics {
        sessions: 3,
        busy_sessions: 1,
        connections: 1,
        ..Default::default()
    };
    agent
        .codespace_activity(true, Some(metrics.clone()))
        .await
        .unwrap();
    let record = UsageRecord {
        run: "r1".into(),
        hour: 3600,
        provider: "openai".into(),
        model: "gpt-5".into(),
        totals: UsageTotals {
            requests: 2,
            input: 10,
            ..Default::default()
        },
    };
    for _ in 0..2 {
        agent.report_usage(vec![record.clone()]).await.unwrap();
    }
    for bad in [
        UsageRecord {
            hour: 3601,
            ..record.clone()
        },
        UsageRecord {
            provider: String::new(),
            ..record.clone()
        },
    ] {
        let err = agent.report_usage(vec![bad]).await.unwrap_err();
        assert_eq!(code(err), ErrorCode::BadRequest);
    }
    let err = agent.usage(0, 0).await.unwrap_err();
    assert_eq!(code(err), ErrorCode::Forbidden);
    let active = wait_codespace(&laptop, &created.id, |c| c.active == Some(true)).await;
    assert_eq!(active.metrics, Some(metrics));
    assert_eq!(active.stop_at, None);
    let text = oracle.oracle.metrics_text();
    assert!(
        text.contains("loom_oracle_codespaces{state=\"ready\"} 1"),
        "{text}"
    );
    assert!(text.contains("loom_oracle_codespace_sessions 3"), "{text}");
    assert!(
        text.contains("loom_oracle_host_codespaces_running{host=\"box\"} 1"),
        "{text}"
    );

    assert_eq!(
        code(
            laptop
                .codespace_connections(&created.id, &["relay", "ssh"])
                .await
                .unwrap_err()
        ),
        ErrorCode::Unavailable
    );
    laptop.set_host_ssh("box", Some("dev@box")).await.unwrap();
    let connections = laptop
        .codespace_connections(&created.id, &["ssh"])
        .await
        .unwrap();
    assert_eq!(
        connections,
        vec![CodespaceConnection::Ssh {
            destination: "dev@box".into(),
            command: ssh_command(&created.id),
        }]
    );

    agent.codespace_activity(false, None).await.unwrap();
    let idle = wait_codespace(&laptop, &created.id, |c| c.active == Some(false)).await;
    let stop_at = idle.stop_at.expect("an idle codespace has a stop time");
    oracle.oracle.check_lifecycle(stop_at - 1);
    oracle.oracle.check_lifecycle(stop_at);
    let stop = HostCall::StopInstance {
        codespace: created.id.clone(),
        instance: created.instance.clone(),
    };
    reply_ok(&host, &mut calls, stop.clone()).await;
    let stopped =
        wait_codespace(&laptop, &created.id, |c| c.state == CodespaceState::Stopped).await;
    assert!(stopped.stopped_at.is_some());
    assert_eq!(stopped.active, None);
    let delete_at = stopped
        .delete_at
        .expect("a stopped codespace has a delete time");
    assert_eq!(delete_at, stopped.stopped_at.unwrap() + 7200);
    assert_eq!(
        code(
            laptop
                .codespace_connections(&created.id, &["relay"])
                .await
                .unwrap_err()
        ),
        ErrorCode::Conflict
    );
    assert_eq!(
        code(laptop.stop_codespace(&created.id).await.unwrap_err()),
        ErrorCode::Conflict
    );

    let resuming = laptop.resume_codespace(&created.id).await.unwrap();
    assert_eq!(resuming.state, CodespaceState::Starting);
    reply_ok(
        &host,
        &mut calls,
        HostCall::StartInstance {
            codespace: created.id.clone(),
            instance: created.instance.clone(),
        },
    )
    .await;
    let (agent, _agent_events) = OracleClient::connect(&agent_endpoint, &agent_key, "test-agent")
        .await
        .unwrap();
    agent.codespace_ready().await.unwrap();
    wait_codespace(&laptop, &created.id, |c| c.state == CodespaceState::Ready).await;

    laptop.stop_codespace(&created.id).await.unwrap();
    let (call_id, call) = next_call(&mut calls).await;
    assert_eq!(call, stop);
    host.reply(
        call_id,
        Err(OracleError::new(
            ErrorCode::Internal,
            "the instance is busy",
        )),
    )
    .await
    .unwrap();
    let failed = wait_codespace(&laptop, &created.id, |c| c.error.is_some()).await;
    assert_eq!(failed.state, CodespaceState::Ready);
    assert!(failed.error.unwrap().contains("busy"));
    laptop.stop_codespace(&created.id).await.unwrap();
    reply_ok(&host, &mut calls, stop.clone()).await;
    let stopped =
        wait_codespace(&laptop, &created.id, |c| c.state == CodespaceState::Stopped).await;

    oracle
        .oracle
        .check_lifecycle(stopped.delete_at.unwrap() + 1);
    reply_ok(&host, &mut calls, stop.clone()).await;
    let large = "x".repeat(1_500_000);
    let store = archive_store(
        oracle.dir.path(),
        "s1",
        &["first", "second", &large, "last"],
    );
    assert!(store.len() > 1 << 20);
    let (call_id, call) = next_call(&mut calls).await;
    assert!(
        matches!(&call, HostCall::ArchiveFiles { codespace, .. } if *codespace == created.id),
        "{call:?}"
    );
    let file = ArchiveFile {
        name: "0a1b.sqlite".into(),
        size: store.len() as u64,
        sha256: sha256_hex(&store),
    };
    host.reply(call_id, Ok(serde_json::json!({ "files": [file] })))
        .await
        .unwrap();
    let (call_id, call) = next_call(&mut calls).await;
    assert_eq!(
        call,
        HostCall::ArchiveChunk {
            codespace: created.id.clone(),
            name: "0a1b.sqlite".into(),
            offset: 0,
        }
    );
    host.reply(
        call_id,
        Ok(serde_json::json!({ "data": STANDARD.encode(&store) })),
    )
    .await
    .unwrap();
    reply_ok(
        &host,
        &mut calls,
        HostCall::DeleteInstance {
            codespace: created.id.clone(),
            instance: created.instance.clone(),
        },
    )
    .await;
    let closed = wait_codespace(&laptop, &created.id, |c| c.state == CodespaceState::Closed).await;
    let archive = closed
        .archive
        .clone()
        .expect("the codespace has an archive");
    assert_eq!(archive.error, None);
    assert!(archive.size > 0);
    let saved_at = archive.saved_at.unwrap();
    assert_eq!(archive.delete_at, Some(saved_at + 90 * 24 * 3600));
    assert_eq!(
        code(laptop.archived_sessions().await.unwrap_err()),
        ErrorCode::Forbidden
    );

    let next = laptop
        .create_codespace(new_codespace("acme", "next"))
        .await
        .unwrap();
    let (call_id, call) = next_call(&mut calls).await;
    let HostCall::CreateInstance(create) = call else {
        panic!("expected a create call, got {call:?}");
    };
    host.reply(call_id, Ok(serde_json::json!({})))
        .await
        .unwrap();
    let next_key = ClientIdentity::generate().unwrap();
    let next_endpoint = pair_oracle(&create.bootstrap.link, &next_key, "agent", None)
        .await
        .unwrap();
    let (next_agent, _next_events) = OracleClient::connect(&next_endpoint, &next_key, "test-agent")
        .await
        .unwrap();
    next_agent.codespace_ready().await.unwrap();
    wait_codespace(&laptop, &next.id, |c| c.state == CodespaceState::Ready).await;
    let sessions = next_agent.archived_sessions().await.unwrap();
    assert_eq!(sessions.len(), 1, "{sessions:?}");
    assert_eq!(sessions[0].codespace, created.id);
    assert_eq!(sessions[0].name, closed.name);
    assert_eq!(sessions[0].id, "s1");
    assert_eq!(sessions[0].title.as_deref(), Some("Fix the parser"));
    assert_eq!(sessions[0].model.as_deref(), Some("openai/gpt-5"));
    assert_eq!(sessions[0].updated_at, 7);
    let data = next_agent
        .archived_session(&created.id, "s1")
        .await
        .unwrap();
    assert_eq!(data.session, sessions[0]);
    let state: serde_json::Value = serde_json::from_slice(&data.state).unwrap();
    assert_eq!(state["model"], "openai/gpt-5");
    assert_eq!(data.tasks.as_deref(), Some(r#"{"tasks":[],"next_id":4}"#));
    let events = next_agent.archived_events(&created.id, "s1").await.unwrap();
    let texts: Vec<String> = events
        .iter()
        .filter_map(|e| match &e.event {
            SessionEvent::AssistantDelta { text } => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(texts, vec!["first", "second", large.as_str(), "last"]);
    let page = next_agent
        .archive_page(&created.id, "s1", Some(0))
        .await
        .unwrap();
    assert_eq!(page.events.len(), 2);
    assert_eq!(page.last, Some(2));
    assert!(page.more);
    for missing in [
        next_agent.archived_events(&created.id, "s2").await,
        next_agent.archived_events(&next.id, "s1").await,
        next_agent.archived_events("nothing", "s1").await,
    ] {
        assert_eq!(code(missing.unwrap_err()), ErrorCode::NotFound);
    }
    assert_eq!(
        code(
            next_agent
                .archived_session(&created.id, "empty")
                .await
                .unwrap_err()
        ),
        ErrorCode::NotFound
    );
    assert_eq!(
        code(
            laptop
                .archive_page(&created.id, "s1", None)
                .await
                .unwrap_err()
        ),
        ErrorCode::Forbidden
    );
    next_agent
        .mark_session_resumed(&created.id, "s1")
        .await
        .unwrap();
    assert!(next_agent.archived_sessions().await.unwrap().is_empty());

    laptop.close_codespace(&next.id).await.unwrap();
    let stop_next = HostCall::StopInstance {
        codespace: next.id.clone(),
        instance: next.instance.clone(),
    };
    reply_ok(&host, &mut calls, stop_next).await;
    let (call_id, call) = next_call(&mut calls).await;
    assert!(
        matches!(&call, HostCall::ArchiveFiles { codespace, .. } if *codespace == next.id),
        "{call:?}"
    );
    host.reply(call_id, Ok(serde_json::json!({ "files": [] })))
        .await
        .unwrap();
    reply_ok(
        &host,
        &mut calls,
        HostCall::DeleteInstance {
            codespace: next.id.clone(),
            instance: next.instance.clone(),
        },
    )
    .await;
    wait_codespace(&laptop, &next.id, |c| c.state == CodespaceState::Closed).await;
    oracle
        .oracle
        .check_lifecycle(closed.updated_at + 8 * 24 * 3600);
    assert!(
        laptop
            .codespaces()
            .await
            .unwrap()
            .iter()
            .any(|c| c.id == created.id),
        "an archived codespace stays after closed_retention"
    );
    let archive_dir = oracle
        .dirs()
        .data_home
        .join("loom/oracle/archive")
        .join(&created.id);
    assert!(archive_dir.join("0a1b.sqlite").is_file());
    oracle.oracle.check_lifecycle(saved_at + 90 * 24 * 3600 + 1);
    for _ in 0..100 {
        if !laptop
            .codespaces()
            .await
            .unwrap()
            .iter()
            .any(|c| c.id == created.id)
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        !laptop
            .codespaces()
            .await
            .unwrap()
            .iter()
            .any(|c| c.id == created.id)
    );
    assert!(!archive_dir.exists());
    let usage = laptop.usage(0, 0).await.unwrap();
    assert_eq!(usage.len(), 1, "{usage:?}");
    assert_eq!(usage[0].provider, "openai");
    assert_eq!(usage[0].totals, record.totals);

    let audit = laptop.audit(Some(50), None).await.unwrap();
    let actions: Vec<&str> = audit.entries.iter().map(|e| e.action.as_str()).collect();
    for action in [
        "codespace_idle_stopped",
        "codespace_resumed",
        "codespace_stopped",
        "codespace_expired",
        "session_resumed",
        "host_limits_set",
    ] {
        assert!(actions.contains(&action), "{action} not in {actions:?}");
    }
    let resumed = audit
        .entries
        .iter()
        .find(|e| e.action == "codespace_resumed")
        .unwrap();
    assert_eq!(resumed.peer_label.as_deref(), Some("laptop"));
    let older = laptop
        .audit(Some(2), Some(audit.entries[0].id))
        .await
        .unwrap();
    assert_eq!(older.entries.len(), 2);
    assert!(older.entries[0].id < audit.entries[0].id);
    oracle.shutdown.cancel();
}

fn sha256_hex(data: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn archive_store(dir: &std::path::Path, session: &str, texts: &[&str]) -> Vec<u8> {
    let path = dir.join("session-store.sqlite");
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE sessions (id TEXT PRIMARY KEY, created_at INTEGER NOT NULL,
             updated_at INTEGER NOT NULL, state TEXT NOT NULL);
         CREATE TABLE events (session_id TEXT NOT NULL, seq INTEGER NOT NULL,
             event BLOB NOT NULL, PRIMARY KEY (session_id, seq));
         CREATE TABLE tasks (session_id TEXT PRIMARY KEY, list TEXT NOT NULL,
             updated_at INTEGER NOT NULL);
         INSERT INTO sessions VALUES ('empty', 1, 9, '{\"history\":[]}');",
    )
    .unwrap();
    let state = serde_json::json!({
        "model": "openai/gpt-5",
        "history": [{"role": "user", "content": [{"type": "text", "text": "\nFix the parser\nplease"}]}],
    });
    conn.execute(
        "INSERT INTO sessions VALUES (?1, 1, 7, ?2)",
        rusqlite::params![session, state.to_string()],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO tasks VALUES (?1, '{\"tasks\":[],\"next_id\":4}', 7)",
        [session],
    )
    .unwrap();
    for (seq, text) in texts.iter().enumerate() {
        let event = SequencedEvent {
            seq: seq as u64,
            event: SessionEvent::AssistantDelta {
                text: (*text).to_owned(),
            },
        };
        conn.execute(
            "INSERT INTO events VALUES (?1, ?2, ?3)",
            rusqlite::params![session, seq as i64, loom_proto::encode(&event).unwrap()],
        )
        .unwrap();
    }
    drop(conn);
    std::fs::read(&path).unwrap()
}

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
    let data = tar.into_inner().unwrap().finish().unwrap();
    (format!("{stem}.tar.gz"), data)
}

fn summary(id: &str, state: &str) -> SessionSummary {
    SessionSummary {
        id: id.into(),
        title: None,
        state: state.into(),
        archived: false,
        model: None,
        created_at: 1,
        updated_at: 2,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn devices_update_hosts_and_the_agents_of_codespaces() {
    let oracle = start_oracle().await;
    let (laptop, _events) = oracle.device("laptop").await;
    let link = laptop.create_host_pairing(None).await.unwrap();
    let host_key = ClientIdentity::generate().unwrap();
    let endpoint = pair_oracle(&link.link, &host_key, "box", None)
        .await
        .unwrap();
    let (host, _host_events, mut calls) =
        OracleClient::connect_with_calls(&endpoint, &host_key, "test-host")
            .await
            .unwrap();
    host.host_report(HostReport {
        version: "0.1.0 (abc 2026-11-01)".into(),
        driver: "process".into(),
        cpus: 4,
        memory_mib: 8192,
        ..Default::default()
    })
    .await
    .unwrap();
    host.host_instances(Vec::new()).await.unwrap();

    for (name, version, expected) in [
        ("box", "0.1.0", ErrorCode::Conflict),
        ("box", "0.0.9", ErrorCode::Conflict),
        ("box", "latest", ErrorCode::BadRequest),
        ("nobox", "9.0.0", ErrorCode::NotFound),
    ] {
        assert_eq!(
            code(laptop.update_host(name, version).await.unwrap_err()),
            expected,
            "{name} {version}"
        );
    }
    let updating = tokio::spawn({
        let laptop = laptop.clone();
        async move { laptop.update_host("box", "9.0.0").await }
    });
    let (call_id, call) = next_call(&mut calls).await;
    assert_eq!(
        call,
        HostCall::Update {
            version: "9.0.0".into()
        }
    );
    host.reply(call_id, Ok(serde_json::json!({"version": "9.0.0"})))
        .await
        .unwrap();
    assert_eq!(updating.await.unwrap().unwrap(), "9.0.0");

    laptop
        .set_environment("acme", on_host("box"))
        .await
        .unwrap();
    laptop.set_preset("dev", "{}").await.unwrap();
    let created = laptop
        .create_codespace(NewCodespace {
            cpus: Some(1),
            memory_mib: Some(512),
            ..new_codespace("acme", "main")
        })
        .await
        .unwrap();
    assert_eq!(
        code(laptop.update_host("box", "9.1.0").await.unwrap_err()),
        ErrorCode::Conflict
    );
    assert_eq!(
        code(
            laptop
                .update_codespace_agent(&created.id, "9.0.0")
                .await
                .unwrap_err()
        ),
        ErrorCode::Conflict
    );
    let (call_id, call) = next_call(&mut calls).await;
    let HostCall::CreateInstance(create) = call else {
        panic!("expected a create call, got {call:?}");
    };
    host.reply(call_id, Ok(serde_json::json!({})))
        .await
        .unwrap();
    let agent_key = ClientIdentity::generate().unwrap();
    let agent_endpoint = pair_oracle(&create.bootstrap.link, &agent_key, "agent", None)
        .await
        .unwrap();
    let (agent, _agent_events) = OracleClient::connect(&agent_endpoint, &agent_key, "test-agent")
        .await
        .unwrap();
    let relay_agent = start_agent(&oracle.url, "codespace");
    agent
        .codespace_agent(AgentAddress {
            host_id: relay_agent.host.host_id().to_string(),
            host_key: loom_crypto::encode_key(&relay_agent.host.static_public()),
            instance: Some("codespace".into()),
            version: Some("0.1.0 (abc 2026-11-01)".into()),
            notes_sync: false,
        })
        .await
        .unwrap();
    agent.codespace_ready().await.unwrap();
    let ready = wait_codespace(&laptop, &created.id, |c| c.state == CodespaceState::Ready).await;
    assert_eq!(
        ready.agent.unwrap().version.as_deref(),
        Some("0.1.0 (abc 2026-11-01)")
    );

    agent
        .session_summaries(
            vec![summary("s1", "completed"), summary("s2", "running_tool")],
            Vec::new(),
            true,
        )
        .await
        .unwrap();
    let err = laptop
        .update_codespace_agent(&created.id, "9.0.0")
        .await
        .unwrap_err();
    assert!(err.to_string().contains("1 session"), "{err}");
    assert_eq!(code(err), ErrorCode::Conflict);
    assert_eq!(
        code(
            laptop
                .update_codespace_agent(&created.id, "0.1.0")
                .await
                .unwrap_err()
        ),
        ErrorCode::Conflict
    );
    agent
        .session_summaries(vec![summary("s2", "idle")], Vec::new(), false)
        .await
        .unwrap();
    let updating = tokio::spawn({
        let laptop = laptop.clone();
        let id = created.id.clone();
        async move { laptop.update_codespace_agent(&id, "9.0.0").await }
    });
    let (call_id, call) = next_call(&mut calls).await;
    assert_eq!(
        call,
        HostCall::UpdateAgent {
            codespace: created.id.clone(),
            instance: created.instance.clone(),
            version: "9.0.0".into(),
        }
    );
    host.reply(call_id, Ok(serde_json::json!({"version": "9.0.0"})))
        .await
        .unwrap();
    assert_eq!(updating.await.unwrap().unwrap(), "9.0.0");
    let audit = laptop.audit(None, None).await.unwrap();
    let actions: Vec<&str> = audit.entries.iter().map(|e| e.action.as_str()).collect();
    assert!(actions.contains(&"host_updated"), "{actions:?}");
    assert!(actions.contains(&"codespace_agent_updated"), "{actions:?}");
    oracle.shutdown.cancel();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_updates_the_oracle_which_then_restarts() {
    let Ok(target) = loom_update::Package::Oracle.target() else {
        return;
    };
    let oracle = start_oracle().await;
    let (laptop, _events) = oracle.device("laptop").await;
    let server = wiremock::MockServer::start().await;
    let (name, data) = release_archive("loom-oracle", "99.0.0", target);
    wiremock::Mock::given(wiremock::matchers::path(format!(
        "/download/v99.0.0/{name}"
    )))
    .respond_with(wiremock::ResponseTemplate::new(200).set_body_bytes(data.clone()))
    .mount(&server)
    .await;
    wiremock::Mock::given(wiremock::matchers::path("/download/v99.0.0/SHA256SUMS"))
        .respond_with(
            wiremock::ResponseTemplate::new(200)
                .set_body_string(format!("{}  {name}\n", sha256_hex(&data))),
        )
        .mount(&server)
        .await;
    let bin = tempfile::tempdir().unwrap();
    oracle
        .oracle
        .set_update_source(server.uri(), bin.path().to_path_buf());

    assert_eq!(
        code(laptop.update_oracle("0.0.1").await.unwrap_err()),
        ErrorCode::Conflict
    );
    assert_eq!(
        code(laptop.update_oracle("98.0.0").await.unwrap_err()),
        ErrorCode::Unavailable
    );
    assert!(!oracle.oracle.restart_requested());
    assert!(!oracle.shutdown.is_cancelled());

    assert_eq!(laptop.update_oracle("99.0.0").await.unwrap(), "99.0.0");
    let installed = std::fs::read_to_string(bin.path().join("loom-oracle")).unwrap();
    assert!(installed.contains("loom-oracle 99.0.0"));
    assert!(oracle.oracle.restart_requested());
    tokio::time::timeout(WAIT, oracle.shutdown.cancelled())
        .await
        .expect("the oracle did not stop to restart");
    let audit = oracle.oracle.store().audit_log(10).unwrap();
    assert!(audit.iter().any(|e| e.action == "oracle_updated"));
}

#[tokio::test(flavor = "multi_thread")]
async fn codespaces_save_their_notes_before_they_stop_or_close() {
    let oracle = start_oracle().await;
    let (laptop, _events) = oracle.device("laptop").await;
    let link = laptop.create_host_pairing(None).await.unwrap();
    let host_key = ClientIdentity::generate().unwrap();
    let endpoint = pair_oracle(&link.link, &host_key, "box", None)
        .await
        .unwrap();
    let (host, _host_events, mut calls) =
        OracleClient::connect_with_calls(&endpoint, &host_key, "test-host")
            .await
            .unwrap();
    host.host_report(HostReport {
        version: "test".into(),
        driver: "process".into(),
        cpus: 4,
        memory_mib: 8192,
        ..Default::default()
    })
    .await
    .unwrap();
    host.host_instances(Vec::new()).await.unwrap();
    laptop
        .set_environment("acme", on_host("box"))
        .await
        .unwrap();
    const DIR: &str = "/workspaces/server";
    laptop.set_notes("acme", DIR, "SHARED").await.unwrap();
    laptop.set_preset("dev", "").await.unwrap();
    let created = laptop
        .create_codespace(new_codespace("acme", "main"))
        .await
        .unwrap();
    let (call_id, call) = next_call(&mut calls).await;
    let HostCall::CreateInstance(create) = call else {
        panic!("expected a create call, got {call:?}");
    };
    host.reply(call_id, Ok(serde_json::json!({})))
        .await
        .unwrap();
    let agent_key = ClientIdentity::generate().unwrap();
    let agent_endpoint = pair_oracle(&create.bootstrap.link, &agent_key, "agent", None)
        .await
        .unwrap();
    let connect = async || {
        let (agent, events) = OracleClient::connect(&agent_endpoint, &agent_key, "test-agent")
            .await
            .unwrap();
        agent.subscribe().await.unwrap();
        (agent, events)
    };
    let (agent, mut agent_events) = connect().await;
    let agent_dir = tempfile::tempdir().unwrap();
    let agent_host = HostIdentity::load_or_create(agent_dir.path()).unwrap();
    agent
        .codespace_agent(AgentAddress {
            host_id: agent_host.host_id().to_string(),
            host_key: loom_crypto::encode_key(&agent_host.static_public()),
            instance: Some("codespace".into()),
            version: None,
            notes_sync: true,
        })
        .await
        .unwrap();
    agent.codespace_ready().await.unwrap();
    wait_codespace(&laptop, &created.id, |c| c.state == CodespaceState::Ready).await;

    let bundle = agent.bundle().await.unwrap();
    assert_eq!(
        bundle.notes[DIR],
        SharedNotes {
            text: "SHARED".into(),
            revision: 1
        }
    );
    laptop.set_notes("acme", DIR, "OTHER").await.unwrap();
    assert_eq!(
        agent.save_codespace_notes(DIR, "MINE", 1).await.unwrap(),
        SavedNotes {
            saved: false,
            revision: 2
        }
    );
    assert_eq!(laptop.notes("acme", DIR).await.unwrap().text, "OTHER");
    assert_eq!(
        agent.codespace_latest_notes(DIR).await.unwrap(),
        SharedNotes {
            text: "OTHER".into(),
            revision: 2
        }
    );
    assert_eq!(
        agent.save_codespace_notes(DIR, "MERGED", 2).await.unwrap(),
        SavedNotes {
            saved: true,
            revision: 3
        }
    );
    assert_eq!(laptop.notes("acme", DIR).await.unwrap().text, "MERGED");
    assert_eq!(
        agent
            .save_codespace_notes("/workspaces/web", "WEB", 0)
            .await
            .unwrap(),
        SavedNotes {
            saved: true,
            revision: 1
        }
    );
    assert_eq!(laptop.notes("acme", DIR).await.unwrap().text, "MERGED");

    let stop = HostCall::StopInstance {
        codespace: created.id.clone(),
        instance: created.instance.clone(),
    };
    laptop.stop_codespace(&created.id).await.unwrap();
    next_event(
        &mut agent_events,
        |e| matches!(e, Event::CodespaceNotesWanted { codespace } if *codespace == created.id),
    )
    .await;
    assert!(
        tokio::time::timeout(Duration::from_millis(300), calls.recv())
            .await
            .is_err(),
        "the oracle stops the instance only after the notes are saved"
    );
    agent.codespace_notes_done().await.unwrap();
    reply_ok(&host, &mut calls, stop.clone()).await;
    wait_codespace(&laptop, &created.id, |c| c.state == CodespaceState::Stopped).await;

    laptop.resume_codespace(&created.id).await.unwrap();
    reply_ok(
        &host,
        &mut calls,
        HostCall::StartInstance {
            codespace: created.id.clone(),
            instance: created.instance.clone(),
        },
    )
    .await;
    let (agent, mut agent_events) = connect().await;
    agent.codespace_ready().await.unwrap();
    wait_codespace(&laptop, &created.id, |c| c.state == CodespaceState::Ready).await;

    laptop.close_codespace(&created.id).await.unwrap();
    next_event(
        &mut agent_events,
        |e| matches!(e, Event::CodespaceNotesWanted { codespace } if *codespace == created.id),
    )
    .await;
    assert_eq!(
        agent.codespace_latest_notes(DIR).await.unwrap().text,
        "MERGED",
        "the agent can still save its notes while the codespace closes"
    );
    agent.codespace_notes_done().await.unwrap();
    reply_ok(&host, &mut calls, stop).await;
    let (call_id, call) = next_call(&mut calls).await;
    assert!(matches!(&call, HostCall::ArchiveFiles { .. }), "{call:?}");
    host.reply(call_id, Ok(serde_json::json!({"files": []})))
        .await
        .unwrap();
    reply_ok(
        &host,
        &mut calls,
        HostCall::DeleteInstance {
            codespace: created.id.clone(),
            instance: created.instance.clone(),
        },
    )
    .await;
    wait_codespace(&laptop, &created.id, |c| c.state == CodespaceState::Closed).await;
    assert!(agent.bundle().await.is_err());
    oracle.shutdown.cancel();
}

#[tokio::test(flavor = "multi_thread")]
async fn environments_combine_their_image_and_host_settings_and_prebuild() {
    let oracle = start_oracle().await;
    let (laptop, mut events) = oracle.device("laptop").await;
    let link = laptop.create_host_pairing(None).await.unwrap();
    let host_key = ClientIdentity::generate().unwrap();
    let endpoint = pair_oracle(&link.link, &host_key, "box", None)
        .await
        .unwrap();
    let (host, _host_events, mut calls) =
        OracleClient::connect_with_calls(&endpoint, &host_key, "test-host")
            .await
            .unwrap();
    host.host_report(HostReport::default()).await.unwrap();
    laptop.subscribe().await.unwrap();

    let mut host_env = HostEnvironment::default();
    host_env
        .docker
        .registry_mirrors
        .push("https://mirror.example".into());
    laptop
        .set_host_environment("box", host_env.clone())
        .await
        .unwrap();

    let rust = Image {
        base_image: Some("images:debian/13".into()),
        setup_script: Some("apt-get update".into()),
        variables: BTreeMap::from([("RUSTUP_HOME".into(), "/usr/local/rustup".into())]),
        features: Vec::new(),
    };
    let input = Environment {
        image: rust.clone(),
        startup_script: Some("git clone https://github.com/acme/server.git".into()),
        ..on_host("box")
    };
    let saved = laptop.set_environment("rust", input.clone()).await.unwrap();
    assert_eq!(saved.environment, input);
    assert_eq!(laptop.environments().await.unwrap().len(), 1);
    let same_image = Environment {
        startup_script: None,
        ..input.clone()
    };
    laptop.set_environment("other", same_image).await.unwrap();

    let prebuild = tokio::spawn({
        let laptop = laptop.clone();
        async move { laptop.prebuild_environment("rust").await }
    });
    let (call_id, call) = next_call(&mut calls).await;
    let HostCall::PrebuildImage(req) = call else {
        panic!("expected prebuild call, got {call:?}");
    };
    assert_eq!(req.environment.environment, rust);
    assert_eq!(req.environment.docker, host_env.docker);
    assert_eq!(req.environment_name.as_deref(), Some("rust"));
    assert_eq!(req.keep_environments.len(), 1);
    host.reply(
        call_id,
        Ok(serde_json::json!({"hash": "abcd1234", "built": true})),
    )
    .await
    .unwrap();
    let result = prebuild.await.unwrap().unwrap();
    assert_eq!(result.hash, "abcd1234");
    assert!(result.built);
    assert_eq!(
        code(laptop.prebuild_environment("missing").await.unwrap_err()),
        ErrorCode::NotFound
    );

    laptop.delete_environment("rust").await.unwrap();
    assert_eq!(laptop.environments().await.unwrap().len(), 1);
    let _ = events.try_recv();
    oracle.shutdown.cancel();
}

#[tokio::test(flavor = "multi_thread")]
async fn one_environment_is_the_default_choice() {
    let oracle = start_oracle().await;
    let (laptop, mut events) = oracle.device("laptop").await;
    let link = laptop.create_host_pairing(None).await.unwrap();
    let host_key = ClientIdentity::generate().unwrap();
    let endpoint = pair_oracle(&link.link, &host_key, "box", None)
        .await
        .unwrap();
    let (host, _host_events, _calls) =
        OracleClient::connect_with_calls(&endpoint, &host_key, "test-host")
            .await
            .unwrap();
    host.host_report(HostReport::default()).await.unwrap();
    laptop.subscribe().await.unwrap();

    laptop
        .set_environment("rust", on_host("box"))
        .await
        .unwrap();
    laptop
        .set_environment("plain", on_host("box"))
        .await
        .unwrap();
    assert_eq!(
        code(
            laptop
                .set_default_environment(Some("missing"))
                .await
                .unwrap_err()
        ),
        ErrorCode::NotFound
    );
    let environments = laptop.set_default_environment(Some("rust")).await.unwrap();
    let defaults: Vec<&str> = environments
        .iter()
        .filter(|e| e.default)
        .map(|e| e.name.as_str())
        .collect();
    assert_eq!(defaults, ["rust"]);
    next_event(&mut events, |e| {
        matches!(e, Event::EnvironmentChanged { environment } if environment.name == "rust" && environment.default)
    })
    .await;

    laptop.set_default_environment(Some("plain")).await.unwrap();
    next_event(&mut events, |e| {
        matches!(e, Event::EnvironmentChanged { environment } if environment.name == "rust" && !environment.default)
    })
    .await;
    laptop.delete_environment("rust").await.unwrap();
    let environments = laptop.set_default_environment(None).await.unwrap();
    assert!(environments.iter().all(|e| !e.default));
    oracle.shutdown.cancel();
}

#[tokio::test(flavor = "multi_thread")]
async fn environments_get_new_names_and_copies() {
    let oracle = start_oracle().await;
    let (laptop, mut events) = oracle.device("laptop").await;
    let link = laptop.create_host_pairing(None).await.unwrap();
    let host_key = ClientIdentity::generate().unwrap();
    let endpoint = pair_oracle(&link.link, &host_key, "box", None)
        .await
        .unwrap();
    let (host, _host_events, mut calls) =
        OracleClient::connect_with_calls(&endpoint, &host_key, "test-host")
            .await
            .unwrap();
    host.host_report(HostReport {
        version: "test".into(),
        driver: "process".into(),
        cpus: 4,
        memory_mib: 8192,
        ..Default::default()
    })
    .await
    .unwrap();
    host.host_instances(Vec::new()).await.unwrap();
    laptop.subscribe().await.unwrap();
    laptop.set_preset("dev", "{}").await.unwrap();
    let acme = Environment {
        startup_script: Some("git clone x".into()),
        defaults: EnvironmentDefaults {
            preset: Some("dev".into()),
            cpus: Some(1),
            memory_mib: Some(512),
        },
        ..on_host("box")
    };
    laptop.set_environment("acme", acme.clone()).await.unwrap();
    laptop
        .set_environment("beta", on_host("box"))
        .await
        .unwrap();
    laptop
        .set_notes("acme", "/workspaces/server", "acme notes")
        .await
        .unwrap();

    let created = laptop
        .create_codespace(new_codespace("acme", "main"))
        .await
        .unwrap();
    let (call_id, call) = next_call(&mut calls).await;
    let HostCall::CreateInstance(create) = call else {
        panic!("expected a create call, got {call:?}");
    };
    host.reply(call_id, Ok(serde_json::json!({})))
        .await
        .unwrap();
    let agent_key = ClientIdentity::generate().unwrap();
    let agent_endpoint = pair_oracle(&create.bootstrap.link, &agent_key, "agent", None)
        .await
        .unwrap();
    let (agent, mut agent_events) =
        OracleClient::connect(&agent_endpoint, &agent_key, "test-agent")
            .await
            .unwrap();
    agent.subscribe().await.unwrap();
    assert_eq!(agent.bundle().await.unwrap().environment, "acme");

    for (from, to, expected) in [
        ("acme", "Bad", ErrorCode::BadRequest),
        ("missing", "other", ErrorCode::NotFound),
        ("acme", "beta", ErrorCode::Conflict),
    ] {
        assert_eq!(
            code(laptop.rename_environment(from, to).await.unwrap_err()),
            expected,
            "{from} to {to}"
        );
    }
    let renamed = laptop.rename_environment("acme", "web").await.unwrap();
    assert_eq!(renamed.name, "web");
    assert_eq!(renamed.environment, acme);
    next_event(
        &mut events,
        |e| matches!(e, Event::EnvironmentRemoved { name } if name == "acme"),
    )
    .await;
    next_event(&mut events, |e| {
        matches!(e, Event::CodespaceChanged { codespace } if codespace.id == created.id && codespace.environment == "web")
    })
    .await;
    next_event(
        &mut agent_events,
        |e| matches!(e, Event::ConfigChanged { environments, .. } if environments == &["acme"]),
    )
    .await;
    assert_eq!(agent.bundle().await.unwrap().environment, "web");
    let names: Vec<String> = laptop
        .environments()
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(names, ["beta", "web"]);
    assert_eq!(laptop.notes_list("web").await.unwrap().len(), 1);
    assert_eq!(
        code(
            laptop
                .create_codespace(new_codespace("web", "main"))
                .await
                .unwrap_err()
        ),
        ErrorCode::Conflict
    );

    for (from, to, expected) in [
        ("web", "Bad", ErrorCode::BadRequest),
        ("missing", "other", ErrorCode::NotFound),
        ("web", "beta", ErrorCode::Conflict),
    ] {
        assert_eq!(
            code(laptop.copy_environment(from, to, false).await.unwrap_err()),
            expected,
            "{from} to {to}"
        );
    }
    let copy = laptop.copy_environment("web", "copy", true).await.unwrap();
    assert_eq!(copy.environment.name, "copy");
    assert_eq!(copy.environment.environment, acme);
    assert!(!copy.environment.default);
    let notes = laptop.notes_list("copy").await.unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].text, "acme notes");
    let plain = laptop
        .copy_environment("web", "plain", false)
        .await
        .unwrap();
    assert_eq!(plain.environment.environment, acme);
    assert!(laptop.notes_list("plain").await.unwrap().is_empty());
    let codespaces = laptop.codespaces().await.unwrap();
    assert_eq!(codespaces.len(), 1);
    assert_eq!(codespaces[0].environment, "web");
    oracle.shutdown.cancel();
}

#[tokio::test(flavor = "multi_thread")]
async fn environments_compose_features_into_the_image_setup() {
    let oracle = start_oracle().await;
    let (laptop, _events) = oracle.device("laptop").await;
    let link = laptop.create_host_pairing(None).await.unwrap();
    let host_key = ClientIdentity::generate().unwrap();
    let endpoint = pair_oracle(&link.link, &host_key, "box", None)
        .await
        .unwrap();
    let (host, _host_events, mut calls) =
        OracleClient::connect_with_calls(&endpoint, &host_key, "test-host")
            .await
            .unwrap();
    host.host_report(HostReport::default()).await.unwrap();

    let java_image = Image {
        setup_script: Some("echo project".into()),
        features: vec!["rust".into(), "btop".into()],
        ..Image::default()
    };
    let java = Environment {
        image: java_image.clone(),
        ..on_host("box")
    };
    assert_eq!(
        code(
            laptop
                .set_environment("java", java.clone())
                .await
                .unwrap_err()
        ),
        ErrorCode::NotFound
    );
    let rust = Feature {
        setup_script: Some("echo rust".into()),
        variables: BTreeMap::from([("CARGO_HOME".into(), "/opt/cargo".into())]),
    };
    laptop.set_feature("rust", rust).await.unwrap();
    let btop = Feature {
        setup_script: Some("apt-get install -y btop".into()),
        ..Feature::default()
    };
    laptop.set_feature("btop", btop).await.unwrap();
    assert_eq!(
        laptop
            .features()
            .await
            .unwrap()
            .iter()
            .map(|f| f.name.as_str())
            .collect::<Vec<_>>(),
        ["btop", "rust"]
    );
    let saved = laptop.set_environment("java", java.clone()).await.unwrap();
    assert_eq!(saved.environment, java);
    assert_eq!(
        code(laptop.delete_feature("rust").await.unwrap_err()),
        ErrorCode::Conflict
    );
    let duplicate = Environment {
        image: Image {
            features: vec!["rust".into(), "rust".into()],
            ..Image::default()
        },
        ..on_host("box")
    };
    assert_eq!(
        code(
            laptop
                .set_environment("twice", duplicate)
                .await
                .unwrap_err()
        ),
        ErrorCode::BadRequest
    );

    let prebuild = tokio::spawn({
        let laptop = laptop.clone();
        async move { laptop.prebuild_environment("java").await }
    });
    let (call_id, call) = next_call(&mut calls).await;
    let HostCall::PrebuildImage(req) = call else {
        panic!("expected prebuild call, got {call:?}");
    };
    let sent = &req.environment.environment;
    assert!(sent.features.is_empty());
    assert_eq!(sent.variables["CARGO_HOME"], "/opt/cargo");
    let script = sent.setup_script.as_deref().unwrap();
    let order: Vec<usize> = ["echo rust", "apt-get install -y btop", "echo project"]
        .iter()
        .map(|part| script.find(part).unwrap())
        .collect();
    assert!(order.is_sorted());
    host.reply(
        call_id,
        Ok(serde_json::json!({"hash": "abcd1234", "built": true})),
    )
    .await
    .unwrap();
    prebuild.await.unwrap().unwrap();

    laptop
        .set_environment(
            "java",
            Environment {
                image: Image {
                    features: vec!["btop".into()],
                    ..java_image
                },
                ..java
            },
        )
        .await
        .unwrap();
    laptop.delete_feature("rust").await.unwrap();
    assert_eq!(
        code(laptop.delete_feature("rust").await.unwrap_err()),
        ErrorCode::NotFound
    );
    oracle.shutdown.cancel();
}
