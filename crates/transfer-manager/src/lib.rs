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
}
