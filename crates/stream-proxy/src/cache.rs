//! Dual-layer ciphertext-only LRU cache (L1 memory + L2 disk) and runtime metrics.
//!
//! Security invariant: BOTH layers store exclusively un-decrypted ciphertext chunks
//! (`<= CHUNK_CIPHERTEXT_SIZE`) and raw 32-byte encrypted file headers (`hdr.enc`).
//! Plaintext bytes are NEVER stored in cache and NEVER written to disk.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use sha1::{Digest as _, Sha1};
use vault_crypt::{CHUNK_CIPHERTEXT_SIZE, FILE_HEADER_SIZE};

const MAX_HEADER_ENTRIES: usize = 256;

/// Atomic diagnostic counters shared across proxy tasks.
#[derive(Default)]
pub struct ProxyMetrics {
    pub l1_hits: AtomicU64,
    pub l1_misses: AtomicU64,
    pub l2_hits: AtomicU64,
    pub l2_misses: AtomicU64,
    pub upstream_bytes: AtomicU64,
    pub decrypted_bytes: AtomicU64,
    pub active_streams: AtomicUsize,
    pub prefetch_cancelled: AtomicU64,
    pub requests_total: AtomicU64,
}

/// Serializable diagnostics snapshot exposed to the desktop UI.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyDiagnostics {
    pub port: u16,
    pub l1_used_bytes: usize,
    pub l1_max_bytes: usize,
    pub l1_hits: u64,
    pub l1_misses: u64,
    pub l2_used_bytes: u64,
    pub l2_max_bytes: u64,
    pub l2_hits: u64,
    pub l2_misses: u64,
    pub l2_clear_on_exit: bool,
    pub l2_dir: Option<String>,
    pub upstream_bytes: u64,
    pub decrypted_bytes: u64,
    pub active_streams: usize,
    pub prefetch_cancelled: u64,
    pub requests_total: u64,
}

type ChunkKey = (String, u64);

struct L1Inner {
    max_bytes: usize,
    used_bytes: usize,
    next_seq: u64,
    chunks: HashMap<ChunkKey, (Arc<Vec<u8>>, u64)>,
    lru: BTreeMap<u64, ChunkKey>,
    headers: HashMap<String, ([u8; FILE_HEADER_SIZE], u64)>,
    header_lru: BTreeMap<u64, String>,
}

/// Bounded in-memory LRU cache holding raw ciphertext chunks and 32-byte file headers.
pub struct L1CipherCache {
    inner: Mutex<L1Inner>,
}

impl L1CipherCache {
    /// Creates an empty L1 cache capped at `max_bytes`.
    pub fn new(max_bytes: usize) -> Self {
        Self {
            inner: Mutex::new(L1Inner {
                max_bytes,
                used_bytes: 0,
                next_seq: 1,
                chunks: HashMap::new(),
                lru: BTreeMap::new(),
                headers: HashMap::new(),
                header_lru: BTreeMap::new(),
            }),
        }
    }

    pub fn get(&self, fid: &str, block_index: u64) -> Option<Arc<Vec<u8>>> {
        let mut inner = self.inner.lock().ok()?;
        let key = (fid.to_owned(), block_index);
        let (data, old_seq) = inner.chunks.get(&key)?.clone();
        let new_seq = inner.next_seq;
        inner.next_seq += 1;
        inner.lru.remove(&old_seq);
        inner.lru.insert(new_seq, key.clone());
        if let Some(entry) = inner.chunks.get_mut(&key) {
            entry.1 = new_seq;
        }
        Some(data)
    }

    pub fn contains(&self, fid: &str, block_index: u64) -> bool {
        self.inner
            .lock()
            .map(|inner| inner.chunks.contains_key(&(fid.to_owned(), block_index)))
            .unwrap_or(false)
    }

    pub fn insert(&self, fid: &str, block_index: u64, data: Arc<Vec<u8>>) {
        if data.is_empty() || data.len() > CHUNK_CIPHERTEXT_SIZE {
            return;
        }
        let Ok(mut inner) = self.inner.lock() else {
            return;
        };
        if inner.max_bytes == 0 || data.len() > inner.max_bytes {
            return;
        }
        let key = (fid.to_owned(), block_index);
        if let Some((prev, old_seq)) = inner.chunks.remove(&key) {
            inner.used_bytes = inner.used_bytes.saturating_sub(prev.len());
            inner.lru.remove(&old_seq);
        }
        while inner.used_bytes + data.len() > inner.max_bytes {
            let Some((_, victim_key)) = inner.lru.pop_first() else {
                break;
            };
            if let Some((victim, _)) = inner.chunks.remove(&victim_key) {
                inner.used_bytes = inner.used_bytes.saturating_sub(victim.len());
            }
        }
        let seq = inner.next_seq;
        inner.next_seq += 1;
        inner.used_bytes += data.len();
        inner.lru.insert(seq, key.clone());
        inner.chunks.insert(key, (data, seq));
    }

    pub fn get_header(&self, fid: &str) -> Option<[u8; FILE_HEADER_SIZE]> {
        let mut inner = self.inner.lock().ok()?;
        let (hdr, old_seq) = *inner.headers.get(fid)?;
        let new_seq = inner.next_seq;
        inner.next_seq += 1;
        inner.header_lru.remove(&old_seq);
        inner.header_lru.insert(new_seq, fid.to_owned());
        if let Some(entry) = inner.headers.get_mut(fid) {
            entry.1 = new_seq;
        }
        Some(hdr)
    }

    pub fn insert_header(&self, fid: &str, header: [u8; FILE_HEADER_SIZE]) {
        let Ok(mut inner) = self.inner.lock() else {
            return;
        };
        if let Some((_, old_seq)) = inner.headers.remove(fid) {
            inner.header_lru.remove(&old_seq);
        }
        while inner.headers.len() >= MAX_HEADER_ENTRIES {
            let Some((_, victim)) = inner.header_lru.pop_first() else {
                break;
            };
            inner.headers.remove(&victim);
        }
        let seq = inner.next_seq;
        inner.next_seq += 1;
        inner.header_lru.insert(seq, fid.to_owned());
        inner.headers.insert(fid.to_owned(), (header, seq));
    }

    pub fn set_max_bytes(&self, max_bytes: usize) {
        let Ok(mut inner) = self.inner.lock() else {
            return;
        };
        inner.max_bytes = max_bytes;
        while inner.used_bytes > inner.max_bytes {
            let Some((_, victim_key)) = inner.lru.pop_first() else {
                break;
            };
            if let Some((victim, _)) = inner.chunks.remove(&victim_key) {
                inner.used_bytes = inner.used_bytes.saturating_sub(victim.len());
            }
        }
    }

    pub fn clear(&self) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.chunks.clear();
            inner.lru.clear();
            inner.headers.clear();
            inner.header_lru.clear();
            inner.used_bytes = 0;
        }
    }

    pub fn stats(&self) -> (usize, usize) {
        self.inner
            .lock()
            .map(|inner| (inner.used_bytes, inner.max_bytes))
            .unwrap_or((0, 0))
    }
}

struct L2Inner {
    dir: PathBuf,
    max_bytes: u64,
    clear_on_exit: bool,
    used_bytes: u64,
    next_seq: u64,
    files: HashMap<PathBuf, (u64, u64)>,
    lru: BTreeMap<u64, PathBuf>,
}

/// Bounded ciphertext-only disk LRU cache using hashed directory names and atomic writes.
pub struct L2DiskCache {
    inner: Arc<Mutex<L2Inner>>,
}

impl L2DiskCache {
    /// Opens (or initializes) an L2 ciphertext cache directory and enforces `max_bytes`.
    pub fn open(dir: PathBuf, max_bytes: u64, clear_on_exit: bool) -> std::io::Result<Self> {
        fs::create_dir_all(&dir)?;

        let mut existing: Vec<(SystemTime, PathBuf, u64)> = Vec::new();
        collect_enc_files(&dir, &mut existing)?;
        existing.sort_by_key(|(mtime, _, _)| *mtime);

        let mut inner = L2Inner {
            dir,
            max_bytes,
            clear_on_exit,
            used_bytes: 0,
            next_seq: 1,
            files: HashMap::new(),
            lru: BTreeMap::new(),
        };
        for (_, path, size) in existing {
            let seq = inner.next_seq;
            inner.next_seq += 1;
            inner.used_bytes = inner.used_bytes.saturating_add(size);
            inner.lru.insert(seq, path.clone());
            inner.files.insert(path, (size, seq));
        }
        evict_l2_to_budget(&mut inner);
        Ok(Self {
            inner: Arc::new(Mutex::new(inner)),
        })
    }

    /// Creates the directory and returns immediately while indexing existing `.enc` files on a background thread.
    pub fn open_lazy(dir: PathBuf, max_bytes: u64, clear_on_exit: bool) -> std::io::Result<Self> {
        fs::create_dir_all(&dir)?;
        let inner = Arc::new(Mutex::new(L2Inner {
            dir: dir.clone(),
            max_bytes,
            clear_on_exit,
            used_bytes: 0,
            next_seq: 1,
            files: HashMap::new(),
            lru: BTreeMap::new(),
        }));
        let inner_bg = inner.clone();
        let _ = std::thread::Builder::new()
            .name("quarkoad-l2-scan".to_owned())
            .spawn(move || {
                let mut existing: Vec<(SystemTime, PathBuf, u64)> = Vec::new();
                if collect_enc_files(&dir, &mut existing).is_err() {
                    return;
                }
                existing.sort_by_key(|(mtime, _, _)| *mtime);
                let Ok(mut guard) = inner_bg.lock() else {
                    return;
                };
                for (_, path, size) in existing {
                    if guard.files.contains_key(&path) {
                        continue;
                    }
                    let seq = guard.next_seq;
                    guard.next_seq += 1;
                    guard.used_bytes = guard.used_bytes.saturating_add(size);
                    guard.lru.insert(seq, path.clone());
                    guard.files.insert(path, (size, seq));
                }
                evict_l2_to_budget(&mut guard);
            });
        Ok(Self { inner })
    }

    pub fn dir_path(&self) -> Option<PathBuf> {
        self.inner.lock().ok().map(|inner| inner.dir.clone())
    }

    pub fn stats(&self) -> (u64, u64, bool) {
        self.inner
            .lock()
            .map(|inner| (inner.used_bytes, inner.max_bytes, inner.clear_on_exit))
            .unwrap_or((0, 0, false))
    }

    pub fn clear_on_exit(&self) -> bool {
        self.inner
            .lock()
            .map(|inner| inner.clear_on_exit)
            .unwrap_or(false)
    }

    pub fn get_chunk(&self, fid: &str, block_index: u64) -> Option<Vec<u8>> {
        let mut inner = self.inner.lock().ok()?;
        let path = chunk_path(&inner.dir, fid, block_index);
        read_and_touch(&mut inner, &path)
    }

    pub fn get_header(&self, fid: &str) -> Option<[u8; FILE_HEADER_SIZE]> {
        let mut inner = self.inner.lock().ok()?;
        let path = header_path(&inner.dir, fid);
        let bytes = read_and_touch(&mut inner, &path)?;
        bytes.try_into().ok()
    }

    pub fn put_chunk(&self, fid: &str, block_index: u64, data: &[u8]) -> std::io::Result<()> {
        if data.is_empty() || data.len() > CHUNK_CIPHERTEXT_SIZE {
            return Ok(());
        }
        let Ok(mut inner) = self.inner.lock() else {
            return Ok(());
        };
        let path = chunk_path(&inner.dir, fid, block_index);
        write_atomic_and_track(&mut inner, &path, data)
    }

    pub fn put_header(&self, fid: &str, header: &[u8; FILE_HEADER_SIZE]) -> std::io::Result<()> {
        let Ok(mut inner) = self.inner.lock() else {
            return Ok(());
        };
        let path = header_path(&inner.dir, fid);
        write_atomic_and_track(&mut inner, &path, header)
    }

    pub fn set_limits(&self, max_bytes: u64, clear_on_exit: bool) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.max_bytes = max_bytes;
            inner.clear_on_exit = clear_on_exit;
            evict_l2_to_budget(&mut inner);
        }
    }

    pub fn clear(&self) -> std::io::Result<()> {
        let Ok(mut inner) = self.inner.lock() else {
            return Ok(());
        };
        if inner.dir.exists() {
            for entry in fs::read_dir(&inner.dir)? {
                let entry = entry?;
                let path = entry.path();
                if path.is_dir() {
                    let _ = fs::remove_dir_all(&path);
                } else {
                    let _ = fs::remove_file(&path);
                }
            }
        }
        inner.files.clear();
        inner.lru.clear();
        inner.used_bytes = 0;
        Ok(())
    }
}

fn fid_subdir(root: &Path, fid: &str) -> PathBuf {
    let digest = Sha1::digest(fid.as_bytes());
    root.join(data_encoding::HEXLOWER.encode(&digest))
}

fn header_path(root: &Path, fid: &str) -> PathBuf {
    fid_subdir(root, fid).join("hdr.enc")
}

fn chunk_path(root: &Path, fid: &str, block_index: u64) -> PathBuf {
    fid_subdir(root, fid).join(format!("c_{block_index:010}.enc"))
}

fn collect_enc_files(dir: &Path, out: &mut Vec<(SystemTime, PathBuf, u64)>) -> std::io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let meta = entry.metadata()?;
        if meta.is_dir() {
            collect_enc_files(&path, out)?;
        } else if meta.is_file() {
            let is_enc = path.extension().and_then(|e| e.to_str()) == Some("enc");
            if is_enc {
                let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                out.push((mtime, path, meta.len()));
            } else if path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.contains(".tmp."))
            {
                let _ = fs::remove_file(&path);
            }
        }
    }
    Ok(())
}

fn read_and_touch(inner: &mut L2Inner, path: &Path) -> Option<Vec<u8>> {
    if !path.is_file() {
        if let Some((size, seq)) = inner.files.remove(path) {
            inner.used_bytes = inner.used_bytes.saturating_sub(size);
            inner.lru.remove(&seq);
        }
        return None;
    }
    let bytes = fs::read(path).ok()?;
    let size = bytes.len() as u64;
    let new_seq = inner.next_seq;
    inner.next_seq += 1;
    if let Some((old_size, old_seq)) = inner.files.insert(path.to_path_buf(), (size, new_seq)) {
        inner.used_bytes = inner.used_bytes.saturating_sub(old_size);
        inner.lru.remove(&old_seq);
    }
    inner.used_bytes = inner.used_bytes.saturating_add(size);
    inner.lru.insert(new_seq, path.to_path_buf());
    Some(bytes)
}

fn write_atomic_and_track(inner: &mut L2Inner, path: &Path, data: &[u8]) -> std::io::Result<()> {
    let size = data.len() as u64;
    if inner.max_bytes == 0 || size > inner.max_bytes {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let seq = inner.next_seq;
    inner.next_seq += 1;
    let tmp_name = format!(
        "{}.tmp.{}.{}",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("chunk"),
        std::process::id(),
        seq
    );
    let tmp_path = path.with_file_name(tmp_name);
    fs::write(&tmp_path, data)?;
    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Some((old_size, old_seq)) = inner.files.insert(path.to_path_buf(), (size, seq)) {
        inner.used_bytes = inner.used_bytes.saturating_sub(old_size);
        inner.lru.remove(&old_seq);
    }
    inner.used_bytes = inner.used_bytes.saturating_add(size);
    inner.lru.insert(seq, path.to_path_buf());
    evict_l2_to_budget(inner);
    Ok(())
}

fn evict_l2_to_budget(inner: &mut L2Inner) {
    while inner.used_bytes > inner.max_bytes {
        let Some((_, victim)) = inner.lru.pop_first() else {
            break;
        };
        if let Some((size, _)) = inner.files.remove(&victim) {
            inner.used_bytes = inner.used_bytes.saturating_sub(size);
        }
        let _ = fs::remove_file(&victim);
        if let Some(parent) = victim.parent() {
            if parent != inner.dir {
                let _ = fs::remove_dir(parent);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_lazy_serves_existing_chunk_and_evicts_in_background() {
        let dir = std::env::temp_dir().join(format!(
            "quarkoad-l2-lazy-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let p0 = chunk_path(&dir, "fidA", 0);
        let p1 = chunk_path(&dir, "fidA", 1);
        fs::create_dir_all(p0.parent().unwrap()).unwrap();
        fs::write(&p0, vec![1u8; 64]).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(15));
        fs::write(&p1, vec![2u8; 64]).unwrap();

        let cache = L2DiskCache::open_lazy(dir.clone(), 80, false).expect("open_lazy");
        assert_eq!(cache.get_chunk("fidA", 1).unwrap().len(), 64);

        let mut evicted = false;
        for _ in 0..40 {
            let (used, max_b, _) = cache.stats();
            if used <= max_b && (!p0.exists() || !p1.exists()) {
                evicted = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(evicted, "background scan must enforce max_bytes budget");
        let _ = fs::remove_dir_all(&dir);
    }
}
