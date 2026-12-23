//! Streaming `rclone crypt` file encryption/decryption (XSalsa20-Poly1305, 64 KiB chunks).

use std::io::{self, Read, Seek, SeekFrom};

use crypto_secretbox::aead::{Aead, KeyInit};
use crypto_secretbox::{Key, Nonce, XSalsa20Poly1305};

use crate::error::VaultCryptError;
use crate::keys::{add_nonce_u64, generate_random_nonce, DerivedKeyMaterial, NONCE_SIZE};
use crate::VaultCipher;

/// 8-byte `rclone crypt` file header magic.
pub const RCLONE_MAGIC: &[u8; 8] = b"RCLONE\0\0";

/// Total encrypted file header size (`magic + initial_nonce`).
pub const FILE_HEADER_SIZE: usize = RCLONE_MAGIC.len() + NONCE_SIZE;

/// Plaintext chunk size in bytes (64 KiB).
pub const CHUNK_DATA_SIZE: usize = 65_536;

/// Poly1305 MAC overhead per encrypted chunk in bytes.
pub const CHUNK_MAC_SIZE: usize = 16;

/// Encrypted full chunk size in bytes (`64 KiB + 16 B`).
pub const CHUNK_CIPHERTEXT_SIZE: usize = CHUNK_DATA_SIZE + CHUNK_MAC_SIZE;

/// Byte range in the underlying ciphertext file needed to serve a plaintext byte range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CiphertextSpan {
    pub start_block: u64,
    pub end_block_inclusive: u64,
    pub ciphertext_start: u64,
    pub ciphertext_end_inclusive: u64,
    pub first_block_skip: usize,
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

/// Computes the plaintext byte size corresponding to a valid ciphertext file size.
pub fn plaintext_size(ciphertext_size: u64) -> Result<u64, VaultCryptError> {
    let header = FILE_HEADER_SIZE as u64;
    if ciphertext_size < header {
        return Err(VaultCryptError::InvalidCiphertextSize(ciphertext_size));
    }
    let body = ciphertext_size - header;
    if body == 0 {
        return Ok(0);
    }

    let ct_chunk = CHUNK_CIPHERTEXT_SIZE as u64;
    let mac = CHUNK_MAC_SIZE as u64;
    let full_chunks = body / ct_chunk;
    let rem = body % ct_chunk;

    if rem == 0 {
        Ok(full_chunks * (CHUNK_DATA_SIZE as u64))
    } else if rem > mac {
        Ok(full_chunks * (CHUNK_DATA_SIZE as u64) + (rem - mac))
    } else {
        Err(VaultCryptError::InvalidCiphertextSize(ciphertext_size))
    }
}

/// Maps an inclusive plaintext byte range onto the exact inclusive ciphertext byte range.
pub fn ciphertext_span_for_plaintext_range(
    plaintext_start: u64,
    plaintext_end_inclusive: u64,
    total_plaintext_size: u64,
) -> Result<CiphertextSpan, VaultCryptError> {
    if total_plaintext_size == 0
        || plaintext_start > plaintext_end_inclusive
        || plaintext_end_inclusive >= total_plaintext_size
    {
        return Err(VaultCryptError::SeekOutOfBounds);
    }

    let chunk_data = CHUNK_DATA_SIZE as u64;
    let chunk_ct = CHUNK_CIPHERTEXT_SIZE as u64;
    let header = FILE_HEADER_SIZE as u64;
    let mac = CHUNK_MAC_SIZE as u64;

    let start_block = plaintext_start / chunk_data;
    let end_block_inclusive = plaintext_end_inclusive / chunk_data;
    let first_block_skip = (plaintext_start % chunk_data) as usize;

    let ciphertext_start = header + start_block * chunk_ct;
    let last_block_start_plain = end_block_inclusive * chunk_data;
    let last_block_plain_len = (total_plaintext_size - last_block_start_plain).min(chunk_data);
    let ciphertext_end_inclusive =
        header + end_block_inclusive * chunk_ct + mac + last_block_plain_len - 1;

    Ok(CiphertextSpan {
        start_block,
        end_block_inclusive,
        ciphertext_start,
        ciphertext_end_inclusive,
        first_block_skip,
    })
}

/// Encrypts a single non-empty plaintext chunk (`1..=65_536` bytes) into `MAC (16 B) || ciphertext`.
pub fn encrypt_chunk(
    keys: &DerivedKeyMaterial,
    initial_nonce: &[u8; NONCE_SIZE],
    block_index: u64,
    plaintext: &[u8],
) -> Result<Vec<u8>, VaultCryptError> {
    if plaintext.is_empty() || plaintext.len() > CHUNK_DATA_SIZE {
        return Err(VaultCryptError::InvalidChunkSize(plaintext.len()));
    }
    let chunk_nonce = add_nonce_u64(initial_nonce, block_index);
    let cipher = XSalsa20Poly1305::new(Key::from_slice(keys.data_key()));
    cipher
        .encrypt(Nonce::from_slice(&chunk_nonce), plaintext)
        .map_err(|_| VaultCryptError::AuthenticationFailed)
}

/// Decrypts a single ciphertext chunk (`17..=65_552` bytes) formatted as `MAC (16 B) || ciphertext`.
pub fn decrypt_chunk(
    keys: &DerivedKeyMaterial,
    initial_nonce: &[u8; NONCE_SIZE],
    block_index: u64,
    ciphertext: &[u8],
) -> Result<Vec<u8>, VaultCryptError> {
    if ciphertext.len() <= CHUNK_MAC_SIZE || ciphertext.len() > CHUNK_CIPHERTEXT_SIZE {
        return Err(VaultCryptError::InvalidChunkSize(ciphertext.len()));
    }
    let chunk_nonce = add_nonce_u64(initial_nonce, block_index);
    let cipher = XSalsa20Poly1305::new(Key::from_slice(keys.data_key()));
    cipher
        .decrypt(Nonce::from_slice(&chunk_nonce), ciphertext)
        .map_err(|_| VaultCryptError::AuthenticationFailed)
}

/// Maximum size for authenticated small binary blobs such as local encrypted thumbnails (256 KiB).
pub const MAX_SEALED_BLOB_SIZE: usize = 256 * 1024;

/// Encrypts a small arbitrary local blob (e.g. thumbnail) with XSalsa20-Poly1305.
pub fn seal_blob(
    keys: &DerivedKeyMaterial,
    nonce: &[u8; NONCE_SIZE],
    plaintext: &[u8],
) -> Result<Vec<u8>, VaultCryptError> {
    if plaintext.is_empty() || plaintext.len() > MAX_SEALED_BLOB_SIZE {
        return Err(VaultCryptError::InvalidChunkSize(plaintext.len()));
    }
    let cipher = XSalsa20Poly1305::new(Key::from_slice(keys.data_key()));
    cipher
        .encrypt(Nonce::from_slice(nonce), plaintext)
        .map_err(|_| VaultCryptError::AuthenticationFailed)
}

/// Decrypts a small authenticated local blob produced by [`seal_blob`].
pub fn open_blob(
    keys: &DerivedKeyMaterial,
    nonce: &[u8; NONCE_SIZE],
    ciphertext: &[u8],
) -> Result<Vec<u8>, VaultCryptError> {
    if ciphertext.len() <= CHUNK_MAC_SIZE
        || ciphertext.len() > MAX_SEALED_BLOB_SIZE + CHUNK_MAC_SIZE
    {
        return Err(VaultCryptError::InvalidChunkSize(ciphertext.len()));
    }
    let cipher = XSalsa20Poly1305::new(Key::from_slice(keys.data_key()));
    cipher
        .decrypt(Nonce::from_slice(nonce), ciphertext)
        .map_err(|_| VaultCryptError::AuthenticationFailed)
}

/// Streaming reader that encrypts an arbitrary plaintext `Read` source on the fly.
///
/// Memory overhead is bounded to ~130 KiB regardless of input file size.
pub struct EncryptingReader<R> {
    inner: R,
    cipher: VaultCipher,
    initial_nonce: [u8; NONCE_SIZE],
    block_index: u64,
    out_buf: Vec<u8>,
    out_pos: usize,
    plain_buf: Vec<u8>,
    eof: bool,
}

impl<R: Read> EncryptingReader<R> {
    /// Creates an encrypting reader with an explicit deterministic 24-byte initial nonce.
    ///
    /// Persisting `initial_nonce` allows resumable uploads to reproduce identical ciphertext.
    pub fn new(inner: R, cipher: VaultCipher, initial_nonce: [u8; NONCE_SIZE]) -> Self {
        let mut header = Vec::with_capacity(FILE_HEADER_SIZE);
        header.extend_from_slice(RCLONE_MAGIC);
        header.extend_from_slice(&initial_nonce);

        Self {
            inner,
            cipher,
            initial_nonce,
            block_index: 0,
            out_buf: header,
            out_pos: 0,
            plain_buf: vec![0u8; CHUNK_DATA_SIZE],
            eof: false,
        }
    }

    /// Creates an encrypting reader with a freshly generated CSPRNG initial nonce.
    pub fn new_random(inner: R, cipher: VaultCipher) -> Result<Self, VaultCryptError> {
        let nonce = generate_random_nonce()?;
        Ok(Self::new(inner, cipher, nonce))
    }

    /// Returns the 24-byte initial nonce written in the file header.
    pub fn initial_nonce(&self) -> &[u8; NONCE_SIZE] {
        &self.initial_nonce
    }

    fn fill_next_chunk(&mut self) -> io::Result<bool> {
        if self.eof {
            return Ok(false);
        }

        let mut filled = 0;
        while filled < CHUNK_DATA_SIZE {
            match self.inner.read(&mut self.plain_buf[filled..]) {
                Ok(0) => {
                    self.eof = true;
                    break;
                }
                Ok(n) => filled += n,
                Err(ref e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }

        if filled == 0 {
            return Ok(false);
        }

        let encrypted = encrypt_chunk(
            self.cipher.keys(),
            &self.initial_nonce,
            self.block_index,
            &self.plain_buf[..filled],
        )
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;

        self.block_index += 1;
        self.out_buf = encrypted;
        self.out_pos = 0;
        Ok(true)
    }
}

impl<R: Read> Read for EncryptingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }

        if self.out_pos >= self.out_buf.len() && !self.fill_next_chunk()? {
            return Ok(0);
        }

        let avail = &self.out_buf[self.out_pos..];
        let to_copy = buf.len().min(avail.len());
        buf[..to_copy].copy_from_slice(&avail[..to_copy]);
        self.out_pos += to_copy;
        Ok(to_copy)
    }
}

/// Streaming reader with O(1) `Seek` that decrypts an `rclone crypt` file on demand.
pub struct DecryptingReader<R> {
    inner: R,
    cipher: VaultCipher,
    initial_nonce: [u8; NONCE_SIZE],
    total_plaintext_len: u64,
    pos: u64,
    loaded_block: Option<u64>,
    plain_chunk: Vec<u8>,
    ct_buf: Vec<u8>,
}

impl<R: Read + Seek> DecryptingReader<R> {
    /// Validates the ciphertext size, parses the 32-byte header, and prepares lazy decryption.
    pub fn new(
        mut inner: R,
        cipher: VaultCipher,
        ciphertext_len: u64,
    ) -> Result<Self, VaultCryptError> {
        let total_plaintext_len = plaintext_size(ciphertext_len)?;
        inner.seek(SeekFrom::Start(0))?;

        let mut header = [0u8; FILE_HEADER_SIZE];
        let mut read = 0;
        while read < FILE_HEADER_SIZE {
            match inner.read(&mut header[read..]) {
                Ok(0) => {
                    return Err(VaultCryptError::InvalidHeaderLength {
                        expected: FILE_HEADER_SIZE,
                        actual: read,
                    });
                }
                Ok(n) => read += n,
                Err(ref e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(VaultCryptError::Io(e)),
            }
        }

        if &header[..RCLONE_MAGIC.len()] != RCLONE_MAGIC {
            return Err(VaultCryptError::InvalidHeaderMagic);
        }

        let mut initial_nonce = [0u8; NONCE_SIZE];
        initial_nonce.copy_from_slice(&header[RCLONE_MAGIC.len()..]);

        Ok(Self {
            inner,
            cipher,
            initial_nonce,
            total_plaintext_len,
            pos: 0,
            loaded_block: None,
            plain_chunk: Vec::new(),
            ct_buf: vec![0u8; CHUNK_CIPHERTEXT_SIZE],
        })
    }

    /// Returns the total decrypted plaintext length in bytes.
    pub fn plaintext_len(&self) -> u64 {
        self.total_plaintext_len
    }

    fn load_block(&mut self, block_index: u64) -> io::Result<()> {
        if self.loaded_block == Some(block_index) {
            return Ok(());
        }

        let chunk_data = CHUNK_DATA_SIZE as u64;
        let block_plain_start = block_index * chunk_data;
        let expected_plain_len = (self.total_plaintext_len - block_plain_start).min(chunk_data);
        let expected_ct_len = (CHUNK_MAC_SIZE as u64 + expected_plain_len) as usize;
        let ct_offset = FILE_HEADER_SIZE as u64 + block_index * (CHUNK_CIPHERTEXT_SIZE as u64);

        self.inner.seek(SeekFrom::Start(ct_offset))?;
        self.inner.read_exact(&mut self.ct_buf[..expected_ct_len])?;

        let decrypted = decrypt_chunk(
            self.cipher.keys(),
            &self.initial_nonce,
            block_index,
            &self.ct_buf[..expected_ct_len],
        )
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;

        self.plain_chunk = decrypted;
        self.loaded_block = Some(block_index);
        Ok(())
    }
}

impl<R: Read + Seek> Read for DecryptingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() || self.pos >= self.total_plaintext_len {
            return Ok(0);
        }

        let chunk_data = CHUNK_DATA_SIZE as u64;
        let block_index = self.pos / chunk_data;
        let in_block = (self.pos % chunk_data) as usize;

        self.load_block(block_index)?;

        let avail = &self.plain_chunk[in_block..];
        let to_copy = buf.len().min(avail.len());
        buf[..to_copy].copy_from_slice(&avail[..to_copy]);
        self.pos += to_copy as u64;
        Ok(to_copy)
    }
}

impl<R: Read + Seek> Seek for DecryptingReader<R> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        let len = i128::from(self.total_plaintext_len);
        let next: i128 = match pos {
            SeekFrom::Start(offset) => i128::from(offset),
            SeekFrom::Current(delta) => i128::from(self.pos) + i128::from(delta),
            SeekFrom::End(delta) => len + i128::from(delta),
        };

        if next < 0 || next > len {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                VaultCryptError::SeekOutOfBounds,
            ));
        }

        self.pos = next as u64;
        Ok(self.pos)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;
    use crate::FilenameEncoding;

    #[test]
    fn chunk_sizes_match_rclone_crypt_spec() {
        assert_eq!(FILE_HEADER_SIZE, 32);
        assert_eq!(CHUNK_DATA_SIZE + CHUNK_MAC_SIZE, 65_552);
        assert_eq!(CHUNK_CIPHERTEXT_SIZE, 65_552);
    }

    #[test]
    fn size_math_round_trips_and_rejects_truncated_mac() {
        for plain in [0u64, 1, 65_535, 65_536, 65_537, 131_072, 300_000] {
            let ct = ciphertext_size(plain);
            assert_eq!(plaintext_size(ct).expect("valid ct size"), plain);
        }
        assert!(plaintext_size(0).is_err());
        assert!(plaintext_size(31).is_err());
        assert!(plaintext_size(33).is_err());
        assert!(plaintext_size(48).is_err()); // header + 16B MAC with 0B data
        assert_eq!(plaintext_size(49).expect("1B plain"), 1);
    }

    #[test]
    fn stream_encrypt_decrypt_round_trip_and_tamper_detection() {
        let cipher =
            VaultCipher::new("test-pass", Some("test-salt"), FilenameEncoding::Base32Hex).unwrap();
        let data: Vec<u8> = (0..150_000u32)
            .map(|i| (i.wrapping_mul(31) ^ (i >> 3)) as u8)
            .collect();

        let mut enc = EncryptingReader::new(Cursor::new(&data), cipher.clone(), [7u8; 24]);
        let mut ct = Vec::new();
        enc.read_to_end(&mut ct).expect("encrypt");
        assert_eq!(ct.len() as u64, ciphertext_size(data.len() as u64));

        let mut dec = DecryptingReader::new(Cursor::new(&ct), cipher.clone(), ct.len() as u64)
            .expect("open decrypt");
        let mut recovered = Vec::new();
        dec.read_to_end(&mut recovered).expect("decrypt");
        assert_eq!(recovered, data);

        // Wrong password
        let bad_pw =
            VaultCipher::new("wrong-pass", Some("test-salt"), FilenameEncoding::Base32Hex).unwrap();
        let mut dec_bad =
            DecryptingReader::new(Cursor::new(&ct), bad_pw, ct.len() as u64).expect("header ok");
        assert!(dec_bad.read_to_end(&mut Vec::new()).is_err());

        // Corrupted magic
        let mut bad_magic = ct.clone();
        bad_magic[0] ^= 1;
        assert!(DecryptingReader::new(
            Cursor::new(&bad_magic),
            cipher.clone(),
            bad_magic.len() as u64
        )
        .is_err());

        // Flipped bit in nonce
        let mut bad_nonce = ct.clone();
        bad_nonce[10] ^= 1;
        let mut dec_nonce = DecryptingReader::new(
            Cursor::new(&bad_nonce),
            cipher.clone(),
            bad_nonce.len() as u64,
        )
        .unwrap();
        assert!(dec_nonce.read_to_end(&mut Vec::new()).is_err());

        // Flipped bit in Poly1305 tag
        let mut bad_tag = ct.clone();
        bad_tag[FILE_HEADER_SIZE] ^= 1;
        let mut dec_tag =
            DecryptingReader::new(Cursor::new(&bad_tag), cipher.clone(), bad_tag.len() as u64)
                .unwrap();
        assert!(dec_tag.read_to_end(&mut Vec::new()).is_err());

        // Flipped bit in ciphertext payload
        let mut bad_body = ct.clone();
        bad_body[FILE_HEADER_SIZE + CHUNK_MAC_SIZE + 100] ^= 1;
        let mut dec_body =
            DecryptingReader::new(Cursor::new(&bad_body), cipher, bad_body.len() as u64).unwrap();
        assert!(dec_body.read_to_end(&mut Vec::new()).is_err());
    }

    #[test]
    fn seal_blob_and_open_blob_round_trip() {
        let cipher =
            VaultCipher::new("thumb-pw", Some("thumb-salt"), FilenameEncoding::Base32Hex).unwrap();
        let nonce = [0x42u8; NONCE_SIZE];
        let payload = vec![0x7Eu8; 100_000]; // larger than 64 KiB single chunk
        let sealed = seal_blob(cipher.keys(), &nonce, &payload).expect("seal");
        assert_eq!(sealed.len(), payload.len() + CHUNK_MAC_SIZE);
        let opened = open_blob(cipher.keys(), &nonce, &sealed).expect("open");
        assert_eq!(opened, payload);

        let mut tampered = sealed.clone();
        tampered[10] ^= 1;
        assert!(open_blob(cipher.keys(), &nonce, &tampered).is_err());
        assert!(seal_blob(cipher.keys(), &nonce, &[]).is_err());
    }
}
