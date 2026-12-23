//! Loopback-only decrypting HTTP 206 Range proxy with dual-layer ciphertext-only LRU cache.

pub mod cache;
pub mod error;
pub mod fetcher;
pub mod server;

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, RwLock};
use std::time::Instant;

use quark_client::QuarkClient;
use reqwest::header::RANGE;
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use vault_crypt::{plaintext_size, VaultCipher};

pub use cache::ProxyDiagnostics;
use cache::{L1CipherCache, L2DiskCache, ProxyMetrics};
pub use error::StreamProxyError;
use fetcher::ChunkFetcher;
use server::{build_router, is_valid_fid, FileMeta, ServerState};

/// Default L1 in-memory ciphertext cache budget (64 MiB).
pub const DEFAULT_L1_CACHE_BYTES: usize = 64 * 1024 * 1024;

/// Default L2 ciphertext-only disk cache budget (512 MiB).
pub const DEFAULT_L2_CACHE_BYTES: u64 = 512 * 1024 * 1024;

/// Default upstream batch fetch size (`32 * 64 KiB` ≈ 2 MiB).
pub const DEFAULT_FETCH_BATCH_CHUNKS: u64 = 32;

/// Default sequential prefetch window (`192 * 64 KiB` ≈ 12 MiB).
pub const DEFAULT_PREFETCH_CHUNKS: u64 = 192;

/// Configuration for the loopback decryption gateway.
#[derive(Debug, Clone)]
pub struct StreamProxyConfig {
    pub bind_addr: SocketAddr,
    pub l1_cache_bytes: usize,
    pub l2_cache_bytes: u64,
    pub l2_cache_dir: Option<PathBuf>,
    pub l2_clear_on_exit: bool,
    pub async_l2_scan: bool,
    pub fetch_batch_chunks: u64,
    pub prefetch_chunks: u64,
}

impl Default for StreamProxyConfig {
    fn default() -> Self {
        Self {
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            l1_cache_bytes: DEFAULT_L1_CACHE_BYTES,
            l2_cache_bytes: DEFAULT_L2_CACHE_BYTES,
            l2_cache_dir: None,
            l2_clear_on_exit: false,
            async_l2_scan: true,
            fetch_batch_chunks: DEFAULT_FETCH_BATCH_CHUNKS,
            prefetch_chunks: DEFAULT_PREFETCH_CHUNKS,
        }
    }
}

impl StreamProxyConfig {
    /// Validates that the proxy only ever binds to `127.0.0.1`.
    pub fn validate(&self) -> Result<(), StreamProxyError> {
        if self.bind_addr.ip() != IpAddr::V4(Ipv4Addr::LOCALHOST) {
            return Err(StreamProxyError::NonLoopbackBind(self.bind_addr.ip()));
        }
        Ok(())
    }
}

/// Loopback decryption throughput measurement returned by [`StreamProxyHandle::run_speed_test`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeedTestResult {
    pub fid: String,
    pub bytes_read: u64,
    pub elapsed_ms: u64,
    pub bytes_per_sec: u64,
    pub mb_per_sec: f64,
}

/// Running handle for the loopback decryption proxy server.
#[derive(Clone)]
pub struct StreamProxyHandle {
    port: u16,
    token: Arc<String>,
    cipher: Arc<RwLock<Option<VaultCipher>>>,
    files: Arc<RwLock<HashMap<String, FileMeta>>>,
    l1: Arc<L1CipherCache>,
    l2: Option<Arc<L2DiskCache>>,
    fetcher: ChunkFetcher,
    metrics: Arc<ProxyMetrics>,
    shutdown: CancellationToken,
}

impl StreamProxyHandle {
    /// Starts the loopback-only HTTP 206 decryption proxy on an ephemeral or specified local port.
    pub async fn start(
        config: StreamProxyConfig,
        client: QuarkClient,
        initial_cipher: Option<VaultCipher>,
    ) -> Result<Self, StreamProxyError> {
        config.validate()?;

        let mut token_bytes = [0u8; 32];
        getrandom::getrandom(&mut token_bytes).map_err(|e| std::io::Error::other(e.to_string()))?;
        let token = Arc::new(data_encoding::HEXLOWER.encode(&token_bytes));

        let l1 = Arc::new(L1CipherCache::new(config.l1_cache_bytes));
        let l2 = match config.l2_cache_dir {
            Some(dir) => {
                let cache = if config.async_l2_scan {
                    L2DiskCache::open_lazy(dir, config.l2_cache_bytes, config.l2_clear_on_exit)?
                } else {
                    L2DiskCache::open(dir, config.l2_cache_bytes, config.l2_clear_on_exit)?
                };
                Some(Arc::new(cache))
            }
            None => None,
        };
        let metrics = Arc::new(ProxyMetrics::default());
        let cipher = Arc::new(RwLock::new(initial_cipher));
        let files = Arc::new(RwLock::new(HashMap::new()));
        let fetcher = ChunkFetcher::new(
            client,
            l1.clone(),
            l2.clone(),
            metrics.clone(),
            config.fetch_batch_chunks,
            config.prefetch_chunks,
        );

        let listener = TcpListener::bind(config.bind_addr).await?;
        let port = listener.local_addr()?.port();
        let shutdown = CancellationToken::new();

        let state = ServerState {
            token: token.clone(),
            cipher: cipher.clone(),
            files: files.clone(),
            fetcher: fetcher.clone(),
            metrics: metrics.clone(),
        };
        let router = build_router(state);
        let shutdown_signal = shutdown.clone();

        tokio::spawn(async move {
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(async move {
                    shutdown_signal.cancelled().await;
                })
                .await;
        });

        tracing::info!(port, "stream-proxy started on loopback");
        Ok(Self {
            port,
            token,
            cipher,
            files,
            l1,
            l2,
            fetcher,
            metrics,
            shutdown,
        })
    }

    /// Returns the bound loopback TCP port.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Updates or clears the in-memory vault decryption cipher.
    pub fn set_cipher(&self, new_cipher: Option<VaultCipher>) {
        if let Ok(mut guard) = self.cipher.write() {
            *guard = new_cipher;
        }
        if self.cipher.read().ok().and_then(|g| g.clone()).is_none() {
            self.fetcher.cancel_all_prefetch();
            self.l1.clear();
        }
    }

    /// Registers decrypted filename and ciphertext size metadata for a remote `fid`.
    pub fn register_file(&self, fid: &str, display_name: &str, ciphertext_size: u64) {
        if let Ok(mut map) = self.files.write() {
            map.insert(
                fid.to_owned(),
                FileMeta {
                    display_name: display_name.to_owned(),
                    ciphertext_size,
                },
            );
        }
    }

    /// Builds a one-launch-token loopback stream URL for the given remote `fid`.
    pub fn stream_url(
        &self,
        fid: &str,
        display_name: &str,
        ciphertext_size: u64,
    ) -> Result<String, StreamProxyError> {
        if !is_valid_fid(fid) {
            return Err(StreamProxyError::InvalidFid);
        }
        self.register_file(fid, display_name, ciphertext_size);
        Ok(format!(
            "http://127.0.0.1:{}/stream/{}/{fid}",
            self.port, self.token
        ))
    }

    /// Returns a snapshot of cache utilization, hit counts, and throughput metrics.
    pub fn diagnostics(&self) -> ProxyDiagnostics {
        let (l1_used, l1_max) = self.l1.stats();
        let (l2_used, l2_max, l2_clear_on_exit) =
            self.l2.as_ref().map(|c| c.stats()).unwrap_or((0, 0, false));
        ProxyDiagnostics {
            port: self.port,
            l1_used_bytes: l1_used,
            l1_max_bytes: l1_max,
            l1_hits: self.metrics.l1_hits.load(Ordering::Relaxed),
            l1_misses: self.metrics.l1_misses.load(Ordering::Relaxed),
            l2_used_bytes: l2_used,
            l2_max_bytes: l2_max,
            l2_hits: self.metrics.l2_hits.load(Ordering::Relaxed),
            l2_misses: self.metrics.l2_misses.load(Ordering::Relaxed),
            l2_clear_on_exit,
            l2_dir: self
                .l2
                .as_ref()
                .and_then(|c| c.dir_path())
                .map(|p| p.to_string_lossy().into_owned()),
            upstream_bytes: self.metrics.upstream_bytes.load(Ordering::Relaxed),
            decrypted_bytes: self.metrics.decrypted_bytes.load(Ordering::Relaxed),
            active_streams: self.metrics.active_streams.load(Ordering::Relaxed),
            prefetch_cancelled: self.metrics.prefetch_cancelled.load(Ordering::Relaxed),
            requests_total: self.metrics.requests_total.load(Ordering::Relaxed),
        }
    }

    /// Dynamically updates L1/L2 cache limits and evicts excess entries immediately.
    pub fn update_cache_settings(
        &self,
        l1_max_bytes: usize,
        l2_max_bytes: u64,
        l2_clear_on_exit: bool,
    ) {
        self.l1.set_max_bytes(l1_max_bytes);
        if let Some(l2) = &self.l2 {
            l2.set_limits(l2_max_bytes, l2_clear_on_exit);
        }
    }

    /// Removes all ciphertext files from the L2 disk cache directory.
    pub fn clear_l2_cache(&self) -> Result<(), StreamProxyError> {
        if let Some(l2) = &self.l2 {
            l2.clear()?;
        }
        Ok(())
    }

    /// Measures end-to-end loopback decryption throughput by streaming up to `sample_bytes`.
    pub async fn run_speed_test(
        &self,
        fid: &str,
        sample_bytes: u64,
    ) -> Result<SpeedTestResult, StreamProxyError> {
        if !is_valid_fid(fid) {
            return Err(StreamProxyError::InvalidFid);
        }
        let ct_size = match self.files.read().ok().and_then(|m| m.get(fid).cloned()) {
            Some(meta) => meta.ciphertext_size,
            None => self.fetcher.get_download_link(fid).await?.size,
        };
        let plain_total = plaintext_size(ct_size)?;
        let target = plain_total.min(sample_bytes.max(1));
        if target == 0 {
            return Ok(SpeedTestResult {
                fid: fid.to_owned(),
                bytes_read: 0,
                elapsed_ms: 0,
                bytes_per_sec: 0,
                mb_per_sec: 0.0,
            });
        }

        let url = format!("http://127.0.0.1:{}/stream/{}/{fid}", self.port, self.token);
        let http = reqwest::Client::builder()
            .no_proxy()
            .build()
            .map_err(quark_client::QuarkClientError::Http)?;
        let started = Instant::now();
        let mut resp = http
            .get(url)
            .header(RANGE, format!("bytes=0-{}", target - 1))
            .send()
            .await
            .map_err(quark_client::QuarkClientError::Http)?;
        if !resp.status().is_success() {
            return Err(StreamProxyError::UpstreamHttp(resp.status().as_u16()));
        }

        let mut bytes_read = 0u64;
        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(quark_client::QuarkClientError::Http)?
        {
            bytes_read += chunk.len() as u64;
        }
        let elapsed = started.elapsed();
        let secs = elapsed.as_secs_f64().max(0.000_001);
        let bps = (bytes_read as f64 / secs) as u64;
        let mb_per_sec = ((bytes_read as f64 / (1024.0 * 1024.0)) / secs * 100.0).round() / 100.0;

        Ok(SpeedTestResult {
            fid: fid.to_owned(),
            bytes_read,
            elapsed_ms: elapsed.as_millis() as u64,
            bytes_per_sec: bps,
            mb_per_sec,
        })
    }

    /// Gracefully stops the server, cancels prefetch tasks, and clears L2 if configured.
    pub fn shutdown(&self) {
        self.fetcher.cancel_all_prefetch();
        self.shutdown.cancel();
        if let Some(l2) = &self.l2 {
            if l2.clear_on_exit() {
                let _ = l2.clear();
            }
        }
    }
}

/// Returns the decryption plaintext chunk size used by the streaming gateway.
pub fn chunk_bytes() -> usize {
    vault_crypt::CHUNK_DATA_SIZE
}

#[cfg(test)]
mod tests {
    use super::*;
    use server::{infer_content_type, parse_range_header};

    #[test]
    fn config_enforces_loopback_bind() {
        let ok = StreamProxyConfig::default();
        assert!(ok.validate().is_ok());

        let bad = StreamProxyConfig {
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 8080),
            ..Default::default()
        };
        assert!(bad.validate().is_err());
    }

    #[test]
    fn range_parser_handles_rfc9110_cases() {
        assert_eq!(parse_range_header("bytes=0-9", 100), Ok((0, 9)));
        assert_eq!(parse_range_header("bytes=50-500", 100), Ok((50, 99)));
        assert_eq!(parse_range_header("bytes=90-", 100), Ok((90, 99)));
        assert_eq!(parse_range_header("bytes=-10", 100), Ok((90, 99)));
        assert_eq!(parse_range_header("bytes=-500", 100), Ok((0, 99)));
        assert!(parse_range_header("bytes=100-", 100).is_err());
        assert!(parse_range_header("bytes=50-10", 100).is_err());
        assert!(parse_range_header("bytes=-0", 100).is_err());
        assert!(parse_range_header("bytes=0-1, 2-3", 100).is_err());
        assert!(parse_range_header("bytes=0-0", 0).is_err());
    }

    #[test]
    fn content_type_inference_and_fid_validation() {
        assert_eq!(infer_content_type("movie.MP4"), "video/mp4");
        assert_eq!(infer_content_type("clip.mkv"), "video/x-matroska");
        assert_eq!(infer_content_type("noext"), "application/octet-stream");
        assert!(is_valid_fid("abc123_fid-9"));
        assert!(!is_valid_fid(""));
        assert!(!is_valid_fid("../secret"));
        assert!(!is_valid_fid("a/b"));
        assert!(!is_valid_fid("a\\b"));
    }
}
