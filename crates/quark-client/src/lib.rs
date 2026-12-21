//! Quark Drive HTTP client, QR login, and cookie management.
//!
//! Full API implementation lands in milestone M2.

use reqwest::Client;
use thiserror::Error;

/// Errors returned by `quark-client`.
#[derive(Debug, Error)]
pub enum QuarkClientError {
    #[error("HTTP client error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("not implemented yet: {0}")]
    NotImplemented(&'static str),
}

/// Redacts sensitive values (cookies, `__pus`, `__puus`, tokens, passwords) before logging.
pub fn redact_secret(value: &str) -> String {
    if value.is_empty() {
        return String::new();
    }
    let char_count = value.chars().count();
    if char_count <= 4 {
        return "***".to_owned();
    }
    let prefix: String = value.chars().take(2).collect();
    let suffix: String = value
        .chars()
        .rev()
        .take(2)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("{prefix}***{suffix} (len={char_count})")
}

/// HTTP client wrapper configured with `rustls` (`ring` backend) and cookie support.
#[derive(Debug, Clone)]
pub struct QuarkClient {
    http: Client,
}

impl QuarkClient {
    /// Builds a new client with cookies enabled and TLS powered by `rustls`.
    pub fn new() -> Result<Self, QuarkClientError> {
        let http = Client::builder()
            .cookie_store(true)
            .user_agent("Quarkoad/0.1.0")
            .build()?;
        Ok(Self { http })
    }

    /// Returns a reference to the underlying `reqwest::Client`.
    pub fn http(&self) -> &Client {
        &self.http
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redact_secret_never_exposes_token_verbatim() {
        let raw = "__puus=abcdef1234567890secret";
        let masked = redact_secret(raw);
        assert!(!masked.contains("abcdef1234567890"));
        assert!(!masked.contains("secret"));
        assert!(masked.contains("***"));
        assert_eq!(redact_secret(""), "");
        assert_eq!(redact_secret("abcd"), "***");
    }

    #[test]
    fn rustls_client_builds_cleanly() {
        let client = QuarkClient::new().expect("reqwest rustls client should build");
        let _ = client.http();
    }
}
