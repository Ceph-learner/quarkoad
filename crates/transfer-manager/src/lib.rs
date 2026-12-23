//! Streaming encrypted multipart upload queue and resumable transfer manager.

pub mod error;
pub mod manager;
pub mod protocol;
pub mod sha1_ctx;
pub mod slicer;

pub use error::TransferError;
pub use manager::{ProgressCallback, TransferManager, TransferTaskView, VerifyMode};
pub use protocol::{
    build_complete_auth_meta, build_complete_multipart_xml, build_put_auth_meta,
    content_md5_base64, format_oss_date, RetryPolicy,
};
pub use sha1_ctx::{Sha1CtxTracker, Sha1Snapshot};
pub use slicer::{
    compute_encrypted_hashes, compute_encrypted_hashes_and_part_ctxs, read_ciphertext_window,
    EncryptedFileHashes,
};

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
        assert_eq!(estimate_encrypted_bytes(0), 32);
    }
}
