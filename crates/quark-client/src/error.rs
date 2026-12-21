use thiserror::Error;

/// Errors returned by `quark-client`.
#[derive(Debug, Error)]
pub enum QuarkClientError {
    #[error("HTTP client error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("Quark API error ({code}): {message}")]
    Api { code: i64, message: String },
    #[error("QR code expired")]
    QrExpired,
    #[error("authentication required or cookie expired")]
    Unauthorized,
    #[error("invalid response payload: {0}")]
    InvalidResponse(String),
    #[error("QR SVG render error: {0}")]
    QrRender(String),
    #[error("vault crypt error: {0}")]
    Crypt(#[from] vault_crypt::VaultCryptError),
}
