mod commands;
mod state;

use tauri::Manager;
use vault_store::VaultDatabase;

use crate::state::AppState;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        .setup(|app| {
            let app_data_dir = app.path().app_data_dir().ok();
            let db = match &app_data_dir {
                Some(dir) => VaultDatabase::open(dir.join("quarkoad.db"))
                    .or_else(|_| VaultDatabase::open_in_memory())?,
                None => VaultDatabase::open_in_memory()?,
            };
            app.manage(AppState::initialize(db, app_data_dir));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_app_info,
            commands::get_auth_status,
            commands::start_qr_login,
            commands::poll_qr_login,
            commands::open_webview_login,
            commands::logout,
            commands::generate_random_salt,
            commands::setup_or_unlock_vault,
            commands::list_vault_dir,
            commands::create_vault_folder,
            commands::list_upload_tasks,
            commands::enqueue_uploads,
            commands::pause_upload_task,
            commands::resume_upload_task,
            commands::remove_upload_task,
            commands::clear_completed_uploads,
            commands::get_stream_url,
            commands::get_proxy_diagnostics,
            commands::update_cache_settings,
            commands::clear_l2_cache,
            commands::run_stream_speed_test,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Quarkoad desktop application");

    app.run(|app_handle, event| {
        if let tauri::RunEvent::Exit = event {
            app_handle.state::<AppState>().proxy.shutdown();
        }
    });
}
