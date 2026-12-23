//! Async HTTP client for Quark Drive authentication, browsing, and PC download links.

use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use qrcode::render::svg;
use qrcode::QrCode;
use reqwest::header::{
    HeaderMap, HeaderValue, AUTHORIZATION, CONTENT_TYPE, COOKIE, ORIGIN, RANGE, REFERER, USER_AGENT,
};
use reqwest::{Client, Response};
use serde_json::{json, Value};
use uuid::Uuid;
use vault_crypt::{clamp_segment_for_cloud, VaultCipher, CLOUD_MAX_ENCODED_CHARS};

use crate::error::QuarkClientError;
use crate::models::{
    AccountInfo, DecryptedEntry, DownloadLink, FileListPage, MemberInfo, OssPartResult,
    QrLoginSession, QrPollStatus, RawFileItem, RawMemberData, RemoteItem, UploadHashResponse,
    UploadPreResponse,
};
use crate::session::CookieMap;

const PC_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) quark-cloud-drive/2.5.56 Chrome/100.0.4896.160 Electron/18.3.5.4-b478491100 Safari/537.36 Channel/pckk_other_ch";
pub const OSS_USER_AGENT: &str = "aliyun-sdk-js/6.6.1 Chrome 98.0.4758.102 on Windows 10 64-bit";
const QR_CLIENT_ID: &str = "532";

/// Callback invoked whenever HTTP `Set-Cookie` headers update session cookies (e.g. `__puus`).
pub type CookieUpdateHook = Arc<dyn Fn(&str) + Send + Sync>;

/// Configurable base URLs enabling local Mock HTTP server testing.
#[derive(Debug, Clone)]
pub struct QuarkEndpoints {
    pub uop_base: String,
    pub pan_base: String,
    pub drive_pc_base: String,
    pub drive_web_base: String,
    pub oss_base_override: Option<String>,
}

impl Default for QuarkEndpoints {
    fn default() -> Self {
        Self {
            uop_base: "https://uop.quark.cn".to_owned(),
            pan_base: "https://pan.quark.cn".to_owned(),
            drive_pc_base: "https://drive-pc.quark.cn".to_owned(),
            drive_web_base: "https://drive.quark.cn".to_owned(),
            oss_base_override: None,
        }
    }
}

/// HTTP client wrapper configured with `rustls` (`ring` backend) and automatic cookie rotation.
#[derive(Clone)]
pub struct QuarkClient {
    http: Client,
    endpoints: QuarkEndpoints,
    cookies: Arc<RwLock<CookieMap>>,
    cookie_hook: Arc<RwLock<Option<CookieUpdateHook>>>,
}

impl std::fmt::Debug for QuarkClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QuarkClient")
            .field("endpoints", &self.endpoints)
            .field("logged_in", &self.is_logged_in())
            .finish()
    }
}

impl QuarkClient {
    /// Builds a production client pointing at Quark Drive endpoints.
    pub fn new() -> Result<Self, QuarkClientError> {
        Self::with_endpoints(QuarkEndpoints::default())
    }

    /// Builds a client pointing at custom base URLs (for integration testing with Mock HTTP).
    pub fn with_endpoints(endpoints: QuarkEndpoints) -> Result<Self, QuarkClientError> {
        let http = Client::builder()
            .cookie_store(false)
            .user_agent(PC_USER_AGENT)
            .pool_max_idle_per_host(8)
            .tcp_nodelay(true)
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(Duration::from_secs(90))
            .build()?;
        Ok(Self {
            http,
            endpoints,
            cookies: Arc::new(RwLock::new(CookieMap::default())),
            cookie_hook: Arc::new(RwLock::new(None)),
        })
    }

    /// Returns a reference to the underlying `reqwest::Client`.
    pub fn http(&self) -> &Client {
        &self.http
    }

    /// Registers a hook called whenever cookies change due to login or `Set-Cookie` rotation.
    pub fn set_cookie_update_hook(&self, hook: CookieUpdateHook) {
        if let Ok(mut guard) = self.cookie_hook.write() {
            *guard = Some(hook);
        }
    }

    /// Replaces/merges the active session cookie string from a raw `Cookie` header.
    pub fn set_cookie_header(&self, raw_cookie: &str) {
        let updated = {
            let Ok(mut guard) = self.cookies.write() else {
                return;
            };
            guard.clear();
            let changed = guard.merge_header_str(raw_cookie);
            if changed {
                tracing::debug!(cookies = %guard.redacted_summary(), "session cookies loaded");
                Some(guard.to_header_string())
            } else {
                None
            }
        };
        if let Some(serialized) = updated {
            self.notify_cookie_hook(&serialized);
        }
    }

    /// Returns the serialized `Cookie` header string (sensitive — never log raw!).
    pub fn cookie_header(&self) -> String {
        self.cookies
            .read()
            .map(|g| g.to_header_string())
            .unwrap_or_default()
    }

    /// Clears all in-memory session cookies.
    pub fn clear_cookies(&self) {
        if let Ok(mut guard) = self.cookies.write() {
            guard.clear();
        }
        tracing::debug!("session cookies cleared");
    }

    /// Returns whether authentication cookies (`__pus` or `__puus`) are loaded.
    pub fn is_logged_in(&self) -> bool {
        self.cookies
            .read()
            .map(|g| g.has_auth_cookies())
            .unwrap_or(false)
    }

    fn base_headers(&self) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static(PC_USER_AGENT));
        headers.insert(REFERER, HeaderValue::from_static("https://pan.quark.cn/"));
        headers.insert(ORIGIN, HeaderValue::from_static("https://pan.quark.cn"));
        let cookie = self.cookie_header();
        if !cookie.is_empty() {
            if let Ok(hv) = HeaderValue::from_str(&cookie) {
                headers.insert(COOKIE, hv);
            }
        }
        headers
    }

    fn capture_set_cookies(&self, headers: &HeaderMap) {
        let updated = {
            let Ok(mut guard) = self.cookies.write() else {
                return;
            };
            if guard.apply_set_cookie_headers(headers) {
                tracing::debug!(cookies = %guard.redacted_summary(), "session cookies rotated");
                Some(guard.to_header_string())
            } else {
                None
            }
        };
        if let Some(serialized) = updated {
            self.notify_cookie_hook(&serialized);
        }
    }

    fn notify_cookie_hook(&self, cookie_str: &str) {
        let hook = self.cookie_hook.read().ok().and_then(|g| g.clone());
        if let Some(cb) = hook {
            cb(cookie_str);
        }
    }

    async fn get_json(&self, url: &str) -> Result<Value, QuarkClientError> {
        let resp = self
            .http
            .get(url)
            .headers(self.base_headers())
            .send()
            .await?;
        self.capture_set_cookies(resp.headers());
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            if status.as_u16() == 401 || status.as_u16() == 403 {
                return Err(QuarkClientError::Unauthorized);
            }
            return Err(QuarkClientError::Api {
                code: i64::from(status.as_u16()),
                message: truncate_body(&text),
            });
        }
        serde_json::from_str(&text)
            .map_err(|e| QuarkClientError::InvalidResponse(format!("invalid JSON: {e}")))
    }

    async fn post_json(&self, url: &str, body: &Value) -> Result<Value, QuarkClientError> {
        let resp = self
            .http
            .post(url)
            .headers(self.base_headers())
            .json(body)
            .send()
            .await?;
        self.capture_set_cookies(resp.headers());
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            if status.as_u16() == 401 || status.as_u16() == 403 {
                return Err(QuarkClientError::Unauthorized);
            }
            return Err(QuarkClientError::Api {
                code: i64::from(status.as_u16()),
                message: truncate_body(&text),
            });
        }
        serde_json::from_str(&text)
            .map_err(|e| QuarkClientError::InvalidResponse(format!("invalid JSON: {e}")))
    }

    /// Initiates QR login and renders the scan URL as a local SVG string.
    pub async fn start_qr_login(&self) -> Result<QrLoginSession, QuarkClientError> {
        let request_id = Uuid::new_v4();
        let url = format!(
            "{}/cas/ajax/getTokenForQrcodeLogin?client_id={QR_CLIENT_ID}&v=1.2&request_id={request_id}",
            self.endpoints.uop_base
        );
        let body = self.get_json(&url).await?;
        let status = body.get("status").and_then(Value::as_i64).unwrap_or(-1);
        if status != 2_000_000 {
            let msg = body
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("failed to get QR token")
                .to_owned();
            return Err(QuarkClientError::Api {
                code: status,
                message: msg,
            });
        }

        let token = body
            .pointer("/data/members/token")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| QuarkClientError::InvalidResponse("missing QR token".to_owned()))?
            .to_owned();

        let qr_url = format!(
            "https://su.quark.cn/4_eMHBJ?token={token}&client_id={QR_CLIENT_ID}&ssb=weblogin&uc_param_str=&uc_biz_str=S%3Acustom%7COPT%3ASAREA%400%7COPT%3AIMMERSIVE%401%7COPT%3ABACK_BTN_STYLE%400"
        );
        let code = QrCode::new(qr_url.as_bytes())
            .map_err(|e| QuarkClientError::QrRender(e.to_string()))?;
        let qr_svg = code
            .render::<svg::Color<'_>>()
            .min_dimensions(220, 220)
            .quiet_zone(true)
            .build();

        Ok(QrLoginSession {
            token,
            qr_url,
            qr_svg,
        })
    }

    /// Polls QR scan state once (`Waiting`, `Confirmed`, or `Expired`).
    pub async fn poll_qr_login(&self, token: &str) -> Result<QrPollStatus, QuarkClientError> {
        let request_id = Uuid::new_v4();
        let url = format!(
            "{}/cas/ajax/getServiceTicketByQrcodeToken?client_id={QR_CLIENT_ID}&v=1.2&token={}&request_id={request_id}",
            self.endpoints.uop_base,
            urlencoding_minimal(token)
        );
        let body = self.get_json(&url).await?;
        let status = body.get("status").and_then(Value::as_i64).unwrap_or(-1);
        let message = body.get("message").and_then(Value::as_str).unwrap_or("");

        match status {
            2_000_000 if message.eq_ignore_ascii_case("ok") => {
                let service_ticket = body
                    .pointer("/data/members/service_ticket")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        QuarkClientError::InvalidResponse("missing service_ticket".to_owned())
                    })?
                    .to_owned();
                Ok(QrPollStatus::Confirmed { service_ticket })
            }
            50_004_001 => Ok(QrPollStatus::Waiting),
            50_004_002..=50_004_004 => Ok(QrPollStatus::Expired),
            _ => Err(QuarkClientError::Api {
                code: status,
                message: message.to_owned(),
            }),
        }
    }

    /// Exchanges a QR `service_ticket` for session cookies (`__pus`, `__puus`) and account info.
    pub async fn exchange_service_ticket(
        &self,
        service_ticket: &str,
    ) -> Result<AccountInfo, QuarkClientError> {
        let url = format!(
            "{}/account/info?st={}&lw=scan",
            self.endpoints.pan_base,
            urlencoding_minimal(service_ticket)
        );
        let body = self.get_json(&url).await?;
        parse_account_info(&body)
    }

    /// Fetches the current logged-in account profile.
    pub async fn fetch_account_info(&self) -> Result<AccountInfo, QuarkClientError> {
        let url = format!("{}/account/info?fr=pc&platform=pc", self.endpoints.pan_base);
        let body = self.get_json(&url).await?;
        parse_account_info(&body)
    }

    /// Fetches SVIP membership tier and storage capacity, falling back from PC to web host.
    pub async fn fetch_member_info(&self) -> Result<MemberInfo, QuarkClientError> {
        let pc_url = format!(
            "{}/1/clouddrive/member?pr=ucpro&fr=pc&fetch_subscribe=true",
            self.endpoints.drive_pc_base
        );
        match self.get_json(&pc_url).await {
            Ok(body) => parse_member_info(&body),
            Err(QuarkClientError::Unauthorized) => Err(QuarkClientError::Unauthorized),
            Err(primary_err) => {
                tracing::debug!(error = %primary_err, "member endpoint fallback to web host");
                let web_url = format!(
                    "{}/1/clouddrive/member?pr=ucpro&fr=pc&fetch_subscribe=true",
                    self.endpoints.drive_web_base
                );
                let body = self.get_json(&web_url).await?;
                parse_member_info(&body)
            }
        }
    }

    /// Lists entries inside a remote directory (`pdir_fid = "0"` for root).
    pub async fn list_dir(
        &self,
        pdir_fid: &str,
        page: u32,
        size: u32,
    ) -> Result<FileListPage, QuarkClientError> {
        let url = format!(
            "{}/1/clouddrive/file/sort?pr=ucpro&fr=pc&pdir_fid={}&_page={page}&_size={size}&_fetch_total=1&_sort=file_type:asc,file_name:asc",
            self.endpoints.drive_pc_base,
            urlencoding_minimal(pdir_fid)
        );
        let body = self.get_json(&url).await?;
        check_drive_status(&body)?;

        let data = body.get("data").unwrap_or(&Value::Null);
        let raw_list = data
            .get("list")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut items = Vec::with_capacity(raw_list.len());
        for entry in raw_list {
            let parsed: RawFileItem = serde_json::from_value(entry)
                .map_err(|e| QuarkClientError::InvalidResponse(e.to_string()))?;
            if let Some(item) = parsed.into_remote_item() {
                items.push(item);
            }
        }

        let total = body
            .pointer("/metadata/_total")
            .and_then(Value::as_u64)
            .unwrap_or(items.len() as u64);

        Ok(FileListPage { items, total })
    }

    /// Lists all entries inside a remote directory and decrypts names using `VaultCipher`.
    ///
    /// Non-vault/unencrypted stray entries are preserved with `encrypted_valid = false`.
    pub async fn list_decrypted_dir(
        &self,
        pdir_fid: &str,
        cipher: &VaultCipher,
    ) -> Result<Vec<DecryptedEntry>, QuarkClientError> {
        let mut all_items = Vec::new();
        let page_size = 100u32;
        let mut page = 1u32;
        loop {
            let resp = self.list_dir(pdir_fid, page, page_size).await?;
            let fetched = resp.items.len();
            all_items.extend(resp.items);
            if fetched == 0
                || (all_items.len() as u64) >= resp.total
                || (fetched as u32) < page_size
            {
                break;
            }
            page += 1;
        }

        let mut entries = Vec::with_capacity(all_items.len());
        for item in all_items {
            let (display_name, encrypted_valid, plaintext_size, name_issue) =
                match decrypt_entry_name(&item.file_name, cipher) {
                    Ok(plain_name) => {
                        let plain_size = if item.is_dir {
                            0
                        } else {
                            vault_crypt::plaintext_size(item.size).unwrap_or(0)
                        };
                        (plain_name, true, plain_size, None)
                    }
                    Err(()) => (
                        item.file_name.clone(),
                        false,
                        item.size,
                        Some(diagnose_name_issue(&item.file_name, cipher.encoding())),
                    ),
                };

            entries.push(DecryptedEntry {
                fid: item.fid,
                pdir_fid: item.pdir_fid,
                encrypted_name: item.file_name,
                display_name,
                is_dir: item.is_dir,
                encrypted_valid,
                ciphertext_size: item.size,
                plaintext_size,
                updated_at: item.updated_at,
                name_issue,
            });
        }
        Ok(entries)
    }

    /// Creates a new folder under `pdir_fid` and returns its assigned `fid`.
    pub async fn create_dir(
        &self,
        pdir_fid: &str,
        dir_name: &str,
    ) -> Result<String, QuarkClientError> {
        let url = format!(
            "{}/1/clouddrive/file?pr=ucpro&fr=pc&uc_param_str=",
            self.endpoints.drive_pc_base
        );
        let payload = json!({
            "pdir_fid": pdir_fid,
            "file_name": dir_name,
            "dir_path": "",
            "dir_init_lock": false,
        });
        let body = self.post_json(&url, &payload).await?;
        check_drive_status(&body)?;
        body.pointer("/data/fid")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| QuarkClientError::InvalidResponse("missing created dir fid".to_owned()))
    }

    /// Ensures the remote encrypted vault root folder exists under `"0"`, creating it if absent.
    pub async fn ensure_vault_root(
        &self,
        folder_name: &str,
    ) -> Result<RemoteItem, QuarkClientError> {
        let listing = self.list_dir("0", 1, 200).await?;
        if let Some(existing) = listing
            .items
            .into_iter()
            .find(|item| item.is_dir && item.file_name == folder_name)
        {
            return Ok(existing);
        }
        let fid = self.create_dir("0", folder_name).await?;
        Ok(RemoteItem {
            fid,
            file_name: folder_name.to_owned(),
            pdir_fid: "0".to_owned(),
            size: 0,
            is_dir: true,
            updated_at: now_epoch_secs() as i64,
            format_type: None,
        })
    }

    /// Ensures a remote encrypted subfolder with decrypted name `plain_name` exists under `pdir_fid`.
    pub async fn ensure_encrypted_dir(
        &self,
        pdir_fid: &str,
        plain_name: &str,
        cipher: &VaultCipher,
    ) -> Result<String, QuarkClientError> {
        let safe_name =
            clamp_segment_for_cloud(plain_name, cipher.encoding(), CLOUD_MAX_ENCODED_CHARS);
        let existing = self.list_decrypted_dir(pdir_fid, cipher).await?;
        if let Some(dir) = existing
            .into_iter()
            .find(|e| e.is_dir && e.encrypted_valid && e.display_name == safe_name)
        {
            return Ok(dir.fid);
        }
        let encrypted = cipher
            .encrypt_segment(&safe_name)
            .map_err(|e| QuarkClientError::InvalidResponse(format!("encrypt dir failed: {e}")))?;
        self.create_dir(pdir_fid, &encrypted).await
    }

    /// Renames a remote file or folder.
    pub async fn rename_file(&self, fid: &str, new_name: &str) -> Result<(), QuarkClientError> {
        let url = format!(
            "{}/1/clouddrive/file/rename?pr=ucpro&fr=pc&uc_param_str=",
            self.endpoints.drive_pc_base
        );
        let payload = json!({
            "fid": fid,
            "file_name": new_name,
        });
        let body = self.post_json(&url, &payload).await?;
        check_drive_status(&body)
    }

    /// Deletes one or more remote files or folders.
    pub async fn delete_files(&self, fids: &[String]) -> Result<(), QuarkClientError> {
        let url = format!(
            "{}/1/clouddrive/file/delete?pr=ucpro&fr=pc",
            self.endpoints.drive_pc_base
        );
        let payload = json!({
            "action_type": 2,
            "filelist": fids,
            "exclude_fids": [],
        });
        let body = self.post_json(&url, &payload).await?;
        check_drive_status(&body)
    }

    /// Requests a high-speed PC download URL (avoiding web >100 MB `23018` restriction).
    pub async fn get_download_link(&self, fid: &str) -> Result<DownloadLink, QuarkClientError> {
        let url = format!(
            "{}/1/clouddrive/file/download?pr=ucpro&fr=pc&sys=win32&ve=2.5.56&ut=&guid=",
            self.endpoints.drive_pc_base
        );
        let payload = json!({ "fids": [fid] });
        let body = self.post_json(&url, &payload).await?;
        check_drive_status(&body)?;

        let first = body
            .get("data")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .ok_or_else(|| {
                QuarkClientError::InvalidResponse("missing download data entry".to_owned())
            })?;

        let download_url = first
            .get("download_url")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| QuarkClientError::InvalidResponse("missing download_url".to_owned()))?
            .to_owned();

        Ok(DownloadLink {
            fid: first
                .get("fid")
                .and_then(Value::as_str)
                .unwrap_or(fid)
                .to_owned(),
            file_name: first
                .get("file_name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            download_url,
            size: first.get("size").and_then(Value::as_u64).unwrap_or(0),
            md5: first.get("md5").and_then(Value::as_str).map(str::to_owned),
            fetched_at_epoch_secs: now_epoch_secs(),
        })
    }

    /// Issues an authenticated HTTP `Range` GET against a Quark CDN download URL.
    pub async fn http_get_range(
        &self,
        url: &str,
        start: u64,
        end_inclusive: u64,
    ) -> Result<Response, QuarkClientError> {
        let mut headers = self.base_headers();
        let range_val = format!("bytes={start}-{end_inclusive}");
        if let Ok(hv) = HeaderValue::from_str(&range_val) {
            headers.insert(RANGE, hv);
        }
        let resp = self.http.get(url).headers(headers).send().await?;
        self.capture_set_cookies(resp.headers());
        Ok(resp)
    }

    /// Exposes the configured endpoints (used internally by `transfer-manager`).
    pub fn endpoints(&self) -> &QuarkEndpoints {
        &self.endpoints
    }

    fn oss_object_url(&self, bucket: &str, upload_host: &str, obj_key: &str) -> String {
        let trimmed_key = obj_key.trim_start_matches('/');
        match &self.endpoints.oss_base_override {
            Some(base) => format!("{}/{bucket}/{trimmed_key}", base.trim_end_matches('/')),
            None => {
                let host = upload_host
                    .trim()
                    .trim_start_matches("https://")
                    .trim_start_matches("http://")
                    .trim_end_matches('/');
                let host = if host.is_empty() {
                    "pds.quark.cn"
                } else {
                    host
                };
                if host.starts_with(&format!("{bucket}.")) {
                    format!("https://{host}/{trimmed_key}")
                } else {
                    format!("https://{bucket}.{host}/{trimmed_key}")
                }
            }
        }
    }

    /// Initiates a Quark Drive multipart upload session (`POST /file/upload/pre`).
    pub async fn upload_pre(
        &self,
        pdir_fid: &str,
        encrypted_file_name: &str,
        ciphertext_size: u64,
    ) -> Result<UploadPreResponse, QuarkClientError> {
        let url = format!(
            "{}/1/clouddrive/file/upload/pre?pr=ucpro&fr=pc",
            self.endpoints.drive_pc_base
        );
        let now_ms = now_epoch_secs() * 1000;
        let payload = json!({
            "ccp_hash_update": true,
            "dir_name": "",
            "file_name": encrypted_file_name,
            "format_type": "application/octet-stream",
            "l_created_at": now_ms,
            "l_updated_at": now_ms,
            "pdir_fid": pdir_fid,
            "size": ciphertext_size,
        });
        let body = self.post_json(&url, &payload).await?;
        check_drive_status(&body)?;

        let data = body.get("data").unwrap_or(&Value::Null);
        let finish = data.get("finish").and_then(Value::as_bool).unwrap_or(false);
        let fid = data.get("fid").and_then(Value::as_str).map(str::to_owned);
        let callback_json = data
            .get("callback")
            .map(|v| {
                if let Some(s) = v.as_str() {
                    s.to_owned()
                } else {
                    v.to_string()
                }
            })
            .unwrap_or_default();
        let part_size = body
            .pointer("/metadata/part_size")
            .or_else(|| data.get("part_size"))
            .and_then(Value::as_u64)
            .unwrap_or(4 * 1024 * 1024);

        let upload_url = data
            .get("upload_url")
            .and_then(Value::as_str)
            .map(|s| {
                s.trim()
                    .trim_start_matches("https://")
                    .trim_start_matches("http://")
                    .trim_end_matches('/')
                    .to_owned()
            })
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "pds.quark.cn".to_owned());

        Ok(UploadPreResponse {
            task_id: data
                .get("task_id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            upload_id: data
                .get("upload_id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            bucket: data
                .get("bucket")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            obj_key: data
                .get("obj_key")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            auth_info: data
                .get("auth_info")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            upload_url,
            callback_json,
            part_size: part_size.max(1024),
            finish,
            fid,
        })
    }

    /// Submits ciphertext MD5 and SHA1 hashes (`POST /file/update/hash`).
    pub async fn upload_update_hash(
        &self,
        task_id: &str,
        md5_hex: &str,
        sha1_hex: &str,
    ) -> Result<UploadHashResponse, QuarkClientError> {
        let url = format!(
            "{}/1/clouddrive/file/update/hash?pr=ucpro&fr=pc",
            self.endpoints.drive_pc_base
        );
        let payload = json!({
            "task_id": task_id,
            "md5": md5_hex,
            "sha1": sha1_hex,
        });
        let body = self.post_json(&url, &payload).await?;
        check_drive_status(&body)?;
        let data = body.get("data").unwrap_or(&Value::Null);
        Ok(UploadHashResponse {
            finish: data.get("finish").and_then(Value::as_bool).unwrap_or(false),
            fid: data.get("fid").and_then(Value::as_str).map(str::to_owned),
        })
    }

    /// Requests an OSS Authorization signature (`POST /file/upload/auth`).
    pub async fn upload_auth(
        &self,
        task_id: &str,
        auth_info: &str,
        auth_meta: &str,
    ) -> Result<String, QuarkClientError> {
        let url = format!(
            "{}/1/clouddrive/file/upload/auth?pr=ucpro&fr=pc",
            self.endpoints.drive_pc_base
        );
        let payload = json!({
            "task_id": task_id,
            "auth_info": auth_info,
            "auth_meta": auth_meta,
        });
        let body = self.post_json(&url, &payload).await?;
        check_drive_status(&body)?;
        body.pointer("/data/auth_key")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| QuarkClientError::InvalidResponse("missing OSS auth_key".to_owned()))
    }

    /// Uploads a single ciphertext multipart chunk to Alibaba OSS.
    #[allow(clippy::too_many_arguments)]
    pub async fn oss_put_part(
        &self,
        bucket: &str,
        upload_host: &str,
        obj_key: &str,
        part_number: u32,
        upload_id: &str,
        date_rfc1123: &str,
        authorization: &str,
        hash_ctx: Option<&str>,
        data: Vec<u8>,
    ) -> Result<OssPartResult, QuarkClientError> {
        let url = format!(
            "{}?partNumber={part_number}&uploadId={}",
            self.oss_object_url(bucket, upload_host, obj_key),
            urlencoding_minimal(upload_id)
        );
        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static(PC_USER_AGENT));
        headers.insert(
            CONTENT_TYPE,
            HeaderValue::from_static("application/octet-stream"),
        );
        if let Ok(hv) = HeaderValue::from_str(date_rfc1123) {
            headers.insert("x-oss-date", hv);
        }
        if let Ok(hv) = HeaderValue::from_str(authorization) {
            headers.insert(AUTHORIZATION, hv);
        }
        if let Some(ctx) = hash_ctx.filter(|s| !s.is_empty()) {
            if let Ok(hv) = HeaderValue::from_str(ctx) {
                headers.insert("x-oss-hash-ctx", hv);
            }
        }
        headers.insert("x-oss-user-agent", HeaderValue::from_static(OSS_USER_AGENT));

        let resp = self
            .http
            .put(&url)
            .headers(headers)
            .body(data)
            .send()
            .await?;
        let status = resp.status();
        let resp_headers = resp.headers().clone();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(QuarkClientError::Api {
                code: i64::from(status.as_u16()),
                message: truncate_body(&text),
            });
        }

        let etag = resp_headers
            .get(reqwest::header::ETAG)
            .and_then(|v| v.to_str().ok())
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| {
                QuarkClientError::InvalidResponse("missing OSS ETag header".to_owned())
            })?;
        let next_hash_ctx = resp_headers
            .get("x-oss-hash-ctx")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);

        Ok(OssPartResult {
            etag,
            next_hash_ctx,
        })
    }

    /// Commits a multipart upload via OSS `CompleteMultipartUpload` XML (accepts HTTP 200 or 203).
    #[allow(clippy::too_many_arguments)]
    pub async fn oss_complete_multipart(
        &self,
        bucket: &str,
        upload_host: &str,
        obj_key: &str,
        upload_id: &str,
        date_rfc1123: &str,
        authorization: &str,
        content_md5_b64: &str,
        callback_b64: &str,
        xml_body: String,
    ) -> Result<(), QuarkClientError> {
        let url = format!(
            "{}?uploadId={}",
            self.oss_object_url(bucket, upload_host, obj_key),
            urlencoding_minimal(upload_id)
        );
        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static(PC_USER_AGENT));
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/xml"));
        if let Ok(hv) = HeaderValue::from_str(content_md5_b64) {
            headers.insert("content-md5", hv);
        }
        if let Ok(hv) = HeaderValue::from_str(date_rfc1123) {
            headers.insert("x-oss-date", hv);
        }
        if let Ok(hv) = HeaderValue::from_str(authorization) {
            headers.insert(AUTHORIZATION, hv);
        }
        if !callback_b64.is_empty() {
            if let Ok(hv) = HeaderValue::from_str(callback_b64) {
                headers.insert("x-oss-callback", hv);
            }
        }
        headers.insert("x-oss-user-agent", HeaderValue::from_static(OSS_USER_AGENT));

        let resp = self
            .http
            .post(&url)
            .headers(headers)
            .body(xml_body)
            .send()
            .await?;
        let status = resp.status();
        if status.as_u16() == 200 || status.as_u16() == 203 {
            return Ok(());
        }
        let text = resp.text().await.unwrap_or_default();
        Err(QuarkClientError::Api {
            code: i64::from(status.as_u16()),
            message: truncate_body(&text),
        })
    }

    /// Finalizes a Quark Drive upload task (`POST /file/upload/finish`).
    pub async fn upload_finish(
        &self,
        task_id: &str,
        obj_key: &str,
    ) -> Result<String, QuarkClientError> {
        let url = format!(
            "{}/1/clouddrive/file/upload/finish?pr=ucpro&fr=pc",
            self.endpoints.drive_pc_base
        );
        let payload = json!({
            "task_id": task_id,
            "obj_key": obj_key,
        });
        let body = self.post_json(&url, &payload).await?;
        check_drive_status(&body)?;
        body.pointer("/data/fid")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| {
                QuarkClientError::InvalidResponse("missing fid from upload finish".to_owned())
            })
    }
}

fn check_drive_status(body: &Value) -> Result<(), QuarkClientError> {
    let status = body.get("status").and_then(Value::as_i64).unwrap_or(200);
    let code = body.get("code").and_then(Value::as_i64).unwrap_or(0);
    if status == 401 || code == 401 || code == 14_001 {
        return Err(QuarkClientError::Unauthorized);
    }
    if status >= 400 || (code != 0 && code != 200) {
        let message = body
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("Quark Drive API returned an error")
            .to_owned();
        return Err(QuarkClientError::Api {
            code: if code != 0 { code } else { status },
            message,
        });
    }
    Ok(())
}

fn parse_account_info(body: &Value) -> Result<AccountInfo, QuarkClientError> {
    let success = body.get("success").and_then(Value::as_bool).unwrap_or(true);
    let status = body.get("status").and_then(Value::as_i64).unwrap_or(200);
    if !success || status == 401 {
        let msg = body
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("account info unauthorized")
            .to_owned();
        return Err(if status == 401 {
            QuarkClientError::Unauthorized
        } else {
            QuarkClientError::Api {
                code: status,
                message: msg,
            }
        });
    }
    let data = body.get("data").unwrap_or(&Value::Null);
    Ok(AccountInfo {
        nickname: data
            .get("nickname")
            .and_then(Value::as_str)
            .unwrap_or("夸克用户")
            .to_owned(),
        avatar_uri: data
            .get("avatarUri")
            .or_else(|| data.get("avatar_uri"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        mobilekps: data
            .get("mobilekps")
            .and_then(Value::as_str)
            .map(str::to_owned),
    })
}

fn parse_member_info(body: &Value) -> Result<MemberInfo, QuarkClientError> {
    check_drive_status(body)?;
    let data = body.get("data").cloned().unwrap_or(Value::Null);
    let raw: RawMemberData = serde_json::from_value(data)
        .map_err(|e| QuarkClientError::InvalidResponse(format!("invalid member payload: {e}")))?;

    let member_type = raw.member_type.unwrap_or_else(|| "NORMAL".to_owned());
    let upper = member_type.to_ascii_uppercase();
    let is_svip = upper.contains("SUPER_VIP") || upper.contains("SVIP") || upper.contains("88VIP");
    let is_vip = is_svip || upper.contains("VIP");
    let _ = raw.member_status;

    Ok(MemberInfo {
        member_type,
        is_vip,
        is_svip,
        use_capacity: raw.use_capacity.unwrap_or(0),
        total_capacity: raw.total_capacity.unwrap_or(0),
        exp_at: raw.exp_at,
    })
}

fn urlencoding_minimal(input: &str) -> String {
    let mut s = url::form_urlencoded::Serializer::new(String::new());
    s.append_pair("k", input);
    let encoded = s.finish();
    encoded.strip_prefix("k=").unwrap_or(input).to_owned()
}

fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn strip_quark_duplicate_suffix(encoded: &str) -> Option<(&str, String)> {
    // ASCII `(N)` or ` (N)`
    if let Some(stripped) = encoded.strip_suffix(')') {
        if let Some(open_idx) = stripped.rfind('(') {
            let num = &stripped[open_idx + 1..];
            if !num.is_empty() && num.len() <= 6 && num.bytes().all(|b| b.is_ascii_digit()) {
                return Some((stripped[..open_idx].trim_end(), format!(" (副本{num})")));
            }
        }
    }
    // Full-width Chinese `（N）` or ` （N）`
    if let Some(stripped) = encoded.strip_suffix('）') {
        if let Some(open_idx) = stripped.rfind('（') {
            let num = &stripped[open_idx + '（'.len_utf8()..];
            if !num.is_empty() && num.len() <= 6 && num.bytes().all(|b| b.is_ascii_digit()) {
                return Some((stripped[..open_idx].trim_end(), format!(" (副本{num})")));
            }
        }
    }
    // Timestamp conflict suffix `_YYYYMMDD_HHMMSS` (16 bytes)
    if encoded.len() > 16 {
        let (stem, suffix) = encoded.split_at(encoded.len() - 16);
        let b = suffix.as_bytes();
        if b[0] == b'_'
            && b[9] == b'_'
            && b[1..9].iter().all(|c| c.is_ascii_digit())
            && b[10..16].iter().all(|c| c.is_ascii_digit())
        {
            return Some((stem, format!(" (副本{})", &suffix[1..])));
        }
    }
    None
}

fn decrypt_entry_name(encoded: &str, cipher: &VaultCipher) -> Result<String, ()> {
    if let Ok(plain) = cipher.decrypt_segment(encoded) {
        return Ok(plain);
    }
    if let Some((stem, label)) = strip_quark_duplicate_suffix(encoded) {
        if let Ok(plain) = cipher.decrypt_segment(stem) {
            return Ok(format!("{plain}{label}"));
        }
    }
    Err(())
}

fn diagnose_name_issue(encoded: &str, encoding: vault_crypt::FilenameEncoding) -> String {
    let char_len = encoded.chars().count();
    let charset_ok = match encoding {
        vault_crypt::FilenameEncoding::Base32Hex => encoded
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'v' | b'A'..=b'V')),
        vault_crypt::FilenameEncoding::Base64Url => encoded
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
    };
    if !charset_ok {
        return format!("云端名长 {char_len} 字符（包含非加密字符或未加密文件）");
    }
    let raw_bytes = match encoding {
        vault_crypt::FilenameEncoding::Base32Hex => (char_len * 5) / 8,
        vault_crypt::FilenameEncoding::Base64Url => (char_len * 6) / 8,
    };
    if raw_bytes == 0 || !raw_bytes.is_multiple_of(16) || char_len >= 180 {
        return format!("云端名长 {char_len} 字符（疑似超出夸克上限被截断，点重命名可立即修复）");
    }
    format!("云端名长 {char_len} 字符（可能由其他密码/盐加密或已被网盘改名）")
}

fn truncate_body(s: &str) -> String {
    let mut out: String = s.chars().take(160).collect();
    if s.chars().count() > 160 {
        out.push_str("...");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use vault_crypt::FilenameEncoding;

    #[test]
    fn decrypt_entry_name_handles_quark_duplicate_suffix() {
        let cipher = VaultCipher::new(
            "dup-pw",
            Some("dup-salt-123456"),
            FilenameEncoding::Base32Hex,
        )
        .unwrap();
        let enc = cipher.encrypt_segment("旅行录像.mp4").unwrap();
        assert_eq!(decrypt_entry_name(&enc, &cipher).unwrap(), "旅行录像.mp4");
        assert_eq!(
            decrypt_entry_name(&format!("{enc}(1)"), &cipher).unwrap(),
            "旅行录像.mp4 (副本1)"
        );
        assert_eq!(
            decrypt_entry_name(&format!("{enc} (2)"), &cipher).unwrap(),
            "旅行录像.mp4 (副本2)"
        );
        assert_eq!(
            decrypt_entry_name(&format!("{enc}（3）"), &cipher).unwrap(),
            "旅行录像.mp4 (副本3)"
        );
        assert_eq!(
            decrypt_entry_name(&format!("{enc}_20261223_221501"), &cipher).unwrap(),
            "旅行录像.mp4 (副本20261223_221501)"
        );
        assert!(decrypt_entry_name("plain_video.mp4", &cipher).is_err());

        let truncated = "n".repeat(250);
        assert!(
            diagnose_name_issue(&truncated, FilenameEncoding::Base32Hex).contains("截断"),
            "expected truncation hint"
        );
        assert!(
            diagnose_name_issue("plain_video.mp4", FilenameEncoding::Base32Hex)
                .contains("非加密字符")
        );
        let short_wrong = "a".repeat(26);
        assert!(
            diagnose_name_issue(&short_wrong, FilenameEncoding::Base32Hex).contains("其他密码/盐")
        );
    }
}
