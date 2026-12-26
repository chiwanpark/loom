use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use loom_client::{ClientIdentity, OracleClient, pair_oracle};
use loom_config::{Dirs, OracleConfig};
use loom_oracle::store::{ArchiveRow, CodespaceRow, now_unix};
use loom_oracle::{Oracle, web_link};
use loom_oracle_proto::{CodespaceState, Environment, Role, SessionSummary};
use reqwest::{Client, Response, StatusCode, header};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{Error, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};
use tokio_util::sync::CancellationToken;

const WAIT: Duration = Duration::from_secs(10);

struct TestOracle {
    dir: tempfile::TempDir,
    oracle: Arc<Oracle>,
    config: OracleConfig,
    addr: String,
    http: Client,
    shutdown: CancellationToken,
}

fn dirs_in(root: &Path) -> Dirs {
    let home = root.join("home");
    Dirs {
        config_home: home.join(".config"),
        data_home: home.join(".local/share"),
        state_home: home.join(".local/state"),
        runtime_dir: None,
        home,
    }
}

async fn start(extra: &str) -> TestOracle {
    let dir = tempfile::tempdir().unwrap();
    let dirs = dirs_in(dir.path());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let path = dir.path().join("oracle.yaml");
    std::fs::write(
        &path,
        format!("url: ws://{addr}\nlisten: {addr} # local\n{extra}"),
    )
    .unwrap();
    let config = OracleConfig::load(&path, &dirs).unwrap();
    let oracle = Oracle::open(&config, &dirs).unwrap();
    oracle.set_config_file(path, dirs, config.clone());
    let shutdown = CancellationToken::new();
    tokio::spawn(loom_oracle::serve(
        oracle.clone(),
        listener,
        shutdown.clone(),
    ));
    TestOracle {
        dir,
        oracle,
        config,
        addr,
        http: Client::new(),
        shutdown,
    }
}

impl TestOracle {
    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }

    fn link(&self, role: Role) -> String {
        self.oracle
            .create_pairing(role, Duration::from_secs(60), None)
            .unwrap()
            .link
    }

    async fn post(&self, link: &str, label: &str) -> Response {
        self.http
            .post(self.url("/web/session"))
            .header(header::ORIGIN, self.url(""))
            .json(&json!({"link": link, "label": label}))
            .send()
            .await
            .unwrap()
    }

    async fn sign_in(&self, label: &str) -> String {
        let response = self.post(&self.link(Role::Device), label).await;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        let cookie = response.headers()[header::SET_COOKIE].to_str().unwrap();
        for part in ["HttpOnly", "SameSite=Strict", "Path=/", "Max-Age=2592000"] {
            assert!(cookie.contains(part), "{part} in {cookie}");
        }
        assert!(!cookie.contains("Secure"), "{cookie}");
        cookie.split(';').next().unwrap().to_owned()
    }

    async fn session(&self, cookie: &str) -> Response {
        self.http
            .get(self.url("/web/session"))
            .header(header::COOKIE, cookie)
            .send()
            .await
            .unwrap()
    }

    async fn socket(&self, cookie: &str, origin: &str) -> Result<Socket, Error> {
        let mut request = format!("ws://{}/web/socket", self.addr)
            .into_client_request()
            .unwrap();
        let headers = request.headers_mut();
        headers.insert("cookie", cookie.parse().unwrap());
        headers.insert("origin", origin.parse().unwrap());
        let (stream, _) = connect_async(request).await?;
        let mut socket = Socket { stream, next: 0 };
        socket
            .send(json!({"type": "hello", "version": 1, "client": "web"}))
            .await;
        let hello = socket.receive().await.unwrap();
        assert_eq!(hello["type"], "hello");
        assert_eq!(hello["peer"]["role"], "device");
        Ok(socket)
    }

    async fn connect(&self, label: &str) -> Socket {
        let cookie = self.sign_in(label).await;
        self.socket(&cookie, &self.url("")).await.unwrap()
    }
}

struct Socket {
    stream: WebSocketStream<MaybeTlsStream<TcpStream>>,
    next: u64,
}

impl Socket {
    async fn send(&mut self, value: Value) {
        self.stream
            .send(Message::Text(value.to_string().into()))
            .await
            .unwrap();
    }

    async fn receive(&mut self) -> Option<Value> {
        loop {
            let message = tokio::time::timeout(WAIT, self.stream.next())
                .await
                .expect("timed out waiting for a message");
            match message {
                Some(Ok(Message::Text(text))) => return serde_json::from_str(&text).ok(),
                Some(Ok(Message::Close(_)) | Err(_)) | None => return None,
                Some(Ok(_)) => {}
            }
        }
    }

    async fn call(&mut self, command: Value) -> Result<Value, Value> {
        self.next += 1;
        self.send(json!({"type": "request", "id": self.next, "command": command}))
            .await;
        loop {
            let message = self.receive().await.expect("the socket closed");
            if message["type"] == "response" && message["id"] == self.next {
                return match message.get("error") {
                    Some(error) => Err(error.clone()),
                    None => Ok(message["result"].clone()),
                };
            }
        }
    }
}

fn status(result: Result<Socket, Error>) -> u16 {
    match result {
        Err(Error::Http(response)) => response.status().as_u16(),
        Err(other) => panic!("expected an HTTP error, got {other}"),
        Ok(_) => panic!("the socket opened"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_page_and_its_files_need_no_sign_in() {
    let oracle = start("").await;
    let page = oracle.http.get(oracle.url("/")).send().await.unwrap();
    assert_eq!(page.status(), StatusCode::OK);
    let policy = page.headers()["content-security-policy"].to_str().unwrap();
    assert!(policy.contains("default-src 'none'"), "{policy}");
    let etag = page.headers()[header::ETAG].clone();
    let html = page.text().await.unwrap();
    for file in ["web/app.js", "web/style.css", "web/logo.svg"] {
        assert!(html.contains(file), "{file} in {html}");
        let url = oracle.url(&format!("/{file}"));
        let response = oracle.http.get(url).send().await.unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{file}");
        assert_eq!(response.headers()["x-content-type-options"], "nosniff");
    }
    let cached = oracle
        .http
        .get(oracle.url("/"))
        .header(header::IF_NONE_MATCH, etag)
        .send()
        .await
        .unwrap();
    assert_eq!(cached.status(), StatusCode::NOT_MODIFIED);
    let missing = oracle.http.get(oracle.url("/web/oracle.yaml"));
    assert_eq!(
        missing.send().await.unwrap().status(),
        StatusCode::NOT_FOUND
    );
    let health = oracle
        .http
        .get(oracle.url("/healthz"))
        .send()
        .await
        .unwrap();
    assert_eq!(health.text().await.unwrap(), "ok");
    oracle.shutdown.cancel();

    let off = start("web:\n  enabled: false\n").await;
    for path in ["/", "/web/session", "/web/app.js"] {
        let response = off.http.get(off.url(path)).send().await.unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
    }
    off.shutdown.cancel();

    let access = "cloudflare_access:\n  team_domain: team.cloudflareaccess.com\n  audience: loom\n";
    let guarded = start(access).await;
    for path in ["/", "/web/session", "/web/app.js"] {
        let response = guarded.http.get(guarded.url(path)).send().await.unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{path}");
    }
    guarded.shutdown.cancel();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_browser_signs_in_with_a_pairing_link_and_out_again() {
    let oracle = start("").await;
    let link = oracle.link(Role::Device);
    assert_eq!(
        web_link(&oracle.config, &link),
        format!("{}#{}", oracle.url("/"), link.replace('#', "%23"))
    );
    for (link, label, expected) in [
        ("nonsense", "web", StatusCode::BAD_REQUEST),
        (link.as_str(), "bad label", StatusCode::BAD_REQUEST),
        (
            oracle.link(Role::Host).as_str(),
            "web",
            StatusCode::CONFLICT,
        ),
    ] {
        let response = oracle.post(link, label).await;
        assert_eq!(response.status(), expected, "{link} {label}");
        let error: Value = response.json().await.unwrap();
        assert!(error["message"].is_string(), "{error}");
    }
    let foreign = oracle
        .http
        .post(oracle.url("/web/session"))
        .header(header::ORIGIN, "https://evil.example")
        .json(&json!({"link": link, "label": "web"}))
        .send()
        .await
        .unwrap();
    assert_eq!(foreign.status(), StatusCode::FORBIDDEN);

    let response = oracle.post(&link, "web").await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert_eq!(
        oracle.post(&link, "again").await.status(),
        StatusCode::NOT_FOUND
    );

    let cookie = oracle.sign_in("desk").await;
    let who: Value = oracle.session(&cookie).await.json().await.unwrap();
    assert_eq!(who["label"], "desk");
    assert_eq!(
        oracle.session("a=b").await.status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        status(oracle.socket("a=b", &oracle.url("")).await),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        status(oracle.socket(&cookie, "https://evil.example").await),
        StatusCode::FORBIDDEN
    );

    let mut socket = oracle.socket(&cookie, &oracle.url("")).await.unwrap();
    let devices = socket.call(json!({"type": "list_devices"})).await.unwrap();
    let desk = devices["devices"]
        .as_array()
        .unwrap()
        .iter()
        .find(|device| device["label"] == "desk")
        .unwrap();
    assert_eq!(desk["browser"], true);
    assert_eq!(desk["connected"], true);
    assert!(oracle.oracle.device_keys().unwrap().is_empty());
    let audit = oracle.oracle.store().audit_log(10).unwrap();
    assert!(audit.iter().any(|row| row.action == "browser_signed_in"));

    let out = oracle
        .http
        .delete(oracle.url("/web/session"))
        .header(header::COOKIE, &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(out.status(), StatusCode::NO_CONTENT);
    assert_eq!(socket.receive().await, None);
    assert_eq!(
        oracle.session(&cookie).await.status(),
        StatusCode::UNAUTHORIZED
    );
    oracle.shutdown.cancel();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_browser_keeps_the_names_of_devices_and_expires() {
    let oracle = start("").await;
    let key = ClientIdentity::generate().unwrap();
    let endpoint = pair_oracle(&oracle.link(Role::Device), &key, "laptop", None)
        .await
        .unwrap();
    let (laptop, _events) = OracleClient::connect(&endpoint, &key, "test")
        .await
        .unwrap();
    let taken = oracle.post(&oracle.link(Role::Device), "laptop").await;
    assert_eq!(taken.status(), StatusCode::CONFLICT);

    let first = oracle.sign_in("web").await;
    let second = oracle.sign_in("web").await;
    assert_eq!(
        oracle.session(&first).await.status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(oracle.session(&second).await.status(), StatusCode::OK);
    assert_eq!(laptop.devices().await.unwrap().len(), 2);

    let month = 30 * 24 * 3600;
    oracle.oracle.check_lifecycle(now_unix() + month - 60);
    assert_eq!(oracle.session(&second).await.status(), StatusCode::OK);
    oracle.oracle.check_lifecycle(now_unix() + month + 1);
    assert_eq!(
        oracle.session(&second).await.status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(laptop.devices().await.unwrap().len(), 1);
    oracle.shutdown.cancel();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_browser_edits_oracle_yaml_and_restarts_the_oracle() {
    let oracle = start("").await;
    let mut socket = oracle.connect("web").await;
    let file = socket
        .call(json!({"type": "get_oracle_config"}))
        .await
        .unwrap();
    let text = file["text"].as_str().unwrap().to_owned();
    assert!(text.contains("# local"), "{text}");
    assert_eq!(file["writable"], true);
    assert_eq!(file["restart_needed"], false);
    let base = file["revision"].clone();

    let data = oracle.dir.path().join("other").display().to_string();
    for (extra, field) in [
        ("listne: 1\n".to_owned(), "listne"),
        ("codespaces:\n  idle_stop: soon\n".to_owned(), "idle_stop"),
        (format!("data_dir: {data}\n"), "data_dir"),
        ("master_key: /other.key\n".to_owned(), "master_key"),
        (
            "tls:\n  cert: /missing.pem\n  key: /missing.key\n".to_owned(),
            "tls",
        ),
        ("metrics_listen: 192.0.2.1:9\n".to_owned(), "metrics_listen"),
    ] {
        let command =
            json!({"type": "set_oracle_config", "text": format!("{text}{extra}"), "base": base});
        let error = socket.call(command).await.unwrap_err();
        assert_eq!(error["code"], "bad_request", "{error}");
        assert!(
            error["message"].as_str().unwrap().contains(field),
            "{field} in {error}"
        );
    }
    let path = oracle.dir.path().join("oracle.yaml");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text);

    let new = format!("{text}codespaces:\n  idle_stop: 2h\n");
    let command = json!({"type": "set_oracle_config", "text": new, "base": base});
    let saved = socket.call(command.clone()).await.unwrap();
    assert_eq!(saved["restart_needed"], true);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), new);
    let error = socket.call(command).await.unwrap_err();
    assert_eq!(error["code"], "conflict");

    std::fs::write(&path, "listen: nope\n").unwrap();
    let file = socket
        .call(json!({"type": "get_oracle_config"}))
        .await
        .unwrap();
    assert!(file["error"].as_str().unwrap().contains("listen"), "{file}");
    let error = socket
        .call(json!({"type": "restart_oracle"}))
        .await
        .unwrap_err();
    assert_eq!(error["code"], "bad_request");
    assert!(!oracle.oracle.restart_requested());

    std::fs::write(&path, new).unwrap();
    socket
        .call(json!({"type": "restart_oracle"}))
        .await
        .unwrap();
    assert!(oracle.oracle.restart_requested());
    tokio::time::timeout(WAIT, oracle.shutdown.cancelled())
        .await
        .expect("the oracle did not stop to restart");
}

fn archive_codespace(oracle: &TestOracle, id: &str, sessions: &[&str]) -> std::path::PathBuf {
    let store = oracle.oracle.store();
    let host = match store.host_by_name("box").unwrap() {
        Some(host) => host.peer.id,
        None => {
            store
                .add_peer(Role::Host, "box", &[9; 32], None)
                .unwrap()
                .0
                .id
        }
    };
    let environment = store
        .set_environment("acme", host, &Environment::default())
        .unwrap();
    let dir = oracle
        .config
        .data_dir(&dirs_in(oracle.dir.path()))
        .join("archive")
        .join(id);
    std::fs::create_dir_all(&dir).unwrap();
    let conn = rusqlite::Connection::open(dir.join("0a.sqlite")).unwrap();
    conn.execute_batch(
        "CREATE TABLE sessions (id TEXT PRIMARY KEY, created_at INTEGER, updated_at INTEGER, state TEXT);
         CREATE TABLE events (session_id TEXT, seq INTEGER, event BLOB);
         INSERT INTO sessions VALUES ('empty', 1, 1, '{}');",
    )
    .unwrap();
    for (index, session) in sessions.iter().enumerate() {
        let state = json!({
            "title": format!("Title of {session}"),
            "model": "openai/gpt-5",
            "history": [{"role": "user", "content": [{"type": "text", "text": "x".repeat(20_000)}]}],
        });
        conn.execute(
            "INSERT INTO sessions VALUES (?1, 1, ?2, ?3)",
            rusqlite::params![session, index as i64, state.to_string()],
        )
        .unwrap();
        conn.execute("INSERT INTO events VALUES (?1, 0, x'00')", [session])
            .unwrap();
    }
    drop(conn);
    let mut row = CodespaceRow {
        id: id.into(),
        name: format!("name-{id}"),
        environment: environment.id,
        environment_name: environment.name.clone(),
        host,
        host_name: "box".into(),
        preset: None,
        preset_name: None,
        peer: None,
        state: CodespaceState::Provisioning,
        cpus: 2,
        memory_mib: 4096,
        instance: format!("loom-{id}"),
        client_version: None,
        agent: None,
        step: None,
        error: None,
        first_message: None,
        created_at: 1,
        updated_at: now_unix(),
        stopped_at: None,
        active: None,
        active_at: None,
        metrics: None,
        archive: None,
    };
    store.insert_codespace(&row, &[]).unwrap();
    row.state = CodespaceState::Closed;
    row.archive = Some(ArchiveRow {
        size: 1_000_000,
        saved_at: Some(now_unix()),
        error: None,
    });
    store.save_codespace(&row).unwrap();
    let summaries: Vec<SessionSummary> = sessions
        .iter()
        .map(|session| SessionSummary {
            id: (*session).to_owned(),
            title: None,
            state: "idle".into(),
            archived: false,
            model: None,
            created_at: 1,
            updated_at: 1,
        })
        .collect();
    store.put_sessions(id, &summaries, &[], true).unwrap();
    dir
}

#[tokio::test(flavor = "multi_thread")]
async fn a_browser_deletes_stored_sessions() {
    let oracle = start("").await;
    let kept = archive_codespace(&oracle, "c1", &["s1", "s2"]);
    let gone = archive_codespace(&oracle, "c2", &["s3", "s4"]);
    oracle
        .oracle
        .store()
        .mark_session_resumed("c1", "s1", "c3")
        .unwrap();
    let mut socket = oracle.connect("web").await;
    let list = json!({"type": "list_session_archives"});
    let archives = socket.call(list.clone()).await.unwrap()["archives"].take();
    assert_eq!(archives.as_array().unwrap().len(), 2, "{archives}");
    let first = archives
        .as_array()
        .unwrap()
        .iter()
        .find(|archive| archive["codespace"] == "c1")
        .unwrap();
    assert_eq!(first["environment"], "acme");
    assert_eq!(first["name"], "name-c1");
    assert_eq!(first["sessions"][0]["id"], "s2");
    assert_eq!(first["sessions"][0]["title"], "Title of s2");
    assert_eq!(first["sessions"][1]["resumed"], true);
    assert_eq!(first["sessions"].as_array().unwrap().len(), 2);

    let delete = |codespace: &str, session: Option<&str>| json!({"type": "delete_session_archive", "codespace": codespace, "session": session});
    for (codespace, session) in [("c1", Some("s9")), ("c9", None), ("c9", Some("s1"))] {
        let error = socket.call(delete(codespace, session)).await.unwrap_err();
        assert_eq!(error["code"], "not_found", "{codespace} {session:?}");
    }

    let before = kept.join("0a.sqlite").metadata().unwrap().len();
    socket.call(delete("c1", Some("s1"))).await.unwrap();
    let archives = socket.call(list.clone()).await.unwrap()["archives"].take();
    let first = archives
        .as_array()
        .unwrap()
        .iter()
        .find(|archive| archive["codespace"] == "c1")
        .unwrap();
    let after = kept.join("0a.sqlite").metadata().unwrap().len();
    assert!(after < before, "{after} < {before}");
    assert_eq!(first["size"], after);
    assert_eq!(first["sessions"].as_array().unwrap().len(), 1);
    let summaries = oracle.oracle.store().sessions(Some("c1")).unwrap();
    assert_eq!(summaries.len(), 1);

    socket.call(delete("c1", Some("s2"))).await.unwrap();
    assert!(!kept.exists());
    socket.call(delete("c2", None)).await.unwrap();
    assert!(!gone.exists());
    let archives = socket.call(list).await.unwrap()["archives"].take();
    assert_eq!(archives, json!([]));
    assert!(oracle.oracle.store().sessions(None).unwrap().is_empty());
    let row = oracle.oracle.store().codespace("c2").unwrap().unwrap();
    assert_eq!(row.state, CodespaceState::Closed);
    assert_eq!(row.archive, None);
    let actions: Vec<String> = oracle
        .oracle
        .store()
        .audit_log(10)
        .unwrap()
        .into_iter()
        .map(|row| row.action)
        .collect();
    for action in ["archived_session_deleted", "session_archive_deleted"] {
        assert!(actions.iter().any(|a| a == action), "{actions:?}");
    }
    oracle.shutdown.cancel();
}
