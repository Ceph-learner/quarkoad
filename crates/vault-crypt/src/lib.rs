//! `rclone crypt`-compatible streaming encryption engine (XSalsa20-Poly1305 + AES-256-EME).
//!
//! Full cryptographic implementation lands in milestone M1.

use thiserror::Error;
use zeroize::Zeroize;

/// 8-byte rclone crypt file header magic.
pub const RCLONE_MAGIC: &[u8; 8] = b"RCLONE\0\0";

/// Random initial nonce length in bytes.
pub const NONCE_SIZE: usize = 24;

/// Total encrypted file header size (`magic + initial_nonce`).
pub const FILE_HEADER_SIZE: usize = RCLONE_MAGIC.len() + NONCE_SIZE;

/// Plaintext chunk size in bytes (64 KiB).
pub const CHUNK_DATA_SIZE: usize = 65_536;

/// Poly1305 MAC overhead per encrypted chunk in bytes.
pub const CHUNK_MAC_SIZE: usize = 16;

/// Encrypted full chunk size in bytes (`64 KiB + 16 B`).
pub const CHUNK_CIPHERTEXT_SIZE: usize = CHUNK_DATA_SIZE + CHUNK_MAC_SIZE;

/// Errors returned by `vault-crypt`.
#[derive(Debug, Error)]
pub enum VaultCryptError {
    #[error("not implemented yet: {0}")]
    NotImplemented(&'static str),
    #[error("invalid header length: expected {expected}, got {actual}")]
    InvalidHeaderLength { expected: usize, actual: usize },
}

/// Placeholder key material container that zeroes memory on drop.
#[derive(Zeroize)]
#[zeroize(drop)]
pub struct DerivedKeyMaterial {
    pub data_key: [u8; 32],
    pub name_key: [u8; 32],
    pub name_tweak: [u8; 16],
}

/// Computes the exact ciphertext byte size for a plaintext of `plaintext_size` bytes.
pub fn ciphertext_size(plaintext_size: u64) -> u64 {
    let chunk_size = CHUNK_DATA_SIZE as u64;
    let chunks = if plaintext_size == 0 {
        0
    } else {
        plaintext_size.div_ceil(chunk_size)
    };
    (FILE_HEADER_SIZE as u64) + chunks * (CHUNK_MAC_SIZE as u64) + plaintext_size
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunk_sizes_match_rclone_crypt_spec() {
        assert_eq!(FILE_HEADER_SIZE, 32);
        assert_eq!(CHUNK_DATA_SIZE + CHUNK_MAC_SIZE, 65_552);
        assert_eq!(CHUNK_CIPHERTEXT_SIZE, 65_552);
    }

    #[test]
    fn ciphertext_size_boundary_values() {
        assert_eq!(ciphertext_size(0), 32);
        assert_eq!(ciphertext_size(1), 49);
        assert_eq!(ciphertext_size(65_536), 32 + 16 + 65_536);
        assert_eq!(ciphertext_size(65_537), 32 + 32 + 65_537);
    }
}
