use thiserror::Error;

/// Errors returned by `transfer-manager`.
#[derive(Debug, Error)]
pub enum TransferError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("encryption error: {0}")]
    Crypt(#[from] vault_crypt::VaultCryptError),
    #[error("Quark API error: {0}")]
    Quark(#[from] quark_client::QuarkClientError),
    #[error("store error: {0}")]
    Store(#[from] vault_store::VaultStoreError),
    #[error("task paused by user")]
    Paused,
    #[error("task cancelled by user")]
    Cancelled,
    #[error("invalid transfer task: {0}")]
    InvalidTask(String),
    #[error("post-upload verification failed: {0}")]
    VerificationFailed(String),
}
