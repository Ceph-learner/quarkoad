use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use player_engine::{
    discover_libmpv, MpvController, PlayerRuntimeInfo, VideoHostWindow, ANTI_CAPTURE_SUPPORTED,
};
use quark_client::QuarkClient;
use stream_proxy::{StreamProxyConfig, StreamProxyHandle};
use tokio::sync::Notify;
use transfer_manager::TransferManager;
use vault_crypt::{FilenameEncoding, VaultCipher};
use vault_store::{
    default_credential_store, CredentialStore, PlaybackProgress, VaultDatabase, VaultProfile,
    KEY_QUARK_COOKIE, KEY_VAULT_PASSWORD, KEY_VAULT_SALT,
};

pub const SETTING_L1_MAX_MB: &str = "cache.l1_max_mb";
pub const SETTING_L2_MAX_MB: &str = "cache.l2_max_mb";
pub const SETTING_L2_CLEAR_ON_EXIT: &str = "cache.l2_clear_on_exit";
pub const SETTING_LIBMPV_PATH: &str = "player.libmpv_path";
pub const SETTING_EXTERNAL_PLAYER_PATH: &str = "player.external_path";
pub const SETTING_ANTI_CAPTURE: &str = "player.anti_capture";
pub const SETTING_CLOSE_TO_TRAY: &str = "window.close_to_tray";

/// Active unlocked encryption context kept in memory only.
#[derive(Clone)]
pub struct UnlockedVault {
    pub cipher: VaultCipher,
    pub profile: VaultProfile,
}

/// Manages dynamic `libmpv`, Win32 child `HWND` host, privacy flags, and resume tracking.
pub struct PlayerManager {
    pub controller: MpvController,
    pub host_window: Mutex<Option<VideoHostWindow>>,
    pub exe_dir: Option<PathBuf>,
    pub app_data_dir: Option<PathBuf>,
    pub libmpv_path: RwLock<Option<String>>,
    pub external_player_path: RwLock<Option<String>>,
    pub anti_capture_enabled: AtomicBool,
    pub active_fid: Mutex<Option<String>>,
    pub boss_active: AtomicBool,
}

impl PlayerManager {
    pub fn from_db(db: &VaultDatabase, app_data_dir: Option<PathBuf>) -> Self {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(PathBuf::from));
        let libmpv_path = db
            .get_setting(SETTING_LIBMPV_PATH)
            .ok()
            .flatten()
            .filter(|s| !s.trim().is_empty());
        let external_player_path = db
            .get_setting(SETTING_EXTERNAL_PLAYER_PATH)
            .ok()
            .flatten()
            .filter(|s| !s.trim().is_empty());
        let anti_capture_enabled = db
            .get_setting(SETTING_ANTI_CAPTURE)
            .ok()
            .flatten()
            .map(|s| s == "true" || s == "1")
            .unwrap_or(false);

        Self {
            controller: MpvController::new(),
            host_window: Mutex::new(None),
            exe_dir,
            app_data_dir,
            libmpv_path: RwLock::new(libmpv_path),
            external_player_path: RwLock::new(external_player_path),
            anti_capture_enabled: AtomicBool::new(anti_capture_enabled),
            active_fid: Mutex::new(None),
            boss_active: AtomicBool::new(false),
        }
    }

    pub fn resolved_libmpv(&self) -> (Option<PathBuf>, Vec<String>) {
        let custom = self.libmpv_path.read().ok().and_then(|g| g.clone());
        discover_libmpv(
            self.exe_dir.as_deref(),
            self.app_data_dir.as_deref(),
            custom.as_deref(),
        )
    }

    pub fn runtime_info(&self) -> PlayerRuntimeInfo {
        let (found, search_paths) = self.resolved_libmpv();
        let loaded = self.controller.loaded_info();
        let (status, library_path, api_version) = match (loaded, found) {
            (Some((path, ver)), _) => ("ready".to_owned(), Some(path), Some(ver)),
            (None, Some(path)) => (
                "ready".to_owned(),
                Some(path.to_string_lossy().into_owned()),
                None,
            ),
            (None, None) => ("missing_library".to_owned(), None, None),
        };
        PlayerRuntimeInfo {
            status,
            library_path,
            api_version,
            search_paths,
            anti_capture_enabled: self.anti_capture_enabled.load(Ordering::Relaxed),
            anti_capture_supported: ANTI_CAPTURE_SUPPORTED,
            external_player_path: self
                .external_player_path
                .read()
                .ok()
                .and_then(|g| g.clone()),
        }
    }

    pub fn resize_host_window(&self) {
        if let Ok(guard) = self.host_window.lock() {
            if let Some(win) = guard.as_ref() {
                win.resize_to_parent();
            }
        }
    }

    pub fn hide_host_window(&self) {
        if let Ok(guard) = self.host_window.lock() {
            if let Some(win) = guard.as_ref() {
                win.hide();
            }
        }
    }

    pub fn show_host_window(&self) {
        if let Ok(guard) = self.host_window.lock() {
            if let Some(win) = guard.as_ref() {
                win.show_and_fit_parent();
            }
        }
    }

    pub fn set_host_anti_capture(&self, enabled: bool) {
        if let Ok(guard) = self.host_window.lock() {
            if let Some(win) = guard.as_ref() {
                win.set_anti_capture(enabled);
            }
        }
    }

    pub fn save_progress_snapshot(&self, db: &Arc<Mutex<VaultDatabase>>) {
        let st = self.controller.state();
        let Some(fid) = st.fid else {
            return;
        };
        if st.duration <= 0.0 || st.position < 0.0 {
            return;
        }
        if let Ok(db_guard) = db.lock() {
            let _ = db_guard.save_playback_progress(&PlaybackProgress {
                fid,
                position_secs: st.position,
                duration_secs: st.duration,
                updated_at: now_epoch_secs(),
            });
        }
    }

    pub fn shutdown(&self, db: &Arc<Mutex<VaultDatabase>>) {
        self.save_progress_snapshot(db);
        self.controller.set_state_callback(None);
        self.controller.shutdown();
        if let Ok(mut guard) = self.host_window.lock() {
            guard.take();
        }
    }
}

/// Shared Tauri application state.
pub struct AppState {
    pub client: QuarkClient,
    pub credentials: Arc<dyn CredentialStore>,
    pub db: Arc<Mutex<VaultDatabase>>,
    pub transfers: TransferManager,
    pub proxy: StreamProxyHandle,
    pub player: Arc<PlayerManager>,
    pub vault: RwLock<Option<UnlockedVault>>,
    pub close_to_tray: AtomicBool,
    pub quitting: AtomicBool,
    pub thumb_attempted: Mutex<HashSet<String>>,
    startup_done: AtomicBool,
    startup_notify: Notify,
}

impl AppState {
    /// Initializes SQLite WAL store, loopback proxy (lazy L2 scan), and player quickly without
    /// blocking the main GUI thread on DPAPI Credential Manager reads or `scrypt` key derivation.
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
        let close_to_tray = db
            .get_setting(SETTING_CLOSE_TO_TRAY)
            .ok()
            .flatten()
            .map(|s| s != "false" && s != "0")
            .unwrap_or(true);

        let proxy_cfg = StreamProxyConfig {
            l1_cache_bytes: (l1_max_mb as usize).saturating_mul(1024 * 1024),
            l2_cache_bytes: l2_max_mb.saturating_mul(1024 * 1024),
            l2_cache_dir: app_data_dir
                .as_ref()
                .map(|d| d.join("cache").join("l2_cipher")),
            l2_clear_on_exit,
            async_l2_scan: true,
            ..Default::default()
        };
        let proxy = tauri::async_runtime::block_on(StreamProxyHandle::start(
            proxy_cfg,
            client.clone(),
            None,
        ))
        .expect("failed to start loopback stream-proxy");

        let player = Arc::new(PlayerManager::from_db(&db, app_data_dir));
        let db = Arc::new(Mutex::new(db));
        let transfers = TransferManager::new(client.clone(), db.clone());

        Self {
            client,
            credentials,
            db,
            transfers,
            proxy,
            player,
            vault: RwLock::new(None),
            close_to_tray: AtomicBool::new(close_to_tray),
            quitting: AtomicBool::new(false),
            thumb_attempted: Mutex::new(HashSet::new()),
            startup_done: AtomicBool::new(false),
            startup_notify: Notify::new(),
        }
    }

    /// Runs potentially slow startup work (DPAPI keyring reads, `scrypt` unlock, queue recovery)
    /// off the main GUI thread so the frameless window appears immediately.
    pub fn hydrate_background(&self) {
        if let Ok(Some(saved_cookie)) = self.credentials.get_secret(KEY_QUARK_COOKIE) {
            if !saved_cookie.is_empty() {
                self.client.set_cookie_header(&saved_cookie);
            }
        }

        let profile = self
            .db
            .lock()
            .ok()
            .and_then(|db| db.get_vault_profile().ok().flatten());
        if let Some(profile) = profile {
            if let Ok(Some(password)) = self.credentials.get_secret(KEY_VAULT_PASSWORD) {
                if !password.is_empty() {
                    let salt = self
                        .credentials
                        .get_secret(KEY_VAULT_SALT)
                        .ok()
                        .flatten()
                        .filter(|s| !s.is_empty());
                    let encoding = parse_encoding(&profile.filename_encoding);
                    if let Ok(cipher) = VaultCipher::new(&password, salt.as_deref(), encoding) {
                        self.proxy.set_cipher(Some(cipher.clone()));
                        if let Ok(mut guard) = self.vault.write() {
                            *guard = Some(UnlockedVault { cipher, profile });
                        }
                    }
                }
            }
        }

        let _ = self.transfers.recover_interrupted_tasks();
        self.startup_done.store(true, Ordering::Release);
        self.startup_notify.notify_waiters();
    }

    /// Waits until background startup hydration has finished.
    pub async fn wait_startup_ready(&self) {
        loop {
            if self.startup_done.load(Ordering::Acquire) {
                return;
            }
            let notified = self.startup_notify.notified();
            if self.startup_done.load(Ordering::Acquire) {
                return;
            }
            notified.await;
        }
    }

    pub fn active_vault(&self) -> Option<UnlockedVault> {
        self.vault.read().ok().and_then(|g| g.clone())
    }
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
