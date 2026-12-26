use std::collections::HashMap;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use axum::extract::rejection::JsonRejection;
use axum::extract::ws::{Message, Utf8Bytes, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, DefaultBodyLimit, Path, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{Next, from_fn_with_state};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use bytes::Bytes;
use futures::{SinkExt, StreamExt};
use loom_oracle_proto::{ErrorCode, OracleError};
use loom_relay::PeerAddr;
use loom_transport::memory_pair;
use serde::Deserialize;
use serde_json::json;

use crate::oracle::Oracle;
use crate::store::PeerRow;

const MAX_BODY: usize = 16 * 1024;
const MAX_MESSAGE: usize = 4 * 1024 * 1024;
const HEARTBEAT: Duration = Duration::from_secs(30);
const IDLE: Duration = Duration::from_secs(90);
const INDEX: &str = "index.html";
const CONTENT_SECURITY_POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

const HTML: &str = "text/html; charset=utf-8";
const CSS: &str = "text/css; charset=utf-8";
const JS: &str = "text/javascript; charset=utf-8";
const SVG: &str = "image/svg+xml";
const TEXT: &str = "text/plain; charset=utf-8";

struct Asset {
    kind: &'static str,
    body: &'static str,
    etag: String,
}

macro_rules! assets {
    ($($name:literal $kind:ident,)*) => {
        [$(($name, $kind, include_str!(concat!("../web/", $name))),)*]
    };
}

static ASSETS: LazyLock<HashMap<&'static str, Asset>> = LazyLock::new(|| {
    assets![
        "index.html" HTML,
        "style.css" CSS,
        "logo.svg" SVG,
        "app.js" JS,
        "client.js" JS,
        "ui.js" JS,
        "icons.js" JS,
        "lucide-license.txt" TEXT,
        "sessions.js" JS,
        "notes.js" JS,
        "models.js" JS,
        "server.js" JS,
        "devices.js" JS,
        "hosts.js" JS,
        "environments.js" JS,
        "git.js" JS,
        "secrets.js" JS,
        "presets.js" JS,
        "audit.js" JS,
        "usage.js" JS,
    ]
    .into_iter()
    .map(|(name, kind, body)| {
        let etag = format!("\"{}\"", blake3::hash(body.as_bytes()).to_hex());
        (name, Asset { kind, body, etag })
    })
    .collect()
});

pub fn router(oracle: Arc<Oracle>) -> Router {
    Router::new()
        .route(
            "/",
            get(|headers: HeaderMap| async move { asset(INDEX, &headers) }),
        )
        .route(
            "/web/{name}",
            get(|Path(name): Path<String>, headers: HeaderMap| async move { asset(&name, &headers) }),
        )
        .route("/web/session", get(session).post(sign_in).delete(sign_out))
        .route("/web/socket", get(socket))
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .layer(from_fn_with_state(oracle.clone(), guard))
        .with_state(oracle)
}

async fn guard(
    State(oracle): State<Arc<Oracle>>,
    ConnectInfo(PeerAddr(addr)): ConnectInfo<PeerAddr>,
    request: Request,
    next: Next,
) -> Response {
    let headers = request.headers().clone();
    let mut response = match oracle.relay().check_access(&headers, addr).await {
        Err(message) => (StatusCode::FORBIDDEN, message).into_response(),
        Ok(()) if !same_origin(&oracle, &headers) => (
            StatusCode::FORBIDDEN,
            "the request comes from a different site",
        )
            .into_response(),
        Ok(()) => next.run(request).await,
    };
    let headers = response.headers_mut();
    for (name, value) in [
        (header::CONTENT_SECURITY_POLICY, CONTENT_SECURITY_POLICY),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    headers
        .entry(header::CACHE_CONTROL)
        .or_insert(HeaderValue::from_static("no-store"));
    response
}

fn text(headers: &HeaderMap, name: header::HeaderName) -> Option<&str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

fn authority(url: &str) -> Option<&str> {
    let (_, rest) = url.split_once("://")?;
    rest.split('/').next()
}

fn same_origin(oracle: &Oracle, headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get(header::ORIGIN) else {
        return true;
    };
    let Some(origin) = origin.to_str().ok().and_then(authority) else {
        return false;
    };
    text(headers, header::HOST).is_some_and(|host| host.eq_ignore_ascii_case(origin))
        || authority(oracle.url()).is_some_and(|host| host.eq_ignore_ascii_case(origin))
}

fn asset(name: &str, headers: &HeaderMap) -> Response {
    let Some(asset) = ASSETS.get(name) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let caching = [
        (header::CACHE_CONTROL, "no-cache"),
        (header::ETAG, asset.etag.as_str()),
    ];
    if text(headers, header::IF_NONE_MATCH).is_some_and(|tags| tags.contains(&asset.etag)) {
        return (StatusCode::NOT_MODIFIED, caching).into_response();
    }
    (caching, [(header::CONTENT_TYPE, asset.kind)], asset.body).into_response()
}

fn failure(error: OracleError) -> Response {
    let status = match error.code {
        ErrorCode::BadRequest | ErrorCode::UnknownCommand => StatusCode::BAD_REQUEST,
        ErrorCode::NotFound => StatusCode::NOT_FOUND,
        ErrorCode::Forbidden => StatusCode::FORBIDDEN,
        ErrorCode::Conflict => StatusCode::CONFLICT,
        ErrorCode::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        ErrorCode::Internal | ErrorCode::Unknown => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (status, Json(error)).into_response()
}

fn signed_out() -> Response {
    let error = OracleError::new(ErrorCode::Forbidden, "sign in first");
    (StatusCode::UNAUTHORIZED, Json(error)).into_response()
}

fn cookie_name(oracle: &Oracle) -> String {
    let host = oracle.identity().host_id().to_string();
    format!("loom_oracle_{}", &host[..8])
}

fn cookie(oracle: &Oracle, headers: &HeaderMap, value: &str, max_age: u64) -> String {
    let secure = match text(headers, header::ORIGIN) {
        Some(origin) => origin.starts_with("https://"),
        None => oracle.url().starts_with("wss://"),
    };
    format!(
        "{}={value}; Path=/; Max-Age={max_age}; HttpOnly; SameSite=Strict{}",
        cookie_name(oracle),
        if secure { "; Secure" } else { "" }
    )
}

fn signed_in(oracle: &Oracle, headers: &HeaderMap) -> Result<Option<PeerRow>, OracleError> {
    let name = cookie_name(oracle);
    let token = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find_map(|(key, value)| (key == name).then_some(value));
    match token {
        Some(token) => oracle.browser(token),
        None => Ok(None),
    }
}

async fn session(State(oracle): State<Arc<Oracle>>, headers: HeaderMap) -> Response {
    match signed_in(&oracle, &headers) {
        Ok(Some(row)) => Json(json!({"id": row.id, "label": row.label})).into_response(),
        Ok(None) => signed_out(),
        Err(err) => failure(err),
    }
}

#[derive(Deserialize)]
struct SignIn {
    link: String,
    label: String,
}

async fn sign_in(
    State(oracle): State<Arc<Oracle>>,
    headers: HeaderMap,
    body: Result<Json<SignIn>, JsonRejection>,
) -> Response {
    let Json(body) = match body {
        Ok(body) => body,
        Err(err) => return failure(OracleError::new(ErrorCode::BadRequest, err.body_text())),
    };
    match oracle.sign_in_browser(&body.link, &body.label) {
        Ok(token) => {
            let max_age = oracle.web().session.as_duration().as_secs();
            let cookie = cookie(&oracle, &headers, &token, max_age);
            (StatusCode::NO_CONTENT, [(header::SET_COOKIE, cookie)]).into_response()
        }
        Err(err) => failure(err),
    }
}

async fn sign_out(State(oracle): State<Arc<Oracle>>, headers: HeaderMap) -> Response {
    let result = signed_in(&oracle, &headers)
        .and_then(|row| row.map_or(Ok(()), |row| oracle.sign_out_browser(&row)));
    match result {
        Ok(()) => {
            let cookie = cookie(&oracle, &headers, "", 0);
            (StatusCode::NO_CONTENT, [(header::SET_COOKIE, cookie)]).into_response()
        }
        Err(err) => failure(err),
    }
}

async fn socket(
    State(oracle): State<Arc<Oracle>>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    match signed_in(&oracle, &headers) {
        Ok(Some(row)) => ws
            .max_message_size(MAX_MESSAGE)
            .max_frame_size(MAX_MESSAGE)
            .on_upgrade(move |socket| bridge(oracle, row, socket)),
        Ok(None) => signed_out(),
        Err(err) => failure(err),
    }
}

async fn bridge(oracle: Arc<Oracle>, row: PeerRow, socket: WebSocket) {
    let (session, stream) = memory_pair();
    let serving = tokio::spawn(oracle.serve_peer(row, session));
    let (mut sink, mut source) = socket.split();
    let (mut to_session, mut from_session, _) = stream.split();
    let incoming = async {
        while let Ok(Some(Ok(message))) = tokio::time::timeout(IDLE, source.next()).await {
            let bytes = match message {
                Message::Text(text) => Bytes::from(text),
                Message::Binary(bytes) => bytes,
                Message::Close(_) => break,
                Message::Ping(_) | Message::Pong(_) => continue,
            };
            if to_session.send(bytes).await.is_err() {
                break;
            }
        }
    };
    let outgoing = async {
        let mut heartbeat = tokio::time::interval(HEARTBEAT);
        loop {
            let message = tokio::select! {
                frame = from_session.recv() => match frame {
                    Ok(Some(frame)) => match Utf8Bytes::try_from(frame) {
                        Ok(text) => Message::Text(text),
                        Err(_) => break,
                    },
                    _ => break,
                },
                _ = heartbeat.tick() => Message::Ping(Bytes::new()),
            };
            if sink.send(message).await.is_err() {
                return;
            }
        }
        let _ = sink.send(Message::Close(None)).await;
    };
    tokio::select! {
        _ = incoming => {}
        _ = outgoing => {}
    }
    drop((to_session, from_session));
    let _ = serving.await;
}
