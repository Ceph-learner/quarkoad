use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use player_engine::{
    launch_external_player as spawn_external_player, set_window_anti_capture, PlaybackState,
    PlayerControlCommand, PlayerRuntimeInfo, VideoHostWindow, LIBMPV_DLL_NAME,
};
use quark_client::{AccountInfo, CookieMap, DecryptedEntry, MemberInfo, QrPollStatus};
use serde::Serialize;
use serde_json::Value;
use stream_proxy::{ProxyDiagnostics, SpeedTestResult};
use tauri::ipc::Channel;
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};
use transfer_manager::{TransferTaskView, VerifyMode};
use url::Url;
use vault_crypt::{
    clamp_segment_for_cloud, generate_random_nonce, open_blob, seal_blob, VaultCipher,
    CLOUD_MAX_ENCODED_CHARS, NONCE_SIZE,
};
use vault_store::{
    EncryptedThumbnailRecord, PlaybackProgress, VaultProfile, KEY_QUARK_COOKIE, KEY_VAULT_PASSWORD,
    KEY_VAULT_SALT,
};

use crate::state::{
    now_epoch_secs, parse_encoding, AppState, UnlockedVault, SETTING_ANTI_CAPTURE,
    SETTING_CLOSE_TO_TRAY, SETTING_EXTERNAL_PLAYER_PATH, SETTING_L1_MAX_MB,
    SETTING_L2_CLEAR_ON_EXIT, SETTING_L2_MAX_MB, SETTING_LIBMPV_PATH,
};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryBundlePayload {
    pub rclone_conf: String,
    pub guide_zh: String,
    pub remote_name: String,
    pub filename_encoding: String,
    pub default_export_dir: Option<String>,
}

const LOGIN_WINDOW_LABEL: &str = "quark-login";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub name: &'static str,
    pub version: &'static str,
    pub os: &'static str,
    pub arch: &'static str,
    pub crypt_chunk_bytes: usize,
    pub store_ready: bool,
    pub player_backend: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthStatusPayload {
    pub logged_in: bool,
    pub account: Option<AccountInfo>,
    pub member: Option<MemberInfo>,
    pub vault_unlocked: bool,
    pub vault_profile: Option<VaultProfile>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QrStartPayload {
    pub token: String,
    pub qr_svg: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QrPollPayload {
    pub status: String,
    pub account: Option<AccountInfo>,
}

#[tauri::command]
pub fn get_app_info(state: State<'_, AppState>) -> AppInfo {
    let store_ready = state
        .db
        .lock()
        .ok()
        .and_then(|db| db.has_schema_meta_table().ok())
        .unwrap_or(false);
    AppInfo {
        name: "Quarkoad",
        version: env!("CARGO_PKG_VERSION"),
        os: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        crypt_chunk_bytes: vault_crypt::CHUNK_DATA_SIZE,
        store_ready,
        player_backend: state.player.runtime_info().status,
    }
}

#[tauri::command]
pub async fn get_auth_status(state: State<'_, AppState>) -> Result<AuthStatusPayload, String> {
    state.wait_startup_ready().await;
    let logged_in = state.client.is_logged_in();
    let (account, member, valid_login) = if logged_in {
        match state.client.fetch_account_info().await {
            Ok(acc) => {
                let mem = state.client.fetch_member_info().await.ok();
                (Some(acc), mem, true)
            }
            Err(_) => (None, None, false),
        }
    } else {
        (None, None, false)
    };

    let mut active = state.active_vault();
    if valid_login {
        if let Some(mut unlocked) = active.clone() {
            if unlocked.profile.vault_root_fid == "0" {
                if let Ok(root) = state
                    .client
                    .ensure_vault_root(&unlocked.profile.vault_root_name)
                    .await
                {
                    unlocked.profile.vault_root_fid = root.fid;
                    unlocked.profile.updated_at = now_epoch_secs();
                    if let Ok(db) = state.db.lock() {
                        let _ = db.save_vault_profile(&unlocked.profile);
                    }
                    if let Ok(mut guard) = state.vault.write() {
                        *guard = Some(unlocked.clone());
                    }
                    active = Some(unlocked);
                }
            }
        }
    }
    let db_profile = state
        .db
        .lock()
        .ok()
        .and_then(|db| db.get_vault_profile().ok().flatten());

    Ok(AuthStatusPayload {
        logged_in: valid_login,
        account,
        member,
        vault_unlocked: active.is_some(),
        vault_profile: active.map(|v| v.profile).or(db_profile),
    })
}

#[tauri::command]
pub async fn start_qr_login(state: State<'_, AppState>) -> Result<QrStartPayload, String> {
    let session = state
        .client
        .start_qr_login()
        .await
        .map_err(|e| format!("获取扫码二维码失败：{e}"))?;
    Ok(QrStartPayload {
        token: session.token,
        qr_svg: session.qr_svg,
    })
}

#[tauri::command]
pub async fn poll_qr_login(
    state: State<'_, AppState>,
    token: String,
) -> Result<QrPollPayload, String> {
    match state
        .client
        .poll_qr_login(&token)
        .await
        .map_err(|e| format!("检查扫码状态失败：{e}"))?
    {
        QrPollStatus::Waiting => Ok(QrPollPayload {
            status: "waiting".to_owned(),
            account: None,
        }),
        QrPollStatus::Expired => Ok(QrPollPayload {
            status: "expired".to_owned(),
            account: None,
        }),
        QrPollStatus::Confirmed { service_ticket } => {
            let account = state
                .client
                .exchange_service_ticket(&service_ticket)
                .await
                .map_err(|e| format!("换取登录会话失败：{e}"))?;
            // Hook persists cookies automatically; ensure current cookie is stored if non-empty.
            let cookie = state.client.cookie_header();
            if !cookie.is_empty() {
                let _ = state.credentials.set_secret(KEY_QUARK_COOKIE, &cookie);
            }
            Ok(QrPollPayload {
                status: "confirmed".to_owned(),
                account: Some(account),
            })
        }
    }
}

#[tauri::command]
pub async fn open_webview_login(app: AppHandle) -> Result<(), String> {
    if let Some(existing) = app.get_webview_window(LOGIN_WINDOW_LABEL) {
        let _ = existing.set_focus();
        return Ok(());
    }

    let login_url = Url::parse("https://pan.quark.cn").map_err(|e| e.to_string())?;
    WebviewWindowBuilder::new(&app, LOGIN_WINDOW_LABEL, WebviewUrl::External(login_url))
        .title("夸克网盘网页登录（完成后自动关闭）")
        .inner_size(1024.0, 720.0)
        .build()
        .map_err(|e| format!("无法打开网页登录窗口：{e}"))?;

    let app_handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let pan_url = match Url::parse("https://pan.quark.cn") {
            Ok(u) => u,
            Err(_) => return,
        };
        let drive_url = match Url::parse("https://drive-pc.quark.cn") {
            Ok(u) => u,
            Err(_) => return,
        };

        for _ in 0..200 {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            let Some(window) = app_handle.get_webview_window(LOGIN_WINDOW_LABEL) else {
                // User closed the login window manually.
                break;
            };

            let mut jar = CookieMap::default();
            for target in [&pan_url, &drive_url] {
                if let Ok(list) = window.cookies_for_url(target.clone()) {
                    for cookie in list {
                        let pair = format!("{}={}", cookie.name(), cookie.value());
                        jar.merge_header_str(&pair);
                    }
                }
            }

            if jar.has_auth_cookies() {
                let serialized = jar.to_header_string();
                let verified = match quark_client::QuarkClient::new() {
                    Ok(temp_client) => {
                        temp_client.set_cookie_header(&serialized);
                        temp_client.fetch_account_info().await.is_ok()
                    }
                    Err(_) => false,
                };
                if verified {
                    let state = app_handle.state::<AppState>();
                    state.client.set_cookie_header(&serialized);
                    let _ = state.credentials.set_secret(KEY_QUARK_COOKIE, &serialized);
                    let _ = app_handle.emit_to("main", "quark-login-success", ());
                    let _ = window.close();
                    break;
                }
            }
        }
    });

    Ok(())
}

#[tauri::command]
pub fn logout(state: State<'_, AppState>) -> Result<(), String> {
    state.client.clear_cookies();
    state.proxy.set_cipher(None);
    if let Ok(mut set) = state.thumb_attempted.lock() {
        set.clear();
    }
    state
        .credentials
        .delete_secret(KEY_QUARK_COOKIE)
        .map_err(|e| format!("清除登录凭据失败：{e}"))?;
    Ok(())
}

#[tauri::command]
pub fn generate_random_salt() -> Result<String, String> {
    vault_crypt::generate_random_salt().map_err(|e| format!("生成随机盐失败：{e}"))
}

#[tauri::command]
pub async fn setup_or_unlock_vault(
    state: State<'_, AppState>,
    password: String,
    salt: Option<String>,
    encoding: String,
    vault_root_name: Option<String>,
) -> Result<VaultProfile, String> {
    state.wait_startup_ready().await;
    let clean_salt = salt.and_then(|s| {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_owned())
        }
    });
    let enc = parse_encoding(&encoding);
    let cipher = VaultCipher::new(&password, clean_salt.as_deref(), enc)
        .map_err(|e| format!("初始化加密保险库失败：{e}"))?;

    let root_name = vault_root_name
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "VaultEnc".to_owned());

    let root_fid = if state.client.is_logged_in() {
        state
            .client
            .ensure_vault_root(&root_name)
            .await
            .map_err(|e| format!("创建或获取网盘加密根目录失败：{e}"))?
            .fid
    } else {
        state
            .db
            .lock()
            .ok()
            .and_then(|db| db.get_vault_profile().ok().flatten())
            .map(|p| p.vault_root_fid)
            .unwrap_or_else(|| "0".to_owned())
    };

    // Store secrets ONLY in CredentialStore (Windows DPAPI), never in SQLite.
    state
        .credentials
        .set_secret(KEY_VAULT_PASSWORD, &password)
        .map_err(|e| format!("保存主密码到系统凭据管理器失败：{e}"))?;
    match &clean_salt {
        Some(s) => state
            .credentials
            .set_secret(KEY_VAULT_SALT, s)
            .map_err(|e| format!("保存随机盐到系统凭据管理器失败：{e}"))?,
        None => state
            .credentials
            .delete_secret(KEY_VAULT_SALT)
            .map_err(|e| format!("清理旧盐值失败：{e}"))?,
    }

    let profile = VaultProfile {
        vault_root_fid: root_fid,
        vault_root_name: root_name,
        filename_encoding: enc.rclone_name().to_owned(),
        has_custom_salt: clean_salt.is_some(),
        updated_at: now_epoch_secs(),
    };

    state
        .db
        .lock()
        .map_err(|_| "数据库锁异常".to_owned())?
        .save_vault_profile(&profile)
        .map_err(|e| format!("保存保险库元数据失败：{e}"))?;

    state.proxy.set_cipher(Some(cipher.clone()));
    if let Ok(mut guard) = state.vault.write() {
        *guard = Some(UnlockedVault {
            cipher,
            profile: profile.clone(),
        });
    }

    Ok(profile)
}

#[tauri::command]
pub async fn list_vault_dir(
    state: State<'_, AppState>,
    pdir_fid: String,
) -> Result<Vec<DecryptedEntry>, String> {
    state.wait_startup_ready().await;
    if !state.client.is_logged_in() {
        return Err("尚未登录夸克网盘".to_owned());
    }
    let vault = state
        .active_vault()
        .ok_or_else(|| "尚未设置或解锁加密保险库".to_owned())?;
    state
        .client
        .list_decrypted_dir(&pdir_fid, &vault.cipher)
        .await
        .map_err(|e| format!("读取加密目录失败：{e}"))
}

#[tauri::command]
pub async fn create_vault_folder(
    state: State<'_, AppState>,
    pdir_fid: String,
    plain_name: String,
) -> Result<String, String> {
    state.wait_startup_ready().await;
    if !state.client.is_logged_in() {
        return Err("尚未登录夸克网盘".to_owned());
    }
    let trimmed = plain_name.trim();
    if trimmed.is_empty() {
        return Err("文件夹名称不能为空".to_owned());
    }
    let vault = state
        .active_vault()
        .ok_or_else(|| "尚未设置或解锁加密保险库".to_owned())?;
    let safe_name =
        clamp_segment_for_cloud(trimmed, vault.cipher.encoding(), CLOUD_MAX_ENCODED_CHARS);
    let encrypted = vault
        .cipher
        .encrypt_segment(&safe_name)
        .map_err(|e| format!("加密文件夹名称失败：{e}"))?;
    state
        .client
        .create_dir(&pdir_fid, &encrypted)
        .await
        .map_err(|e| format!("创建远程加密文件夹失败：{e}"))
}

#[tauri::command]
pub async fn rename_vault_entry(
    state: State<'_, AppState>,
    fid: String,
    new_plain_name: String,
) -> Result<String, String> {
    state.wait_startup_ready().await;
    if !state.client.is_logged_in() {
        return Err("尚未登录夸克网盘".to_owned());
    }
    let trimmed = new_plain_name.trim();
    if trimmed.is_empty() {
        return Err("新名称不能为空".to_owned());
    }
    let vault = state
        .active_vault()
        .ok_or_else(|| "尚未设置或解锁加密保险库".to_owned())?;
    let safe_name =
        clamp_segment_for_cloud(trimmed, vault.cipher.encoding(), CLOUD_MAX_ENCODED_CHARS);
    let encrypted = vault
        .cipher
        .encrypt_segment(&safe_name)
        .map_err(|e| format!("加密名称失败：{e}"))?;
    state
        .client
        .rename_file(&fid, &encrypted)
        .await
        .map_err(|e| format!("重命名失败：{e}"))?;
    Ok(safe_name)
}

#[tauri::command]
pub async fn list_upload_tasks(
    state: State<'_, AppState>,
) -> Result<Vec<TransferTaskView>, String> {
    state.wait_startup_ready().await;
    state
        .transfers
        .list_tasks()
        .map_err(|e| format!("读取传输队列失败：{e}"))
}

struct LocalUploadTarget {
    rel_dirs: Vec<String>,
    file_path: PathBuf,
}

fn clean_input_path(raw: &str) -> String {
    let trimmed = raw.trim();
    trimmed
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(trimmed)
        .trim()
        .to_owned()
}

fn is_ignored_junk_file(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    matches!(
        name.to_ascii_lowercase().as_str(),
        "thumbs.db" | "desktop.ini" | ".ds_store"
    )
}

fn walk_upload_dir(
    dir: &Path,
    rel_dirs: &[String],
    out: &mut Vec<LocalUploadTarget>,
) -> Result<(), String> {
    let read_dir =
        std::fs::read_dir(dir).map_err(|e| format!("无法读取文件夹（{}）：{e}", dir.display()))?;
    let mut entries = Vec::new();
    for entry in read_dir {
        let entry = entry.map_err(|e| format!("读取目录项失败（{}）：{e}", dir.display()))?;
        entries.push(entry.path());
    }
    entries.sort();

    for path in entries {
        let meta = match std::fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(_) => continue,
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            let mut next_rel = rel_dirs.to_vec();
            next_rel.push(name.to_owned());
            walk_upload_dir(&path, &next_rel, out)?;
        } else if meta.is_file() && !is_ignored_junk_file(&path) {
            out.push(LocalUploadTarget {
                rel_dirs: rel_dirs.to_vec(),
                file_path: path,
            });
        }
    }
    Ok(())
}

fn collect_upload_targets(raw_paths: Vec<String>) -> Result<Vec<LocalUploadTarget>, String> {
    let mut targets = Vec::new();
    for raw in raw_paths {
        let clean = clean_input_path(&raw);
        if clean.is_empty() {
            continue;
        }
        let path = PathBuf::from(&clean);
        let meta = std::fs::metadata(&path)
            .map_err(|e| format!("路径不存在或无法访问（{clean}）：{e}"))?;
        if meta.is_file() {
            targets.push(LocalUploadTarget {
                rel_dirs: Vec::new(),
                file_path: path,
            });
        } else if meta.is_dir() {
            let root_name = path
                .file_name()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let rel_prefix = root_name.into_iter().collect::<Vec<_>>();
            let before = targets.len();
            walk_upload_dir(&path, &rel_prefix, &mut targets)?;
            if targets.len() == before {
                return Err(format!("文件夹为空或没有可上传的文件：{clean}"));
            }
        } else {
            return Err(format!("不支持的路径类型：{clean}"));
        }
    }
    Ok(targets)
}

#[tauri::command]
pub async fn enqueue_uploads(
    app: AppHandle,
    state: State<'_, AppState>,
    paths: Vec<String>,
    remote_parent_fid: String,
    verify_mode: Option<VerifyMode>,
) -> Result<Vec<TransferTaskView>, String> {
    state.wait_startup_ready().await;
    if !state.client.is_logged_in() {
        return Err("尚未登录夸克网盘".to_owned());
    }
    let mut vault = state
        .active_vault()
        .ok_or_else(|| "尚未设置或解锁加密保险库".to_owned())?;

    let mut base_fid = remote_parent_fid.trim().to_owned();
    if base_fid.is_empty() || base_fid == "0" {
        if vault.profile.vault_root_fid == "0" {
            let root = state
                .client
                .ensure_vault_root(&vault.profile.vault_root_name)
                .await
                .map_err(|e| format!("获取网盘加密根目录失败：{e}"))?;
            vault.profile.vault_root_fid = root.fid;
            vault.profile.updated_at = now_epoch_secs();
            if let Ok(db) = state.db.lock() {
                let _ = db.save_vault_profile(&vault.profile);
            }
            if let Ok(mut guard) = state.vault.write() {
                *guard = Some(vault.clone());
            }
        }
        base_fid = vault.profile.vault_root_fid.clone();
    }

    let targets = tauri::async_runtime::spawn_blocking(move || collect_upload_targets(paths))
        .await
        .map_err(|e| format!("扫描文件列表失败：{e}"))??;
    if targets.is_empty() {
        return Err("未找到可上传的文件或文件夹".to_owned());
    }

    let mode = verify_mode.unwrap_or_default();
    let mut dir_cache: HashMap<(String, String), String> = HashMap::new();
    let mut created = Vec::new();

    for target in targets {
        let mut parent_fid = base_fid.clone();
        for dir_name in &target.rel_dirs {
            let key = (parent_fid.clone(), dir_name.clone());
            let next_fid = if let Some(cached) = dir_cache.get(&key) {
                cached.clone()
            } else {
                let fid = state
                    .client
                    .ensure_encrypted_dir(&parent_fid, dir_name, &vault.cipher)
                    .await
                    .map_err(|e| format!("创建远程加密目录失败（{dir_name}）：{e}"))?;
                dir_cache.insert(key, fid.clone());
                fid
            };
            parent_fid = next_fid;
        }

        let rec = state
            .transfers
            .enqueue_file(&target.file_path, &parent_fid, &vault.cipher)
            .map_err(|e| format!("加入上传队列失败（{}）：{e}", target.file_path.display()))?;
        let task_id = rec.id.clone();
        created.push(TransferTaskView::from_record(rec, 0));

        let manager = state.transfers.clone();
        let cipher = vault.cipher.clone();
        let app_handle = app.clone();
        tauri::async_runtime::spawn(async move {
            let cb_app = app_handle.clone();
            let cb = Arc::new(move |view: TransferTaskView| {
                let _ = cb_app.emit_to("main", "transfer-updated", view);
            });
            if let Err(err) = manager.run_task(&task_id, cipher, mode, Some(cb)).await {
                tracing::warn!(task_id = %task_id, error = %err, "upload task stopped");
            }
        });
    }
    Ok(created)
}

#[tauri::command]
pub fn pause_upload_task(state: State<'_, AppState>, task_id: String) -> Result<(), String> {
    state
        .transfers
        .pause_task(&task_id)
        .map_err(|e| format!("暂停任务失败：{e}"))
}

#[tauri::command]
pub fn resume_upload_task(
    app: AppHandle,
    state: State<'_, AppState>,
    task_id: String,
    verify_mode: Option<VerifyMode>,
) -> Result<(), String> {
    if !state.client.is_logged_in() {
        return Err("尚未登录夸克网盘".to_owned());
    }
    let vault = state
        .active_vault()
        .ok_or_else(|| "尚未设置或解锁加密保险库".to_owned())?;
    let manager = state.transfers.clone();
    let cipher = vault.cipher;
    let mode = verify_mode.unwrap_or_default();
    let app_handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let cb_app = app_handle.clone();
        let cb = Arc::new(move |view: TransferTaskView| {
            let _ = cb_app.emit_to("main", "transfer-updated", view);
        });
        if let Err(err) = manager.run_task(&task_id, cipher, mode, Some(cb)).await {
            tracing::warn!(task_id = %task_id, error = %err, "resumed upload task stopped");
        }
    });
    Ok(())
}

#[tauri::command]
pub fn resume_all_uploads(
    app: AppHandle,
    state: State<'_, AppState>,
    verify_mode: Option<VerifyMode>,
) -> Result<usize, String> {
    if !state.client.is_logged_in() {
        return Err("尚未登录夸克网盘".to_owned());
    }
    let vault = state
        .active_vault()
        .ok_or_else(|| "尚未设置或解锁加密保险库".to_owned())?;
    let tasks = state
        .transfers
        .list_tasks()
        .map_err(|e| format!("读取传输队列失败：{e}"))?;
    let mode = verify_mode.unwrap_or_default();
    let mut count = 0usize;

    for task in tasks {
        if task.state != "paused" && task.state != "failed" {
            continue;
        }
        count += 1;
        let task_id = task.id;
        let manager = state.transfers.clone();
        let cipher = vault.cipher.clone();
        let app_handle = app.clone();
        tauri::async_runtime::spawn(async move {
            let cb_app = app_handle.clone();
            let cb = Arc::new(move |view: TransferTaskView| {
                let _ = cb_app.emit_to("main", "transfer-updated", view);
            });
            if let Err(err) = manager.run_task(&task_id, cipher, mode, Some(cb)).await {
                tracing::warn!(task_id = %task_id, error = %err, "resumed upload task stopped");
            }
        });
    }
    Ok(count)
}

#[tauri::command]
pub fn remove_upload_task(state: State<'_, AppState>, task_id: String) -> Result<(), String> {
    state
        .transfers
        .remove_task(&task_id)
        .map_err(|e| format!("移除任务失败：{e}"))
}

#[tauri::command]
pub fn clear_completed_uploads(state: State<'_, AppState>) -> Result<(), String> {
    state
        .transfers
        .clear_completed()
        .map_err(|e| format!("清理已完成记录失败：{e}"))
}

#[tauri::command]
pub fn get_stream_url(
    state: State<'_, AppState>,
    fid: String,
    display_name: String,
    ciphertext_size: u64,
) -> Result<String, String> {
    if !state.client.is_logged_in() {
        return Err("尚未登录夸克网盘".to_owned());
    }
    if state.active_vault().is_none() {
        return Err("尚未设置或解锁加密保险库".to_owned());
    }
    state
        .proxy
        .stream_url(&fid, &display_name, ciphertext_size)
        .map_err(|e| format!("生成回环播放地址失败：{e}"))
}

#[tauri::command]
pub fn get_proxy_diagnostics(state: State<'_, AppState>) -> ProxyDiagnostics {
    state.proxy.diagnostics()
}

#[tauri::command]
pub fn update_cache_settings(
    state: State<'_, AppState>,
    l1_max_mb: u64,
    l2_max_mb: u64,
    l2_clear_on_exit: bool,
) -> Result<ProxyDiagnostics, String> {
    let l1_mb = l1_max_mb.clamp(8, 512);
    let l2_mb = l2_max_mb.clamp(0, 8192);
    state.proxy.update_cache_settings(
        (l1_mb as usize).saturating_mul(1024 * 1024),
        l2_mb.saturating_mul(1024 * 1024),
        l2_clear_on_exit,
    );
    let db = state.db.lock().map_err(|_| "数据库锁异常".to_owned())?;
    db.set_setting(SETTING_L1_MAX_MB, &l1_mb.to_string())
        .map_err(|e| format!("保存 L1 缓存设置失败：{e}"))?;
    db.set_setting(SETTING_L2_MAX_MB, &l2_mb.to_string())
        .map_err(|e| format!("保存 L2 缓存设置失败：{e}"))?;
    db.set_setting(
        SETTING_L2_CLEAR_ON_EXIT,
        if l2_clear_on_exit { "true" } else { "false" },
    )
    .map_err(|e| format!("保存退出清理设置失败：{e}"))?;
    Ok(state.proxy.diagnostics())
}

#[tauri::command]
pub fn clear_l2_cache(state: State<'_, AppState>) -> Result<ProxyDiagnostics, String> {
    state
        .proxy
        .clear_l2_cache()
        .map_err(|e| format!("清空密文磁盘缓存失败：{e}"))?;
    Ok(state.proxy.diagnostics())
}

#[tauri::command]
pub async fn run_stream_speed_test(
    state: State<'_, AppState>,
    fid: String,
    sample_bytes: Option<u64>,
) -> Result<SpeedTestResult, String> {
    if !state.client.is_logged_in() {
        return Err("尚未登录夸克网盘".to_owned());
    }
    if state.active_vault().is_none() {
        return Err("尚未设置或解锁加密保险库".to_owned());
    }
    let sample = sample_bytes.unwrap_or(16 * 1024 * 1024);
    state
        .proxy
        .run_speed_test(&fid, sample)
        .await
        .map_err(|e| format!("流式解密测速失败：{e}"))
}

#[cfg(windows)]
fn main_window_hwnd(app: &AppHandle) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let win = app.get_webview_window("main")?;
    let handle = win.window_handle().ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(w) => Some(w.hwnd.get()),
        _ => None,
    }
}

#[cfg(not(windows))]
fn main_window_hwnd(_app: &AppHandle) -> Option<isize> {
    None
}

pub fn apply_main_anti_capture(app: &AppHandle, enabled: bool) -> Result<bool, String> {
    let Some(hwnd) = main_window_hwnd(app) else {
        return Ok(false);
    };
    set_window_anti_capture(hwnd, enabled).map_err(|e| format!("设置防截屏失败：{e}"))
}

fn is_valid_pe64_dll(path: &Path) -> bool {
    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };
    if bytes.len() < 0x100 || &bytes[0..2] != b"MZ" {
        return false;
    }
    let pe_off = u32::from_le_bytes([bytes[0x3C], bytes[0x3D], bytes[0x3E], bytes[0x3F]]) as usize;
    if pe_off + 26 > bytes.len() || &bytes[pe_off..pe_off + 4] != b"PE\0\0" {
        return false;
    }
    let machine = u16::from_le_bytes([bytes[pe_off + 4], bytes[pe_off + 5]]);
    let chars = u16::from_le_bytes([bytes[pe_off + 22], bytes[pe_off + 23]]);
    let opt_magic = u16::from_le_bytes([bytes[pe_off + 24], bytes[pe_off + 25]]);
    machine == 0x8664 && opt_magic == 0x020B && (chars & 0x2000) != 0
}

#[tauri::command]
pub fn get_player_status(state: State<'_, AppState>) -> PlayerRuntimeInfo {
    state.player.runtime_info()
}

#[tauri::command]
pub fn set_libmpv_path(
    state: State<'_, AppState>,
    path: String,
) -> Result<PlayerRuntimeInfo, String> {
    let trimmed = path.trim();
    if !trimmed.is_empty() && !Path::new(trimmed).is_file() {
        return Err(format!("找不到指定的 DLL 文件：{trimmed}"));
    }
    if let Ok(mut guard) = state.player.libmpv_path.write() {
        *guard = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_owned())
        };
    }
    state
        .db
        .lock()
        .map_err(|_| "数据库锁异常".to_owned())?
        .set_setting(SETTING_LIBMPV_PATH, trimmed)
        .map_err(|e| format!("保存 libmpv 路径失败：{e}"))?;
    Ok(state.player.runtime_info())
}

#[tauri::command]
pub async fn download_libmpv_lgpl(state: State<'_, AppState>) -> Result<PlayerRuntimeInfo, String> {
    let target_dir = state
        .player
        .app_data_dir
        .as_ref()
        .map(|d| d.join("bin"))
        .or_else(|| state.player.exe_dir.clone())
        .ok_or_else(|| "无法确定 libmpv 安装目录".to_owned())?;
    std::fs::create_dir_all(&target_dir).map_err(|e| format!("创建目录失败：{e}"))?;

    let http = reqwest::Client::builder()
        .user_agent("Quarkoad/0.1")
        .timeout(Duration::from_secs(180))
        .build()
        .map_err(|e| format!("初始化下载客户端失败：{e}"))?;

    let meta: Value = http
        .get("https://api.github.com/repos/zhongfly/mpv-winbuild/releases/latest")
        .send()
        .await
        .map_err(|e| format!("查询 zhongfly/mpv-winbuild 失败：{e}"))?
        .json()
        .await
        .map_err(|e| format!("解析发布信息失败：{e}"))?;

    let assets = meta
        .get("assets")
        .and_then(Value::as_array)
        .ok_or_else(|| "发布信息中未找到下载资源".to_owned())?;

    let asset = assets
        .iter()
        .find(|a| {
            a.get("name").and_then(Value::as_str).is_some_and(|n| {
                n.starts_with("mpv-dev-lgpl-x86_64-") && !n.contains("-v3-") && n.ends_with(".7z")
            })
        })
        .ok_or_else(|| {
            "未找到非 v3 的 LGPL x86_64 构建包，请使用 scripts/fetch-libmpv-lgpl.ps1 手动获取"
                .to_owned()
        })?;

    let name = asset
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("mpv-dev-lgpl.7z");
    let url = asset
        .get("browser_download_url")
        .and_then(Value::as_str)
        .ok_or_else(|| "缺少下载链接".to_owned())?;

    let archive_path = target_dir.join(name);
    let bytes = http
        .get(url)
        .send()
        .await
        .map_err(|e| format!("下载 LGPL libmpv 失败：{e}"))?
        .bytes()
        .await
        .map_err(|e| format!("读取下载内容失败：{e}"))?;
    std::fs::write(&archive_path, &bytes).map_err(|e| format!("写入压缩包失败：{e}"))?;

    let extract_res = tauri::async_runtime::spawn_blocking({
        let archive = archive_path.clone();
        let out_dir = target_dir.clone();
        move || extract_libmpv_archive(&archive, &out_dir)
    })
    .await
    .map_err(|e| format!("解压任务异常：{e}"))?;
    let _ = std::fs::remove_file(&archive_path);
    extract_res?;

    let dll_path = target_dir.join(LIBMPV_DLL_NAME);
    if !is_valid_pe64_dll(&dll_path) {
        let _ = std::fs::remove_file(&dll_path);
        return Err("校验失败：解压得到的 libmpv-2.dll 不是有效的 x86_64 PE32+ DLL".to_owned());
    }

    let path_str = dll_path.to_string_lossy().into_owned();
    if let Ok(mut guard) = state.player.libmpv_path.write() {
        *guard = Some(path_str.clone());
    }
    state
        .db
        .lock()
        .map_err(|_| "数据库锁异常".to_owned())?
        .set_setting(SETTING_LIBMPV_PATH, &path_str)
        .map_err(|e| format!("保存 libmpv 路径失败：{e}"))?;

    Ok(state.player.runtime_info())
}

fn extract_libmpv_archive(archive: &Path, out_dir: &Path) -> Result<(), String> {
    let out_arg = format!("-o{}", out_dir.display());
    if Command::new("7z")
        .args(["e", "-y", &out_arg])
        .arg(archive)
        .arg(LIBMPV_DLL_NAME)
        .status()
        .is_ok_and(|s| s.success())
    {
        return Ok(());
    }
    // Windows 10/11 built-in libarchive tar supports .7z extraction.
    if Command::new("tar")
        .arg("-xf")
        .arg(archive)
        .arg("-C")
        .arg(out_dir)
        .arg(LIBMPV_DLL_NAME)
        .status()
        .is_ok_and(|s| s.success())
    {
        return Ok(());
    }
    Err("未能自动解压 .7z（未检测到 7z 或支持 7z 的 tar），请运行 scripts/fetch-libmpv-lgpl.ps1 或手动指定 libmpv-2.dll".to_owned())
}

#[tauri::command]
pub fn start_playback(
    app: AppHandle,
    state: State<'_, AppState>,
    fid: String,
    display_name: String,
    ciphertext_size: u64,
    on_state: Channel<PlaybackState>,
) -> Result<(), String> {
    if !state.client.is_logged_in() {
        return Err("尚未登录夸克网盘".to_owned());
    }
    if state.active_vault().is_none() {
        return Err("尚未设置或解锁加密保险库".to_owned());
    }

    let (Some(dll_path), _) = state.player.resolved_libmpv() else {
        return Err(
            "MISSING_LIBMPV: 未找到 LGPL libmpv-2.dll，请先下载/指定 DLL 或使用外部播放器播放"
                .to_owned(),
        );
    };

    let stream_url = state
        .proxy
        .stream_url(&fid, &display_name, ciphertext_size)
        .map_err(|e| format!("生成回环播放地址失败：{e}"))?;

    let resume_secs = state
        .db
        .lock()
        .ok()
        .and_then(|db| db.get_playback_progress(&fid).ok().flatten())
        .filter(|p| {
            p.position_secs >= 5.0
                && p.duration_secs > 15.0
                && p.position_secs < p.duration_secs - 10.0
        })
        .map(|p| p.position_secs);

    let wid = if let Some(parent_hwnd) = main_window_hwnd(&app) {
        let mut host_guard = state
            .player
            .host_window
            .lock()
            .map_err(|_| "播放器窗口锁异常".to_owned())?;
        if host_guard.is_none() {
            let win = VideoHostWindow::new(parent_hwnd)
                .map_err(|e| format!("创建原生播放宿主窗口失败：{e}"))?;
            win.set_anti_capture(state.player.anti_capture_enabled.load(Ordering::Relaxed));
            *host_guard = Some(win);
        }
        let win = host_guard.as_ref().expect("just created");
        win.set_anti_capture(state.player.anti_capture_enabled.load(Ordering::Relaxed));
        win.show_and_fit_parent();
        win.wid()
    } else {
        0
    };

    let db_for_cb = state.db.clone();
    let app_for_thumb = app.clone();
    let cipher_for_thumb = state.active_vault().map(|v| v.cipher);
    let last_saved = Arc::new(Mutex::new(Instant::now()));
    state
        .player
        .controller
        .set_state_callback(Some(Arc::new(move |snapshot: PlaybackState| {
            if let Some(active_fid) = &snapshot.fid {
                if snapshot.duration > 0.0 {
                    let should_save = last_saved
                        .lock()
                        .map(|mut t| {
                            if t.elapsed() >= Duration::from_secs(5) {
                                *t = Instant::now();
                                true
                            } else {
                                false
                            }
                        })
                        .unwrap_or(false);
                    if should_save {
                        if let Ok(db) = db_for_cb.lock() {
                            let _ = db.save_playback_progress(&PlaybackProgress {
                                fid: active_fid.clone(),
                                position_secs: snapshot.position,
                                duration_secs: snapshot.duration,
                                updated_at: now_epoch_secs(),
                            });
                        }
                    }

                    // Capture a compact encrypted thumbnail once playback passes 1s.
                    if snapshot.position >= 1.0 && !snapshot.paused {
                        let st_handle = app_for_thumb.state::<AppState>();
                        let should_capture = st_handle
                            .thumb_attempted
                            .lock()
                            .map(|mut set| set.insert(active_fid.clone()))
                            .unwrap_or(false);
                        if should_capture {
                            if let Some(cipher) = cipher_for_thumb.clone() {
                                let fid_cap = active_fid.clone();
                                let app_cap = app_for_thumb.clone();
                                tauri::async_runtime::spawn_blocking(move || {
                                    let st = app_cap.state::<AppState>();
                                    let already = st
                                        .db
                                        .lock()
                                        .ok()
                                        .and_then(|db| db.has_thumbnail(&fid_cap).ok())
                                        .unwrap_or(true);
                                    if already {
                                        return;
                                    }
                                    let Some(png_bytes) =
                                        st.player.controller.capture_thumbnail_png(320)
                                    else {
                                        return;
                                    };
                                    if png_bytes.len() > 192 * 1024 {
                                        return;
                                    }
                                    let Ok(nonce) = generate_random_nonce() else {
                                        return;
                                    };
                                    let Ok(enc_blob) = seal_blob(cipher.keys(), &nonce, &png_bytes)
                                    else {
                                        return;
                                    };
                                    let rec = EncryptedThumbnailRecord {
                                        fid: fid_cap.clone(),
                                        nonce_hex: data_encoding::HEXLOWER.encode(&nonce),
                                        mime: "image/png".to_owned(),
                                        enc_blob,
                                        updated_at: now_epoch_secs(),
                                    };
                                    let saved = st.db.lock().ok().is_some_and(|db| {
                                        db.save_encrypted_thumbnail(&rec).is_ok()
                                    });
                                    if saved {
                                        let data_url = format!(
                                            "data:image/png;base64,{}",
                                            data_encoding::BASE64.encode(&png_bytes)
                                        );
                                        let _ = app_cap.emit_to(
                                            "main",
                                            "thumbnail-updated",
                                            serde_json::json!({
                                                "fid": fid_cap,
                                                "dataUrl": data_url,
                                            }),
                                        );
                                    }
                                });
                            }
                        }
                    }
                }
            }
            let _ = on_state.send(snapshot);
        })));

    if let Ok(mut guard) = state.player.active_fid.lock() {
        *guard = Some(fid.clone());
    }
    state.player.boss_active.store(false, Ordering::Relaxed);

    state
        .player
        .controller
        .load_stream(
            &dll_path,
            wid,
            &fid,
            &display_name,
            &stream_url,
            resume_secs,
        )
        .map_err(|e| {
            state.player.hide_host_window();
            format!("启动 libmpv 播放失败：{e}")
        })
}

#[tauri::command]
pub fn player_command(state: State<'_, AppState>, cmd: PlayerControlCommand) -> Result<(), String> {
    if matches!(cmd, PlayerControlCommand::Stop) {
        state.player.save_progress_snapshot(&state.db);
        let _ = state.player.controller.execute(PlayerControlCommand::Stop);
        if let Ok(mut guard) = state.player.active_fid.lock() {
            *guard = None;
        }
        state.player.hide_host_window();
        return Ok(());
    }
    state
        .player
        .controller
        .execute(cmd)
        .map_err(|e| format!("播放控制失败：{e}"))
}

#[tauri::command]
pub fn set_boss_mode(state: State<'_, AppState>, active: bool) -> Result<(), String> {
    state.player.boss_active.store(active, Ordering::Relaxed);
    if active {
        let _ = state
            .player
            .controller
            .execute(PlayerControlCommand::SetPaused { paused: true });
        let _ = state
            .player
            .controller
            .execute(PlayerControlCommand::SetMuted { muted: true });
        state.player.hide_host_window();
    } else if state
        .player
        .active_fid
        .lock()
        .ok()
        .and_then(|g| g.clone())
        .is_some()
    {
        state.player.show_host_window();
    }
    Ok(())
}

#[tauri::command]
pub fn launch_external_player(
    state: State<'_, AppState>,
    fid: String,
    display_name: String,
    ciphertext_size: u64,
    custom_path: Option<String>,
) -> Result<String, String> {
    if !state.client.is_logged_in() {
        return Err("尚未登录夸克网盘".to_owned());
    }
    if state.active_vault().is_none() {
        return Err("尚未设置或解锁加密保险库".to_owned());
    }
    let url = state
        .proxy
        .stream_url(&fid, &display_name, ciphertext_size)
        .map_err(|e| format!("生成回环播放地址失败：{e}"))?;
    let fallback = state
        .player
        .external_player_path
        .read()
        .ok()
        .and_then(|g| g.clone());
    let chosen = custom_path.filter(|s| !s.trim().is_empty()).or(fallback);
    spawn_external_player(&url, chosen.as_deref()).map_err(|e| format!("唤起外部播放器失败：{e}"))
}

#[tauri::command]
pub fn set_external_player_path(
    state: State<'_, AppState>,
    path: String,
) -> Result<PlayerRuntimeInfo, String> {
    let trimmed = path.trim();
    if let Ok(mut guard) = state.player.external_player_path.write() {
        *guard = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_owned())
        };
    }
    state
        .db
        .lock()
        .map_err(|_| "数据库锁异常".to_owned())?
        .set_setting(SETTING_EXTERNAL_PLAYER_PATH, trimmed)
        .map_err(|e| format!("保存外部播放器路径失败：{e}"))?;
    Ok(state.player.runtime_info())
}

#[tauri::command]
pub fn set_anti_capture(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<PlayerRuntimeInfo, String> {
    let _ = apply_main_anti_capture(&app, enabled)?;
    state.player.set_host_anti_capture(enabled);
    state
        .player
        .anti_capture_enabled
        .store(enabled, Ordering::Relaxed);
    state
        .db
        .lock()
        .map_err(|_| "数据库锁异常".to_owned())?
        .set_setting(SETTING_ANTI_CAPTURE, if enabled { "true" } else { "false" })
        .map_err(|e| format!("保存防截屏设置失败：{e}"))?;
    Ok(state.player.runtime_info())
}

#[tauri::command]
pub fn get_playback_progress(
    state: State<'_, AppState>,
    fid: String,
) -> Result<Option<PlaybackProgress>, String> {
    state
        .db
        .lock()
        .map_err(|_| "数据库锁异常".to_owned())?
        .get_playback_progress(&fid)
        .map_err(|e| format!("读取续播进度失败：{e}"))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowSettingsPayload {
    pub close_to_tray: bool,
}

#[tauri::command]
pub fn get_window_settings(state: State<'_, AppState>) -> WindowSettingsPayload {
    WindowSettingsPayload {
        close_to_tray: state.close_to_tray.load(Ordering::Relaxed),
    }
}

#[tauri::command]
pub fn set_close_to_tray(state: State<'_, AppState>, enabled: bool) -> Result<bool, String> {
    state.close_to_tray.store(enabled, Ordering::Relaxed);
    state
        .db
        .lock()
        .map_err(|_| "数据库锁异常".to_owned())?
        .set_setting(
            SETTING_CLOSE_TO_TRAY,
            if enabled { "true" } else { "false" },
        )
        .map_err(|e| format!("保存托盘设置失败：{e}"))?;
    Ok(enabled)
}

#[tauri::command]
pub async fn save_vault_thumbnail(
    state: State<'_, AppState>,
    fid: String,
    mime: String,
    data_base64: String,
) -> Result<(), String> {
    state.wait_startup_ready().await;
    if !matches!(mime.as_str(), "image/webp" | "image/png" | "image/jpeg") {
        return Err("不支持的缩略图格式".to_owned());
    }
    let vault = state
        .active_vault()
        .ok_or_else(|| "尚未解锁加密保险库".to_owned())?;
    let raw = data_encoding::BASE64
        .decode(data_base64.trim().as_bytes())
        .map_err(|_| "缩略图 Base64 无效".to_owned())?;
    if raw.is_empty() || raw.len() > 192 * 1024 {
        return Err("缩略图大小超出限制".to_owned());
    }
    let nonce = generate_random_nonce().map_err(|e| format!("生成缩略图 nonce 失败：{e}"))?;
    let enc_blob =
        seal_blob(vault.cipher.keys(), &nonce, &raw).map_err(|e| format!("加密缩略图失败：{e}"))?;
    let rec = EncryptedThumbnailRecord {
        fid,
        nonce_hex: data_encoding::HEXLOWER.encode(&nonce),
        mime,
        enc_blob,
        updated_at: now_epoch_secs(),
    };
    state
        .db
        .lock()
        .map_err(|_| "数据库锁异常".to_owned())?
        .save_encrypted_thumbnail(&rec)
        .map_err(|e| format!("保存加密缩略图失败：{e}"))?;
    Ok(())
}

#[tauri::command]
pub async fn get_vault_thumbnails(
    state: State<'_, AppState>,
    fids: Vec<String>,
) -> Result<HashMap<String, String>, String> {
    state.wait_startup_ready().await;
    let Some(vault) = state.active_vault() else {
        return Ok(HashMap::new());
    };
    let recs = state
        .db
        .lock()
        .map_err(|_| "数据库锁异常".to_owned())?
        .get_encrypted_thumbnails(&fids)
        .map_err(|e| format!("读取缩略图失败：{e}"))?;
    let mut out = HashMap::new();
    for rec in recs {
        let Ok(nonce_vec) = data_encoding::HEXLOWER.decode(rec.nonce_hex.as_bytes()) else {
            continue;
        };
        let Ok(nonce): Result<[u8; NONCE_SIZE], _> = nonce_vec.try_into() else {
            continue;
        };
        if let Ok(plain) = open_blob(vault.cipher.keys(), &nonce, &rec.enc_blob) {
            let url = format!(
                "data:{};base64,{}",
                rec.mime,
                data_encoding::BASE64.encode(&plain)
            );
            out.insert(rec.fid, url);
        }
    }
    Ok(out)
}

fn build_recovery_bundle(
    state: &AppState,
    remote_name: Option<String>,
    upstream_remote: Option<String>,
) -> Result<RecoveryBundlePayload, String> {
    let vault = state
        .active_vault()
        .ok_or_else(|| "尚未解锁加密保险库，请先设置或解锁保险库".to_owned())?;
    let password = state
        .credentials
        .get_secret(KEY_VAULT_PASSWORD)
        .map_err(|e| format!("读取系统凭据管理器失败：{e}"))?
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "系统凭据管理器中未找到主密码，请重新解锁保险库".to_owned())?;
    let salt = state
        .credentials
        .get_secret(KEY_VAULT_SALT)
        .ok()
        .flatten()
        .filter(|s| !s.is_empty());

    let remote = remote_name
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "quarkoad_vault".to_owned());
    let upstream = upstream_remote
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| r"D:\VaultEnc".to_owned());
    let encoding = parse_encoding(&vault.profile.filename_encoding);

    // NEVER log password, salt, or exported rclone.conf contents.
    let rclone_conf =
        vault_crypt::export_rclone_conf(&remote, &upstream, &password, salt.as_deref(), encoding)
            .map_err(|e| format!("生成 rclone.conf 失败：{e}"))?;
    let guide_zh = vault_crypt::export_recovery_guide_zh(&remote, encoding);
    let default_export_dir = state
        .player
        .app_data_dir
        .as_ref()
        .map(|d| d.join("recovery").to_string_lossy().into_owned());

    Ok(RecoveryBundlePayload {
        rclone_conf,
        guide_zh,
        remote_name: remote,
        filename_encoding: encoding.rclone_name().to_owned(),
        default_export_dir,
    })
}

#[tauri::command]
pub fn generate_recovery_bundle(
    state: State<'_, AppState>,
    remote_name: Option<String>,
    upstream_remote: Option<String>,
) -> Result<RecoveryBundlePayload, String> {
    build_recovery_bundle(&state, remote_name, upstream_remote)
}

#[tauri::command]
pub fn save_recovery_bundle_files(
    state: State<'_, AppState>,
    target_dir: String,
    remote_name: Option<String>,
    upstream_remote: Option<String>,
) -> Result<Vec<String>, String> {
    let trimmed = target_dir.trim();
    if trimmed.is_empty() {
        return Err("请填写要保存恢复包的本地文件夹路径".to_owned());
    }
    let bundle = build_recovery_bundle(&state, remote_name, upstream_remote)?;
    let dir = PathBuf::from(trimmed);
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建目标目录失败：{e}"))?;

    let conf_path = dir.join("rclone.conf");
    let guide_path = dir.join("Quarkoad-离线恢复说明书.md");
    std::fs::write(&conf_path, &bundle.rclone_conf)
        .map_err(|e| format!("写入 rclone.conf 失败：{e}"))?;
    std::fs::write(&guide_path, &bundle.guide_zh)
        .map_err(|e| format!("写入离线恢复说明书失败：{e}"))?;

    Ok(vec![
        conf_path.to_string_lossy().into_owned(),
        guide_path.to_string_lossy().into_owned(),
    ])
}
