//! Quark Drive HTTP client, dual-channel QR/WebView login support, and directory browsing.

pub mod client;
pub mod error;
pub mod models;
pub mod session;

pub use client::{CookieUpdateHook, QuarkClient, QuarkEndpoints, OSS_USER_AGENT};
pub use error::QuarkClientError;
pub use models::{
    AccountInfo, DecryptedEntry, DownloadLink, FileListPage, MemberInfo, OssPartResult,
    QrLoginSession, QrPollStatus, RemoteItem, UploadHashResponse, UploadPreResponse,
};
pub use session::{redact_secret, CookieMap};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rustls_client_builds_cleanly() {
        let client = QuarkClient::new().expect("reqwest rustls client should build");
        let _ = client.http();
        assert!(!client.is_logged_in());
    }
}
