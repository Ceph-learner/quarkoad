mod commands;
mod state;

use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};

use player_engine::PlayerControlCommand;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, WindowEvent};
use vault_store::VaultDatabase;

use crate::state::AppState;

fn restore_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
    let state = app.state::<AppState>();
    let playing = state
        .player
        .active_fid
        .lock()
        .ok()
        .and_then(|g| g.clone())
        .is_some();
    if playing && !state.player.boss_active.load(Ordering::Relaxed) {
        state.player.show_host_window();
    }
}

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

fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let show_item = MenuItem::with_id(app, "tray-show", "显示 Quarkoad", true, None::<&str>)?;
    let boss_item =
        MenuItem::with_id(app, "tray-boss", "老板键（隐藏并静音）", true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, "tray-quit", "退出 Quarkoad", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show_item, &boss_item, &quit_item])?;

    let mut builder = TrayIconBuilder::with_id("main-tray")
        .menu(&menu)
        .tooltip("Quarkoad")
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "tray-show" => restore_main_window(app),
            "tray-boss" => {
                let state = app.state::<AppState>();
                state.player.boss_active.store(true, Ordering::Relaxed);
                let _ = state
                    .player
                    .controller
                    .execute(PlayerControlCommand::SetPaused { paused: true });
                let _ = state
                    .player
                    .controller
                    .execute(PlayerControlCommand::SetMuted { muted: true });
                state.player.hide_host_window();
                let _ = app.emit_to("main", "boss-mode-changed", true);
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.hide();
                }
            }
            "tray-quit" => {
                let state = app.state::<AppState>();
                state.quitting.store(true, Ordering::Relaxed);
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| match event {
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }
            | TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            } => restore_main_window(tray.app_handle()),
            _ => {}
        });

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    let _ = builder.build(app)?;
    Ok(())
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

            if let Err(err) = setup_tray(app.handle()) {
                tracing::warn!(error = %err, "failed to initialize system tray icon");
            }

            // Hydrate credentials, vault cipher (`scrypt`), and interrupted upload tasks off the UI thread.
            let handle = app.handle().clone();
            tauri::async_runtime::spawn_blocking(move || {
                let st = handle.state::<AppState>();
                st.hydrate_background();
                let _ = handle.emit_to("main", "startup-ready", ());
            });

            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "main" {
                match event {
                    WindowEvent::CloseRequested { api, .. } => {
                        let state = window.state::<AppState>();
                        if state.close_to_tray.load(Ordering::Relaxed)
                            && !state.quitting.load(Ordering::Relaxed)
                        {
                            api.prevent_close();
                            let _ = state
                                .player
                                .controller
                                .execute(PlayerControlCommand::SetPaused { paused: true });
                            state.player.hide_host_window();
                            let _ = window.hide();
                        }
                    }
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
            commands::get_window_settings,
            commands::set_close_to_tray,
            commands::save_vault_thumbnail,
            commands::get_vault_thumbnails,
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
