mod oracle;
mod seal;
mod session;
pub mod store;
mod web;

use std::io;
use std::sync::Arc;

use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

pub use oracle::{
    CREDENTIALS_ENV, NewCodespaceArgs, Oracle, RelayHosts, STORE_FILE, master_key_path,
    normalize_url, open_store, pairing_link, pairing_ttl, parse_preset, provider_path,
    select_credential, validate_image, web_link,
};
pub use seal::{MasterKey, SealError, Sealer};
pub use store::{Store, StoreError};

pub fn metrics_router(oracle: Arc<Oracle>) -> axum::Router {
    axum::Router::new().route(
        "/metrics",
        axum::routing::get(move || {
            let oracle = oracle.clone();
            async move {
                tokio::task::spawn_blocking(move || oracle.metrics_text())
                    .await
                    .unwrap_or_default()
            }
        }),
    )
}

fn app(oracle: &Arc<Oracle>) -> axum::Router {
    let app = oracle.relay().router();
    if oracle.web().enabled {
        app.merge(web::router(oracle.clone()))
    } else {
        app
    }
}

pub async fn serve(
    oracle: Arc<Oracle>,
    listener: TcpListener,
    shutdown: CancellationToken,
) -> io::Result<()> {
    oracle.start(shutdown.clone());
    loom_relay::serve_app(oracle.relay().clone(), app(&oracle), listener, shutdown).await
}

pub async fn serve_tls(
    oracle: Arc<Oracle>,
    listener: loom_relay::TlsListener,
    shutdown: CancellationToken,
) -> io::Result<()> {
    oracle.start(shutdown.clone());
    loom_relay::serve_app(oracle.relay().clone(), app(&oracle), listener, shutdown).await
}
