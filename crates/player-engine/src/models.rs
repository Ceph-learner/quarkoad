//! Serializable playback state, track info, runtime diagnostics, and control commands.

use serde::{Deserialize, Serialize};

/// Audio or subtitle track metadata parsed from `mpv`'s `track-list` JSON property.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackInfo {
    pub id: i64,
    pub track_type: String,
    pub title: Option<String>,
    pub lang: Option<String>,
    pub codec: Option<String>,
    pub selected: bool,
}

/// Throttled playback state snapshot pushed to the desktop HUD via Tauri `Channel`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackState {
    pub active: bool,
    pub fid: Option<String>,
    pub title: Option<String>,
    pub position: f64,
    pub duration: f64,
    pub paused: bool,
    pub buffering: bool,
    pub speed: f64,
    pub volume: f64,
    pub muted: bool,
    pub ab_loop_a: Option<f64>,
    pub ab_loop_b: Option<f64>,
    pub audio_tracks: Vec<TrackInfo>,
    pub subtitle_tracks: Vec<TrackInfo>,
    pub eof_reached: bool,
    pub error: Option<String>,
}

impl Default for PlaybackState {
    fn default() -> Self {
        Self {
            active: false,
            fid: None,
            title: None,
            position: 0.0,
            duration: 0.0,
            paused: false,
            buffering: false,
            speed: 1.0,
            volume: 100.0,
            muted: false,
            ab_loop_a: None,
            ab_loop_b: None,
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            eof_reached: false,
            error: None,
        }
    }
}

/// Runtime availability and privacy-feature diagnostics for the player engine.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerRuntimeInfo {
    pub status: String,
    pub library_path: Option<String>,
    pub api_version: Option<String>,
    pub search_paths: Vec<String>,
    pub anti_capture_enabled: bool,
    pub anti_capture_supported: bool,
    pub external_player_path: Option<String>,
}

/// Control commands forwarded from the transparent playback HUD to `libmpv`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum PlayerControlCommand {
    TogglePause,
    SetPaused { paused: bool },
    SeekAbsolute { seconds: f64 },
    SeekRelative { delta: f64 },
    SetSpeed { speed: f64 },
    SetVolume { volume: f64 },
    SetMuted { muted: bool },
    SetAudioTrack { id: i64 },
    SetSubtitleTrack { id: i64 },
    SetAbLoopA { seconds: Option<f64> },
    SetAbLoopB { seconds: Option<f64> },
    Stop,
}
