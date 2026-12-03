use std::sync::Arc;
use std::time::Duration;

use loom_client::oracle_proto::{
    GitProviderInput, Repository, Role, VolumeInput, WorkspaceDefaults,
};
use loom_client::{ClientIdentity, pair_oracle};
use loom_config::{Dirs, OracleConfig};
use loom_mobile::{
    HostVolume, Loom, NewWorkspaceRequest, OracleConnection, OracleLists, WorkspaceMount,
    WorkspaceRepository, repository_directory, repository_url,
};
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

fn repository(url: &str, directory: Option<&str>) -> Repository {
    Repository {
        url: url.into(),
        provider: None,
        directory: directory.map(str::to_owned),
        base_branch: None,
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
        .create_workspace(
            "acme",
            host,
            &[
                repository("https://github.com/acme/server.git", None),
                repository("https://github.com/acme/web.git", Some("client")),
            ],
            &[],
            &WorkspaceDefaults::default(),
        )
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
    let lists = wait_lists(&connection, |l| l.connected && !l.workspaces.is_empty()).await;
    assert_eq!(lists.workspaces[0].name, "acme");
    let directories: Vec<&str> = lists.workspaces[0]
        .repositories
        .iter()
        .map(|r| r.directory.as_str())
        .collect();
    assert_eq!(directories, ["server", "client"]);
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
    assert_eq!((form.cpus, form.memory.as_str()), (2, "4 GiB"));
    assert_eq!(form.host, "box");
    assert_eq!(form.host_detail.as_deref(), Some("not connected"));
    assert!(connection.new_codespace_form("nope".into()).is_err());

    let warnings = connection
        .clone()
        .codespace_warnings("acme".into(), "dev".into())
        .await
        .unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(
        connection
            .clone()
            .codespace_warnings("missing".into(), "dev".into())
            .await
            .is_err()
    );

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
async fn the_app_makes_a_workspace() {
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
        .create_workspace(
            "server",
            host,
            &[repository("https://github.com/acme/server.git", None)],
            &[],
            &WorkspaceDefaults::default(),
        )
        .unwrap();
    oracle
        .set_git_provider(
            &GitProviderInput {
                name: "acme".into(),
                web_url: "https://git.acme.test".into(),
                api_url: None,
                git_name: None,
                git_email: None,
                route: Default::default(),
            },
            None,
        )
        .unwrap();
    oracle
        .create_volume(
            &VolumeInput {
                host: "box".into(),
                name: "cache".into(),
                kind: Default::default(),
                size_mib: None,
                path: None,
            },
            None,
        )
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
    wait_lists(&connection, |l| l.connected && !l.workspaces.is_empty()).await;

    let form = connection.clone().new_workspace_form().await.unwrap();
    assert_eq!(form.host.as_deref(), Some("box"));
    assert_eq!(form.providers, ["acme"]);
    assert_eq!(
        form.volumes,
        [HostVolume {
            host: "box".into(),
            name: "cache".into()
        }]
    );

    assert_eq!(
        repository_url(" https://git.acme.test/acme/web.git ".into()).as_deref(),
        Some("https://git.acme.test/acme/web.git")
    );
    assert_eq!(repository_url("acme/web".into()), None);
    assert_eq!(
        repository_directory("https://git.acme.test/acme/web.git".into()),
        "web"
    );
    assert_eq!(
        connection.suggest_workspace_name("https://github.com/acme/server.git".into()),
        "server-2"
    );

    let request = |name: &str, path: &str| NewWorkspaceRequest {
        name: name.into(),
        host: "box".into(),
        environment: None,
        repositories: vec![WorkspaceRepository {
            url: "https://git.acme.test/acme/web.git".into(),
            provider: Some("acme".into()),
            directory: Some(" client ".into()),
            base_branch: Some("".into()),
        }],
        volumes: vec![WorkspaceMount {
            volume: "cache".into(),
            path: path.into(),
            read_only: true,
        }],
        preset: None,
        cpus: Some(1),
        memory: Some(" 2 GiB ".into()),
    };
    for (name, path) in [
        ("Web", "/home/dev/.cache"),
        ("server", "/home/dev/.cache"),
        ("web", "cache"),
    ] {
        assert!(matches!(
            connection
                .clone()
                .create_workspace(request(name, path))
                .await,
            Err(loom_mobile::LoomError::Invalid { .. })
        ));
    }
    let mut empty = request("web", "/home/dev/.cache");
    empty.repositories.clear();
    assert!(connection.clone().create_workspace(empty).await.is_err());
    let mut no_memory = request("web", "/home/dev/.cache");
    no_memory.memory = Some("lots".into());
    assert!(matches!(
        connection.clone().create_workspace(no_memory).await,
        Err(loom_mobile::LoomError::Invalid { .. })
    ));
    let mut no_preset = request("web", "/home/dev/.cache");
    no_preset.preset = Some("missing".into());
    assert!(
        connection
            .clone()
            .create_workspace(no_preset)
            .await
            .is_err()
    );

    let made = connection
        .clone()
        .create_workspace(request(" web ", "/home/dev/.cache"))
        .await
        .unwrap();
    assert_eq!(made.name, "web");
    assert_eq!(made.host, "box");
    assert_eq!(made.repositories[0].directory, "client");
    assert_eq!(made.repositories[0].base_branch, None);
    let lists = connection.lists();
    let names: Vec<&str> = lists.workspaces.iter().map(|w| w.name.as_str()).collect();
    assert_eq!(names, ["server", "web"]);
    let stored = oracle.store().workspace_by_name("web").unwrap().unwrap();
    assert_eq!(stored.repositories[0].provider.as_deref(), Some("acme"));
    assert_eq!(stored.volumes[0].path, "/home/dev/.cache");
    assert!(stored.volumes[0].read_only);
    assert_eq!(stored.defaults.cpus, Some(1));
    assert_eq!(stored.defaults.memory_mib, Some(2048));

    let found = connection
        .clone()
        .search_repositories("nope".into(), "web".into())
        .await;
    assert!(found.is_err());

    connection.disconnect();
    shutdown.cancel();
}
