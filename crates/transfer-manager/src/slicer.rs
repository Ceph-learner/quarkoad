//! Zero-temp-disk streaming ciphertext hashing and O(1) seekable part slicing.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use md5::{Digest as _, Md5};
use sha1::Sha1;
use tokio_util::sync::CancellationToken;
use vault_crypt::{
    ciphertext_size, encrypt_chunk, EncryptingReader, VaultCipher, CHUNK_CIPHERTEXT_SIZE,
    CHUNK_DATA_SIZE, FILE_HEADER_SIZE, NONCE_SIZE, RCLONE_MAGIC,
};

use crate::error::TransferError;
use crate::sha1_ctx::{Sha1CtxTracker, Sha1Snapshot};

/// Pre-computed hashes over the **encrypted** byte stream (no temporary ciphertext file).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncryptedFileHashes {
    pub plaintext_size: u64,
    pub ciphertext_size: u64,
    pub md5_hex: String,
    pub sha1_hex: String,
}

/// Streams a local plaintext file through `EncryptingReader` in memory to compute ciphertext MD5/SHA1.
///
/// Never writes any temporary encrypted file to disk; RAM usage stays bounded under ~256 KiB.
pub fn compute_encrypted_hashes(
    local_path: &Path,
    cipher: &VaultCipher,
    initial_nonce: &[u8; NONCE_SIZE],
) -> Result<EncryptedFileHashes, TransferError> {
    let cancel = CancellationToken::new();
    compute_encrypted_hashes_cancellable(local_path, cipher, initial_nonce, &cancel)
}

/// Cancellable variant of [`compute_encrypted_hashes`] that checks `cancel` on every 64 KiB read.
pub fn compute_encrypted_hashes_cancellable(
    local_path: &Path,
    cipher: &VaultCipher,
    initial_nonce: &[u8; NONCE_SIZE],
    cancel: &CancellationToken,
) -> Result<EncryptedFileHashes, TransferError> {
    compute_encrypted_hashes_with_progress(local_path, cipher, initial_nonce, cancel, |_, _| {})
}

/// Computes encrypted MD5/SHA1 hashes while reporting `(processed_bytes, total_ciphertext_bytes)`.
pub fn compute_encrypted_hashes_with_progress(
    local_path: &Path,
    cipher: &VaultCipher,
    initial_nonce: &[u8; NONCE_SIZE],
    cancel: &CancellationToken,
    on_progress: impl FnMut(u64, u64),
) -> Result<EncryptedFileHashes, TransferError> {
    let (hashes, _) = compute_encrypted_hashes_and_part_ctxs(
        local_path,
        cipher,
        initial_nonce,
        0,
        cancel,
        on_progress,
    )?;
    Ok(hashes)
}

/// Computes encrypted MD5/SHA1 hashes and 64-byte-aligned pre-part `Sha1Snapshot`s in one pass.
///
/// Returned `part_snapshots[k]` is the SHA-1 state right before 1-indexed part `k + 1`
/// (`part_snapshots[0]` is empty/initial, `part_snapshots[1]` is the state after Part 1).
/// Returns an empty `Vec` when `part_size == 0` or not divisible by 64.
pub fn compute_encrypted_hashes_and_part_ctxs(
    local_path: &Path,
    cipher: &VaultCipher,
    initial_nonce: &[u8; NONCE_SIZE],
    part_size: u64,
    cancel: &CancellationToken,
    mut on_progress: impl FnMut(u64, u64),
) -> Result<(EncryptedFileHashes, Vec<Sha1Snapshot>), TransferError> {
    let file = File::open(local_path)?;
    let plaintext_len = file.metadata()?.len();
    let expected_ct_len = ciphertext_size(plaintext_len);

    let mut reader = EncryptingReader::new(file, cipher.clone(), *initial_nonce);
    let mut buf = vec![0u8; CHUNK_DATA_SIZE];
    let mut md5 = Md5::new();
    let mut sha1 = Sha1::new();
    let track_ctx = part_size > 0 && part_size.is_multiple_of(64);
    let mut ctx_tracker = Sha1CtxTracker::new();
    let mut part_snapshots = Vec::new();
    if track_ctx {
        if let Some(s) = ctx_tracker.snapshot_aligned() {
            part_snapshots.push(s);
        }
    }
    let mut next_boundary = part_size;
    let mut total_read = 0u64;
    let mut last_reported = 0u64;
    const REPORT_INTERVAL_BYTES: u64 = 4 * 1024 * 1024;

    loop {
        if cancel.is_cancelled() {
            return Err(TransferError::Paused);
        }
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        md5.update(&buf[..n]);
        sha1.update(&buf[..n]);
        if track_ctx {
            let mut offset = 0usize;
            while offset < n {
                let current_pos = total_read + offset as u64;
                let to_boundary = next_boundary.saturating_sub(current_pos);
                let step = (n - offset).min(to_boundary as usize);
                let chunk_step = if step == 0 { n - offset } else { step };
                ctx_tracker.update(&buf[offset..offset + chunk_step]);
                offset += chunk_step;
                let after_pos = total_read + offset as u64;
                if after_pos == next_boundary && after_pos < expected_ct_len {
                    if let Some(snap) = ctx_tracker.snapshot_aligned() {
                        part_snapshots.push(snap);
                    }
                    next_boundary = next_boundary.saturating_add(part_size);
                }
            }
        }
        total_read += n as u64;
        if total_read.saturating_sub(last_reported) >= REPORT_INTERVAL_BYTES {
            last_reported = total_read;
            on_progress(total_read, expected_ct_len);
        }
    }

    if total_read != expected_ct_len {
        return Err(TransferError::InvalidTask(format!(
            "encrypted length mismatch: expected {expected_ct_len}, got {total_read}"
        )));
    }
    on_progress(total_read, expected_ct_len);

    Ok((
        EncryptedFileHashes {
            plaintext_size: plaintext_len,
            ciphertext_size: expected_ct_len,
            md5_hex: data_encoding::HEXLOWER.encode(&md5.finalize()),
            sha1_hex: data_encoding::HEXLOWER.encode(&sha1.finalize()),
        },
        part_snapshots,
    ))
}

/// Produces the exact encrypted bytes in `[ct_start, ct_start + ct_len)` directly via O(1) seek.
///
/// Allows multipart upload resume and arbitrary part sizes without creating temporary files.
pub fn read_ciphertext_window(
    local_path: &Path,
    cipher: &VaultCipher,
    initial_nonce: &[u8; NONCE_SIZE],
    plaintext_size: u64,
    ct_start: u64,
    ct_len: usize,
) -> Result<Vec<u8>, TransferError> {
    let total_ct = ciphertext_size(plaintext_size);
    let ct_end = ct_start
        .checked_add(ct_len as u64)
        .ok_or_else(|| TransferError::InvalidTask("ciphertext window overflow".to_owned()))?;
    if ct_end > total_ct {
        return Err(TransferError::InvalidTask(format!(
            "ciphertext window {ct_start}..{ct_end} exceeds total {total_ct}"
        )));
    }

    let mut out = Vec::with_capacity(ct_len);
    let mut pos = ct_start;

    if pos < FILE_HEADER_SIZE as u64 && pos < ct_end {
        let mut header = [0u8; FILE_HEADER_SIZE];
        header[..RCLONE_MAGIC.len()].copy_from_slice(RCLONE_MAGIC);
        header[RCLONE_MAGIC.len()..].copy_from_slice(initial_nonce);

        let h_start = pos as usize;
        let h_end = (ct_end.min(FILE_HEADER_SIZE as u64)) as usize;
        out.extend_from_slice(&header[h_start..h_end]);
        pos = h_end as u64;
    }

    if pos < ct_end {
        let mut file = File::open(local_path)?;
        let mut plain_buf = vec![0u8; CHUNK_DATA_SIZE];

        while pos < ct_end {
            let body_off = pos - FILE_HEADER_SIZE as u64;
            let block_idx = body_off / CHUNK_CIPHERTEXT_SIZE as u64;
            let in_block = (body_off % CHUNK_CIPHERTEXT_SIZE as u64) as usize;
            let block_plain_start = block_idx * CHUNK_DATA_SIZE as u64;
            let block_plain_len =
                (plaintext_size - block_plain_start).min(CHUNK_DATA_SIZE as u64) as usize;

            file.seek(SeekFrom::Start(block_plain_start))?;
            file.read_exact(&mut plain_buf[..block_plain_len])?;

            let encrypted = encrypt_chunk(
                cipher.keys(),
                initial_nonce,
                block_idx,
                &plain_buf[..block_plain_len],
            )?;

            let avail = encrypted.len() - in_block;
            let copy_len = avail.min((ct_end - pos) as usize);
            out.extend_from_slice(&encrypted[in_block..in_block + copy_len]);
            pos += copy_len as u64;
        }
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    use vault_crypt::FilenameEncoding;

    use super::*;

    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

    #[test]
    fn window_slicer_matches_streaming_encrypter_at_unaligned_boundaries() {
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("quarkoad-slicer-{}-{seq}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("sample.bin");

        let plain: Vec<u8> = (0..200_000u32)
            .map(|i| (i.wrapping_mul(73) ^ (i >> 5)) as u8)
            .collect();
        fs::write(&path, &plain).unwrap();

        let cipher =
            VaultCipher::new("slice-pw", Some("slice-salt"), FilenameEncoding::Base32Hex).unwrap();
        let nonce = [0x11u8; NONCE_SIZE];

        let mut full_stream = Vec::new();
        EncryptingReader::new(File::open(&path).unwrap(), cipher.clone(), nonce)
            .read_to_end(&mut full_stream)
            .unwrap();

        let hashes = compute_encrypted_hashes(&path, &cipher, &nonce).unwrap();
        assert_eq!(hashes.plaintext_size, plain.len() as u64);
        assert_eq!(hashes.ciphertext_size, full_stream.len() as u64);

        let splits = [
            0u64,
            17,
            32,
            1_000,
            70_000,
            150_000,
            full_stream.len() as u64,
        ];
        let mut reassembled = Vec::new();
        for win in splits.windows(2) {
            let start = win[0];
            let len = (win[1] - win[0]) as usize;
            let part =
                read_ciphertext_window(&path, &cipher, &nonce, plain.len() as u64, start, len)
                    .unwrap();
            reassembled.extend_from_slice(&part);
        }
        assert_eq!(reassembled, full_stream);

        let _ = fs::remove_dir_all(&dir);
    }
}
