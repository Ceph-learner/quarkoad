//! Axum loopback HTTP `HEAD` / `GET` 206 Range streaming decryption server.

use std::collections::HashMap;
use std::pin::Pin;
use std::sync::atomic::Ordering;
use std::sync::{Arc, RwLock};
use std::task::{Context, Poll};

use axum::body::Body;
use axum::extract::{Path as AxumPath, State};
use axum::http::header::{
    ACCEPT_RANGES, ACCESS_CONTROL_ALLOW_HEADERS, ACCESS_CONTROL_ALLOW_METHODS,
    ACCESS_CONTROL_ALLOW_ORIGIN, ACCESS_CONTROL_EXPOSE_HEADERS, CACHE_CONTROL, CONTENT_LENGTH,
    CONTENT_RANGE, CONTENT_TYPE, RANGE,
};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use bytes::Bytes;
use futures_core::Stream;
use tokio::sync::mpsc;
use vault_crypt::{
    ciphertext_span_for_plaintext_range, decrypt_chunk, plaintext_size, VaultCipher,
    CHUNK_DATA_SIZE,
};

use crate::cache::ProxyMetrics;
use crate::error::StreamProxyError;
use crate::fetcher::ChunkFetcher;

/// Registered file metadata used for accurate MIME detection and `Content-Length`.
#[derive(Debug, Clone)]
pub struct FileMeta {
    pub display_name: String,
    pub ciphertext_size: u64,
}

#[derive(Clone)]
pub(crate) struct ServerState {
    pub token: Arc<String>,
    pub cipher: Arc<RwLock<Option<VaultCipher>>>,
    pub files: Arc<RwLock<HashMap<String, FileMeta>>>,
    pub fetcher: ChunkFetcher,
    pub metrics: Arc<ProxyMetrics>,
}

pub(crate) fn build_router(state: ServerState) -> Router {
    Router::new()
        .route(
            "/stream/{token}/{fid}",
            get(handle_get).head(handle_head).options(handle_options),
        )
        .with_state(state)
}

fn insert_cors_headers(headers: &mut HeaderMap) {
    headers.insert(ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    headers.insert(
        ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, HEAD, OPTIONS"),
    );
    headers.insert(
        ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("Range"),
    );
    headers.insert(
        ACCESS_CONTROL_EXPOSE_HEADERS,
        HeaderValue::from_static("Content-Range, Content-Length, Accept-Ranges"),
    );
}

async fn handle_options(
    State(state): State<ServerState>,
    AxumPath((token, fid)): AxumPath<(String, String)>,
) -> Response {
    if let Some(err_resp) = check_request_auth(&state, &token, &fid) {
        return err_resp;
    }
    let mut headers = HeaderMap::new();
    insert_cors_headers(&mut headers);
    (StatusCode::NO_CONTENT, headers).into_response()
}

/// Validates a remote file identifier against path traversal and control characters.
pub(crate) fn is_valid_fid(fid: &str) -> bool {
    !fid.is_empty()
        && fid.len() <= 256
        && !fid.contains('/')
        && !fid.contains('\\')
        && !fid.contains("..")
        && !fid.chars().any(|c| c.is_control())
}

/// Constant-time equality comparison for the per-launch 256-bit loopback token.
fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Infers a streaming MIME type from the decrypted display filename extension.
pub fn infer_content_type(display_name: &str) -> &'static str {
    let ext = display_name
        .rsplit('.')
        .next()
        .filter(|_| display_name.contains('.'))
        .map(|s| s.to_ascii_lowercase());
    match ext.as_deref() {
        Some("mp4" | "m4v") => "video/mp4",
        Some("mkv") => "video/x-matroska",
        Some("webm") => "video/webm",
        Some("mov") => "video/quicktime",
        Some("ts" | "m2ts") => "video/mp2t",
        Some("avi") => "video/x-msvideo",
        Some("flv") => "video/x-flv",
        Some("mp3") => "audio/mpeg",
        Some("flac") => "audio/flac",
        Some("m4a") => "audio/mp4",
        _ => "application/octet-stream",
    }
}

/// Parses an RFC 9110 single byte `Range` header into inclusive `(start, end)`.
pub(crate) fn parse_range_header(raw: &str, total_len: u64) -> Result<(u64, u64), ()> {
    if total_len == 0 {
        return Err(());
    }
    let spec = raw.trim().strip_prefix("bytes=").ok_or(())?.trim();
    if spec.contains(',') {
        return Err(());
    }
    let (start_s, end_s) = spec.split_once('-').ok_or(())?;
    let start_s = start_s.trim();
    let end_s = end_s.trim();

    if start_s.is_empty() {
        // Suffix range: bytes=-N
        let suffix: u64 = end_s.parse().map_err(|_| ())?;
        if suffix == 0 {
            return Err(());
        }
        let start = total_len.saturating_sub(suffix);
        return Ok((start, total_len - 1));
    }

    let start: u64 = start_s.parse().map_err(|_| ())?;
    if start >= total_len {
        return Err(());
    }

    if end_s.is_empty() {
        return Ok((start, total_len - 1));
    }

    let end: u64 = end_s.parse().map_err(|_| ())?;
    if end < start {
        return Err(());
    }
    Ok((start, end.min(total_len - 1)))
}

async fn resolve_meta(state: &ServerState, fid: &str) -> Result<FileMeta, StreamProxyError> {
    let registered = state.files.read().ok().and_then(|m| m.get(fid).cloned());
    if let Some(meta) = &registered {
        if meta.ciphertext_size > 0 {
            return Ok(meta.clone());
        }
    }
    let link = state.fetcher.get_download_link(fid).await?;
    let display_name = registered
        .map(|m| m.display_name)
        .filter(|n| !n.is_empty())
        .unwrap_or(link.file_name);
    let meta = FileMeta {
        display_name,
        ciphertext_size: link.size,
    };
    if let Ok(mut map) = state.files.write() {
        map.insert(fid.to_owned(), meta.clone());
    }
    Ok(meta)
}

fn check_request_auth(state: &ServerState, token: &str, fid: &str) -> Option<Response> {
    // NEVER log the path token or full stream URL.
    if !ct_eq(token.as_bytes(), state.token.as_bytes()) {
        return Some((StatusCode::FORBIDDEN, "forbidden").into_response());
    }
    if !is_valid_fid(fid) {
        return Some((StatusCode::BAD_REQUEST, "invalid fid").into_response());
    }
    None
}

async fn handle_head(
    State(state): State<ServerState>,
    AxumPath((token, fid)): AxumPath<(String, String)>,
) -> Response {
    if let Some(err_resp) = check_request_auth(&state, &token, &fid) {
        return err_resp;
    }
    if state
        .cipher
        .read()
        .ok()
        .and_then(|g| g.as_ref().map(|_| ()))
        .is_none()
    {
        return (StatusCode::SERVICE_UNAVAILABLE, "vault locked").into_response();
    }
    state.metrics.requests_total.fetch_add(1, Ordering::Relaxed);

    let meta = match resolve_meta(&state, &fid).await {
        Ok(m) => m,
        Err(e) => return map_error_response(e),
    };
    let total_plain = match plaintext_size(meta.ciphertext_size) {
        Ok(len) => len,
        Err(e) => return map_error_response(e.into()),
    };

    let mut resp_headers = HeaderMap::new();
    insert_cors_headers(&mut resp_headers);
    resp_headers.insert(ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    resp_headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp_headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static(infer_content_type(&meta.display_name)),
    );
    if let Ok(hv) = HeaderValue::from_str(&total_plain.to_string()) {
        resp_headers.insert(CONTENT_LENGTH, hv);
    }
    (StatusCode::OK, resp_headers).into_response()
}

async fn handle_get(
    State(state): State<ServerState>,
    AxumPath((token, fid)): AxumPath<(String, String)>,
    headers: HeaderMap,
) -> Response {
    if let Some(err_resp) = check_request_auth(&state, &token, &fid) {
        return err_resp;
    }
    let Some(cipher) = state.cipher.read().ok().and_then(|g| g.clone()) else {
        return (StatusCode::SERVICE_UNAVAILABLE, "vault locked").into_response();
    };
    state.metrics.requests_total.fetch_add(1, Ordering::Relaxed);

    let meta = match resolve_meta(&state, &fid).await {
        Ok(m) => m,
        Err(e) => return map_error_response(e),
    };
    let total_plain = match plaintext_size(meta.ciphertext_size) {
        Ok(len) => len,
        Err(e) => return map_error_response(e.into()),
    };

    let range_hdr = headers.get(RANGE).and_then(|v| v.to_str().ok());
    let (status, start, end_inclusive) = if total_plain == 0 {
        if range_hdr.is_some() {
            return range_not_satisfiable(0);
        }
        let mut resp_headers = HeaderMap::new();
        insert_cors_headers(&mut resp_headers);
        resp_headers.insert(ACCEPT_RANGES, HeaderValue::from_static("bytes"));
        resp_headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
        resp_headers.insert(
            CONTENT_TYPE,
            HeaderValue::from_static(infer_content_type(&meta.display_name)),
        );
        resp_headers.insert(CONTENT_LENGTH, HeaderValue::from_static("0"));
        return (StatusCode::OK, resp_headers, Body::empty()).into_response();
    } else if let Some(raw_range) = range_hdr {
        match parse_range_header(raw_range, total_plain) {
            Ok((s, e)) => (StatusCode::PARTIAL_CONTENT, s, e),
            Err(()) => return range_not_satisfiable(total_plain),
        }
    } else {
        (StatusCode::OK, 0, total_plain - 1)
    };

    // Fetch and validate header BEFORE committing 200/206 response headers.
    let initial_nonce = match state.fetcher.get_header(&fid, meta.ciphertext_size).await {
        Ok(n) => n,
        Err(e) => return map_error_response(e),
    };

    let span = match ciphertext_span_for_plaintext_range(start, end_inclusive, total_plain) {
        Ok(s) => s,
        Err(e) => return map_error_response(e.into()),
    };

    // Trigger sequential prefetch or immediately preempt stale prefetch on seeks.
    state
        .fetcher
        .notify_request_and_prefetch(&fid, span.start_block, meta.ciphertext_size);

    let out_len = end_inclusive - start + 1;
    let mut resp_headers = HeaderMap::new();
    insert_cors_headers(&mut resp_headers);
    resp_headers.insert(ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    resp_headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp_headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static(infer_content_type(&meta.display_name)),
    );
    if let Ok(hv) = HeaderValue::from_str(&out_len.to_string()) {
        resp_headers.insert(CONTENT_LENGTH, hv);
    }
    if status == StatusCode::PARTIAL_CONTENT {
        let cr = format!("bytes {start}-{end_inclusive}/{total_plain}");
        if let Ok(hv) = HeaderValue::from_str(&cr) {
            resp_headers.insert(CONTENT_RANGE, hv);
        }
    }

    let (tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(4);
    let fetcher = state.fetcher.clone();
    let metrics = state.metrics.clone();
    let fid_owned = fid.clone();
    let ct_size = meta.ciphertext_size;

    metrics.active_streams.fetch_add(1, Ordering::Relaxed);
    tokio::spawn(async move {
        let _guard = ActiveStreamGuard(metrics.clone());
        let mut remaining = out_len;
        let mut skip = span.first_block_skip;

        for block_idx in span.start_block..=span.end_block_inclusive {
            if tx.is_closed() || remaining == 0 {
                break;
            }
            if block_idx > span.start_block && block_idx.is_multiple_of(16) {
                fetcher.notify_request_and_prefetch(&fid_owned, block_idx, ct_size);
            }
            let ct_chunk = match fetcher.get_chunk(&fid_owned, block_idx, ct_size).await {
                Ok(c) => c,
                Err(err) => {
                    let _ = tx.send(Err(std::io::Error::other(err))).await;
                    break;
                }
            };
            let plain = match decrypt_chunk(cipher.keys(), &initial_nonce, block_idx, &ct_chunk) {
                Ok(p) => p,
                Err(err) => {
                    let _ = tx
                        .send(Err(std::io::Error::new(
                            std::io::ErrorKind::InvalidData,
                            err,
                        )))
                        .await;
                    break;
                }
            };

            let avail_start = skip.min(plain.len());
            skip = 0;
            let avail_len = (plain.len() - avail_start) as u64;
            let take = avail_len.min(remaining) as usize;
            if take == 0 {
                continue;
            }
            metrics
                .decrypted_bytes
                .fetch_add(take as u64, Ordering::Relaxed);
            remaining -= take as u64;
            let out = Bytes::copy_from_slice(&plain[avail_start..avail_start + take]);
            if tx.send(Ok(out)).await.is_err() {
                break;
            }
            debug_assert!(take <= CHUNK_DATA_SIZE);
        }
    });

    (
        status,
        resp_headers,
        Body::from_stream(ChannelByteStream(rx)),
    )
        .into_response()
}

struct ActiveStreamGuard(Arc<ProxyMetrics>);

impl Drop for ActiveStreamGuard {
    fn drop(&mut self) {
        self.0.active_streams.fetch_sub(1, Ordering::Relaxed);
    }
}

struct ChannelByteStream(mpsc::Receiver<Result<Bytes, std::io::Error>>);

impl Stream for ChannelByteStream {
    type Item = Result<Bytes, std::io::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.poll_recv(cx)
    }
}

fn range_not_satisfiable(total_len: u64) -> Response {
    let mut headers = HeaderMap::new();
    if let Ok(hv) = HeaderValue::from_str(&format!("bytes */{total_len}")) {
        headers.insert(CONTENT_RANGE, hv);
    }
    (StatusCode::RANGE_NOT_SATISFIABLE, headers).into_response()
}

fn map_error_response(err: StreamProxyError) -> Response {
    let status = match err {
        StreamProxyError::UnauthorizedToken => StatusCode::FORBIDDEN,
        StreamProxyError::InvalidFid => StatusCode::BAD_REQUEST,
        StreamProxyError::VaultLocked => StatusCode::SERVICE_UNAVAILABLE,
        StreamProxyError::InvalidRange { total } => return range_not_satisfiable(total),
        StreamProxyError::InvalidHeader
        | StreamProxyError::Crypt(_)
        | StreamProxyError::UpstreamHttp(_)
        | StreamProxyError::Quark(_) => StatusCode::BAD_GATEWAY,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (status, err.to_string()).into_response()
}
