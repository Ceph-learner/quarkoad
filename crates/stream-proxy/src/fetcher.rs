//! CDN download link caching, batched ciphertext fetching, and seek-preemptable prefetching.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use quark_client::{DownloadLink, QuarkClient};
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;
use vault_crypt::{
    plaintext_size, CHUNK_CIPHERTEXT_SIZE, CHUNK_DATA_SIZE, FILE_HEADER_SIZE, NONCE_SIZE,
    RCLONE_MAGIC,
};

use crate::cache::{L1CipherCache, L2DiskCache, ProxyMetrics};
use crate::error::StreamProxyError;

const LINK_TTL: Duration = Duration::from_secs(600);

struct CachedLink {
    link: DownloadLink,
    fetched_at: Instant,
}

/// Caches Quark PC download links per `fid` and refreshes them before expiry or on 401/403/410.
struct LinkCache {
    entries: AsyncMutex<HashMap<String, CachedLink>>,
}

impl LinkCache {
    fn new() -> Self {
        Self {
            entries: AsyncMutex::new(HashMap::new()),
        }
    }

    async fn get_or_fetch(
        &self,
        client: &QuarkClient,
        fid: &str,
    ) -> Result<DownloadLink, StreamProxyError> {
        {
            let guard = self.entries.lock().await;
            if let Some(entry) = guard.get(fid) {
                if entry.fetched_at.elapsed() < LINK_TTL {
                    return Ok(entry.link.clone());
                }
            }
        }
        let fresh = client.get_download_link(fid).await?;
        let mut guard = self.entries.lock().await;
        guard.insert(
            fid.to_owned(),
            CachedLink {
                link: fresh.clone(),
                fetched_at: Instant::now(),
            },
        );
        Ok(fresh)
    }

    async fn invalidate(&self, fid: &str) {
        self.entries.lock().await.remove(fid);
    }
}

struct PrefetchState {
    last_requested_block: u64,
    window_end_block: u64,
    token: CancellationToken,
}

/// Coordinates L1/L2 ciphertext cache lookups, batched CDN Range fetches, and prefetching.
#[derive(Clone)]
pub struct ChunkFetcher {
    client: QuarkClient,
    links: Arc<LinkCache>,
    l1: Arc<L1CipherCache>,
    l2: Option<Arc<L2DiskCache>>,
    metrics: Arc<ProxyMetrics>,
    fetch_batch_chunks: u64,
    prefetch_chunks: u64,
    prefetch_state: Arc<Mutex<HashMap<String, PrefetchState>>>,
}

impl ChunkFetcher {
    pub fn new(
        client: QuarkClient,
        l1: Arc<L1CipherCache>,
        l2: Option<Arc<L2DiskCache>>,
        metrics: Arc<ProxyMetrics>,
        fetch_batch_chunks: u64,
        prefetch_chunks: u64,
    ) -> Self {
        Self {
            client,
            links: Arc::new(LinkCache::new()),
            l1,
            l2,
            metrics,
            fetch_batch_chunks: fetch_batch_chunks.max(1),
            prefetch_chunks,
            prefetch_state: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub async fn get_download_link(&self, fid: &str) -> Result<DownloadLink, StreamProxyError> {
        self.links.get_or_fetch(&self.client, fid).await
    }

    /// Reads, validates, and caches the 32-byte encrypted file header, returning its 24B nonce.
    pub async fn get_header(
        &self,
        fid: &str,
        ciphertext_size: u64,
    ) -> Result<[u8; NONCE_SIZE], StreamProxyError> {
        if ciphertext_size < FILE_HEADER_SIZE as u64 {
            return Err(StreamProxyError::InvalidHeader);
        }

        if let Some(hdr) = self.l1.get_header(fid) {
            return parse_header(&hdr);
        }

        if let Some(l2) = &self.l2 {
            let l2_clone = l2.clone();
            let fid_owned = fid.to_owned();
            if let Ok(Some(hdr)) =
                tokio::task::spawn_blocking(move || l2_clone.get_header(&fid_owned)).await
            {
                self.l1.insert_header(fid, hdr);
                return parse_header(&hdr);
            }
        }

        let raw = self
            .fetch_range_with_link_retry(fid, 0, (FILE_HEADER_SIZE - 1) as u64)
            .await?;
        let hdr: [u8; FILE_HEADER_SIZE] = raw
            .try_into()
            .map_err(|_| StreamProxyError::InvalidHeader)?;
        let nonce = parse_header(&hdr)?;

        self.l1.insert_header(fid, hdr);
        if let Some(l2) = &self.l2 {
            let l2_clone = l2.clone();
            let fid_owned = fid.to_owned();
            let _ =
                tokio::task::spawn_blocking(move || l2_clone.put_header(&fid_owned, &hdr)).await;
        }
        Ok(nonce)
    }

    /// Returns raw ciphertext bytes for `block_index`, populating L1/L2 via batched Range fetch.
    pub async fn get_chunk(
        &self,
        fid: &str,
        block_index: u64,
        ciphertext_size: u64,
    ) -> Result<Arc<Vec<u8>>, StreamProxyError> {
        if let Some(hit) = self.l1.get(fid, block_index) {
            self.metrics.l1_hits.fetch_add(1, Ordering::Relaxed);
            return Ok(hit);
        }
        self.metrics.l1_misses.fetch_add(1, Ordering::Relaxed);

        if let Some(l2) = &self.l2 {
            let l2_clone = l2.clone();
            let fid_owned = fid.to_owned();
            let found =
                tokio::task::spawn_blocking(move || l2_clone.get_chunk(&fid_owned, block_index))
                    .await
                    .ok()
                    .flatten();
            if let Some(bytes) = found {
                self.metrics.l2_hits.fetch_add(1, Ordering::Relaxed);
                let arc = Arc::new(bytes);
                self.l1.insert(fid, block_index, arc.clone());
                return Ok(arc);
            }
            self.metrics.l2_misses.fetch_add(1, Ordering::Relaxed);
        }

        let batch = self.fetch_batch(fid, block_index, ciphertext_size).await?;
        batch
            .into_iter()
            .find(|(idx, _)| *idx == block_index)
            .map(|(_, data)| data)
            .ok_or(StreamProxyError::InvalidRange {
                total: ciphertext_size,
            })
    }

    /// Updates sequential/seek tracking and spawns or preempts background ciphertext prefetch.
    pub fn notify_request_and_prefetch(&self, fid: &str, start_block: u64, ciphertext_size: u64) {
        if self.prefetch_chunks == 0 {
            return;
        }
        let total_blocks = plaintext_size(ciphertext_size)
            .map(|p| p.div_ceil(CHUNK_DATA_SIZE as u64))
            .unwrap_or(0);
        if start_block.saturating_add(1) >= total_blocks {
            return;
        }

        let spawn_range: Option<(u64, u64, CancellationToken)> = {
            let Ok(mut map) = self.prefetch_state.lock() else {
                return;
            };
            match map.get_mut(fid) {
                None => {
                    let token = CancellationToken::new();
                    let p_start = start_block + 1;
                    let p_end = (p_start + self.prefetch_chunks).min(total_blocks);
                    map.insert(
                        fid.to_owned(),
                        PrefetchState {
                            last_requested_block: start_block,
                            window_end_block: p_end,
                            token: token.clone(),
                        },
                    );
                    Some((p_start, p_end, token))
                }
                Some(state) => {
                    let jumped = start_block < state.last_requested_block
                        || start_block
                            > state
                                .last_requested_block
                                .saturating_add(self.fetch_batch_chunks);
                    state.last_requested_block = start_block;
                    if jumped {
                        state.token.cancel();
                        self.metrics
                            .prefetch_cancelled
                            .fetch_add(1, Ordering::Relaxed);
                        let token = CancellationToken::new();
                        let p_start = start_block + 1;
                        let p_end = (p_start + self.prefetch_chunks).min(total_blocks);
                        state.window_end_block = p_end;
                        state.token = token.clone();
                        Some((p_start, p_end, token))
                    } else if start_block.saturating_add(self.prefetch_chunks / 2)
                        >= state.window_end_block
                        && state.window_end_block < total_blocks
                    {
                        let p_start = state.window_end_block;
                        let p_end = (p_start + self.prefetch_chunks).min(total_blocks);
                        state.window_end_block = p_end;
                        Some((p_start, p_end, state.token.clone()))
                    } else {
                        None
                    }
                }
            }
        };

        if let Some((p_start, p_end, token)) = spawn_range {
            let fetcher = self.clone();
            let fid_owned = fid.to_owned();
            tokio::spawn(async move {
                let mut cur = p_start;
                while cur < p_end {
                    if token.is_cancelled() {
                        return;
                    }
                    if fetcher.l1.contains(&fid_owned, cur) {
                        cur += 1;
                        continue;
                    }
                    let remaining = p_end - cur;
                    let batch_len = remaining.min(fetcher.fetch_batch_chunks);
                    let res = tokio::select! {
                        biased;
                        () = token.cancelled() => return,
                        out = fetcher.fetch_batch_with_count(&fid_owned, cur, batch_len, ciphertext_size) => out,
                    };
                    if res.is_err() {
                        return;
                    }
                    cur += batch_len;
                }
            });
        }
    }

    /// Cancels all in-flight background prefetch tasks.
    pub fn cancel_all_prefetch(&self) {
        if let Ok(mut map) = self.prefetch_state.lock() {
            for (_, state) in map.drain() {
                state.token.cancel();
            }
        }
    }

    async fn fetch_batch(
        &self,
        fid: &str,
        start_block: u64,
        ciphertext_size: u64,
    ) -> Result<Vec<(u64, Arc<Vec<u8>>)>, StreamProxyError> {
        self.fetch_batch_with_count(fid, start_block, self.fetch_batch_chunks, ciphertext_size)
            .await
    }

    async fn fetch_batch_with_count(
        &self,
        fid: &str,
        start_block: u64,
        count: u64,
        ciphertext_size: u64,
    ) -> Result<Vec<(u64, Arc<Vec<u8>>)>, StreamProxyError> {
        let plain_total = plaintext_size(ciphertext_size)?;
        let total_blocks = plain_total.div_ceil(CHUNK_DATA_SIZE as u64);
        if start_block >= total_blocks {
            return Err(StreamProxyError::InvalidRange {
                total: ciphertext_size,
            });
        }

        let end_block_inclusive = start_block
            .saturating_add(count.max(1) - 1)
            .min(total_blocks - 1);
        let ct_start = (FILE_HEADER_SIZE as u64) + start_block * (CHUNK_CIPHERTEXT_SIZE as u64);
        let ct_end_inclusive = ((FILE_HEADER_SIZE as u64)
            + (end_block_inclusive + 1) * (CHUNK_CIPHERTEXT_SIZE as u64)
            - 1)
        .min(ciphertext_size - 1);

        let body = self
            .fetch_range_with_link_retry(fid, ct_start, ct_end_inclusive)
            .await?;

        let mut chunks: Vec<(u64, Arc<Vec<u8>>)> = Vec::new();
        let mut offset = 0usize;
        let mut blk = start_block;
        while offset < body.len() && blk <= end_block_inclusive {
            let take = (body.len() - offset).min(CHUNK_CIPHERTEXT_SIZE);
            let slice = Arc::new(body[offset..offset + take].to_vec());
            self.l1.insert(fid, blk, slice.clone());
            chunks.push((blk, slice));
            offset += take;
            blk += 1;
        }

        if let Some(l2) = &self.l2 {
            let l2_clone = l2.clone();
            let fid_owned = fid.to_owned();
            let to_write = chunks.clone();
            let _ = tokio::task::spawn_blocking(move || {
                for (block_idx, data) in to_write {
                    let _ = l2_clone.put_chunk(&fid_owned, block_idx, &data);
                }
            })
            .await;
        }

        Ok(chunks)
    }

    async fn fetch_range_with_link_retry(
        &self,
        fid: &str,
        start: u64,
        end_inclusive: u64,
    ) -> Result<Vec<u8>, StreamProxyError> {
        let expected_len = (end_inclusive - start + 1) as usize;
        for attempt in 0..2u8 {
            let link = self.links.get_or_fetch(&self.client, fid).await?;
            let resp = self
                .client
                .http_get_range(&link.download_url, start, end_inclusive)
                .await?;
            let status = resp.status();
            if matches!(status.as_u16(), 401 | 403 | 410) && attempt == 0 {
                tracing::debug!(fid, status = status.as_u16(), "refreshing expired CDN link");
                self.links.invalidate(fid).await;
                continue;
            }
            if status.as_u16() != 206 && status.as_u16() != 200 {
                return Err(StreamProxyError::UpstreamHttp(status.as_u16()));
            }
            let bytes = resp
                .bytes()
                .await
                .map_err(quark_client::QuarkClientError::Http)?;
            if bytes.len() != expected_len {
                return Err(StreamProxyError::UpstreamHttp(status.as_u16()));
            }
            self.metrics
                .upstream_bytes
                .fetch_add(bytes.len() as u64, Ordering::Relaxed);
            return Ok(bytes.to_vec());
        }
        Err(StreamProxyError::UpstreamHttp(403))
    }
}

fn parse_header(hdr: &[u8; FILE_HEADER_SIZE]) -> Result<[u8; NONCE_SIZE], StreamProxyError> {
    if &hdr[..RCLONE_MAGIC.len()] != RCLONE_MAGIC {
        return Err(StreamProxyError::InvalidHeader);
    }
    let mut nonce = [0u8; NONCE_SIZE];
    nonce.copy_from_slice(&hdr[RCLONE_MAGIC.len()..]);
    Ok(nonce)
}
