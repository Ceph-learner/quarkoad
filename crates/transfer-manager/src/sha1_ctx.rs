//! Incremental FIPS 180-4 SHA-1 state tracker for Alibaba OSS `x-oss-hash-ctx` verification.

use serde_json::{json, Value};

/// Snapshot of unpadded SHA-1 internal state registers at a 64-byte block boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sha1Snapshot {
    pub h: [u32; 5],
    pub nl: u32,
    pub nh: u32,
}

impl Sha1Snapshot {
    /// Encodes the snapshot as the Base64 JSON format expected by OSS `x-oss-hash-ctx`.
    pub fn to_oss_hash_ctx_base64(&self) -> String {
        let payload = json!({
            "hash_type": "sha1",
            "h0": self.h[0].to_string(),
            "h1": self.h[1].to_string(),
            "h2": self.h[2].to_string(),
            "h3": self.h[3].to_string(),
            "h4": self.h[4].to_string(),
            "Nl": self.nl.to_string(),
            "Nh": self.nh.to_string(),
            "data": "",
        });
        data_encoding::BASE64.encode(payload.to_string().as_bytes())
    }

    /// Returns `true` iff `server_b64` decodes to the exact same unpadded SHA-1 state.
    pub fn matches_server_ctx(&self, server_b64: &str) -> bool {
        let Ok(raw) = data_encoding::BASE64.decode(server_b64.trim().as_bytes()) else {
            return false;
        };
        let Ok(val) = serde_json::from_slice::<Value>(&raw) else {
            return false;
        };
        if let Some(ht) = val.get("hash_type").and_then(Value::as_str) {
            if !ht.eq_ignore_ascii_case("sha1") {
                return false;
            }
        }
        if let Some(data) = val.get("data").and_then(Value::as_str) {
            if !data.is_empty() {
                return false;
            }
        }
        let parse_u32 = |key: &str| -> Option<u32> {
            let v = val.get(key)?;
            match v {
                Value::Number(n) => n.as_u64().and_then(|x| u32::try_from(x).ok()),
                Value::String(s) => s.trim().parse::<u32>().ok(),
                _ => None,
            }
        };
        Some(self.h[0]) == parse_u32("h0")
            && Some(self.h[1]) == parse_u32("h1")
            && Some(self.h[2]) == parse_u32("h2")
            && Some(self.h[3]) == parse_u32("h3")
            && Some(self.h[4]) == parse_u32("h4")
            && Some(self.nl) == parse_u32("Nl")
            && Some(self.nh) == parse_u32("Nh")
    }
}

/// Pure-Rust streaming SHA-1 state tracker supporting block-aligned context snapshots.
#[derive(Debug, Clone)]
pub struct Sha1CtxTracker {
    h: [u32; 5],
    buf: [u8; 64],
    buf_len: usize,
    total_bytes: u64,
}

impl Default for Sha1CtxTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha1CtxTracker {
    pub fn new() -> Self {
        Self {
            h: [
                0x6745_2301,
                0xefcd_ab89,
                0x98ba_dcfe,
                0x1032_5476,
                0xc3d2_e1f0,
            ],
            buf: [0u8; 64],
            buf_len: 0,
            total_bytes: 0,
        }
    }

    pub fn update(&mut self, mut data: &[u8]) {
        self.total_bytes = self.total_bytes.wrapping_add(data.len() as u64);
        while !data.is_empty() {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                compress_block(&mut self.h, &self.buf);
                self.buf_len = 0;
            }
        }
    }

    /// Snapshots internal SHA-1 state if `total_bytes` is an exact multiple of 64 bytes.
    pub fn snapshot_aligned(&self) -> Option<Sha1Snapshot> {
        if self.buf_len != 0 {
            return None;
        }
        let total_bits = self.total_bytes.wrapping_mul(8);
        Some(Sha1Snapshot {
            h: self.h,
            nl: total_bits as u32,
            nh: (total_bits >> 32) as u32,
        })
    }

    #[cfg(test)]
    pub fn finalize(&self) -> [u8; 20] {
        let mut clone = self.clone();
        let total_bits = clone.total_bytes.wrapping_mul(8);
        clone.update(&[0x80]);
        let pad_len = if clone.buf_len <= 56 {
            56 - clone.buf_len
        } else {
            120 - clone.buf_len
        };
        let zeros = [0u8; 64];
        let mut left = pad_len;
        while left > 0 {
            let step = left.min(64);
            clone.update(&zeros[..step]);
            left -= step;
        }
        clone.update(&total_bits.to_be_bytes());
        let mut out = [0u8; 20];
        for (i, word) in clone.h.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        out
    }
}

fn compress_block(state: &mut [u32; 5], block: &[u8; 64]) {
    let mut w = [0u32; 80];
    for (i, slot) in w.iter_mut().take(16).enumerate() {
        *slot = u32::from_be_bytes([
            block[i * 4],
            block[i * 4 + 1],
            block[i * 4 + 2],
            block[i * 4 + 3],
        ]);
    }
    for i in 16..80 {
        w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
    }

    let mut a = state[0];
    let mut b = state[1];
    let mut c = state[2];
    let mut d = state[3];
    let mut e = state[4];

    for (i, &wi) in w.iter().enumerate() {
        let (f, k) = match i {
            0..=19 => ((b & c) | ((!b) & d), 0x5a82_7999u32),
            20..=39 => (b ^ c ^ d, 0x6ed9_eba1u32),
            40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1b_bcdcu32),
            _ => (b ^ c ^ d, 0xca62_c1d6u32),
        };
        let temp = a
            .rotate_left(5)
            .wrapping_add(f)
            .wrapping_add(e)
            .wrapping_add(k)
            .wrapping_add(wi);
        e = d;
        d = c;
        c = b.rotate_left(30);
        b = a;
        a = temp;
    }

    state[0] = state[0].wrapping_add(a);
    state[1] = state[1].wrapping_add(b);
    state[2] = state[2].wrapping_add(c);
    state[3] = state[3].wrapping_add(d);
    state[4] = state[4].wrapping_add(e);
}

#[cfg(test)]
mod tests {
    use sha1::{Digest as _, Sha1};

    use super::*;

    #[test]
    fn tracker_matches_sha1_crate_across_boundary_sizes() {
        for len in [0usize, 1, 63, 64, 65, 65_536, 5 * 1024 * 1024] {
            let data: Vec<u8> = (0..len)
                .map(|i| (i.wrapping_mul(37) ^ (i >> 3)) as u8)
                .collect();
            let mut tracker = Sha1CtxTracker::new();
            for chunk in data.chunks(16_384) {
                tracker.update(chunk);
            }
            let expected = Sha1::digest(&data);
            assert_eq!(&tracker.finalize()[..], &expected[..], "mismatch at {len}");
        }
    }

    #[test]
    fn oss_hash_ctx_round_trips_and_accepts_numeric_or_string_fields() {
        let mut tracker = Sha1CtxTracker::new();
        tracker.update(&[0xABu8; 128]);
        let snap = tracker.snapshot_aligned().expect("128B is block-aligned");
        let b64 = snap.to_oss_hash_ctx_base64();
        assert!(snap.matches_server_ctx(&b64));

        // Numeric JSON representation from some OSS gateways must also match.
        let numeric_json = json!({
            "hash_type": "sha1",
            "h0": snap.h[0],
            "h1": snap.h[1],
            "h2": snap.h[2],
            "h3": snap.h[3],
            "h4": snap.h[4],
            "Nl": snap.nl,
            "Nh": snap.nh,
        });
        let numeric_b64 = data_encoding::BASE64.encode(numeric_json.to_string().as_bytes());
        assert!(snap.matches_server_ctx(&numeric_b64));

        assert!(!snap.matches_server_ctx("not-valid-base64-json"));
        let mut wrong = snap;
        wrong.h[0] ^= 1;
        assert!(!wrong.matches_server_ctx(&b64));

        tracker.update(&[1u8]);
        assert!(tracker.snapshot_aligned().is_none());
    }
}
