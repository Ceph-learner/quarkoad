//! Error types for the loopback decryption streaming proxy.

use std::net::IpAddr;

use quark_client::QuarkClientError;
use thiserror::Error;
use vault_crypt::VaultCryptError;

/// Errors returned by `stream-proxy`.
#[derive(Debug, Error)]
pub enum StreamProxyError {
    #[error("proxy bind address must be loopback 127.0.0.1, got {0}")]
    NonLoopbackBind(IpAddr),
    #[error("vault is locked")]
    VaultLocked,
    #[error("invalid or missing stream token")]
    UnauthorizedToken,
    #[error("invalid file identifier")]
    InvalidFid,
    #[error("requested range is not satisfiable for total size {total}")]
    InvalidRange { total: u64 },
    #[error("invalid or corrupt encrypted file header")]
    InvalidHeader,
    #[error("upstream CDN returned HTTP {0}")]
    UpstreamHttp(u16),
    #[error("stream request cancelled")]
    Cancelled,
    #[error("crypt error: {0}")]
    Crypt(#[from] VaultCryptError),
    #[error("quark client error: {0}")]
    Quark(#[from] QuarkClientError),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}
