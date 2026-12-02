use gpui::{App, AsyncWindowContext, Entity, Window};
use loom_client::oracle_proto::{Codespace, CodespaceState, Host};
use loom_update::{Version, current_version, parse_version};

use crate::oracle::{OracleLink, OracleStatus};
use crate::ui::{dialogs, notify};

pub fn client_version() -> Version {
    current_version()
}

pub fn outdated(current: &str) -> bool {
    parse_version(current).is_some_and(|version| version < client_version())
}

pub fn oracle_outdated(link: &OracleLink) -> Option<String> {
    if link.status != OracleStatus::Connected {
        return None;
    }
    let version = link.oracle_version()?;
    outdated(&version).then_some(version)
}

pub fn host_outdated(host: &Host) -> Option<String> {
    let version = &host.report.as_ref()?.version;
    (host.connected && outdated(version)).then(|| version.clone())
}

pub fn agent_outdated(codespace: &Codespace) -> Option<String> {
    if codespace.state != CodespaceState::Ready {
        return None;
    }
    let agent = codespace.agent.as_ref()?;
    match &agent.version {
        Some(version) => outdated(version).then(|| version.clone()),
        None => Some("an earlier version".to_owned()),
    }
}

fn short(version: &str) -> String {
    parse_version(version)
        .map(|v| v.to_string())
        .unwrap_or_else(|| version.to_owned())
}

fn run<F, Fut>(
    link: &Entity<OracleLink>,
    call: F,
    done: impl FnOnce(&mut Window, &mut App, String) + 'static,
    window: &mut Window,
    cx: &mut App,
) where
    F: FnOnce(loom_client::OracleClient) -> Fut,
    Fut: std::future::Future<Output = loom_client::Result<String>> + Send + 'static,
{
    let read = link.read(cx);
    let Some(client) = read.client() else {
        notify::error(window, cx, "The client is not connected to the oracle.");
        return;
    };
    let task = read.backend().run(call(client));
    window
        .spawn(cx, async move |cx: &mut AsyncWindowContext| {
            let result = task.await;
            let _ = cx.update(|window, cx| match result {
                Some(Ok(version)) => done(window, cx, version),
                Some(Err(err)) => notify::error(window, cx, err.to_string()),
                None => {}
            });
        })
        .detach();
}

pub fn update_oracle(link: Entity<OracleLink>, window: &mut Window, cx: &mut App) {
    let read = link.read(cx);
    let name = read.name().to_owned();
    let current = read.oracle_version().unwrap_or_default();
    let target = client_version().to_string();
    dialogs::confirm(
        "Update oracle",
        format!(
            "Update the oracle {name} from {} to {target}? The oracle downloads the release and restarts. Clients, hosts, and agents connect again after the restart.",
            short(&current)
        ),
        "Update",
        move |window, cx| {
            let target = target.clone();
            let name = name.clone();
            run(
                &link,
                move |client| async move { client.update_oracle(&target).await },
                move |window, cx, version| {
                    notify::success(
                        window,
                        cx,
                        format!("The oracle {name} installed {version} and restarts."),
                    )
                },
                window,
                cx,
            );
        },
        window,
        cx,
    );
}

pub fn update_host(link: Entity<OracleLink>, host: &Host, window: &mut Window, cx: &mut App) {
    let name = host.name.clone();
    let current = host
        .report
        .as_ref()
        .map(|r| short(&r.version))
        .unwrap_or_default();
    let target = client_version().to_string();
    dialogs::confirm(
        "Update host",
        format!(
            "Update loom-host on {name} from {current} to {target}? The host downloads the release and restarts. Codespaces that run continue, and new codespaces get the agent of the new version."
        ),
        "Update",
        move |window, cx| {
            let (target, name) = (target.clone(), name.clone());
            let host = name.clone();
            run(
                &link,
                move |client| async move { client.update_host(&host, &target).await },
                move |window, cx, version| {
                    notify::success(
                        window,
                        cx,
                        format!("The host {name} installed loom-host {version} and restarts."),
                    )
                },
                window,
                cx,
            );
        },
        window,
        cx,
    );
}

pub fn update_agent(link: Entity<OracleLink>, id: &str, window: &mut Window, cx: &mut App) {
    let Some(codespace) = link.read(cx).codespace(id).cloned() else {
        return;
    };
    let current = agent_outdated(&codespace)
        .map(|v| short(&v))
        .unwrap_or_else(|| "its version".to_owned());
    let target = client_version().to_string();
    let title = loom_view_model::codespaces::title(&codespace);
    let id = codespace.id.clone();
    dialogs::confirm(
        "Update agent",
        format!(
            "Update the agent of the codespace {title} from {current} to {target}? The agent restarts. Its terminals end, and its sessions stay. The oracle refuses the update while a session works on a turn."
        ),
        "Update",
        move |window, cx| {
            let (target, id) = (target.clone(), id.clone());
            let title = title.clone();
            run(
                &link,
                move |client| async move { client.update_codespace_agent(&id, &target).await },
                move |window, cx, version| {
                    notify::success(
                        window,
                        cx,
                        format!("The agent of {title} is now {version}."),
                    )
                },
                window,
                cx,
            );
        },
        window,
        cx,
    );
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn only_older_versions_are_outdated() {
        let client = client_version();
        assert!(!outdated(&client.to_string()));
        assert!(!outdated(&format!("{client} (abc 2026-12-01)")));
        assert!(outdated("0.0.1 (abc 2026-01-01)"));
        assert!(!outdated("999.0.0"));
        assert!(!outdated("test"));
    }

    #[test]
    fn connected_hosts_and_ready_agents_offer_updates() {
        let host = |connected: bool, version: &str| -> Host {
            serde_json::from_value(json!({
                "id": 1, "name": "box", "added_at": 1, "connected": connected,
                "report": {"version": version, "driver": "incus", "cpus": 4, "memory_mib": 1024},
            }))
            .unwrap()
        };
        assert_eq!(
            host_outdated(&host(true, "0.0.1 (abc 2026-01-01)")).as_deref(),
            Some("0.0.1 (abc 2026-01-01)")
        );
        assert_eq!(host_outdated(&host(false, "0.0.1")), None);
        assert_eq!(
            host_outdated(&host(true, &client_version().to_string())),
            None
        );

        let codespace = |state: &str, version: Option<&str>| -> Codespace {
            serde_json::from_value(json!({
                "id": "c1", "workspace": "acme", "host": "box", "state": state,
                "cpus": 1, "memory_mib": 512, "instance": "loom-c1", "branch": "loom/c1",
                "created_at": 1, "updated_at": 1,
                "agent": {"host_id": "h", "host_key": "k", "version": version},
            }))
            .unwrap()
        };
        assert_eq!(
            agent_outdated(&codespace("ready", Some("0.0.1"))).as_deref(),
            Some("0.0.1")
        );
        assert!(agent_outdated(&codespace("ready", None)).is_some());
        assert_eq!(agent_outdated(&codespace("stopped", Some("0.0.1"))), None);
        let current = client_version().to_string();
        assert_eq!(agent_outdated(&codespace("ready", Some(&current))), None);
    }
}
