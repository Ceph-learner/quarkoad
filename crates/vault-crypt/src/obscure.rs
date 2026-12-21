//! `rclone obscure` and `rclone reveal` password obfuscation (AES-256-CTR + base64url).
//!
//! Uses rclone's public fixed obfuscation key from `fs/config/obscure/obscure.go` (MIT).

use aes::cipher::{generic_array::GenericArray, BlockEncrypt, KeyInit};
use aes::Aes256;
use data_encoding::BASE64URL_NOPAD;
use zeroize::Zeroize;

use crate::error::VaultCryptError;

const IV_SIZE: usize = 16;

/// Public fixed AES-256 key published by `rclone` for config obfuscation (not a secret).
const RCLONE_OBSCURE_KEY: [u8; 32] = [
    0x9c, 0x93, 0x5b, 0x48, 0x73, 0x0a, 0x55, 0x4d, 0x6b, 0xfd, 0x7c, 0x63, 0xc8, 0x86, 0xa9, 0x2b,
    0xd3, 0x90, 0x19, 0x8e, 0xb8, 0x12, 0x8a, 0xfb, 0xf4, 0xde, 0x16, 0x2b, 0x8b, 0x95, 0xf6, 0x38,
];

/// Applies AES-256-CTR matching Go's `crypto/cipher.NewCTR` (128-bit big-endian counter).
fn aes_256_ctr_xor(data: &mut [u8], iv: &[u8; IV_SIZE]) {
    let cipher = Aes256::new(GenericArray::from_slice(&RCLONE_OBSCURE_KEY));
    let mut counter = u128::from_be_bytes(*iv);
    let mut keystream = [0u8; IV_SIZE];

    for chunk in data.chunks_mut(IV_SIZE) {
        keystream = counter.to_be_bytes();
        cipher.encrypt_block(GenericArray::from_mut_slice(&mut keystream));
        for (byte, ks) in chunk.iter_mut().zip(keystream.iter()) {
            *byte ^= ks;
        }
        counter = counter.wrapping_add(1);
    }

    keystream.zeroize();
}

/// Obscures a password string into `rclone.conf`-compatible format.
pub fn obscure(plaintext: &str) -> Result<String, VaultCryptError> {
    let mut iv = [0u8; IV_SIZE];
    getrandom::getrandom(&mut iv).map_err(|e| VaultCryptError::RandomFailed(e.to_string()))?;

    let mut buf = Vec::with_capacity(IV_SIZE + plaintext.len());
    buf.extend_from_slice(&iv);
    buf.extend_from_slice(plaintext.as_bytes());
    aes_256_ctr_xor(&mut buf[IV_SIZE..], &iv);

    let encoded = BASE64URL_NOPAD.encode(&buf);
    buf.zeroize();
    Ok(encoded)
}

/// Reveals a password string previously encoded with `rclone obscure`.
pub fn reveal(obscured: &str) -> Result<String, VaultCryptError> {
    let mut raw = BASE64URL_NOPAD
        .decode(obscured.as_bytes())
        .map_err(|e| VaultCryptError::ObscureFailed(format!("invalid base64url: {e}")))?;

    if raw.len() < IV_SIZE {
        raw.zeroize();
        return Err(VaultCryptError::ObscureFailed(
            "input too short to contain IV".to_owned(),
        ));
    }

    let mut iv = [0u8; IV_SIZE];
    iv.copy_from_slice(&raw[..IV_SIZE]);
    aes_256_ctr_xor(&mut raw[IV_SIZE..], &iv);

    let plain_bytes = raw[IV_SIZE..].to_vec();
    raw.zeroize();
    String::from_utf8(plain_bytes)
        .map_err(|_| VaultCryptError::ObscureFailed("revealed value is not valid UTF-8".to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn obscure_reveal_round_trip() {
        for sample in [
            "",
            "abc",
            "hello-quarkoad-测试",
            "p@ssw0rd!#$%^&*()_+-=[]{}|;:',.<>/?~`",
            &"x".repeat(100),
        ] {
            let obs = obscure(sample).expect("obscure");
            let rev = reveal(&obs).expect("reveal");
            assert_eq!(rev, sample);
        }
    }

    #[test]
    fn reveal_rejects_short_or_invalid_input() {
        assert!(reveal("%%%").is_err());
        assert!(reveal("YWJj").is_err()); // 3 bytes < 16 byte IV
    }
}
