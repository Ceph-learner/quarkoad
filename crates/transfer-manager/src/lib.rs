//! Streaming encrypted multipart upload queue and resumable transfer manager.
//!
//! Full upload orchestration lands in milestone M3.

use thiserror::Error;

/// Errors returned by `transfer-manager`.
#[derive(Debug, Error)]
pub enum TransferError {
    #[error("not implemented yet: {0}")]
    NotImplemented(&'static str),
}

/// Lifecycle state of an upload or download task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferState {
    Queued,
    Running,
    Paused,
    Completed,
    Failed,
}

impl TransferState {
    /// Returns whether the task has reached a terminal state.
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed)
    }
}

/// Estimates the encrypted ciphertext byte size for a plaintext file length.
pub fn estimate_encrypted_bytes(plaintext_bytes: u64) -> u64 {
    vault_crypt::ciphertext_size(plaintext_bytes)
}

/// Coordinates encrypted uploads using Quark Drive HTTP and local SQLite state (M0 stub).
pub struct TransferCoordinator {
    client: quark_client::QuarkClient,
    db: vault_store::VaultDatabase,
}

impl TransferCoordinator {
    pub fn new(client: quark_client::QuarkClient, db: vault_store::VaultDatabase) -> Self {
        tracing::debug!("transfer coordinator initialized");
        Self { client, db }
    }

    pub fn client(&self) -> &quark_client::QuarkClient {
        &self.client
    }

    pub fn db(&self) -> &vault_store::VaultDatabase {
        &self.db
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_states_are_identified() {
        assert!(!TransferState::Queued.is_terminal());
        assert!(!TransferState::Running.is_terminal());
        assert!(!TransferState::Paused.is_terminal());
        assert!(TransferState::Completed.is_terminal());
        assert!(TransferState::Failed.is_terminal());
    }

    #[test]
    fn coordinator_stub_wires_dependencies_cleanly() {
        let client = quark_client::QuarkClient::new().expect("client");
        let db = vault_store::VaultDatabase::open_in_memory().expect("db");
        let coordinator = TransferCoordinator::new(client, db);
        assert_eq!(estimate_encrypted_bytes(0), 32);
        let _ = coordinator.client();
        assert!(coordinator
            .db()
            .has_schema_meta_table()
            .expect("schema check"));
    }
}
