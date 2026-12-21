use scrypt::Params;
use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::error::VaultCryptError;

/// Random initial nonce length in bytes (`rclone crypt` file header).
pub const NONCE_SIZE: usize = 24;

/// Fixed default salt used by `rclone crypt` when no custom salt (`password2`) is configured.
pub const DEFAULT_SALT: [u8; 16] = [
    0xA8, 0x0D, 0xF4, 0x3A, 0x8F, 0xBD, 0x03, 0x08, 0xA7, 0xCA, 0xB8, 0x3E, 0x58, 0x1F, 0x86, 0xB1,
];

/// `scrypt` cost parameter `log2(N)` (`N = 16384`).
pub const SCRYPT_LOG_N: u8 = 14;
/// `scrypt` block size `r`.
pub const SCRYPT_R: u32 = 8;
/// `scrypt` parallelization `p`.
pub const SCRYPT_P: u32 = 1;
/// Total derived key material length in bytes (`32 + 32 + 16`).
pub const DERIVED_KEY_LEN: usize = 80;

/// Derived `rclone crypt` key material, automatically zeroized when dropped.
#[derive(Zeroize, ZeroizeOnDrop)]
pub struct DerivedKeyMaterial {
    pub(crate) data_key: [u8; 32],
    pub(crate) name_key: [u8; 32],
    pub(crate) name_tweak: [u8; 16],
}

impl DerivedKeyMaterial {
    /// Returns a slice view of the 32-byte file data key (XSalsa20-Poly1305).
    pub fn data_key(&self) -> &[u8; 32] {
        &self.data_key
    }

    /// Returns a slice view of the 32-byte filename cipher key (AES-256-EME).
    pub fn name_key(&self) -> &[u8; 32] {
        &self.name_key
    }

    /// Returns a slice view of the 16-byte filename cipher tweak (AES-256-EME).
    pub fn name_tweak(&self) -> &[u8; 16] {
        &self.name_tweak
    }
}

/// Derives `rclone crypt` keys using `scrypt(N=16384, r=8, p=1, dkLen=80)`.
///
/// Rejects empty passwords to enforce safe vault creation. When `salt` is `None`
/// or `Some("")`, falls back to rclone's standard `DEFAULT_SALT`.
pub fn derive_keys(
    password: &str,
    salt: Option<&str>,
) -> Result<DerivedKeyMaterial, VaultCryptError> {
    if password.is_empty() {
        return Err(VaultCryptError::EmptyPassword);
    }

    let salt_bytes: &[u8] = match salt {
        Some(s) if !s.is_empty() => s.as_bytes(),
        _ => &DEFAULT_SALT,
    };

    // `scrypt 0.11` caps `Params::len` to `10..=64` (used only by PHC string formatting);
    // `scrypt::scrypt()` derives exactly `out.len()` (80) bytes.
    let params = Params::new(SCRYPT_LOG_N, SCRYPT_R, SCRYPT_P, Params::RECOMMENDED_LEN)
        .map_err(|_| VaultCryptError::InvalidScryptParams("failed to construct scrypt params"))?;

    let mut out = [0u8; DERIVED_KEY_LEN];
    let res = scrypt::scrypt(password.as_bytes(), salt_bytes, &params, &mut out);
    if res.is_err() {
        out.zeroize();
        return Err(VaultCryptError::InvalidScryptParams(
            "scrypt derivation failed",
        ));
    }

    let mut data_key = [0u8; 32];
    let mut name_key = [0u8; 32];
    let mut name_tweak = [0u8; 16];
    data_key.copy_from_slice(&out[0..32]);
    name_key.copy_from_slice(&out[32..64]);
    name_tweak.copy_from_slice(&out[64..80]);
    out.zeroize();

    Ok(DerivedKeyMaterial {
        data_key,
        name_key,
        name_tweak,
    })
}

/// Generates a 24-byte CSPRNG initial nonce for a new encrypted file.
pub fn generate_random_nonce() -> Result<[u8; NONCE_SIZE], VaultCryptError> {
    let mut nonce = [0u8; NONCE_SIZE];
    getrandom::getrandom(&mut nonce).map_err(|e| VaultCryptError::RandomFailed(e.to_string()))?;
    Ok(nonce)
}

/// Generates a 256-bit random salt encoded as 64 lowercase hexadecimal ASCII characters.
///
/// The ASCII representation is losslessly compatible with `rclone obscure` and `rclone.conf`.
pub fn generate_random_salt() -> Result<String, VaultCryptError> {
    let mut bytes = [0u8; 32];
    getrandom::getrandom(&mut bytes).map_err(|e| VaultCryptError::RandomFailed(e.to_string()))?;
    let hex = data_encoding::HEXLOWER.encode(&bytes);
    bytes.zeroize();
    Ok(hex)
}

/// Adds a `u64` block index to a 24-byte nonce using little-endian byte order with full carry.
///
/// Matches `rclone`'s `nonce.add(uint64)` implementation verbatim.
pub fn add_nonce_u64(initial: &[u8; NONCE_SIZE], mut delta: u64) -> [u8; NONCE_SIZE] {
    let mut out = *initial;
    let mut carry: u16 = 0;

    for byte in out.iter_mut().take(8) {
        let d = (delta & 0xFF) as u16;
        delta >>= 8;
        carry += u16::from(*byte) + d;
        *byte = carry as u8;
        carry >>= 8;
    }

    if carry != 0 {
        for byte in out.iter_mut().skip(8) {
            let digit = *byte;
            let next = digit.wrapping_add(1);
            *byte = next;
            if next >= digit {
                break;
            }
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_password_is_rejected() {
        assert!(matches!(
            derive_keys("", None),
            Err(VaultCryptError::EmptyPassword)
        ));
    }

    #[test]
    fn derive_keys_differs_by_salt() {
        let k_default = derive_keys("password-123", None).expect("default");
        let k_empty = derive_keys("password-123", Some("")).expect("empty salt");
        let k_custom = derive_keys("password-123", Some("custom-salt")).expect("custom");

        assert_eq!(k_default.data_key(), k_empty.data_key());
        assert_eq!(k_default.name_key(), k_empty.name_key());
        assert_eq!(k_default.name_tweak(), k_empty.name_tweak());
        assert_ne!(k_default.data_key(), k_custom.data_key());
        assert_ne!(k_default.name_key(), k_custom.name_key());
        assert_ne!(k_default.name_tweak(), k_custom.name_tweak());
    }

    #[test]
    fn random_salt_is_64_ascii_hex_chars() {
        let salt = generate_random_salt().expect("salt");
        assert_eq!(salt.len(), 64);
        assert!(salt.bytes().all(|b| b.is_ascii_hexdigit()));
        let other = generate_random_salt().expect("salt2");
        assert_ne!(salt, other);
    }

    #[test]
    fn nonce_add_little_endian_carries_correctly() {
        let mut n = [0u8; NONCE_SIZE];
        n[0] = 0xFF;
        let r1 = add_nonce_u64(&n, 1);
        assert_eq!(r1[0], 0x00);
        assert_eq!(r1[1], 0x01);

        let n2 = [
            0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        ];
        let r2 = add_nonce_u64(&n2, 1);
        assert_eq!(&r2[0..8], &[0u8; 8]);
        assert_eq!(r2[8], 0x02);

        let max_n = [0xFF; NONCE_SIZE];
        let r3 = add_nonce_u64(&max_n, 1);
        assert_eq!(r3, [0u8; NONCE_SIZE]);
    }
}
