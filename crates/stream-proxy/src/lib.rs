//! Loopback-only decrypting HTTP Range proxy with L1 memory and L2 ciphertext-only disk cache.
//!
//! Full streaming proxy lands in milestone M4.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use thiserror::Error;

/// Default L1 in-memory cache budget (64 MiB).
pub const DEFAULT_L1_CACHE_BYTES: usize = 64 * 1024 * 1024;

/// Default L2 ciphertext-only disk cache budget (512 MiB).
pub const DEFAULT_L2_CACHE_BYTES: u64 = 512 * 1024 * 1024;

/// Errors returned by `stream-proxy`.
#[derive(Debug, Error)]
pub enum StreamProxyError {
    #[error("proxy bind address must be loopback 127.0.0.1, got {0}")]
    NonLoopbackBind(IpAddr),
}

/// Configuration for the loopback decryption gateway.
#[derive(Debug, Clone)]
pub struct StreamProxyConfig {
    pub bind_addr: SocketAddr,
    pub l1_cache_bytes: usize,
    pub l2_cache_bytes: u64,
}

impl Default for StreamProxyConfig {
    fn default() -> Self {
        Self {
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            l1_cache_bytes: DEFAULT_L1_CACHE_BYTES,
            l2_cache_bytes: DEFAULT_L2_CACHE_BYTES,
        }
    }
}

impl StreamProxyConfig {
    /// Validates that the proxy only ever binds to `127.0.0.1`.
    pub fn validate(&self) -> Result<(), StreamProxyError> {
        if self.bind_addr.ip() != IpAddr::V4(Ipv4Addr::LOCALHOST) {
            return Err(StreamProxyError::NonLoopbackBind(self.bind_addr.ip()));
        }
        Ok(())
    }
}

/// Returns the decryption plaintext chunk size used by the streaming gateway.
pub fn chunk_bytes() -> usize {
    vault_crypt::CHUNK_DATA_SIZE
}

/// Builds a minimal stub router for the loopback gateway (M0 placeholder).
pub fn build_stub_router() -> axum::Router {
    axum::Router::new()
}

/// Loopback decrypting HTTP Range proxy handle (M0 configuration stub).
pub struct StreamProxy {
    config: StreamProxyConfig,
    client: quark_client::QuarkClient,
}

impl StreamProxy {
    /// Creates a new proxy handle after enforcing loopback-only binding.
    pub fn new(
        config: StreamProxyConfig,
        client: quark_client::QuarkClient,
    ) -> Result<Self, StreamProxyError> {
        config.validate()?;
        tracing::debug!(bind = %config.bind_addr, "stream proxy configured");
        Ok(Self { config, client })
    }

    pub fn config(&self) -> &StreamProxyConfig {
        &self.config
    }

    pub fn client(&self) -> &quark_client::QuarkClient {
        &self.client
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_enforces_loopback_bind() {
        let ok = StreamProxyConfig::default();
        assert!(ok.validate().is_ok());

        let bad = StreamProxyConfig {
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 8080),
            ..Default::default()
        };
        assert!(bad.validate().is_err());
    }

    #[test]
    fn proxy_stub_wires_dependencies_cleanly() {
        let client = quark_client::QuarkClient::new().expect("client");
        let proxy = StreamProxy::new(StreamProxyConfig::default(), client).expect("proxy");
        assert_eq!(chunk_bytes(), 65_536);
        assert!(proxy.config().validate().is_ok());
        let _ = proxy.client();
        let _router = build_stub_router();
    }
}
