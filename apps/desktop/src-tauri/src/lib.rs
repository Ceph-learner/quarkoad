mod commands;
mod state;

use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};

use tauri::{Manager, WindowEvent};
use vault_store::VaultDatabase;

use crate::state::AppState;

fn install_crash_logger(app_data_dir: Option<PathBuf>) {
    let log_path = app_data_dir.map(|d| d.join("crash.log"));
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(path) = &log_path {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let ts = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            if let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
            {
                let loc = info
                    .location()
                    .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
                    .unwrap_or_else(|| "unknown".to_owned());
                let _ = writeln!(file, "[{ts}] PANIC at {loc}: {info}");
            }
        }
        prev(info);
    }));
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        .setup(|app| {
            let app_data_dir = app.path().app_data_dir().ok();
            install_crash_logger(app_data_dir.clone());
            let db = match &app_data_dir {
                Some(dir) => VaultDatabase::open(dir.join("quarkoad.db"))
                    .or_else(|_| VaultDatabase::open_in_memory())?,
                None => VaultDatabase::open_in_memory()?,
            };
            let state = AppState::initialize(db, app_data_dir);
            if state.player.anti_capture_enabled.load(Ordering::Relaxed) {
                let _ = commands::apply_main_anti_capture(app.handle(), true);
            }
            app.manage(state);
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "main" {
                match event {
                    WindowEvent::Resized(_)
                    | WindowEvent::Moved(_)
                    | WindowEvent::Focused(true)
                    | WindowEvent::ScaleFactorChanged { .. } => {
                        let state = window.state::<AppState>();
                        state.player.resize_host_window();
                    }
                    _ => {}
                }
            }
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
            commands::rename_vault_entry,
            commands::list_upload_tasks,
            commands::enqueue_uploads,
            commands::pause_upload_task,
            commands::resume_upload_task,
            commands::resume_all_uploads,
            commands::remove_upload_task,
            commands::clear_completed_uploads,
            commands::get_stream_url,
            commands::get_proxy_diagnostics,
            commands::update_cache_settings,
            commands::clear_l2_cache,
            commands::run_stream_speed_test,
            commands::get_player_status,
            commands::set_libmpv_path,
            commands::download_libmpv_lgpl,
            commands::start_playback,
            commands::player_command,
            commands::set_boss_mode,
            commands::launch_external_player,
            commands::set_external_player_path,
            commands::set_anti_capture,
            commands::get_playback_progress,
            commands::generate_recovery_bundle,
            commands::save_recovery_bundle_files,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Quarkoad desktop application");

    app.run(|app_handle, event| {
        if let tauri::RunEvent::Exit = event {
            let state = app_handle.state::<AppState>();
            state.player.shutdown(&state.db);
            state.proxy.shutdown();
        }
    });
}
