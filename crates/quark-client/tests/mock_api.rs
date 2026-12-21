use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use quark_client::{AccountInfo, QrPollStatus, QuarkClient, QuarkClientError, QuarkEndpoints};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use vault_crypt::{ciphertext_size, FilenameEncoding, VaultCipher};

#[derive(Default)]
struct MockState {
    poll_count: usize,
    member_pc_fail: bool,
    vault_root_exists: bool,
    last_seen_cookie: Option<String>,
    last_download_body: Option<Value>,
}

async fn spawn_mock_server(state: Arc<Mutex<MockState>>) -> (String, tokio::task::JoinHandle<()>) {
    let app = Router::new()
        .route("/cas/ajax/getTokenForQrcodeLogin", get(qr_token))
        .route("/cas/ajax/getServiceTicketByQrcodeToken", get(qr_poll))
        .route("/account/info", get(account_info))
        .route("/pc/1/clouddrive/member", get(member_pc))
        .route("/web/1/clouddrive/member", get(member_web))
        .route("/pc/1/clouddrive/file/sort", get(file_sort))
        .route("/pc/1/clouddrive/file", post(file_create))
        .route("/pc/1/clouddrive/file/download", post(file_download))
        .with_state(state);

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}"), handle)
}

async fn qr_token() -> Json<Value> {
    Json(json!({
        "status": 2000000,
        "message": "ok",
        "data": { "members": { "token": "tok-12345" } }
    }))
}

async fn qr_poll(
    State(state): State<Arc<Mutex<MockState>>>,
    Query(params): Query<HashMap<String, String>>,
) -> Json<Value> {
    let token = params.get("token").map(String::as_str).unwrap_or("");
    if token == "expired-4002" {
        return Json(json!({ "status": 50004002, "message": "expired" }));
    }
    if token == "expired-4003" {
        return Json(json!({ "status": 50004003, "message": "canceled" }));
    }
    if token == "expired-4004" {
        return Json(json!({ "status": 50004004, "message": "timeout" }));
    }
    if token == "unexpected" {
        return Json(json!({ "status": 59999999, "message": "weird" }));
    }

    let mut st = state.lock().unwrap();
    st.poll_count += 1;
    if st.poll_count == 1 {
        Json(json!({ "status": 50004001, "message": "waiting" }))
    } else {
        Json(json!({
            "status": 2000000,
            "message": "ok",
            "data": { "members": { "service_ticket": "st-secret-ticket" } }
        }))
    }
}

async fn account_info() -> Response {
    let mut headers = HeaderMap::new();
    headers.append(
        header::SET_COOKIE,
        "__pus=pus-val-1; Path=/; HttpOnly".parse().unwrap(),
    );
    headers.append(
        header::SET_COOKIE,
        "__puus=puus-v1; Path=/; HttpOnly".parse().unwrap(),
    );
    (
        StatusCode::OK,
        headers,
        Json(json!({
            "success": true,
            "data": { "nickname": "测试用户", "avatarUri": "https://example.com/a.png" }
        })),
    )
        .into_response()
}

async fn member_pc(State(state): State<Arc<Mutex<MockState>>>) -> Response {
    if state.lock().unwrap().member_pc_fail {
        return (StatusCode::INTERNAL_SERVER_ERROR, "pc down").into_response();
    }
    Json(json!({
        "status": 200,
        "code": 0,
        "data": {
            "member_type": "SUPER_VIP",
            "use_capacity": "1048576",
            "total_capacity": 6597069766656u64,
            "exp_at": 1800000000
        }
    }))
    .into_response()
}

async fn member_web() -> Json<Value> {
    Json(json!({
        "status": 200,
        "code": 0,
        "data": {
            "member_type": "EXP_SVIP",
            "use_capacity": 2048,
            "total_capacity": 4096
        }
    }))
}

async fn file_sort(
    State(state): State<Arc<Mutex<MockState>>>,
    headers: HeaderMap,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    let cookie = headers
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let mut st = state.lock().unwrap();
    st.last_seen_cookie = cookie;

    let pdir = params.get("pdir_fid").map(String::as_str).unwrap_or("0");
    let mut resp_headers = HeaderMap::new();
    resp_headers.append(
        header::SET_COOKIE,
        "__puus=puus-v2; Path=/; HttpOnly".parse().unwrap(),
    );

    if pdir == "0" {
        let list = if st.vault_root_exists {
            json!([{
                "fid": "vault-root-fid",
                "file_name": "VaultEnc",
                "pdir_fid": "0",
                "size": 0,
                "dir": true,
                "updated_at": 1000
            }])
        } else {
            json!([])
        };
        return (
            StatusCode::OK,
            resp_headers,
            Json(json!({ "status": 200, "code": 0, "data": { "list": list }, "metadata": { "_total": list.as_array().unwrap().len() } })),
        )
            .into_response();
    }

    let cipher = VaultCipher::new("pw", Some("salt"), FilenameEncoding::Base32Hex).unwrap();
    let enc_dir = cipher.encrypt_segment("旅行视频").unwrap();
    let enc_vid = cipher.encrypt_segment("东京夜景.mp4").unwrap();
    let ct_len = ciphertext_size(123_456);

    (
        StatusCode::OK,
        resp_headers,
        Json(json!({
            "status": 200,
            "code": 0,
            "data": {
                "list": [
                    { "fid": "d1", "file_name": enc_dir, "pdir_fid": pdir, "size": 0, "dir": true, "updated_at": 10 },
                    { "fid": "v1", "file_name": enc_vid, "pdir_fid": pdir, "size": ct_len, "file": true, "updated_at": 20 },
                    { "fid": "u1", "file_name": "stray_unencrypted.txt", "pdir_fid": pdir, "size": 99, "file": true, "updated_at": 30 }
                ]
            },
            "metadata": { "_total": 3 }
        })),
    )
        .into_response()
}

async fn file_create(State(state): State<Arc<Mutex<MockState>>>) -> Json<Value> {
    state.lock().unwrap().vault_root_exists = true;
    Json(json!({
        "status": 200,
        "code": 0,
        "data": { "fid": "vault-root-fid" }
    }))
}

async fn file_download(
    State(state): State<Arc<Mutex<MockState>>>,
    Json(body): Json<Value>,
) -> Json<Value> {
    state.lock().unwrap().last_download_body = Some(body);
    Json(json!({
        "status": 200,
        "code": 0,
        "data": [{
            "fid": "v1",
            "file_name": "enc",
            "download_url": "https://cdn.example.invalid/blob",
            "size": 123504,
            "md5": "deadbeef"
        }]
    }))
}

#[tokio::test]
async fn qr_login_rotation_member_fallback_browse_and_download() {
    let state = Arc::new(Mutex::new(MockState::default()));
    let (base, server) = spawn_mock_server(state.clone()).await;

    let saved_cookies = Arc::new(Mutex::new(Vec::<String>::new()));
    let hook_target = saved_cookies.clone();

    let client = QuarkClient::with_endpoints(QuarkEndpoints {
        uop_base: base.clone(),
        pan_base: base.clone(),
        drive_pc_base: format!("{base}/pc"),
        drive_web_base: format!("{base}/web"),
        oss_base_override: None,
    })
    .expect("client");
    client.set_cookie_update_hook(Arc::new(move |c| {
        hook_target.lock().unwrap().push(c.to_owned());
    }));

    // 1. QR login flow: start -> Waiting -> Confirmed -> exchange ticket
    let session = client.start_qr_login().await.expect("qr start");
    assert_eq!(session.token, "tok-12345");
    assert!(session.qr_svg.contains("<svg"));

    assert_eq!(
        client.poll_qr_login(&session.token).await.unwrap(),
        QrPollStatus::Waiting
    );
    let ticket = match client.poll_qr_login(&session.token).await.unwrap() {
        QrPollStatus::Confirmed { service_ticket } => service_ticket,
        other => panic!("expected confirmed, got {other:?}"),
    };

    let acc: AccountInfo = client.exchange_service_ticket(&ticket).await.unwrap();
    assert_eq!(acc.nickname, "测试用户");
    assert!(client.is_logged_in());
    assert!(client.cookie_header().contains("__puus=puus-v1"));
    assert!(!saved_cookies.lock().unwrap().is_empty());

    // 2. Expired and unexpected poll responses
    for expired in ["expired-4002", "expired-4003", "expired-4004"] {
        assert_eq!(
            client.poll_qr_login(expired).await.unwrap(),
            QrPollStatus::Expired
        );
    }
    assert!(matches!(
        client.poll_qr_login("unexpected").await,
        Err(QuarkClientError::Api { code: 59999999, .. })
    ));

    // 3. Member info primary + fallback
    let member = client.fetch_member_info().await.unwrap();
    assert!(member.is_svip);
    assert_eq!(member.use_capacity, 1_048_576);
    assert_eq!(member.total_capacity, 6_597_069_766_656);

    state.lock().unwrap().member_pc_fail = true;
    let fallback_member = client.fetch_member_info().await.unwrap();
    assert!(fallback_member.is_svip);
    assert_eq!(fallback_member.total_capacity, 4096);

    // 4. ensure_vault_root creates then reuses, and __puus rotates v1 -> v2
    let root1 = client.ensure_vault_root("VaultEnc").await.unwrap();
    assert_eq!(root1.fid, "vault-root-fid");
    assert!(client.cookie_header().contains("__puus=puus-v2"));
    let root2 = client.ensure_vault_root("VaultEnc").await.unwrap();
    assert_eq!(root2.fid, "vault-root-fid");
    assert!(state
        .lock()
        .unwrap()
        .last_seen_cookie
        .as_deref()
        .unwrap()
        .contains("__puus=puus-v2"));

    // 5. list_decrypted_dir decrypts valid entries and preserves stray unencrypted file
    let cipher = VaultCipher::new("pw", Some("salt"), FilenameEncoding::Base32Hex).unwrap();
    let entries = client
        .list_decrypted_dir(&root1.fid, &cipher)
        .await
        .unwrap();
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0].display_name, "旅行视频");
    assert!(entries[0].is_dir && entries[0].encrypted_valid);
    assert_eq!(entries[1].display_name, "东京夜景.mp4");
    assert_eq!(entries[1].plaintext_size, 123_456);
    assert!(entries[1].encrypted_valid);
    assert_eq!(entries[2].display_name, "stray_unencrypted.txt");
    assert!(!entries[2].encrypted_valid);

    // 6. get_download_link
    let link = client.get_download_link("v1").await.unwrap();
    assert_eq!(link.download_url, "https://cdn.example.invalid/blob");
    assert_eq!(
        state.lock().unwrap().last_download_body,
        Some(json!({ "fids": ["v1"] }))
    );

    server.abort();
}
