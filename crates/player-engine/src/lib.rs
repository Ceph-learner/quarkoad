//! Dynamic LGPL `libmpv-2.dll` loader, minimal C FFI bindings, and Win32 HWND composition.

pub mod error;
pub mod ffi;
pub mod models;
pub mod player;
pub mod win32;

pub use error::PlayerEngineError;
pub use models::{PlaybackState, PlayerControlCommand, PlayerRuntimeInfo, TrackInfo};
pub use player::{discover_libmpv, launch_external_player, parse_track_list_json, MpvController};
pub use win32::{set_window_anti_capture, VideoHostWindow, ANTI_CAPTURE_SUPPORTED};

/// Canonical DLL filename loaded dynamically at runtime on Windows.
pub const LIBMPV_DLL_NAME: &str = "libmpv-2.dll";

/// Availability status of the optional external LGPL `libmpv-2.dll` runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlayerBackendStatus {
    /// Dynamic runtime not initialized yet.
    NotInitialized,
    /// `libmpv-2.dll` could not be found in the search paths.
    MissingLibrary,
    /// `libmpv-2.dll` found or loaded at the given path.
    Ready { library_path: String },
}

impl PlayerBackendStatus {
    /// Returns a concise human-readable status label.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::NotInitialized => "not_initialized",
            Self::MissingLibrary => "missing_library",
            Self::Ready { .. } => "ready",
        }
    }
}

/// Probes default search paths for `libmpv-2.dll` without executing it.
pub fn probe_default_status() -> PlayerBackendStatus {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(std::path::Path::to_path_buf));
    match discover_libmpv(exe_dir.as_deref(), None, None).0 {
        Some(path) => PlayerBackendStatus::Ready {
            library_path: path.to_string_lossy().into_owned(),
        },
        None => PlayerBackendStatus::MissingLibrary,
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::mem::size_of;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;
    use ffi::{MpvByteArray, MpvEvent, MpvEventProperty, MpvNode, MpvNodeList};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    #[test]
    fn ffi_event_structs_match_x64_abi() {
        if size_of::<usize>() == 8 {
            assert_eq!(size_of::<MpvEvent>(), 24);
            assert_eq!(size_of::<MpvEventProperty>(), 24);
            assert_eq!(size_of::<MpvNode>(), 16);
            assert_eq!(size_of::<MpvNodeList>(), 24);
            assert_eq!(size_of::<MpvByteArray>(), 16);
        }
    }

    #[test]
    fn backend_status_labels_are_stable() {
        assert_eq!(
            PlayerBackendStatus::NotInitialized.as_str(),
            "not_initialized"
        );
        assert_eq!(
            PlayerBackendStatus::MissingLibrary.as_str(),
            "missing_library"
        );
        assert_eq!(
            PlayerBackendStatus::Ready {
                library_path: LIBMPV_DLL_NAME.to_owned()
            }
            .as_str(),
            "ready"
        );
    }

    #[test]
    fn discover_libmpv_respects_priority_order() {
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("quarkoad-mpv-disc-{}-{id}", std::process::id()));
        let exe_dir = root.join("exe");
        let data_dir = root.join("data");
        let custom_dll = root.join("custom.dll");
        fs::create_dir_all(&exe_dir).unwrap();
        fs::create_dir_all(data_dir.join("bin")).unwrap();
        fs::write(data_dir.join("bin").join(LIBMPV_DLL_NAME), b"data").unwrap();

        let (found, _) = discover_libmpv(Some(&exe_dir), Some(&data_dir), None);
        assert_eq!(found.unwrap(), data_dir.join("bin").join(LIBMPV_DLL_NAME));

        fs::write(exe_dir.join(LIBMPV_DLL_NAME), b"exe").unwrap();
        let (found, _) = discover_libmpv(Some(&exe_dir), Some(&data_dir), None);
        assert_eq!(found.unwrap(), exe_dir.join(LIBMPV_DLL_NAME));

        fs::write(&custom_dll, b"custom").unwrap();
        let (found, _) = discover_libmpv(
            Some(&exe_dir),
            Some(&data_dir),
            Some(custom_dll.to_str().unwrap()),
        );
        assert_eq!(found.unwrap(), custom_dll);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn parse_track_list_splits_audio_and_subtitles() {
        let json = r#"[
            {"id":1,"type":"video","codec":"hevc","selected":true},
            {"id":2,"type":"audio","title":"国语","lang":"zh","codec":"aac","selected":true},
            {"id":3,"type":"sub","title":"简中","lang":"chs","codec":"subrip","selected":false}
        ]"#;
        let (audio, subs) = parse_track_list_json(json);
        assert_eq!(audio.len(), 1);
        assert_eq!(audio[0].title.as_deref(), Some("国语"));
        assert!(audio[0].selected);
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].lang.as_deref(), Some("chs"));
        assert!(!subs[0].selected);
    }

    #[test]
    fn control_command_serde_round_trip_and_missing_dll_error() {
        let cmd = PlayerControlCommand::SeekAbsolute { seconds: 42.5 };
        let json = serde_json::to_string(&cmd).unwrap();
        let back: PlayerControlCommand = serde_json::from_str(&json).unwrap();
        assert_eq!(back, cmd);

        let ctrl = MpvController::new();
        assert!(!ctrl.state().active);
        let err = ctrl
            .load_stream(
                std::path::Path::new("/nonexistent/libmpv-2.dll"),
                0,
                "f1",
                "t",
                "http://127.0.0.1:1/x",
                None,
            )
            .expect_err("missing dll must fail gracefully");
        assert!(matches!(err, PlayerEngineError::Load(_)));
        assert!(!set_window_anti_capture(0, true).unwrap());
    }
}
