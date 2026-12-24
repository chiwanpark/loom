use std::sync::Arc;
use std::time::Duration;

use loom_client::oracle_proto::{Environment, EnvironmentDefaults, HostReport, Role};
use loom_client::{ClientIdentity, OracleClient, pair_oracle};
use loom_config::{Dirs, OracleConfig};
use loom_mobile::{Loom, NewCodespaceRequest, OracleConnection, OracleLists, is_codespace_name};
use loom_oracle::Oracle;
use tokio_util::sync::CancellationToken;

const WAIT: Duration = Duration::from_secs(10);

fn dirs(root: &std::path::Path) -> Dirs {
    Dirs {
        home: root.to_path_buf(),
        config_home: root.join("config"),
        data_home: root.join("data"),
        state_home: root.join("state"),
        runtime_dir: None,
    }
}

async fn start_oracle(root: &std::path::Path) -> (Arc<Oracle>, CancellationToken) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let config = OracleConfig {
        url: Some(format!("ws://{addr}")),
        listen: addr.to_string(),
        ..Default::default()
    };
    let oracle = Oracle::open(&config, &dirs(root)).unwrap();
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
    (oracle, shutdown)
}

async fn wait_lists(
    connection: &Arc<OracleConnection>,
    check: impl Fn(&OracleLists) -> bool,
) -> OracleLists {
    let lists = connection.lists();
    if check(&lists) {
        return lists;
    }
    tokio::time::timeout(WAIT, async {
        loop {
            let lists = connection.clone().next_lists().await.unwrap();
            if check(&lists) {
                return lists;
            }
        }
    })
    .await
    .expect("timed out waiting for the lists")
}

fn on_box() -> Environment {
    Environment {
        host: "box".into(),
        ..Default::default()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_app_pairs_with_an_oracle_and_follows_its_lists() {
    let dir = tempfile::tempdir().unwrap();
    let (oracle, shutdown) = start_oracle(&dir.path().join("oracle")).await;
    let host_link = oracle
        .create_pairing(Role::Host, Duration::from_secs(60), None)
        .unwrap()
        .link;
    pair_oracle(
        &host_link,
        &ClientIdentity::generate().unwrap(),
        "box",
        None,
    )
    .await
    .unwrap();
    let host = oracle.store().peers(Some(Role::Host)).unwrap()[0].id;
    oracle
        .store()
        .set_environment("acme", host, &on_box())
        .unwrap();
    oracle
        .store()
        .set_environment("beta", host, &on_box())
        .unwrap();
    oracle
        .store()
        .set_default_environment(Some("beta"))
        .unwrap();
    oracle.set_preset("dev", "", None, None, None).unwrap();

    let app_dir = dir.path().join("app");
    let loom = Loom::new(app_dir.to_string_lossy().into_owned()).unwrap();
    let link = oracle
        .create_pairing(Role::Device, Duration::from_secs(60), None)
        .unwrap()
        .link;
    let paired = loom
        .clone()
        .pair(link, "phone".into(), "next".into())
        .await
        .unwrap();
    assert_eq!(paired.name, "next");
    assert_eq!(loom.hosts(), std::slice::from_ref(&paired));

    let connection = loom.clone().connect_oracle("next".into()).await.unwrap();
    let lists = wait_lists(&connection, |l| l.connected && !l.environments.is_empty()).await;
    let environments: Vec<(&str, &str, bool)> = lists
        .environments
        .iter()
        .map(|e| (e.name.as_str(), e.host.as_str(), e.is_default))
        .collect();
    assert_eq!(
        environments,
        [("beta", "box", true), ("acme", "box", false)]
    );
    assert_eq!(lists.presets[0].name, "dev");
    let hosts: Vec<(&str, bool)> = lists
        .hosts
        .iter()
        .map(|h| (h.name.as_str(), h.connected))
        .collect();
    assert_eq!(hosts, [("box", false)]);
    assert_eq!(lists.hosts[0].codespaces, 0);
    assert!(lists.codespaces.is_empty());

    let form = connection.new_codespace_form("acme".into()).unwrap();
    assert_eq!(form.preset.as_deref(), Some("dev"));
    assert_eq!((form.cpus, form.memory.as_str()), (2, "4"));
    assert_eq!((form.max_cpus, form.max_memory), (None, None));
    assert_eq!(form.host, "box");
    assert_eq!(form.host_detail.as_deref(), Some("not connected"));
    assert!(connection.new_codespace_form("nope".into()).is_err());

    oracle.set_preset("ops", "", None, None, None).unwrap();
    wait_lists(&connection, |l| l.presets.iter().any(|p| p.name == "ops")).await;
    connection
        .clone()
        .set_push_token(Some("phone-token".into()))
        .await
        .unwrap();
    assert!(
        oracle
            .device_keys()
            .unwrap()
            .iter()
            .any(|d| d.label == "phone" && d.push_token.as_deref() == Some("phone-token"))
    );
    assert!(
        connection
            .clone()
            .connect_codespace("nope".into())
            .await
            .is_err()
    );
    assert!(matches!(
        loom.clone().connect("next".into(), "missing".into()).await,
        Err(loom_mobile::LoomError::Offline { .. })
    ));

    connection.disconnect();
    assert!(connection.clone().next_lists().await.is_none());
    shutdown.cancel();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_app_names_a_new_codespace_and_follows_the_environments() {
    let dir = tempfile::tempdir().unwrap();
    let (oracle, shutdown) = start_oracle(&dir.path().join("oracle")).await;
    let host_link = oracle
        .create_pairing(Role::Host, Duration::from_secs(60), None)
        .unwrap()
        .link;
    pair_oracle(
        &host_link,
        &ClientIdentity::generate().unwrap(),
        "box",
        None,
    )
    .await
    .unwrap();
    oracle.set_preset("dev", "", None, None, None).unwrap();

    let loom = Loom::new(dir.path().join("app").to_string_lossy().into_owned()).unwrap();
    let link = oracle
        .create_pairing(Role::Device, Duration::from_secs(60), None)
        .unwrap()
        .link;
    loom.clone()
        .pair(link, "phone".into(), "next".into())
        .await
        .unwrap();
    let connection = loom.clone().connect_oracle("next".into()).await.unwrap();
    wait_lists(&connection, |l| l.connected).await;

    let environment = Environment {
        defaults: EnvironmentDefaults {
            cpus: Some(1),
            memory_mib: Some(2048),
            ..Default::default()
        },
        ..on_box()
    };
    oracle
        .set_environment("web", &environment, None)
        .await
        .unwrap();
    let lists = wait_lists(&connection, |l| !l.environments.is_empty()).await;
    assert_eq!(lists.environments[0].name, "web");
    let form = connection.new_codespace_form("web".into()).unwrap();
    assert_eq!((form.cpus, form.memory.as_str()), (1, "2"));
    assert_eq!(form.environment, "web");

    let request = |name: &str, memory: &str| NewCodespaceRequest {
        environment: "web".into(),
        name: name.into(),
        preset: "dev".into(),
        cpus: 1,
        memory: memory.into(),
        first_message: None,
        model: None,
    };
    for (name, memory) in [
        ("", "2"),
        ("Fix Login", "2"),
        ("fix", "lots"),
        ("fix", "2 GiB"),
    ] {
        assert!(matches!(
            connection
                .clone()
                .create_codespace(request(name, memory))
                .await,
            Err(loom_mobile::LoomError::Invalid { .. })
        ));
    }
    let err = connection
        .clone()
        .create_codespace(request(" fix-login ", "0.5"))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("not connected"), "{err}");

    oracle.delete_environment("web", None).await.unwrap();
    wait_lists(&connection, |l| l.environments.is_empty()).await;

    connection.disconnect();
    shutdown.cancel();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_app_renames_a_codespace() {
    let dir = tempfile::tempdir().unwrap();
    let (oracle, shutdown) = start_oracle(&dir.path().join("oracle")).await;
    let host_link = oracle
        .create_pairing(Role::Host, Duration::from_secs(60), None)
        .unwrap()
        .link;
    let host_key = ClientIdentity::generate().unwrap();
    let endpoint = pair_oracle(&host_link, &host_key, "box", None)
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
    oracle.set_preset("dev", "", None, None, None).unwrap();
    oracle
        .set_environment("web", &on_box(), None)
        .await
        .unwrap();

    let loom = Loom::new(dir.path().join("app").to_string_lossy().into_owned()).unwrap();
    let link = oracle
        .create_pairing(Role::Device, Duration::from_secs(60), None)
        .unwrap()
        .link;
    loom.clone()
        .pair(link, "phone".into(), "next".into())
        .await
        .unwrap();
    let connection = loom.clone().connect_oracle("next".into()).await.unwrap();
    wait_lists(&connection, |l| !l.environments.is_empty()).await;
    let created = connection
        .clone()
        .create_codespace(NewCodespaceRequest {
            environment: "web".into(),
            name: "login".into(),
            preset: "dev".into(),
            cpus: 1,
            memory: "1".into(),
            first_message: None,
            model: None,
        })
        .await
        .unwrap()
        .codespace;

    assert!(is_codespace_name(" sign-in ".into()));
    assert!(!is_codespace_name("Sign In".into()));
    assert!(matches!(
        connection
            .clone()
            .rename_codespace(created.id.clone(), "Sign In".into())
            .await,
        Err(loom_mobile::LoomError::Invalid { .. })
    ));
    let renamed = connection
        .clone()
        .rename_codespace(created.id.clone(), " sign-in ".into())
        .await
        .unwrap();
    assert_eq!(renamed.title, "web / sign-in");
    let lists = wait_lists(&connection, |l| {
        l.codespaces.iter().any(|c| c.name == "sign-in")
    })
    .await;
    assert_eq!(lists.codespaces.len(), 1);
    assert_eq!(lists.codespaces[0].id, created.id);

    connection.disconnect();
    shutdown.cancel();
}
