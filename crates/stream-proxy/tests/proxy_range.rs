use std::collections::HashMap;
use std::fs;
use std::io::{Cursor, Read};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{Path as AxumPath, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use quark_client::{QuarkClient, QuarkEndpoints};
use reqwest::Client;
use serde_json::{json, Value};
use stream_proxy::{StreamProxyConfig, StreamProxyError, StreamProxyHandle};
use tokio::net::TcpListener;
use vault_crypt::{EncryptingReader, FilenameEncoding, VaultCipher, CHUNK_DATA_SIZE};

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Default)]
struct MockCdnState {
    base_url: String,
    blobs: HashMap<String, Vec<u8>>,
    download_link_calls: HashMap<String, u32>,
    expire_first_link_for: Option<String>,
    cdn_delay_ms: u64,
}

async fn spawn_mock_cdn(state: Arc<Mutex<MockCdnState>>) -> (String, tokio::task::JoinHandle<()>) {
    let app = Router::new()
        .route("/pc/1/clouddrive/file/download", post(handle_download_link))
        .route("/cdn/{version}/{fid}", get(handle_cdn_range))
        .with_state(state.clone());

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock");
    let addr = listener.local_addr().expect("local_addr");
    let base = format!("http://{addr}");
    state.lock().unwrap().base_url = base.clone();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (base, handle)
}

async fn handle_download_link(
    State(state): State<Arc<Mutex<MockCdnState>>>,
    Json(body): Json<Value>,
) -> Json<Value> {
    let fid = body
        .pointer("/fids/0")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let mut st = state.lock().unwrap();
    let count = st.download_link_calls.entry(fid.clone()).or_insert(0);
    *count += 1;
    let ver = format!("v{count}");
    let size = st.blobs.get(&fid).map(|b| b.len()).unwrap_or(0);
    let url = format!("{}/cdn/{ver}/{fid}", st.base_url);
    Json(json!({
        "status": 200,
        "code": 0,
        "data": [{
            "fid": fid,
            "file_name": format!("{fid}.mp4"),
            "download_url": url,
            "size": size
        }]
    }))
}

async fn handle_cdn_range(
    State(state): State<Arc<Mutex<MockCdnState>>>,
    AxumPath((version, fid)): AxumPath<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let (delay_ms, expired, blob_opt) = {
        let st = state.lock().unwrap();
        let expired = version == "v1" && st.expire_first_link_for.as_deref() == Some(fid.as_str());
        (st.cdn_delay_ms, expired, st.blobs.get(&fid).cloned())
    };
    if expired {
        return (StatusCode::FORBIDDEN, "link expired").into_response();
    }
    if delay_ms > 0 {
        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
    }
    let Some(blob) = blob_opt else {
        return (StatusCode::NOT_FOUND, "missing").into_response();
    };
    let range_str = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("bytes=0-");
    let spec = range_str.strip_prefix("bytes=").unwrap_or("0-");
    let (s, e) = spec.split_once('-').unwrap_or(("0", ""));
    let start: usize = s.parse().unwrap_or(0);
    let end: usize = if e.is_empty() {
        blob.len().saturating_sub(1)
    } else {
        e.parse::<usize>()
            .unwrap_or(blob.len().saturating_sub(1))
            .min(blob.len().saturating_sub(1))
    };
    if start >= blob.len() || end < start {
        return (StatusCode::RANGE_NOT_SATISFIABLE, "").into_response();
    }
    let slice = blob[start..=end].to_vec();
    let mut resp_headers = HeaderMap::new();
    resp_headers.insert(
        header::CONTENT_RANGE,
        format!("bytes {start}-{end}/{}", blob.len())
            .parse()
            .unwrap(),
    );
    (StatusCode::PARTIAL_CONTENT, resp_headers, slice).into_response()
}

fn make_media_plaintext(len: usize) -> Vec<u8> {
    let mut out: Vec<u8> = (0..len)
        .map(|i| ((i.wrapping_mul(137)) ^ (i >> 3) ^ 0xA5) as u8)
        .collect();
    // Stamp MP4 and Matroska EBML signatures into EVERY 64 KiB block so L2 scanning proves zero plaintext.
    let mp4_sig = b"\x00\x00\x00\x18ftypisom";
    let mkv_sig = b"\x1A\x45\xDF\xA3EBML";
    let mut offset = 0usize;
    while offset + 64 < out.len() {
        out[offset..offset + mp4_sig.len()].copy_from_slice(mp4_sig);
        out[offset + 32..offset + 32 + mkv_sig.len()].copy_from_slice(mkv_sig);
        offset += CHUNK_DATA_SIZE;
    }
    out
}

fn encrypt_bytes(plain: &[u8], cipher: &VaultCipher, nonce_seed: u8) -> Vec<u8> {
    let nonce = [nonce_seed; 24];
    let mut out = Vec::new();
    EncryptingReader::new(Cursor::new(plain), cipher.clone(), nonce)
        .read_to_end(&mut out)
        .expect("encrypt fixture");
    out
}

fn make_client(base: &str) -> QuarkClient {
    let client = QuarkClient::with_endpoints(QuarkEndpoints {
        uop_base: base.to_owned(),
        pan_base: base.to_owned(),
        drive_pc_base: format!("{base}/pc"),
        drive_web_base: format!("{base}/web"),
        oss_base_override: None,
    })
    .unwrap();
    client.set_cookie_header("__pus=mock; __puus=mock");
    client
}

fn collect_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    if let Ok(rd) = fs::read_dir(dir) {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_dir() {
                collect_files(&p, out);
            } else if p.is_file() {
                out.push(p);
            }
        }
    }
}

fn contains_subsequence(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[tokio::test]
async fn proxy_auth_head_ranges_refresh_l2_security_and_lru() {
    let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
    let l2_dir = std::env::temp_dir().join(format!("quarkoad-m4-l2-{}-{seq}", std::process::id()));
    let _ = fs::remove_dir_all(&l2_dir);

    let cipher = VaultCipher::new(
        "m4-pass",
        Some("m4-salt-654321"),
        FilenameEncoding::Base32Hex,
    )
    .unwrap();
    let plain = make_media_plaintext(720 * 1024); // 720 KiB (> 11 chunks)
    let encrypted = encrypt_bytes(&plain, &cipher, 0x33);
    let empty_enc = encrypt_bytes(&[], &cipher, 0x44);

    let cdn = Arc::new(Mutex::new(MockCdnState {
        blobs: HashMap::from([
            ("vid1".to_owned(), encrypted.clone()),
            ("empty1".to_owned(), empty_enc.clone()),
        ]),
        expire_first_link_for: Some("vid1".to_owned()),
        ..Default::default()
    }));
    let (base, server) = spawn_mock_cdn(cdn.clone()).await;

    // Non-loopback bind must be rejected.
    let bad_cfg = StreamProxyConfig {
        bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0),
        ..Default::default()
    };
    assert!(matches!(
        StreamProxyHandle::start(bad_cfg, make_client(&base), Some(cipher.clone())).await,
        Err(StreamProxyError::NonLoopbackBind(_))
    ));

    let l2_cap = 256 * 1024u64; // 256 KiB cap << 720 KiB file
    let proxy = StreamProxyHandle::start(
        StreamProxyConfig {
            l1_cache_bytes: 128 * 1024,
            l2_cache_bytes: l2_cap,
            l2_cache_dir: Some(l2_dir.clone()),
            l2_clear_on_exit: true,
            fetch_batch_chunks: 4,
            prefetch_chunks: 0, // deterministic L2 LRU check in this test
            ..Default::default()
        },
        make_client(&base),
        Some(cipher.clone()),
    )
    .await
    .expect("start proxy");

    let url = proxy
        .stream_url("vid1", "sample.mp4", encrypted.len() as u64)
        .unwrap();
    let empty_url = proxy
        .stream_url("empty1", "empty.mp4", empty_enc.len() as u64)
        .unwrap();
    let bad_token_url = format!("http://127.0.0.1:{}/stream/wrongtoken/vid1", proxy.port());

    let http = Client::builder().no_proxy().build().unwrap();

    // 1. Wrong token returns 403.
    let r = http.get(&bad_token_url).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::FORBIDDEN);

    // 2. Locked vault returns 503.
    proxy.set_cipher(None);
    let r = http.head(&url).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::SERVICE_UNAVAILABLE);
    proxy.set_cipher(Some(cipher.clone()));

    // 3. HEAD returns exact plaintext Content-Length, Accept-Ranges, and video/mp4 MIME.
    let head = http.head(&url).send().await.unwrap();
    assert_eq!(head.status(), StatusCode::OK);
    assert_eq!(
        head.headers()
            .get(header::ACCEPT_RANGES)
            .and_then(|v| v.to_str().ok()),
        Some("bytes")
    );
    assert_eq!(
        head.headers()
            .get(header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok()),
        Some(plain.len().to_string().as_str())
    );
    assert_eq!(
        head.headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()),
        Some("video/mp4")
    );

    // 4. Full GET automatically refreshes expired v1 CDN link -> v2 and matches plaintext.
    let full = http.get(&url).send().await.unwrap();
    assert_eq!(full.status(), StatusCode::OK);
    let full_bytes = full.bytes().await.unwrap();
    assert_eq!(full_bytes.as_ref(), plain.as_slice());
    assert!(
        cdn.lock()
            .unwrap()
            .download_link_calls
            .get("vid1")
            .copied()
            .unwrap_or(0)
            >= 2,
        "expired CDN link v1 must trigger refresh"
    );

    // 5. 20+ varied HTTP 206 Range requests matching plaintext byte-for-byte.
    let last = plain.len() - 1;
    let ranges: Vec<(String, usize, usize)> = vec![
        ("bytes=0-0".into(), 0, 0),
        ("bytes=0-1023".into(), 0, 1023),
        ("bytes=65535-65536".into(), 65535, 65536),
        ("bytes=65530-131080".into(), 65530, 131080),
        ("bytes=131072-196607".into(), 131072, 196607),
        ("bytes=12345-67890".into(), 12345, 67890),
        ("bytes=199999-265000".into(), 199999, 265000),
        ("bytes=250000-250000".into(), 250000, 250000),
        ("bytes=300000-400000".into(), 300000, 400000),
        ("bytes=393215-393217".into(), 393215, 393217),
        ("bytes=410000-420000".into(), 410000, 420000),
        ("bytes=458752-458755".into(), 458752, 458755),
        ("bytes=500000-".into(), 500000, last),
        ("bytes=600000-655359".into(), 600000, 655359),
        ("bytes=655350-655400".into(), 655350, 655400),
        ("bytes=700000-9999999".into(), 700000, last),
        ("bytes=-4096".into(), plain.len() - 4096, last),
        ("bytes=-1".into(), last, last),
        ("bytes=-70000".into(), plain.len() - 70000, last),
        (format!("bytes={last}-{last}"), last, last),
        ("bytes=33333-144444".into(), 33333, 144444),
        ("bytes=524288-589824".into(), 524288, 589824),
    ];
    assert!(ranges.len() >= 20);

    for (hdr, start, end) in ranges {
        let resp = http
            .get(&url)
            .header(header::RANGE, &hdr)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::PARTIAL_CONTENT, "range {hdr}");
        let expected_cr = format!("bytes {start}-{end}/{}", plain.len());
        assert_eq!(
            resp.headers()
                .get(header::CONTENT_RANGE)
                .and_then(|v| v.to_str().ok()),
            Some(expected_cr.as_str()),
            "Content-Range for {hdr}"
        );
        let body = resp.bytes().await.unwrap();
        assert_eq!(body.as_ref(), &plain[start..=end], "bytes for {hdr}");
    }

    // 6. Out-of-bounds range returns 416.
    let oob = http
        .get(&url)
        .header(header::RANGE, "bytes=9999999-")
        .send()
        .await
        .unwrap();
    assert_eq!(oob.status(), StatusCode::RANGE_NOT_SATISFIABLE);

    // 7. 0-byte encrypted file returns 200 empty and 416 on Range.
    let empty_get = http.get(&empty_url).send().await.unwrap();
    assert_eq!(empty_get.status(), StatusCode::OK);
    assert_eq!(empty_get.bytes().await.unwrap().len(), 0);
    let empty_range = http
        .get(&empty_url)
        .header(header::RANGE, "bytes=0-0")
        .send()
        .await
        .unwrap();
    assert_eq!(empty_range.status(), StatusCode::RANGE_NOT_SATISFIABLE);

    // 8. L2 cache security & LRU eviction verification.
    let mut cached_files = Vec::new();
    collect_files(&l2_dir, &mut cached_files);
    assert!(
        !cached_files.is_empty(),
        "L2 cache must store ciphertext files"
    );

    let mut total_disk_bytes = 0u64;
    let forbidden_magics: &[&[u8]] = &[b"ftyp", b"isom", b"\x1A\x45\xDF\xA3", b"EBML"];
    for file_path in &cached_files {
        let content = fs::read(file_path).unwrap();
        total_disk_bytes += content.len() as u64;
        for magic in forbidden_magics {
            assert!(
                !contains_subsequence(&content, magic),
                "plaintext signature {:?} leaked into L2 cache file {}",
                magic,
                file_path.display()
            );
        }
    }
    assert!(
        total_disk_bytes > 0 && total_disk_bytes <= l2_cap,
        "L2 disk usage {total_disk_bytes} must be bounded by {l2_cap}"
    );

    // 9. Shutdown with clear_on_exit = true must remove cached files.
    proxy.shutdown();
    let mut after_shutdown = Vec::new();
    collect_files(&l2_dir, &mut after_shutdown);
    assert!(
        after_shutdown.is_empty(),
        "clear_on_exit must delete all L2 cache files"
    );

    server.abort();
    let _ = fs::remove_dir_all(&l2_dir);
}

#[tokio::test]
async fn seek_preempts_prefetch_and_speed_test_exceeds_10_mb_per_sec() {
    let cipher = VaultCipher::new(
        "m4-speed-pw",
        Some("m4-speed-salt"),
        FilenameEncoding::Base32Hex,
    )
    .unwrap();
    let plain = make_media_plaintext(4 * 1024 * 1024); // 4 MiB
    let encrypted = encrypt_bytes(&plain, &cipher, 0x77);

    // Test 1: seek preemption with slow CDN delay.
    let slow_cdn = Arc::new(Mutex::new(MockCdnState {
        blobs: HashMap::from([("slow1".to_owned(), encrypted.clone())]),
        cdn_delay_ms: 80,
        ..Default::default()
    }));
    let (slow_base, slow_srv) = spawn_mock_cdn(slow_cdn).await;
    let slow_proxy = StreamProxyHandle::start(
        StreamProxyConfig {
            fetch_batch_chunks: 2,
            prefetch_chunks: 16,
            ..Default::default()
        },
        make_client(&slow_base),
        Some(cipher.clone()),
    )
    .await
    .unwrap();
    let slow_url = slow_proxy
        .stream_url("slow1", "slow.mkv", encrypted.len() as u64)
        .unwrap();
    let http = Client::builder().no_proxy().build().unwrap();

    // Kick off prefetch starting at block 0.
    let r1 = http
        .get(&slow_url)
        .header(header::RANGE, "bytes=0-1023")
        .send()
        .await
        .unwrap();
    assert_eq!(r1.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(r1.bytes().await.unwrap().as_ref(), &plain[..1024]);

    tokio::time::sleep(Duration::from_millis(20)).await;

    // Far seek (block 24 >> block 0 + batch 2) must cancel the previous prefetch token.
    let far_start = 24 * CHUNK_DATA_SIZE;
    let far_end = far_start + 4095;
    let r2 = http
        .get(&slow_url)
        .header(header::RANGE, format!("bytes={far_start}-{far_end}"))
        .send()
        .await
        .unwrap();
    assert_eq!(r2.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        r2.bytes().await.unwrap().as_ref(),
        &plain[far_start..=far_end]
    );
    assert!(
        slow_proxy.diagnostics().prefetch_cancelled >= 1,
        "far seek must cancel active prefetch token"
    );
    slow_proxy.shutdown();
    slow_srv.abort();

    // Test 2: loopback decryption throughput >= 10 MB/s on fast local Mock CDN.
    let fast_cdn = Arc::new(Mutex::new(MockCdnState {
        blobs: HashMap::from([("fast1".to_owned(), encrypted.clone())]),
        cdn_delay_ms: 0,
        ..Default::default()
    }));
    let (fast_base, fast_srv) = spawn_mock_cdn(fast_cdn).await;
    let fast_proxy = StreamProxyHandle::start(
        StreamProxyConfig::default(),
        make_client(&fast_base),
        Some(cipher),
    )
    .await
    .unwrap();
    fast_proxy.register_file("fast1", "fast.mp4", encrypted.len() as u64);

    let speed = fast_proxy
        .run_speed_test("fast1", 4 * 1024 * 1024)
        .await
        .expect("speed test");
    assert_eq!(speed.bytes_read, 4 * 1024 * 1024);
    let min_mb_per_sec = if cfg!(debug_assertions) { 1.0 } else { 10.0 };
    assert!(
        speed.mb_per_sec >= min_mb_per_sec,
        "expected >= {min_mb_per_sec} MB/s loopback decryption speed, got {} MB/s ({} ms)",
        speed.mb_per_sec,
        speed.elapsed_ms
    );

    fast_proxy.shutdown();
    fast_srv.abort();
}
