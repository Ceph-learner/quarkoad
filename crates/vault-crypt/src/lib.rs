//! `rclone crypt`-compatible streaming encryption engine (XSalsa20-Poly1305 + AES-256-EME).
//!
//! All sensitive key material is automatically zeroized on drop.

pub mod eme;
pub mod error;
pub mod filename;
pub mod keys;
pub mod obscure;
pub mod recovery;
pub mod stream;

use std::sync::Arc;

pub use error::VaultCryptError;
pub use filename::{
    clamp_segment_for_cloud, decrypt_path, decrypt_segment, encrypt_path, encrypt_segment,
    FilenameEncoding, CLOUD_MAX_ENCODED_CHARS,
};
pub use keys::{
    add_nonce_u64, derive_keys, generate_random_nonce, generate_random_salt, DerivedKeyMaterial,
    DEFAULT_SALT, NONCE_SIZE,
};
pub use obscure::{obscure, reveal};
pub use recovery::{export_rclone_conf, export_recovery_guide_zh};
pub use stream::{
    ciphertext_size, ciphertext_span_for_plaintext_range, decrypt_chunk, encrypt_chunk, open_blob,
    plaintext_size, seal_blob, CiphertextSpan, DecryptingReader, EncryptingReader,
    CHUNK_CIPHERTEXT_SIZE, CHUNK_DATA_SIZE, CHUNK_MAC_SIZE, FILE_HEADER_SIZE, MAX_SEALED_BLOB_SIZE,
    RCLONE_MAGIC,
};

/// High-level `rclone crypt` cipher handle holding zeroize-on-drop derived keys.
#[derive(Clone)]
pub struct VaultCipher {
    keys: Arc<DerivedKeyMaterial>,
    encoding: FilenameEncoding,
}

impl VaultCipher {
    /// Derives keys via `scrypt` and constructs a new cipher handle.
    pub fn new(
        password: &str,
        salt: Option<&str>,
        encoding: FilenameEncoding,
    ) -> Result<Self, VaultCryptError> {
        let keys = derive_keys(password, salt)?;
        Ok(Self {
            keys: Arc::new(keys),
            encoding,
        })
    }

    /// Returns a reference to the derived key material.
    pub fn keys(&self) -> &DerivedKeyMaterial {
        &self.keys
    }

    /// Returns the active filename encoding scheme.
    pub fn encoding(&self) -> FilenameEncoding {
        self.encoding
    }

    /// Encrypts a single filename or directory segment.
    pub fn encrypt_segment(&self, segment: &str) -> Result<String, VaultCryptError> {
        encrypt_segment(&self.keys, self.encoding, segment)
    }

    /// Decrypts a single filename or directory segment.
    pub fn decrypt_segment(&self, encoded: &str) -> Result<String, VaultCryptError> {
        decrypt_segment(&self.keys, self.encoding, encoded)
    }

    /// Encrypts a `/`-separated relative path.
    pub fn encrypt_path(&self, path: &str) -> Result<String, VaultCryptError> {
        encrypt_path(&self.keys, self.encoding, path)
    }

    /// Decrypts a `/`-separated relative encrypted path.
    pub fn decrypt_path(&self, encrypted_path: &str) -> Result<String, VaultCryptError> {
        decrypt_path(&self.keys, self.encoding, encrypted_path)
    }
}
