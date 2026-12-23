//! High-level `libmpv` playback controller, DLL discovery, track parsing, and external players.

use std::ffi::CStr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::error::PlayerEngineError;
use crate::ffi::{
    MpvApi, MpvEventProperty, MpvInstance, RawVideoFrame, MPV_EVENT_END_FILE,
    MPV_EVENT_FILE_LOADED, MPV_EVENT_PROPERTY_CHANGE, MPV_EVENT_SHUTDOWN, MPV_FORMAT_DOUBLE,
    MPV_FORMAT_FLAG, MPV_FORMAT_STRING,
};
use crate::models::{PlaybackState, PlayerControlCommand, TrackInfo};
use crate::LIBMPV_DLL_NAME;

const EVENT_THROTTLE: Duration = Duration::from_millis(80); // ~12.5 Hz

/// Callback notified with throttled [`PlaybackState`] snapshots.
pub type StateCallback = Arc<dyn Fn(PlaybackState) + Send + Sync>;

/// Searches for LGPL `libmpv-2.dll` in deterministic order without modifying system state.
///
/// Order: custom path → `<exe_dir>/libmpv-2.dll` → `<app_data_dir>/bin/libmpv-2.dll` → `PATH`.
pub fn discover_libmpv(
    exe_dir: Option<&Path>,
    app_data_dir: Option<&Path>,
    custom_path: Option<&str>,
) -> (Option<PathBuf>, Vec<String>) {
    let mut searched = Vec::new();

    if let Some(custom) = custom_path.map(str::trim).filter(|s| !s.is_empty()) {
        let p = PathBuf::from(custom);
        searched.push(p.to_string_lossy().into_owned());
        if p.is_file() {
            return (Some(p), searched);
        }
    }

    if let Some(dir) = exe_dir {
        let p = dir.join(LIBMPV_DLL_NAME);
        searched.push(p.to_string_lossy().into_owned());
        if p.is_file() {
            return (Some(p), searched);
        }
    }

    if let Some(dir) = app_data_dir {
        let p = dir.join("bin").join(LIBMPV_DLL_NAME);
        searched.push(p.to_string_lossy().into_owned());
        if p.is_file() {
            return (Some(p), searched);
        }
    }

    if let Some(path_var) = std::env::var_os("PATH") {
        for entry in std::env::split_paths(&path_var) {
            let p = entry.join(LIBMPV_DLL_NAME);
            if p.is_file() {
                searched.push(p.to_string_lossy().into_owned());
                return (Some(p), searched);
            }
        }
    }
    searched.push(format!("%PATH%\\{LIBMPV_DLL_NAME}"));

    (None, searched)
}

/// Splits `mpv`'s `track-list` JSON string into audio and subtitle track lists.
pub fn parse_track_list_json(raw: &str) -> (Vec<TrackInfo>, Vec<TrackInfo>) {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(raw) else {
        return (Vec::new(), Vec::new());
    };
    let mut audio = Vec::new();
    let mut subs = Vec::new();
    for item in items {
        let Some(track_type) = item.get("type").and_then(Value::as_str) else {
            continue;
        };
        let Some(id) = item.get("id").and_then(Value::as_i64) else {
            continue;
        };
        let info = TrackInfo {
            id,
            track_type: track_type.to_owned(),
            title: item.get("title").and_then(Value::as_str).map(str::to_owned),
            lang: item.get("lang").and_then(Value::as_str).map(str::to_owned),
            codec: item.get("codec").and_then(Value::as_str).map(str::to_owned),
            selected: item
                .get("selected")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        };
        match track_type {
            "audio" => audio.push(info),
            "sub" => subs.push(info),
            _ => {}
        }
    }
    (audio, subs)
}

/// Launches a user-installed external video player with the ephemeral loopback stream URL.
pub fn launch_external_player(
    stream_url: &str,
    custom_path: Option<&str>,
) -> Result<String, PlayerEngineError> {
    if let Some(custom) = custom_path.map(str::trim).filter(|s| !s.is_empty()) {
        let p = Path::new(custom);
        if p.is_file() {
            Command::new(p).arg(stream_url).spawn()?;
            return Ok(p.to_string_lossy().into_owned());
        }
    }

    for candidate in external_player_candidates() {
        if candidate.is_file() {
            Command::new(&candidate).arg(stream_url).spawn()?;
            return Ok(candidate.to_string_lossy().into_owned());
        }
    }

    // Fallback to executable names on PATH.
    #[cfg(windows)]
    let names = [
        "PotPlayerMini64.exe",
        "PotPlayerMini.exe",
        "mpv.exe",
        "vlc.exe",
    ];
    #[cfg(not(windows))]
    let names = ["mpv", "vlc"];

    for name in names {
        if Command::new(name).arg(stream_url).spawn().is_ok() {
            return Ok(name.to_owned());
        }
    }

    Err(PlayerEngineError::ExternalPlayerNotFound)
}

fn external_player_candidates() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        vec![
            PathBuf::from(r"C:\Program Files\DAUM\PotPlayer\PotPlayerMini64.exe"),
            PathBuf::from(r"C:\Program Files (x86)\DAUM\PotPlayer\PotPlayerMini.exe"),
            PathBuf::from(r"C:\Program Files\mpv\mpv.exe"),
            PathBuf::from(r"C:\Program Files\VideoLAN\VLC\vlc.exe"),
            PathBuf::from(r"C:\Program Files (x86)\VideoLAN\VLC\vlc.exe"),
        ]
    }
    #[cfg(not(windows))]
    {
        vec![PathBuf::from("/usr/bin/mpv"), PathBuf::from("/usr/bin/vlc")]
    }
}

struct RunningSession {
    instance: Arc<MpvInstance>,
    stopping: Arc<AtomicBool>,
    event_thread: Option<JoinHandle<()>>,
    library_path: PathBuf,
    api_version: String,
    wid: i64,
}

/// Manages a lazily initialized, dynamically loaded `libmpv` playback session.
pub struct MpvController {
    session: Mutex<Option<RunningSession>>,
    state: Arc<Mutex<PlaybackState>>,
    callback: Arc<Mutex<Option<StateCallback>>>,
}

impl Default for MpvController {
    fn default() -> Self {
        Self::new()
    }
}

impl MpvController {
    pub fn new() -> Self {
        Self {
            session: Mutex::new(None),
            state: Arc::new(Mutex::new(PlaybackState::default())),
            callback: Arc::new(Mutex::new(None)),
        }
    }

    pub fn set_state_callback(&self, cb: Option<StateCallback>) {
        if let Ok(mut guard) = self.callback.lock() {
            *guard = cb;
        }
    }

    pub fn state(&self) -> PlaybackState {
        self.state.lock().map(|s| s.clone()).unwrap_or_default()
    }

    pub fn loaded_info(&self) -> Option<(String, String)> {
        self.session.lock().ok().and_then(|g| {
            g.as_ref().map(|s| {
                (
                    s.library_path.to_string_lossy().into_owned(),
                    s.api_version.clone(),
                )
            })
        })
    }

    /// Captures the active video frame and encodes a compact RGB PNG thumbnail in memory.
    pub fn capture_thumbnail_png(&self, max_w: u32) -> Option<Vec<u8>> {
        let instance = self
            .session
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|s| s.instance.clone()))?;
        let frame = instance.capture_raw_frame()?;
        encode_frame_thumbnail_png(&frame, max_w)
    }

    /// Loads `stream_url` into the embedded `libmpv` instance (creating it on demand).
    pub fn load_stream(
        &self,
        dll_path: &Path,
        wid: i64,
        fid: &str,
        title: &str,
        stream_url: &str,
        resume_secs: Option<f64>,
    ) -> Result<(), PlayerEngineError> {
        let instance = self.ensure_instance(dll_path, wid)?;

        if let Ok(mut st) = self.state.lock() {
            st.active = true;
            st.fid = Some(fid.to_owned());
            st.title = Some(title.to_owned());
            st.position = resume_secs.unwrap_or(0.0);
            st.duration = 0.0;
            st.paused = false;
            st.buffering = true;
            st.eof_reached = false;
            st.ab_loop_a = None;
            st.ab_loop_b = None;
            st.error = None;
            st.audio_tracks.clear();
            st.subtitle_tracks.clear();
        }
        let _ = instance.set_property_string("ab-loop-a", "no");
        let _ = instance.set_property_string("ab-loop-b", "no");
        if let Some(pos) = resume_secs.filter(|p| *p >= 5.0) {
            let _ = instance.set_property_string("start", &format!("+{pos:.1}"));
        } else {
            let _ = instance.set_property_string("start", "none");
        }
        instance.command(&["loadfile", stream_url, "replace"])?;
        let _ = instance.set_property_flag("pause", false);
        emit_state(&self.callback, &self.state);
        Ok(())
    }

    /// Executes a playback control command on the active `libmpv` instance.
    pub fn execute(&self, cmd: PlayerControlCommand) -> Result<(), PlayerEngineError> {
        let instance = {
            let guard = self
                .session
                .lock()
                .map_err(|_| PlayerEngineError::LibraryNotLoaded)?;
            guard
                .as_ref()
                .map(|s| s.instance.clone())
                .ok_or(PlayerEngineError::LibraryNotLoaded)?
        };

        match cmd {
            PlayerControlCommand::TogglePause => {
                let paused = instance.get_property_flag("pause").unwrap_or(false);
                instance.set_property_flag("pause", !paused)?;
            }
            PlayerControlCommand::SetPaused { paused } => {
                instance.set_property_flag("pause", paused)?;
            }
            PlayerControlCommand::SeekAbsolute { seconds } => {
                let s = format!("{:.3}", seconds.max(0.0));
                instance.command(&["seek", &s, "absolute"])?;
            }
            PlayerControlCommand::SeekRelative { delta } => {
                let d = format!("{delta:.3}");
                instance.command(&["seek", &d, "relative"])?;
            }
            PlayerControlCommand::SetSpeed { speed } => {
                let clamped = speed.clamp(0.25, 4.0);
                instance.set_property_double("speed", clamped)?;
            }
            PlayerControlCommand::SetVolume { volume } => {
                instance.set_property_double("volume", volume.clamp(0.0, 150.0))?;
            }
            PlayerControlCommand::SetMuted { muted } => {
                instance.set_property_flag("mute", muted)?;
            }
            PlayerControlCommand::SetAudioTrack { id } => {
                if id <= 0 {
                    instance.set_property_string("aid", "no")?;
                } else {
                    instance.set_property_int64("aid", id)?;
                }
            }
            PlayerControlCommand::SetSubtitleTrack { id } => {
                if id <= 0 {
                    instance.set_property_string("sid", "no")?;
                } else {
                    instance.set_property_int64("sid", id)?;
                }
            }
            PlayerControlCommand::SetAbLoopA { seconds } => match seconds {
                Some(sec) => {
                    instance.set_property_double("ab-loop-a", sec.max(0.0))?;
                    if let Ok(mut st) = self.state.lock() {
                        st.ab_loop_a = Some(sec.max(0.0));
                    }
                }
                None => {
                    instance.set_property_string("ab-loop-a", "no")?;
                    if let Ok(mut st) = self.state.lock() {
                        st.ab_loop_a = None;
                    }
                }
            },
            PlayerControlCommand::SetAbLoopB { seconds } => match seconds {
                Some(sec) => {
                    instance.set_property_double("ab-loop-b", sec.max(0.0))?;
                    if let Ok(mut st) = self.state.lock() {
                        st.ab_loop_b = Some(sec.max(0.0));
                    }
                }
                None => {
                    instance.set_property_string("ab-loop-b", "no")?;
                    if let Ok(mut st) = self.state.lock() {
                        st.ab_loop_b = None;
                    }
                }
            },
            PlayerControlCommand::Stop => {
                let _ = instance.command(&["stop"]);
                if let Ok(mut st) = self.state.lock() {
                    st.active = false;
                    st.buffering = false;
                    st.paused = false;
                }
            }
        }
        emit_state(&self.callback, &self.state);
        Ok(())
    }

    /// Gracefully stops the event loop thread and destroys the `libmpv` instance.
    pub fn shutdown(&self) {
        let taken = self.session.lock().ok().and_then(|mut g| g.take());
        if let Some(mut sess) = taken {
            sess.stopping.store(true, Ordering::Relaxed);
            sess.instance.wakeup();
            if let Some(handle) = sess.event_thread.take() {
                let _ = handle.join();
            }
            drop(sess.instance);
        }
        if let Ok(mut st) = self.state.lock() {
            st.active = false;
            st.buffering = false;
        }
    }

    fn ensure_instance(
        &self,
        dll_path: &Path,
        wid: i64,
    ) -> Result<Arc<MpvInstance>, PlayerEngineError> {
        {
            if let Ok(guard) = self.session.lock() {
                if let Some(sess) = guard.as_ref() {
                    if sess.library_path == dll_path && sess.wid == wid {
                        return Ok(sess.instance.clone());
                    }
                }
            }
        }
        self.shutdown();

        let api = MpvApi::load(dll_path)?;
        let instance = Arc::new(MpvInstance::create(api)?);
        let api_version = instance.api_version();

        if wid != 0 {
            instance.set_option_int64("wid", wid)?;
        }
        for (opt, val) in [
            ("vo", "gpu-next,gpu"),
            ("gpu-context", "auto"),
            ("hwdec", "auto-safe"),
            ("keep-open", "yes"),
            ("force-window", "no"),
            ("osc", "no"),
            ("osd-level", "0"),
            ("input-default-bindings", "no"),
            ("input-vo-keyboard", "no"),
            ("idle", "yes"),
            ("cache", "yes"),
            ("demuxer-max-bytes", "32MiB"),
            ("demuxer-max-back-bytes", "16MiB"),
        ] {
            let _ = instance.set_option_string(opt, val);
        }
        instance.initialize()?;

        for (prop, fmt) in [
            ("time-pos", MPV_FORMAT_DOUBLE),
            ("duration", MPV_FORMAT_DOUBLE),
            ("pause", MPV_FORMAT_FLAG),
            ("paused-for-cache", MPV_FORMAT_FLAG),
            ("speed", MPV_FORMAT_DOUBLE),
            ("volume", MPV_FORMAT_DOUBLE),
            ("mute", MPV_FORMAT_FLAG),
            ("eof-reached", MPV_FORMAT_FLAG),
            ("track-list", MPV_FORMAT_STRING),
        ] {
            let _ = instance.observe_property(prop, fmt);
        }

        let stopping = Arc::new(AtomicBool::new(false));
        let stop_clone = stopping.clone();
        let inst_clone = instance.clone();
        let state_clone = self.state.clone();
        let cb_clone = self.callback.clone();

        let event_thread = thread::Builder::new()
            .name("quarkoad-mpv-events".to_owned())
            .spawn(move || {
                run_event_loop(inst_clone, stop_clone, state_clone, cb_clone);
            })?;

        if let Ok(mut guard) = self.session.lock() {
            *guard = Some(RunningSession {
                instance: instance.clone(),
                stopping,
                event_thread: Some(event_thread),
                library_path: dll_path.to_path_buf(),
                api_version,
                wid,
            });
        }
        Ok(instance)
    }
}

impl Drop for MpvController {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn run_event_loop(
    instance: Arc<MpvInstance>,
    stopping: Arc<AtomicBool>,
    state: Arc<Mutex<PlaybackState>>,
    callback: Arc<Mutex<Option<StateCallback>>>,
) {
    let mut last_emit = Instant::now() - EVENT_THROTTLE;
    let mut dirty = false;

    while !stopping.load(Ordering::Relaxed) {
        let Some(event) = instance.wait_event(0.08) else {
            continue;
        };
        let mut urgent = false;

        match event.event_id {
            MPV_EVENT_SHUTDOWN => break,
            MPV_EVENT_FILE_LOADED => {
                let _ = instance.set_property_string("start", "none");
                if let Ok(mut st) = state.lock() {
                    st.buffering = false;
                    st.eof_reached = false;
                    if let Some(raw) = instance.get_property_string("track-list") {
                        let (a, s) = parse_track_list_json(&raw);
                        st.audio_tracks = a;
                        st.subtitle_tracks = s;
                    }
                    if let Some(dur) = instance.get_property_double("duration") {
                        st.duration = dur;
                    }
                }
                urgent = true;
            }
            MPV_EVENT_END_FILE => {
                if let Ok(mut st) = state.lock() {
                    st.buffering = false;
                }
                urgent = true;
            }
            MPV_EVENT_PROPERTY_CHANGE if !event.data.is_null() => {
                let prop = unsafe { &*(event.data as *const MpvEventProperty) };
                if !prop.name.is_null() {
                    let name = unsafe { CStr::from_ptr(prop.name).to_string_lossy() };
                    urgent = apply_property_change(&state, &name, prop);
                    dirty = true;
                }
            }
            _ => {}
        }

        if urgent || (dirty && last_emit.elapsed() >= EVENT_THROTTLE) {
            emit_state(&callback, &state);
            last_emit = Instant::now();
            dirty = false;
        }
    }
}

fn apply_property_change(
    state: &Arc<Mutex<PlaybackState>>,
    name: &str,
    prop: &MpvEventProperty,
) -> bool {
    let Ok(mut st) = state.lock() else {
        return false;
    };
    if prop.data.is_null() {
        return false;
    }
    match (name, prop.format) {
        ("time-pos", MPV_FORMAT_DOUBLE) => {
            st.position = unsafe { *(prop.data as *const f64) };
            false
        }
        ("duration", MPV_FORMAT_DOUBLE) => {
            st.duration = unsafe { *(prop.data as *const f64) };
            true
        }
        ("speed", MPV_FORMAT_DOUBLE) => {
            st.speed = unsafe { *(prop.data as *const f64) };
            true
        }
        ("volume", MPV_FORMAT_DOUBLE) => {
            st.volume = unsafe { *(prop.data as *const f64) };
            true
        }
        ("pause", MPV_FORMAT_FLAG) => {
            st.paused = unsafe { *(prop.data as *const i32) } != 0;
            true
        }
        ("paused-for-cache", MPV_FORMAT_FLAG) => {
            st.buffering = unsafe { *(prop.data as *const i32) } != 0;
            true
        }
        ("mute", MPV_FORMAT_FLAG) => {
            st.muted = unsafe { *(prop.data as *const i32) } != 0;
            true
        }
        ("eof-reached", MPV_FORMAT_FLAG) => {
            st.eof_reached = unsafe { *(prop.data as *const i32) } != 0;
            true
        }
        ("track-list", MPV_FORMAT_STRING) => {
            let ptr = unsafe { *(prop.data as *const *const std::ffi::c_char) };
            if !ptr.is_null() {
                let json = unsafe { CStr::from_ptr(ptr).to_string_lossy() };
                let (audio, subs) = parse_track_list_json(&json);
                st.audio_tracks = audio;
                st.subtitle_tracks = subs;
                return true;
            }
            false
        }
        _ => false,
    }
}

fn emit_state(callback: &Arc<Mutex<Option<StateCallback>>>, state: &Arc<Mutex<PlaybackState>>) {
    let cb = callback.lock().ok().and_then(|g| g.clone());
    if let Some(cb) = cb {
        let snapshot = state.lock().map(|s| s.clone()).unwrap_or_default();
        cb(snapshot);
    }
}

/// Downsamples a raw `bgr0`/`bgra`/`rgba` video frame bilinearly and encodes an 8-bit RGB PNG.
pub fn encode_frame_thumbnail_png(frame: &RawVideoFrame, max_w: u32) -> Option<Vec<u8>> {
    if frame.width == 0 || frame.height == 0 || max_w == 0 {
        return None;
    }
    let bgr_order = match frame.format.as_str() {
        "bgr0" | "bgra" => true,
        "rgba" => false,
        _ => return None,
    };
    let abs_stride = frame.stride.unsigned_abs() as usize;
    let min_row = (frame.width as usize).checked_mul(4)?;
    if abs_stride < min_row {
        return None;
    }
    let needed = abs_stride.checked_mul(frame.height as usize)?;
    if frame.bytes.len() < needed {
        return None;
    }

    let max_h = (max_w.saturating_mul(9) / 16).max(1);
    let scale = (f64::from(max_w) / f64::from(frame.width))
        .min(f64::from(max_h) / f64::from(frame.height))
        .min(1.0);
    let out_w = ((f64::from(frame.width) * scale).round() as u32).max(1);
    let out_h = ((f64::from(frame.height) * scale).round() as u32).max(1);

    let read_rgb = |x: u32, y: u32| -> [f32; 3] {
        let row = if frame.stride >= 0 {
            y as usize
        } else {
            (frame.height - 1 - y) as usize
        };
        let off = row * abs_stride + (x as usize) * 4;
        if bgr_order {
            [
                f32::from(frame.bytes[off + 2]),
                f32::from(frame.bytes[off + 1]),
                f32::from(frame.bytes[off]),
            ]
        } else {
            [
                f32::from(frame.bytes[off]),
                f32::from(frame.bytes[off + 1]),
                f32::from(frame.bytes[off + 2]),
            ]
        }
    };

    let mut rgb = Vec::with_capacity((out_w as usize) * (out_h as usize) * 3);
    let src_max_x = (frame.width - 1) as f64;
    let src_max_y = (frame.height - 1) as f64;
    for oy in 0..out_h {
        let sy = if out_h == 1 {
            0.0
        } else {
            (f64::from(oy) / f64::from(out_h - 1)) * src_max_y
        };
        let y0 = sy.floor() as u32;
        let y1 = (y0 + 1).min(frame.height - 1);
        let fy = (sy - f64::from(y0)) as f32;
        for ox in 0..out_w {
            let sx = if out_w == 1 {
                0.0
            } else {
                (f64::from(ox) / f64::from(out_w - 1)) * src_max_x
            };
            let x0 = sx.floor() as u32;
            let x1 = (x0 + 1).min(frame.width - 1);
            let fx = (sx - f64::from(x0)) as f32;

            let p00 = read_rgb(x0, y0);
            let p10 = read_rgb(x1, y0);
            let p01 = read_rgb(x0, y1);
            let p11 = read_rgb(x1, y1);
            for ch in 0..3 {
                let top = p00[ch] * (1.0 - fx) + p10[ch] * fx;
                let bot = p01[ch] * (1.0 - fx) + p11[ch] * fx;
                let val = top * (1.0 - fy) + bot * fy;
                rgb.push(val.round().clamp(0.0, 255.0) as u8);
            }
        }
    }

    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, out_w, out_h);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(&rgb).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumbnail_encoder_handles_positive_and_negative_stride_and_zero_dims() {
        let zero = RawVideoFrame {
            width: 0,
            height: 10,
            stride: 40,
            format: "bgr0".to_owned(),
            bytes: vec![],
        };
        assert!(encode_frame_thumbnail_png(&zero, 320).is_none());

        // 4x2 BGRA frame with 4 bytes of row padding (stride = 20)
        let mut bytes = Vec::new();
        for y in 0..2u8 {
            for x in 0..4u8 {
                bytes.extend_from_slice(&[x * 60, y * 120, 200, 255]);
            }
            bytes.extend_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF]);
        }
        let pos_frame = RawVideoFrame {
            width: 4,
            height: 2,
            stride: 20,
            format: "bgr0".to_owned(),
            bytes: bytes.clone(),
        };
        let png_pos = encode_frame_thumbnail_png(&pos_frame, 320).expect("pos png");
        assert!(png_pos.starts_with(b"\x89PNG\r\n\x1a\n"));

        let neg_frame = RawVideoFrame {
            width: 4,
            height: 2,
            stride: -20,
            format: "rgba".to_owned(),
            bytes,
        };
        let png_neg = encode_frame_thumbnail_png(&neg_frame, 2).expect("neg png");
        assert!(png_neg.starts_with(b"\x89PNG\r\n\x1a\n"));
    }
}
