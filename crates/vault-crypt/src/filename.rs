//! `rclone crypt` standard filename and directory path encryption (AES-256-EME).

use std::sync::LazyLock;

use data_encoding::{Encoding, Specification, Translate, BASE64URL_NOPAD};

use crate::eme::{eme_decrypt, eme_encrypt, pkcs7_pad, pkcs7_unpad, BLOCK_SIZE, MAX_EME_BYTES};
use crate::error::VaultCryptError;
use crate::keys::DerivedKeyMaterial;

static BASE32HEX_LOWER_NOPAD: LazyLock<Encoding> = LazyLock::new(|| {
    let mut spec = Specification::new();
    spec.symbols.push_str("0123456789abcdefghijklmnopqrstuv");
    spec.padding = None;
    spec.translate = Translate {
        from: "ABCDEFGHIJKLMNOPQRSTUV".to_owned(),
        to: "abcdefghijklmnopqrstuv".to_owned(),
    };
    spec.encoding()
        .expect("static base32hex specification must be valid")
});

/// Filename encoding scheme matching `rclone`'s `filename_encoding` setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FilenameEncoding {
    /// Lowercase unpadded RFC 4648 `base32hex` (`0-9a-v`, rclone default `base32`).
    #[default]
    Base32Hex,
    /// Unpadded RFC 4648 `base64url` (rclone `base64`, compatible with OpenList Crypt).
    Base64Url,
}

impl FilenameEncoding {
    /// Returns the corresponding `rclone.conf` `filename_encoding` value.
    pub fn rclone_name(self) -> &'static str {
        match self {
            Self::Base32Hex => "base32",
            Self::Base64Url => "base64",
        }
    }

    fn encode(self, bytes: &[u8]) -> String {
        match self {
            Self::Base32Hex => BASE32HEX_LOWER_NOPAD.encode(bytes),
            Self::Base64Url => BASE64URL_NOPAD.encode(bytes),
        }
    }

    fn decode(self, text: &str) -> Result<Vec<u8>, VaultCryptError> {
        let res = match self {
            Self::Base32Hex => BASE32HEX_LOWER_NOPAD.decode(text.as_bytes()),
            Self::Base64Url => BASE64URL_NOPAD.decode(text.as_bytes()),
        };
        res.map_err(|e| VaultCryptError::InvalidFilenameEncoding(e.to_string()))
    }
}

/// Safe maximum encoded filename length kept well below cloud drive ~200-255 char limits
/// (leaves ample headroom for duplicate suffixes appended by Quark Drive).
pub const CLOUD_MAX_ENCODED_CHARS: usize = 160;

fn sanitize_cloud_segment(segment: &str) -> String {
    let mut cleaned: String = segment
        .chars()
        .map(|c| match c {
            '\0'..='\x1f' | '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            _ => c,
        })
        .collect();
    while cleaned.ends_with([' ', '.']) {
        cleaned.pop();
    }
    if cleaned.is_empty() {
        "_".to_owned()
    } else {
        cleaned
    }
}

/// Returns a cloud-safe plaintext filename/folder name whose encrypted output fits in `max_encoded_chars`.
///
/// Illegal path/control characters are replaced with `_` and trailing dots/spaces are trimmed.
/// Clean names that already fit are returned unchanged. Oversized names keep their extension
/// (up to 16 bytes) and append a deterministic 8-hex-char FNV-1a hash suffix so truncated names
/// remain collision-resistant.
pub fn clamp_segment_for_cloud(
    segment: &str,
    encoding: FilenameEncoding,
    max_encoded_chars: usize,
) -> String {
    let sanitized = sanitize_cloud_segment(segment);
    let raw_bytes = match encoding {
        FilenameEncoding::Base32Hex => max_encoded_chars.saturating_mul(5) / 8,
        FilenameEncoding::Base64Url => max_encoded_chars.saturating_mul(6) / 8,
    };
    let max_blocks = raw_bytes / BLOCK_SIZE;
    if max_blocks == 0 {
        return sanitized;
    }
    let max_plain = max_blocks * BLOCK_SIZE - 1;
    if sanitized.len() <= max_plain {
        return sanitized;
    }

    let (stem, ext) = match sanitized.rfind('.') {
        Some(dot)
            if dot > 0
                && sanitized.len() - dot <= 16
                && !sanitized[dot..].chars().any(char::is_whitespace) =>
        {
            (&sanitized[..dot], &sanitized[dot..])
        }
        _ => (sanitized.as_str(), ""),
    };

    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in segment.as_bytes() {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    let suffix = format!("~{:08x}", (hash ^ (hash >> 32)) as u32);
    let stem_budget = max_plain.saturating_sub(suffix.len() + ext.len());
    let mut end = stem.len().min(stem_budget);
    while end > 0 && !stem.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{suffix}{ext}", &stem[..end])
}

/// Encrypts a single filename or directory segment in `rclone crypt` `standard` mode.
pub fn encrypt_segment(
    keys: &DerivedKeyMaterial,
    encoding: FilenameEncoding,
    segment: &str,
) -> Result<String, VaultCryptError> {
    if segment.is_empty() {
        return Ok(String::new());
    }
    if segment.contains('/') || segment.contains('\0') {
        return Err(VaultCryptError::InvalidPathSegment(segment.to_owned()));
    }

    let padded = pkcs7_pad(segment.as_bytes());
    if padded.len() > MAX_EME_BYTES {
        return Err(VaultCryptError::InvalidFilenameLength(padded.len()));
    }

    let encrypted = eme_encrypt(keys.name_key(), keys.name_tweak(), &padded)?;
    Ok(encoding.encode(&encrypted))
}

/// Decrypts a single encrypted filename or directory segment in `rclone crypt` `standard` mode.
pub fn decrypt_segment(
    keys: &DerivedKeyMaterial,
    encoding: FilenameEncoding,
    encoded: &str,
) -> Result<String, VaultCryptError> {
    if encoded.is_empty() {
        return Ok(String::new());
    }

    let raw = encoding.decode(encoded)?;
    if raw.is_empty() || !raw.len().is_multiple_of(BLOCK_SIZE) || raw.len() > MAX_EME_BYTES {
        return Err(VaultCryptError::InvalidFilenameLength(raw.len()));
    }

    let padded = eme_decrypt(keys.name_key(), keys.name_tweak(), &raw)?;
    let unpadded = pkcs7_unpad(&padded)?;
    let plain = String::from_utf8(unpadded.to_vec()).map_err(|_| VaultCryptError::InvalidUtf8)?;
    if plain.contains('/') || plain.contains('\0') {
        return Err(VaultCryptError::InvalidPathSegment(
            "decrypted segment contains forbidden separator or NUL".to_owned(),
        ));
    }
    Ok(plain)
}

/// Encrypts a relative `/`-separated path segment by segment.
pub fn encrypt_path(
    keys: &DerivedKeyMaterial,
    encoding: FilenameEncoding,
    path: &str,
) -> Result<String, VaultCryptError> {
    let mut parts = Vec::new();
    for seg in path.split('/') {
        parts.push(encrypt_segment(keys, encoding, seg)?);
    }
    Ok(parts.join("/"))
}

/// Decrypts a relative `/`-separated encrypted path segment by segment.
pub fn decrypt_path(
    keys: &DerivedKeyMaterial,
    encoding: FilenameEncoding,
    encrypted_path: &str,
) -> Result<String, VaultCryptError> {
    let mut parts = Vec::new();
    for seg in encrypted_path.split('/') {
        parts.push(decrypt_segment(keys, encoding, seg)?);
    }
    Ok(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::derive_keys;

    #[test]
    fn segment_and_path_round_trip_both_encodings() {
        let keys = derive_keys("vault-pw", Some("vault-salt")).expect("keys");
        let samples = [
            "",
            "video.mp4",
            "2026年度旅行/北京_故宫_4K_HDR_杜比视界_第01集.mp4",
        ];

        for encoding in [FilenameEncoding::Base32Hex, FilenameEncoding::Base64Url] {
            for sample in samples {
                let enc = encrypt_path(&keys, encoding, sample).expect("encrypt path");
                if !sample.is_empty() {
                    assert_ne!(enc, sample);
                }
                if encoding == FilenameEncoding::Base32Hex {
                    assert_eq!(enc, enc.to_ascii_lowercase());
                }
                let dec = decrypt_path(&keys, encoding, &enc).expect("decrypt path");
                assert_eq!(dec, sample);
            }
        }
    }

    #[test]
    fn base32hex_decodes_case_insensitively() {
        let keys = derive_keys("vault-pw", None).expect("keys");
        let enc = encrypt_segment(&keys, FilenameEncoding::Base32Hex, "Movie.mkv").expect("enc");
        let upper = enc.to_ascii_uppercase();
        let dec = decrypt_segment(&keys, FilenameEncoding::Base32Hex, &upper).expect("dec");
        assert_eq!(dec, "Movie.mkv");
    }

    #[test]
    fn rejects_invalid_and_oversized_filenames() {
        let keys = derive_keys("vault-pw", None).expect("keys");
        assert!(decrypt_segment(&keys, FilenameEncoding::Base32Hex, "!!!not-base32!!!").is_err());
        let long_name = "a".repeat(2049);
        assert!(encrypt_segment(&keys, FilenameEncoding::Base32Hex, &long_name).is_err());
        let too_long_raw = vec![0u8; MAX_EME_BYTES + BLOCK_SIZE];
        let encoded = BASE32HEX_LOWER_NOPAD.encode(&too_long_raw);
        assert!(decrypt_segment(&keys, FilenameEncoding::Base32Hex, &encoded).is_err());
        assert!(encrypt_segment(&keys, FilenameEncoding::Base32Hex, "a/b").is_err());
    }

    #[test]
    fn clamp_segment_keeps_short_names_and_bounds_long_unicode_names() {
        let keys = derive_keys("vault-pw", Some("vault-salt")).expect("keys");
        for encoding in [FilenameEncoding::Base32Hex, FilenameEncoding::Base64Url] {
            let short = "普通视频.mp4";
            assert_eq!(
                clamp_segment_for_cloud(short, encoding, CLOUD_MAX_ENCODED_CHARS),
                short
            );
            assert_eq!(
                clamp_segment_for_cloud(
                    "bad:name*?\"<>|/\\test.mp4 .",
                    encoding,
                    CLOUD_MAX_ENCODED_CHARS
                ),
                "bad_name________test.mp4"
            );

            let prefix = "超长中文视频名称测试".repeat(5); // 50 Chinese chars = 150 UTF-8 bytes
            let long_a = format!("{prefix}第一集.mp4");
            let long_b = format!("{prefix}第二集.mp4");

            let clamped_a = clamp_segment_for_cloud(&long_a, encoding, CLOUD_MAX_ENCODED_CHARS);
            let clamped_b = clamp_segment_for_cloud(&long_b, encoding, CLOUD_MAX_ENCODED_CHARS);
            assert!(clamped_a.ends_with(".mp4"));
            assert_ne!(clamped_a, clamped_b);

            let enc_a = encrypt_segment(&keys, encoding, &clamped_a).expect("encrypt clamped");
            assert!(
                enc_a.len() <= CLOUD_MAX_ENCODED_CHARS,
                "encoded len {} exceeded limit {} for {encoding:?}",
                enc_a.len(),
                CLOUD_MAX_ENCODED_CHARS
            );
            assert_eq!(
                decrypt_segment(&keys, encoding, &enc_a).expect("decrypt clamped"),
                clamped_a
            );
        }
    }
}
