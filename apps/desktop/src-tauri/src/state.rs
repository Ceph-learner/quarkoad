use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use quark_client::QuarkClient;
use stream_proxy::{StreamProxyConfig, StreamProxyHandle};
use transfer_manager::TransferManager;
use vault_crypt::{FilenameEncoding, VaultCipher};
use vault_store::{
    default_credential_store, CredentialStore, VaultDatabase, VaultProfile, KEY_QUARK_COOKIE,
    KEY_VAULT_PASSWORD, KEY_VAULT_SALT,
};

pub const SETTING_L1_MAX_MB: &str = "cache.l1_max_mb";
pub const SETTING_L2_MAX_MB: &str = "cache.l2_max_mb";
pub const SETTING_L2_CLEAR_ON_EXIT: &str = "cache.l2_clear_on_exit";

/// Active unlocked encryption context kept in memory only.
#[derive(Clone)]
pub struct UnlockedVault {
    pub cipher: VaultCipher,
    pub profile: VaultProfile,
}

/// Shared Tauri application state.
pub struct AppState {
    pub client: QuarkClient,
    pub credentials: Arc<dyn CredentialStore>,
    pub db: Arc<Mutex<VaultDatabase>>,
    pub transfers: TransferManager,
    pub proxy: StreamProxyHandle,
    pub vault: RwLock<Option<UnlockedVault>>,
}

impl AppState {
    /// Initializes SQLite WAL store, credential store, Quark client, and loopback stream proxy.
    pub fn initialize(db: VaultDatabase, app_data_dir: Option<PathBuf>) -> Self {
        let credentials = default_credential_store();
        let client = QuarkClient::new().expect("failed to construct QuarkClient with rustls");

        // Persist rotated `__puus` / session cookies automatically to DPAPI CredentialStore.
        let creds_for_hook = credentials.clone();
        client.set_cookie_update_hook(Arc::new(move |cookie_str| {
            if let Err(err) = creds_for_hook.set_secret(KEY_QUARK_COOKIE, cookie_str) {
                tracing::warn!(error = %err, "failed to persist updated cookie to credential store");
            }
        }));

        if let Ok(Some(saved_cookie)) = credentials.get_secret(KEY_QUARK_COOKIE) {
            if !saved_cookie.is_empty() {
                client.set_cookie_header(&saved_cookie);
            }
        }

        // Auto-unlock vault if non-secret metadata and password are both present.
        let initial_vault = load_initial_vault(&db, credentials.as_ref());
        let l1_max_mb = db
            .get_setting(SETTING_L1_MAX_MB)
            .ok()
            .flatten()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(64);
        let l2_max_mb = db
            .get_setting(SETTING_L2_MAX_MB)
            .ok()
            .flatten()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(512);
        let l2_clear_on_exit = db
            .get_setting(SETTING_L2_CLEAR_ON_EXIT)
            .ok()
            .flatten()
            .map(|s| s == "true" || s == "1")
            .unwrap_or(false);

        let proxy_cfg = StreamProxyConfig {
            l1_cache_bytes: (l1_max_mb as usize).saturating_mul(1024 * 1024),
            l2_cache_bytes: l2_max_mb.saturating_mul(1024 * 1024),
            l2_cache_dir: app_data_dir.map(|d| d.join("cache").join("l2_cipher")),
            l2_clear_on_exit,
            ..Default::default()
        };
        let initial_cipher = initial_vault.as_ref().map(|v| v.cipher.clone());
        let proxy = tauri::async_runtime::block_on(StreamProxyHandle::start(
            proxy_cfg,
            client.clone(),
            initial_cipher,
        ))
        .expect("failed to start loopback stream-proxy");

        let db = Arc::new(Mutex::new(db));
        let transfers = TransferManager::new(client.clone(), db.clone());

        Self {
            client,
            credentials,
            db,
            transfers,
            proxy,
            vault: RwLock::new(initial_vault),
        }
    }

    pub fn active_vault(&self) -> Option<UnlockedVault> {
        self.vault.read().ok().and_then(|g| g.clone())
    }
}

fn load_initial_vault(
    db: &VaultDatabase,
    credentials: &dyn CredentialStore,
) -> Option<UnlockedVault> {
    let profile = db.get_vault_profile().ok().flatten()?;
    let password = credentials.get_secret(KEY_VAULT_PASSWORD).ok().flatten()?;
    if password.is_empty() {
        return None;
    }
    let salt = credentials
        .get_secret(KEY_VAULT_SALT)
        .ok()
        .flatten()
        .filter(|s| !s.is_empty());
    let encoding = parse_encoding(&profile.filename_encoding);
    let cipher = VaultCipher::new(&password, salt.as_deref(), encoding).ok()?;
    Some(UnlockedVault { cipher, profile })
}

pub fn parse_encoding(raw: &str) -> FilenameEncoding {
    if raw.eq_ignore_ascii_case("base64") || raw.eq_ignore_ascii_case("base64url") {
        FilenameEncoding::Base64Url
    } else {
        FilenameEncoding::Base32Hex
    }
}

pub fn now_epoch_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
