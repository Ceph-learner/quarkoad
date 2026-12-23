use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Cursor, Read};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use quark_client::{QuarkClient, QuarkEndpoints};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use transfer_manager::{RetryPolicy, TransferError, TransferManager, VerifyMode};
use vault_crypt::{DecryptingReader, FilenameEncoding, VaultCipher};
use vault_store::VaultDatabase;

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Default)]
struct MockOssState {
    expected_md5: Option<String>,
    parts: BTreeMap<u32, Vec<u8>>,
    put_part_numbers: Vec<u32>,
    saw_hash_ctx_on_part2: Option<String>,
    saw_hash_ctx_on_part3: Option<String>,
    saw_put_oss_ua: bool,
    saw_complete_oss_ua: bool,
    complete_xml: Option<String>,
    assembled: Vec<u8>,
    fail_part3_permanently: bool,
    fail_part2_503_remaining: usize,
    corrupt_cdn_byte: bool,
    part_size: u64,
    base_url: String,
    hash_ctx_mode: HashCtxMode,
    max_inflight: usize,
    cur_inflight: usize,
    verified_ctxs: BTreeMap<u32, String>,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum HashCtxMode {
    #[default]
    Synthetic,
    None,
    RealSha1,
}

async fn spawn_mock_oss(state: Arc<Mutex<MockOssState>>) -> (String, tokio::task::JoinHandle<()>) {
    let app = Router::new()
        .route("/pc/1/clouddrive/file/upload/pre", post(upload_pre))
        .route("/pc/1/clouddrive/file/update/hash", post(upload_hash))
        .route("/pc/1/clouddrive/file/upload/auth", post(upload_auth))
        .route("/pc/1/clouddrive/file/upload/finish", post(upload_finish))
        .route("/pc/1/clouddrive/file/download", post(file_download))
        .route("/oss/{bucket}/{obj}", put(oss_put_part))
        .route("/oss/{bucket}/{obj}", post(oss_complete))
        .route("/cdn/blob", get(cdn_range))
        .with_state(state.clone());

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    let base = format!("http://{addr}");
    state.lock().unwrap().base_url = base.clone();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (base, handle)
}

async fn upload_pre(State(state): State<Arc<Mutex<MockOssState>>>) -> Json<Value> {
    let part_size = state.lock().unwrap().part_size;
    Json(json!({
        "status": 200,
        "code": 0,
        "data": {
            "task_id": "srv-task-1",
            "upload_id": "oss-uid-1",
            "bucket": "test-bucket",
            "obj_key": "obj1",
            "auth_info": "auth-info-1",
            "upload_url": "pds.quark.cn",
            "callback": { "callbackUrl": "https://callback.invalid" },
            "finish": false
        },
        "metadata": { "part_size": part_size }
    }))
}

async fn upload_hash(
    State(state): State<Arc<Mutex<MockOssState>>>,
    Json(body): Json<Value>,
) -> Json<Value> {
    state.lock().unwrap().expected_md5 = body.get("md5").and_then(Value::as_str).map(str::to_owned);
    Json(json!({
        "status": 200,
        "code": 0,
        "data": { "finish": false }
    }))
}

async fn upload_auth() -> Json<Value> {
    Json(json!({
        "status": 200,
        "code": 0,
        "data": { "auth_key": "OSS mocked:signature" }
    }))
}

async fn oss_put_part(
    State(state): State<Arc<Mutex<MockOssState>>>,
    AxumPath((_bucket, _obj)): AxumPath<(String, String)>,
    Query(query): Query<BTreeMap<String, String>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let part_num: u32 = query
        .get("partNumber")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let (mode, expected_ctx, req_hash_ctx, early_resp) = {
        let mut st = state.lock().unwrap();
        st.put_part_numbers.push(part_num);
        st.cur_inflight += 1;
        if st.cur_inflight > st.max_inflight {
            st.max_inflight = st.cur_inflight;
        }
        if headers
            .get("x-oss-user-agent")
            .and_then(|v| v.to_str().ok())
            == Some(quark_client::OSS_USER_AGENT)
        {
            st.saw_put_oss_ua = true;
        }

        let req_hash_ctx = headers
            .get("x-oss-hash-ctx")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let mut early = None;
        if part_num == 2 {
            st.saw_hash_ctx_on_part2 = req_hash_ctx.clone();
            if st.fail_part2_503_remaining > 0 {
                st.fail_part2_503_remaining -= 1;
                st.cur_inflight = st.cur_inflight.saturating_sub(1);
                early = Some((StatusCode::SERVICE_UNAVAILABLE, "transient").into_response());
            }
        }
        if early.is_none() && part_num == 3 {
            st.saw_hash_ctx_on_part3 = req_hash_ctx.clone();
            if st.fail_part3_permanently {
                st.cur_inflight = st.cur_inflight.saturating_sub(1);
                early = Some((StatusCode::INTERNAL_SERVER_ERROR, "injected fault").into_response());
            }
        }
        let mode = st.hash_ctx_mode;
        let expected_ctx = st.verified_ctxs.get(&part_num).cloned();
        if early.is_none() {
            st.parts.insert(part_num, body.to_vec());
        }
        (mode, expected_ctx, req_hash_ctx, early)
    };
    if let Some(resp) = early_resp {
        return resp;
    }

    if mode == HashCtxMode::None || mode == HashCtxMode::RealSha1 {
        tokio::time::sleep(std::time::Duration::from_millis(60)).await;
    }

    let mut st = state.lock().unwrap();
    st.cur_inflight = st.cur_inflight.saturating_sub(1);
    if mode == HashCtxMode::RealSha1 && part_num >= 2 && req_hash_ctx != expected_ctx {
        return (StatusCode::BAD_REQUEST, "hash ctx mismatch").into_response();
    }

    let mut resp_headers = HeaderMap::new();
    resp_headers.insert(
        header::ETAG,
        format!("\"etag-part-{part_num}\"").parse().unwrap(),
    );
    match mode {
        HashCtxMode::Synthetic => {
            resp_headers.insert(
                "x-oss-hash-ctx",
                format!("ctx-after-{part_num}").parse().unwrap(),
            );
        }
        HashCtxMode::RealSha1 => {
            if let Some(ctx_val) = st.verified_ctxs.get(&(part_num + 1)) {
                resp_headers.insert("x-oss-hash-ctx", ctx_val.parse().unwrap());
            }
        }
        HashCtxMode::None => {}
    }
    (StatusCode::OK, resp_headers, "").into_response()
}

async fn oss_complete(
    State(state): State<Arc<Mutex<MockOssState>>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let xml = String::from_utf8(body.to_vec()).unwrap();
    let mut st = state.lock().unwrap();
    st.saw_complete_oss_ua = headers
        .get("x-oss-user-agent")
        .and_then(|v| v.to_str().ok())
        == Some(quark_client::OSS_USER_AGENT);
    st.complete_xml = Some(xml);
    let mut assembled = Vec::new();
    for bytes in st.parts.values() {
        assembled.extend_from_slice(bytes);
    }
    st.assembled = assembled;
    // Intentionally return HTTP 203 Non-Authoritative Information (Alibaba OSS callback behavior).
    (StatusCode::NON_AUTHORITATIVE_INFORMATION, "<ok/>").into_response()
}

async fn upload_finish() -> Json<Value> {
    Json(json!({
        "status": 200,
        "code": 0,
        "data": { "fid": "remote-fid-1" }
    }))
}

async fn file_download(State(state): State<Arc<Mutex<MockOssState>>>) -> Json<Value> {
    let st = state.lock().unwrap();
    let url = format!("{}/cdn/blob", st.base_url);
    Json(json!({
        "status": 200,
        "code": 0,
        "data": [{
            "fid": "remote-fid-1",
            "file_name": "enc",
            "download_url": url,
            "size": st.assembled.len()
        }]
    }))
}

async fn cdn_range(State(state): State<Arc<Mutex<MockOssState>>>, headers: HeaderMap) -> Response {
    let st = state.lock().unwrap();
    let range = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("bytes=0-0");
    let spec = range.strip_prefix("bytes=").unwrap_or("0-0");
    let (s, e) = spec.split_once('-').unwrap();
    let start: usize = s.parse().unwrap();
    let end: usize = e.parse::<usize>().unwrap().min(st.assembled.len() - 1);
    let mut slice = st.assembled[start..=end].to_vec();
    if st.corrupt_cdn_byte && !slice.is_empty() {
        slice[0] ^= 0xFF;
    }
    (StatusCode::PARTIAL_CONTENT, slice).into_response()
}

fn deterministic_data(len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| ((i.wrapping_mul(131)) ^ (i >> 4) ^ 0x5A) as u8)
        .collect()
}

fn snapshot_dir_entries(dir: &std::path::Path) -> BTreeSet<String> {
    fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

#[tokio::test]
async fn streaming_upload_resume_retry_and_verification() {
    let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
    let test_dir = std::env::temp_dir().join(format!("quarkoad-m3-{}-{seq}", std::process::id()));
    let _ = fs::remove_dir_all(&test_dir);
    fs::create_dir_all(&test_dir).unwrap();

    let plain = deterministic_data(600 * 1024); // 600 KiB
    let src_path = test_dir.join("movie_4k_test.mp4");
    fs::write(&src_path, &plain).unwrap();

    let tmp_before = snapshot_dir_entries(&test_dir);

    let oss = Arc::new(Mutex::new(MockOssState {
        part_size: 150 * 1024, // 150 KiB -> unaligned with 64 KiB encryption chunks
        fail_part2_503_remaining: 2,
        fail_part3_permanently: true,
        ..Default::default()
    }));
    let (base, server) = spawn_mock_oss(oss.clone()).await;

    let client = QuarkClient::with_endpoints(QuarkEndpoints {
        uop_base: base.clone(),
        pan_base: base.clone(),
        drive_pc_base: format!("{base}/pc"),
        drive_web_base: format!("{base}/web"),
        oss_base_override: Some(format!("{base}/oss")),
    })
    .unwrap();
    client.set_cookie_header("__pus=abc; __puus=def");

    let db = Arc::new(Mutex::new(VaultDatabase::open_in_memory().unwrap()));
    let manager = TransferManager::with_retry_policy(
        client,
        db.clone(),
        RetryPolicy {
            max_retries: 3,
            base_delay_ms: 10,
        },
    );
    let cipher = VaultCipher::new(
        "m3-pass",
        Some("m3-salt-123456"),
        FilenameEncoding::Base32Hex,
    )
    .unwrap();

    let task = manager
        .enqueue_file(&src_path, "vault-root", &cipher)
        .expect("enqueue");
    assert_eq!(task.state, "queued");
    assert_eq!(manager.recover_interrupted_tasks().unwrap(), 1);
    assert_eq!(
        manager.list_tasks().unwrap()[0].state,
        "paused",
        "interrupted queued task must recover to paused on startup"
    );

    let saw_hashing = Arc::new(Mutex::new(false));
    let saw_hashing_cb = saw_hashing.clone();
    let cb = Arc::new(move |view: transfer_manager::TransferTaskView| {
        if view.state == "hashing" {
            *saw_hashing_cb.lock().unwrap() = true;
        }
    });

    // Attempt 1: part 2 retries 503 twice and succeeds; part 3 fails permanently -> task fails cleanly.
    let err = manager
        .run_task(
            &task.id,
            cipher.clone(),
            VerifyMode::SampleHeaderAndTail,
            Some(cb),
        )
        .await
        .expect_err("part 3 fault should fail attempt 1");
    assert!(
        *saw_hashing.lock().unwrap(),
        "Phase 1 must emit hashing state"
    );
    assert!(matches!(err, TransferError::Quark(_)));
    assert_eq!(
        db.lock()
            .unwrap()
            .list_upload_parts(&task.id)
            .unwrap()
            .len(),
        2,
        "parts 1 and 2 must be persisted for resume (err={err:?}, put_parts={:?})",
        oss.lock().unwrap().put_part_numbers
    );
    assert_eq!(
        oss.lock().unwrap().saw_hash_ctx_on_part2.as_deref(),
        Some("ctx-after-1")
    );

    // Clear fault & resume: Mock OSS must NOT receive PUT for parts 1 or 2 again.
    {
        let mut st = oss.lock().unwrap();
        st.fail_part3_permanently = false;
        st.put_part_numbers.clear();
    }

    let remote_fid = manager
        .run_task(
            &task.id,
            cipher.clone(),
            VerifyMode::SampleHeaderAndTail,
            None,
        )
        .await
        .expect("resume should succeed and verify");
    assert_eq!(remote_fid, "remote-fid-1");

    {
        let st = oss.lock().unwrap();
        assert_eq!(
            st.put_part_numbers,
            vec![3, 4, 5],
            "resumed run must skip parts 1 and 2"
        );
        assert!(st.saw_put_oss_ua, "PUT must send x-oss-user-agent");
        assert!(
            st.saw_complete_oss_ua,
            "CompleteMultipartUpload must send x-oss-user-agent"
        );
        assert_eq!(
            st.saw_hash_ctx_on_part3.as_deref(),
            Some("ctx-after-2"),
            "resumed run must restore persisted x-oss-hash-ctx"
        );
        let xml = st.complete_xml.as_deref().unwrap();
        for p in 1..=5 {
            assert!(xml.contains(&format!("<PartNumber>{p}</PartNumber>")));
            assert!(xml.contains(&format!("<ETag>\"etag-part-{p}\"</ETag>")));
        }

        let mut dec = DecryptingReader::new(
            Cursor::new(&st.assembled),
            cipher.clone(),
            st.assembled.len() as u64,
        )
        .expect("open decrypt");
        let mut recovered = Vec::new();
        dec.read_to_end(&mut recovered).expect("decrypt");
        assert_eq!(recovered, plain);
    }

    // Verify source file untouched and zero temp files created inside test_dir.
    assert_eq!(fs::read(&src_path).unwrap(), plain);
    assert_eq!(snapshot_dir_entries(&test_dir), tmp_before);

    // Verify corrupted CDN byte causes SampleHeaderAndTail verification failure.
    oss.lock().unwrap().corrupt_cdn_byte = true;
    let task2 = manager
        .enqueue_file(&src_path, "vault-root", &cipher)
        .expect("enqueue 2");
    let v_err = manager
        .run_task(&task2.id, cipher, VerifyMode::SampleHeaderAndTail, None)
        .await
        .expect_err("corrupted CDN byte must fail verification");
    assert!(matches!(v_err, TransferError::VerificationFailed(_)));

    server.abort();
    let _ = fs::remove_dir_all(&test_dir);
}

#[tokio::test]
async fn concurrent_upload_without_hash_ctx_and_with_verified_sha1_ctx() {
    let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
    let test_dir =
        std::env::temp_dir().join(format!("quarkoad-m3-par-{}-{seq}", std::process::id()));
    let _ = fs::remove_dir_all(&test_dir);
    fs::create_dir_all(&test_dir).unwrap();

    let plain = deterministic_data(900 * 1024); // 900 KiB -> 7 parts at 128 KiB (64-byte aligned)
    let src_path = test_dir.join("parallel_test.mp4");
    fs::write(&src_path, &plain).unwrap();
    let cipher = VaultCipher::new(
        "par-pass",
        Some("par-salt-123456"),
        FilenameEncoding::Base32Hex,
    )
    .unwrap();

    // Case A: server omits x-oss-hash-ctx -> 4-way concurrent uploads
    let oss_no_ctx = Arc::new(Mutex::new(MockOssState {
        part_size: 128 * 1024,
        hash_ctx_mode: HashCtxMode::None,
        ..Default::default()
    }));
    let (base_a, srv_a) = spawn_mock_oss(oss_no_ctx.clone()).await;
    let client_a = QuarkClient::with_endpoints(QuarkEndpoints {
        uop_base: base_a.clone(),
        pan_base: base_a.clone(),
        drive_pc_base: format!("{base_a}/pc"),
        drive_web_base: format!("{base_a}/web"),
        oss_base_override: Some(format!("{base_a}/oss")),
    })
    .unwrap();
    client_a.set_cookie_header("__pus=abc; __puus=def");
    let db_a = Arc::new(Mutex::new(VaultDatabase::open_in_memory().unwrap()));
    let mgr_a = TransferManager::new(client_a, db_a);
    let task_a = mgr_a.enqueue_file(&src_path, "root", &cipher).unwrap();
    mgr_a
        .run_task(&task_a.id, cipher.clone(), VerifyMode::None, None)
        .await
        .expect("concurrent no-ctx upload");
    assert!(
        oss_no_ctx.lock().unwrap().max_inflight >= 2,
        "expected concurrent part uploads when server omits x-oss-hash-ctx"
    );
    srv_a.abort();

    // Case B: server returns real matching SHA-1 x-oss-hash-ctx -> self-verified 4-way concurrent
    let oss_ctx = Arc::new(Mutex::new(MockOssState {
        part_size: 128 * 1024,
        hash_ctx_mode: HashCtxMode::RealSha1,
        ..Default::default()
    }));
    let (base_b, srv_b) = spawn_mock_oss(oss_ctx.clone()).await;
    let client_b = QuarkClient::with_endpoints(QuarkEndpoints {
        uop_base: base_b.clone(),
        pan_base: base_b.clone(),
        drive_pc_base: format!("{base_b}/pc"),
        drive_web_base: format!("{base_b}/web"),
        oss_base_override: Some(format!("{base_b}/oss")),
    })
    .unwrap();
    client_b.set_cookie_header("__pus=abc; __puus=def");
    let db_b = Arc::new(Mutex::new(VaultDatabase::open_in_memory().unwrap()));
    let mgr_b = TransferManager::new(client_b, db_b);
    let task_b = mgr_b.enqueue_file(&src_path, "root", &cipher).unwrap();
    let nonce_bytes: [u8; 24] = data_encoding::HEXLOWER
        .decode(task_b.initial_nonce_hex.as_bytes())
        .unwrap()
        .try_into()
        .unwrap();
    let cancel = tokio_util::sync::CancellationToken::new();
    let (_, snaps) = transfer_manager::compute_encrypted_hashes_and_part_ctxs(
        &src_path,
        &cipher,
        &nonce_bytes,
        128 * 1024,
        &cancel,
        |_, _| {},
    )
    .unwrap();
    {
        let mut st = oss_ctx.lock().unwrap();
        for (idx, snap) in snaps.iter().enumerate().skip(1) {
            st.verified_ctxs
                .insert((idx + 1) as u32, snap.to_oss_hash_ctx_base64());
        }
    }
    mgr_b
        .run_task(
            &task_b.id,
            cipher.clone(),
            VerifyMode::SampleHeaderAndTail,
            None,
        )
        .await
        .expect("self-verified concurrent sha1-ctx upload");
    {
        let st = oss_ctx.lock().unwrap();
        assert!(
            st.max_inflight >= 2,
            "expected verified concurrent uploads (max_inflight={})",
            st.max_inflight
        );
        let mut dec = DecryptingReader::new(
            Cursor::new(&st.assembled),
            cipher,
            st.assembled.len() as u64,
        )
        .expect("decrypt");
        let mut out = Vec::new();
        dec.read_to_end(&mut out).unwrap();
        assert_eq!(out, plain);
    }
    srv_b.abort();
    let _ = fs::remove_dir_all(&test_dir);
}
