//! Dynamic LGPL `libmpv-2.dll` loader and playback engine bindings.
//!
//! Full C FFI bindings and Win32 HWND composition land in milestone M5.

use thiserror::Error;

/// Canonical DLL filename loaded dynamically at runtime on Windows.
pub const LIBMPV_DLL_NAME: &str = "libmpv-2.dll";

/// Errors returned by `player-engine`.
#[derive(Debug, Error)]
pub enum PlayerEngineError {
    #[error("libmpv dynamic library not loaded")]
    LibraryNotLoaded,
    #[error("dynamic loading error: {0}")]
    Load(#[from] libloading::Error),
}

/// Availability status of the optional external LGPL `libmpv-2.dll` runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlayerBackendStatus {
    /// Dynamic runtime not initialized yet (milestone M0 stub).
    NotInitialized,
    /// `libmpv-2.dll` could not be found in the search paths.
    MissingLibrary,
    /// `libmpv-2.dll` loaded successfully from the given path.
    Ready { library_path: String },
}

impl PlayerBackendStatus {
    /// Returns a concise human-readable status label.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::NotInitialized => "not_initialized",
            Self::MissingLibrary => "missing_library",
            Self::Ready { .. } => "ready",
        }
    }
}

/// Returns the initial backend status without loading `libmpv-2.dll` (M0 stub).
pub fn probe_default_status() -> PlayerBackendStatus {
    tracing::debug!(dll = LIBMPV_DLL_NAME, "player backend probe (M0 stub)");
    PlayerBackendStatus::NotInitialized
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backend_status_labels_are_stable() {
        assert_eq!(probe_default_status().as_str(), "not_initialized");
        assert_eq!(
            PlayerBackendStatus::MissingLibrary.as_str(),
            "missing_library"
        );
        assert_eq!(
            PlayerBackendStatus::Ready {
                library_path: LIBMPV_DLL_NAME.to_owned()
            }
            .as_str(),
            "ready"
        );
    }
}
