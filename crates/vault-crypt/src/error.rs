use thiserror::Error;

/// Errors returned by `vault-crypt`.
#[derive(Debug, Error)]
pub enum VaultCryptError {
    #[error("encryption password must not be empty")]
    EmptyPassword,
    #[error("invalid scrypt parameters: {0}")]
    InvalidScryptParams(&'static str),
    #[error("invalid file header magic")]
    InvalidHeaderMagic,
    #[error("invalid header length: expected {expected}, got {actual}")]
    InvalidHeaderLength { expected: usize, actual: usize },
    #[error("invalid ciphertext file size: {0} bytes")]
    InvalidCiphertextSize(u64),
    #[error("invalid chunk size: {0} bytes")]
    InvalidChunkSize(usize),
    #[error("chunk authentication failed (wrong password, wrong salt, or corrupted data)")]
    AuthenticationFailed,
    #[error("invalid encrypted filename encoding: {0}")]
    InvalidFilenameEncoding(String),
    #[error("invalid encrypted filename length after decode: {0} bytes")]
    InvalidFilenameLength(usize),
    #[error("invalid PKCS#7 padding")]
    InvalidPadding,
    #[error("decrypted filename is not valid UTF-8")]
    InvalidUtf8,
    #[error("invalid path segment: {0}")]
    InvalidPathSegment(String),
    #[error("invalid seek offset")]
    SeekOutOfBounds,
    #[error("obscure/reveal error: {0}")]
    ObscureFailed(String),
    #[error("invalid recovery config field: {0}")]
    InvalidConfigField(&'static str),
    #[error("CSPRNG failure: {0}")]
    RandomFailed(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}
