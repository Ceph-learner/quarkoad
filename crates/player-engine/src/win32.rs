//! Borderless Win32 backdrop `HWND` placed directly behind the transparent Tauri main window.
//!
//! On Windows 10/11, Tauri v2 `transparent: true` enables `DwmEnableBlurBehindWindow` and places
//! a full-client WebView2 `WS_CHILD` window at `HWND_TOP` with `DefaultBackgroundColor=(0,0,0,0)`.
//! That punches transparency straight through the parent window to whatever top-level window sits
//! behind it in DWM Z-order, bypassing sibling `WS_CHILD` windows. Hosting `libmpv` inside an
//! unowned `WS_POPUP` backdrop window directly behind `main_hwnd` (synced at 60 Hz via a dedicated
//! Win32 message-pump thread) renders hardware-accelerated video cleanly behind the transparent HUD.

use crate::error::PlayerEngineError;

#[cfg(windows)]
mod imp {
    use std::mem;
    use std::ptr;
    use std::sync::mpsc;
    use std::sync::Once;
    use std::thread::{self, JoinHandle};

    use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{ClientToScreen, GetStockObject, BLACK_BRUSH, HBRUSH};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
        GetMessageW, GetWindow, GetWindowLongPtrW, IsIconic, IsWindowVisible, KillTimer,
        PostMessageW, PostQuitMessage, RegisterClassW, SetTimer, SetWindowDisplayAffinity,
        SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage, GWLP_USERDATA, GW_HWNDNEXT,
        MSG, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WM_DESTROY,
        WM_TIMER, WM_USER, WNDCLASSW, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_POPUP,
    };

    use super::PlayerEngineError;

    const TIMER_ID: usize = 1;
    const SYNC_INTERVAL_MS: u32 = 16;

    const WM_APP_SYNC: u32 = WM_USER + 1;
    const WM_APP_SHOW: u32 = WM_USER + 2;
    const WM_APP_HIDE: u32 = WM_USER + 3;
    const WM_APP_AFFINITY: u32 = WM_USER + 4;
    const WM_APP_CLOSE: u32 = WM_USER + 5;

    static REGISTER_CLASS: Once = Once::new();
    const CLASS_NAME_UTF16: &[u16] = &[
        b'Q' as u16,
        b'u' as u16,
        b'a' as u16,
        b'r' as u16,
        b'k' as u16,
        b'o' as u16,
        b'a' as u16,
        b'd' as u16,
        b'M' as u16,
        b'p' as u16,
        b'v' as u16,
        b'B' as u16,
        b'a' as u16,
        b'c' as u16,
        b'k' as u16,
        b'd' as u16,
        b'r' as u16,
        b'o' as u16,
        b'p' as u16,
        0,
    ];

    struct BackdropState {
        main_hwnd: isize,
        visible_wanted: bool,
        currently_visible: bool,
        last_rect: (i32, i32, i32, i32),
    }

    unsafe fn sync_bounds_and_zorder(hwnd: HWND, state: &mut BackdropState) {
        let main = state.main_hwnd as HWND;
        if !state.visible_wanted
            || main.is_null()
            || IsIconic(main) != 0
            || IsWindowVisible(main) == 0
        {
            if state.currently_visible {
                let _ = ShowWindow(hwnd, SW_HIDE);
                state.currently_visible = false;
            }
            return;
        }

        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if GetClientRect(main, &mut rect) == 0 {
            return;
        }
        let mut origin = POINT {
            x: rect.left,
            y: rect.top,
        };
        if ClientToScreen(main, &mut origin) == 0 {
            return;
        }
        let w = rect.right - rect.left;
        let h = rect.bottom - rect.top;
        if w <= 0 || h <= 0 {
            if state.currently_visible {
                let _ = ShowWindow(hwnd, SW_HIDE);
                state.currently_visible = false;
            }
            return;
        }

        let next_rect = (origin.x, origin.y, w, h);
        let z_ok = GetWindow(main, GW_HWNDNEXT) == hwnd;
        if !state.currently_visible || state.last_rect != next_rect || !z_ok {
            let _ = SetWindowPos(
                hwnd,
                main,
                origin.x,
                origin.y,
                w,
                h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            state.last_rect = next_rect;
            state.currently_visible = true;
        }
    }

    unsafe extern "system" fn backdrop_wndproc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut BackdropState;
        match msg {
            WM_TIMER | WM_APP_SYNC => {
                if !ptr.is_null() {
                    sync_bounds_and_zorder(hwnd, &mut *ptr);
                }
                0
            }
            WM_APP_SHOW => {
                if !ptr.is_null() {
                    (*ptr).visible_wanted = true;
                    sync_bounds_and_zorder(hwnd, &mut *ptr);
                }
                0
            }
            WM_APP_HIDE => {
                if !ptr.is_null() {
                    (*ptr).visible_wanted = false;
                    if (*ptr).currently_visible {
                        let _ = ShowWindow(hwnd, SW_HIDE);
                        (*ptr).currently_visible = false;
                    }
                }
                0
            }
            WM_APP_AFFINITY => {
                let affinity = if wparam != 0 {
                    WDA_EXCLUDEFROMCAPTURE
                } else {
                    WDA_NONE
                };
                let _ = SetWindowDisplayAffinity(hwnd, affinity);
                0
            }
            WM_APP_CLOSE => {
                let _ = KillTimer(hwnd, TIMER_ID);
                let _ = DestroyWindow(hwnd);
                0
            }
            WM_DESTROY => {
                if !ptr.is_null() {
                    let _ = Box::from_raw(ptr);
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                }
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    fn ensure_class_registered(hinstance: HINSTANCE) {
        REGISTER_CLASS.call_once(|| {
            let wc = WNDCLASSW {
                style: 0,
                lpfnWndProc: Some(backdrop_wndproc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinstance,
                hIcon: ptr::null_mut(),
                hCursor: ptr::null_mut(),
                hbrBackground: unsafe { GetStockObject(BLACK_BRUSH) } as HBRUSH,
                lpszMenuName: ptr::null(),
                lpszClassName: CLASS_NAME_UTF16.as_ptr(),
            };
            unsafe { RegisterClassW(&wc) };
        });
    }

    /// Unowned top-level `WS_POPUP` backdrop window synchronized behind the transparent main window.
    pub struct VideoHostWindow {
        video_hwnd: isize,
        gui_thread: Option<JoinHandle<()>>,
    }

    impl VideoHostWindow {
        /// Spawns a dedicated Win32 GUI thread owning a hidden backdrop window for `parent_hwnd`.
        pub fn new(parent_hwnd: isize) -> Result<Self, PlayerEngineError> {
            if parent_hwnd == 0 {
                return Err(PlayerEngineError::WindowError(
                    "parent HWND is null".to_owned(),
                ));
            }
            let (tx, rx) = mpsc::sync_channel::<Result<isize, String>>(1);

            let gui_thread = thread::Builder::new()
                .name("quarkoad-mpv-hwnd".to_owned())
                .spawn(move || unsafe {
                    let hinstance = GetModuleHandleW(ptr::null()) as HINSTANCE;
                    ensure_class_registered(hinstance);

                    let hwnd = CreateWindowExW(
                        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                        CLASS_NAME_UTF16.as_ptr(),
                        ptr::null(),
                        WS_POPUP | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
                        0,
                        0,
                        1,
                        1,
                        ptr::null_mut(),
                        ptr::null_mut(),
                        hinstance,
                        ptr::null(),
                    );
                    if hwnd.is_null() {
                        let _ = tx.send(Err(
                            "CreateWindowExW failed for libmpv backdrop HWND".to_owned()
                        ));
                        return;
                    }

                    let state = Box::new(BackdropState {
                        main_hwnd: parent_hwnd,
                        visible_wanted: false,
                        currently_visible: false,
                        last_rect: (0, 0, 0, 0),
                    });
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
                    let _ = SetTimer(hwnd, TIMER_ID, SYNC_INTERVAL_MS, None);
                    let _ = tx.send(Ok(hwnd as isize));

                    let mut msg: MSG = mem::zeroed();
                    while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                })?;

            let video_hwnd = rx
                .recv()
                .map_err(|_| {
                    PlayerEngineError::WindowError("backdrop HWND thread exited".to_owned())
                })?
                .map_err(PlayerEngineError::WindowError)?;

            Ok(Self {
                video_hwnd,
                gui_thread: Some(gui_thread),
            })
        }

        pub fn wid(&self) -> i64 {
            self.video_hwnd as i64
        }

        pub fn resize_to_parent(&self) {
            if self.video_hwnd != 0 {
                unsafe {
                    let _ = PostMessageW(self.video_hwnd as HWND, WM_APP_SYNC, 0, 0);
                }
            }
        }

        pub fn show_and_fit_parent(&self) {
            if self.video_hwnd != 0 {
                unsafe {
                    let _ = PostMessageW(self.video_hwnd as HWND, WM_APP_SHOW, 0, 0);
                }
            }
        }

        pub fn hide(&self) {
            if self.video_hwnd != 0 {
                unsafe {
                    let _ = PostMessageW(self.video_hwnd as HWND, WM_APP_HIDE, 0, 0);
                }
            }
        }

        pub fn set_anti_capture(&self, enabled: bool) {
            if self.video_hwnd != 0 {
                unsafe {
                    let _ = PostMessageW(
                        self.video_hwnd as HWND,
                        WM_APP_AFFINITY,
                        usize::from(enabled),
                        0,
                    );
                }
            }
        }
    }

    impl Drop for VideoHostWindow {
        fn drop(&mut self) {
            if self.video_hwnd != 0 {
                unsafe {
                    let _ = PostMessageW(self.video_hwnd as HWND, WM_APP_CLOSE, 0, 0);
                }
                self.video_hwnd = 0;
            }
            if let Some(handle) = self.gui_thread.take() {
                let _ = handle.join();
            }
        }
    }

    /// Toggles Windows 10/11 screen-capture exclusion via `SetWindowDisplayAffinity`.
    pub fn set_window_anti_capture(
        parent_hwnd: isize,
        enabled: bool,
    ) -> Result<bool, PlayerEngineError> {
        let hwnd = parent_hwnd as HWND;
        if hwnd.is_null() {
            return Err(PlayerEngineError::WindowError(
                "parent HWND is null".to_owned(),
            ));
        }
        let affinity = if enabled {
            WDA_EXCLUDEFROMCAPTURE
        } else {
            WDA_NONE
        };
        let ok = unsafe { SetWindowDisplayAffinity(hwnd, affinity) };
        if ok == 0 {
            return Err(PlayerEngineError::WindowError(
                "SetWindowDisplayAffinity returned false".to_owned(),
            ));
        }
        Ok(true)
    }

    pub const ANTI_CAPTURE_SUPPORTED: bool = true;
}

#[cfg(not(windows))]
mod imp {
    use super::PlayerEngineError;

    /// Non-Windows placeholder so host Linux tests and clippy compile cleanly.
    pub struct VideoHostWindow;

    impl VideoHostWindow {
        pub fn new(_parent_hwnd: isize) -> Result<Self, PlayerEngineError> {
            Ok(Self)
        }

        pub fn wid(&self) -> i64 {
            0
        }

        pub fn resize_to_parent(&self) {}

        pub fn show_and_fit_parent(&self) {}

        pub fn hide(&self) {}

        pub fn set_anti_capture(&self, _enabled: bool) {}
    }

    pub fn set_window_anti_capture(
        _parent_hwnd: isize,
        _enabled: bool,
    ) -> Result<bool, PlayerEngineError> {
        Ok(false)
    }

    pub const ANTI_CAPTURE_SUPPORTED: bool = false;
}

pub use imp::{set_window_anti_capture, VideoHostWindow, ANTI_CAPTURE_SUPPORTED};
