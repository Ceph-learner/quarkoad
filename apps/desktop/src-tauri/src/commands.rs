use std::time::Duration;

use quark_client::{AccountInfo, CookieMap, DecryptedEntry, MemberInfo, QrPollStatus};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};
use url::Url;
use vault_crypt::VaultCipher;
use vault_store::{VaultProfile, KEY_QUARK_COOKIE, KEY_VAULT_PASSWORD, KEY_VAULT_SALT};

use crate::state::{now_epoch_secs, parse_encoding, AppState, UnlockedVault};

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
    pub player_backend: &'static str,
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
        player_backend: player_engine::probe_default_status().as_str(),
    }
}

#[tauri::command]
pub async fn get_auth_status(state: State<'_, AppState>) -> Result<AuthStatusPayload, String> {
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
    tokio::spawn(async move {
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
    let encrypted = vault
        .cipher
        .encrypt_segment(trimmed)
        .map_err(|e| format!("加密文件夹名称失败：{e}"))?;
    state
        .client
        .create_dir(&pdir_fid, &encrypted)
        .await
        .map_err(|e| format!("创建远程加密文件夹失败：{e}"))
}
