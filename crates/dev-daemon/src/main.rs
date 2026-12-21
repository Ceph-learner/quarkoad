//! Lightweight loopback development daemon for browser-based UI iteration on Linux.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use axum::{routing::get, Json, Router};
use serde::Serialize;
use tracing::info;

#[derive(Debug, Serialize)]
struct HealthResponse {
    service: &'static str,
    version: &'static str,
    status: &'static str,
}

fn build_router() -> Router {
    Router::new().route(
        "/health",
        get(|| async {
            Json(HealthResponse {
                service: "quarkoad-dev-daemon",
                version: env!("CARGO_PKG_VERSION"),
                status: "ok",
            })
        }),
    )
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    let port: u16 = std::env::var("QUARKOAD_DEV_PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(19_876);
    let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port);
    let listener = tokio::net::TcpListener::bind(addr).await?;
    info!(bind = %listener.local_addr()?, "dev-daemon listening on loopback");
    axum::serve(listener, build_router()).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn router_builds_cleanly() {
        let _app = build_router();
    }
}
