//! Error types for the dynamic LGPL `libmpv` player engine.

use thiserror::Error;

/// Errors returned by `player-engine`.
#[derive(Debug, Error)]
pub enum PlayerEngineError {
    #[error("libmpv dynamic library not loaded")]
    LibraryNotLoaded,
    #[error("LGPL libmpv-2.dll not found in search paths")]
    LibraryNotFound,
    #[error("dynamic loading error: {0}")]
    Load(#[from] libloading::Error),
    #[error("libmpv error during {op} (code {code}): {message}")]
    MpvError {
        op: &'static str,
        code: i32,
        message: String,
    },
    #[error("invalid UTF-8 or interior NUL byte in mpv argument")]
    InvalidString,
    #[error("window host error: {0}")]
    WindowError(String),
    #[error("no external player executable found (PotPlayer / MPV / VLC)")]
    ExternalPlayerNotFound,
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}
