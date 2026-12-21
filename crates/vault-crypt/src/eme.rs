//! Pure-Rust AES-256-EME (Halevi-Rogaway 2003) wide-block mode and PKCS#7 padding.
//!
//! Algorithm follows the `rfjakob/eme` (MIT) specification used by `rclone crypt`.

use aes::cipher::{generic_array::GenericArray, BlockDecrypt, BlockEncrypt, KeyInit};
use aes::Aes256;

use crate::error::VaultCryptError;

pub const BLOCK_SIZE: usize = 16;
pub const MAX_EME_BLOCKS: usize = 128;
pub const MAX_EME_BYTES: usize = BLOCK_SIZE * MAX_EME_BLOCKS;

#[derive(Clone, Copy)]
enum Direction {
    Encrypt,
    Decrypt,
}

fn mult_by_two(input: &[u8; BLOCK_SIZE]) -> [u8; BLOCK_SIZE] {
    let mut out = [0u8; BLOCK_SIZE];
    let msb_mask = 0u8.wrapping_sub(input[BLOCK_SIZE - 1] >> 7);
    out[0] = input[0].wrapping_mul(2) ^ (135u8 & msb_mask);
    for j in 1..BLOCK_SIZE {
        out[j] = input[j].wrapping_mul(2).wrapping_add(input[j - 1] >> 7);
    }
    out
}

fn xor_block(dst: &mut [u8], a: &[u8], b: &[u8]) {
    for ((d, x), y) in dst.iter_mut().zip(a.iter()).zip(b.iter()) {
        *d = x ^ y;
    }
}

fn aes_transform(cipher: &Aes256, block: &mut [u8], dir: Direction) {
    let ga = GenericArray::from_mut_slice(block);
    match dir {
        Direction::Encrypt => cipher.encrypt_block(ga),
        Direction::Decrypt => cipher.decrypt_block(ga),
    }
}

fn tabulate_l(cipher: &Aes256, m: usize) -> Vec<[u8; BLOCK_SIZE]> {
    let mut li = [0u8; BLOCK_SIZE];
    cipher.encrypt_block(GenericArray::from_mut_slice(&mut li));
    let mut table = Vec::with_capacity(m);
    for _ in 0..m {
        li = mult_by_two(&li);
        table.push(li);
    }
    table
}

fn transform(
    key: &[u8; 32],
    tweak: &[u8; BLOCK_SIZE],
    input: &[u8],
    dir: Direction,
) -> Result<Vec<u8>, VaultCryptError> {
    if input.is_empty() || input.len() > MAX_EME_BYTES || !input.len().is_multiple_of(BLOCK_SIZE) {
        return Err(VaultCryptError::InvalidFilenameLength(input.len()));
    }

    let cipher = Aes256::new(GenericArray::from_slice(key));
    let m = input.len() / BLOCK_SIZE;
    let l_table = tabulate_l(&cipher, m);
    let mut out = vec![0u8; input.len()];

    // Pass 1: PPPj = AES(K, Pj XOR L[j])
    for (j, l_j) in l_table.iter().enumerate() {
        let start = j * BLOCK_SIZE;
        let end = start + BLOCK_SIZE;
        xor_block(&mut out[start..end], &input[start..end], l_j);
        aes_transform(&cipher, &mut out[start..end], dir);
    }

    // MP = (XOR PPPj) XOR T
    let mut mp = [0u8; BLOCK_SIZE];
    xor_block(&mut mp, &out[0..BLOCK_SIZE], tweak);
    for j in 1..m {
        let start = j * BLOCK_SIZE;
        let end = start + BLOCK_SIZE;
        let prev = mp;
        xor_block(&mut mp, &prev, &out[start..end]);
    }

    // MC = AES(K, MP)
    let mut mc = mp;
    aes_transform(&cipher, &mut mc, dir);

    // M = MP XOR MC; CCCj = 2^(j-1)*M XOR PPPj for j >= 1
    let mut m_val = [0u8; BLOCK_SIZE];
    xor_block(&mut m_val, &mp, &mc);
    for j in 1..m {
        m_val = mult_by_two(&m_val);
        let start = j * BLOCK_SIZE;
        let end = start + BLOCK_SIZE;
        for (dst, mv) in out[start..end].iter_mut().zip(m_val.iter()) {
            *dst ^= mv;
        }
    }

    // CCC1 = (XOR_{j>=1} CCCj) XOR T XOR MC
    let mut ccc1 = [0u8; BLOCK_SIZE];
    xor_block(&mut ccc1, &mc, tweak);
    for j in 1..m {
        let start = j * BLOCK_SIZE;
        let end = start + BLOCK_SIZE;
        let prev = ccc1;
        xor_block(&mut ccc1, &prev, &out[start..end]);
    }
    out[0..BLOCK_SIZE].copy_from_slice(&ccc1);

    // Pass 2: Cj = AES(K, CCCj) XOR L[j]
    for (j, l_j) in l_table.iter().enumerate() {
        let start = j * BLOCK_SIZE;
        let end = start + BLOCK_SIZE;
        aes_transform(&cipher, &mut out[start..end], dir);
        for (dst, lv) in out[start..end].iter_mut().zip(l_j.iter()) {
            *dst ^= lv;
        }
    }

    Ok(out)
}

/// Encrypts a 16-byte-aligned buffer (`16..=2048` bytes) with AES-256-EME.
pub fn eme_encrypt(
    key: &[u8; 32],
    tweak: &[u8; BLOCK_SIZE],
    plaintext: &[u8],
) -> Result<Vec<u8>, VaultCryptError> {
    transform(key, tweak, plaintext, Direction::Encrypt)
}

/// Decrypts a 16-byte-aligned buffer (`16..=2048` bytes) with AES-256-EME.
pub fn eme_decrypt(
    key: &[u8; 32],
    tweak: &[u8; BLOCK_SIZE],
    ciphertext: &[u8],
) -> Result<Vec<u8>, VaultCryptError> {
    transform(key, tweak, ciphertext, Direction::Decrypt)
}

/// Applies PKCS#7 padding to a 16-byte block boundary (always adds `1..=16` bytes).
pub fn pkcs7_pad(input: &[u8]) -> Vec<u8> {
    let pad_len = BLOCK_SIZE - (input.len() % BLOCK_SIZE);
    let mut out = Vec::with_capacity(input.len() + pad_len);
    out.extend_from_slice(input);
    out.resize(input.len() + pad_len, pad_len as u8);
    out
}

/// Verifies and removes PKCS#7 padding for a 16-byte block size.
pub fn pkcs7_unpad(padded: &[u8]) -> Result<&[u8], VaultCryptError> {
    if padded.is_empty() || !padded.len().is_multiple_of(BLOCK_SIZE) {
        return Err(VaultCryptError::InvalidPadding);
    }
    let pad_len = padded[padded.len() - 1] as usize;
    if pad_len == 0 || pad_len > BLOCK_SIZE || pad_len > padded.len() {
        return Err(VaultCryptError::InvalidPadding);
    }
    let start = padded.len() - pad_len;
    let mut diff = 0u8;
    for &b in &padded[start..] {
        diff |= b ^ (pad_len as u8);
    }
    if diff != 0 {
        return Err(VaultCryptError::InvalidPadding);
    }
    Ok(&padded[..start])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eme_round_trip_single_and_multi_block() {
        let key = [0x42u8; 32];
        let tweak = [0x24u8; 16];
        for blocks in [1usize, 2, 5, 128] {
            let mut plain = vec![0u8; blocks * BLOCK_SIZE];
            for (i, b) in plain.iter_mut().enumerate() {
                *b = (i as u8).wrapping_mul(37).wrapping_add(13);
            }
            let ct = eme_encrypt(&key, &tweak, &plain).expect("encrypt");
            assert_ne!(ct, plain);
            let dec = eme_decrypt(&key, &tweak, &ct).expect("decrypt");
            assert_eq!(dec, plain);
        }
    }

    #[test]
    fn eme_rejects_invalid_lengths() {
        let key = [0u8; 32];
        let tweak = [0u8; 16];
        assert!(eme_encrypt(&key, &tweak, &[]).is_err());
        assert!(eme_encrypt(&key, &tweak, &[0u8; 15]).is_err());
        assert!(eme_encrypt(&key, &tweak, &[0u8; MAX_EME_BYTES + 16]).is_err());
    }

    #[test]
    fn pkcs7_round_trip_and_rejects_bad_padding() {
        for len in [0usize, 1, 15, 16, 17, 32] {
            let data = vec![0xABu8; len];
            let padded = pkcs7_pad(&data);
            assert_eq!(padded.len() % BLOCK_SIZE, 0);
            assert!(padded.len() > len);
            let unpadded = pkcs7_unpad(&padded).expect("unpad");
            assert_eq!(unpadded, data.as_slice());
        }
        assert!(pkcs7_unpad(&[0u8; 16]).is_err());
        assert!(pkcs7_unpad(&[0u8; 15]).is_err());
        let mut bad = pkcs7_pad(b"hello");
        let last = bad.len() - 1;
        bad[last - 1] ^= 1;
        assert!(pkcs7_unpad(&bad).is_err());
    }
}
