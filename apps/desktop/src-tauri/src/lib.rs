use player_engine::PlayerBackendStatus;
use serde::Serialize;

/// Basic application and backend status payload exposed to the SolidJS shell.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub name: &'static str,
    pub version: &'static str,
    pub os: &'static str,
    pub arch: &'static str,
    pub crypt_chunk_bytes: usize,
    pub player_backend: &'static str,
}

#[tauri::command]
fn get_app_info() -> AppInfo {
    AppInfo {
        name: "Quarkoad",
        version: env!("CARGO_PKG_VERSION"),
        os: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        crypt_chunk_bytes: vault_crypt::CHUNK_DATA_SIZE,
        player_backend: PlayerBackendStatus::NotInitialized.as_str(),
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![get_app_info])
        .run(tauri::generate_context!())
        .expect("error while running Quarkoad desktop application");
}
