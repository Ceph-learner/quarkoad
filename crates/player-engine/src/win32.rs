//! Win32 child `HWND` host window positioned beneath transparent WebView2 + anti-capture.

use crate::error::PlayerEngineError;

#[cfg(windows)]
mod imp {
    use std::ptr;
    use std::sync::Once;

    use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{GetStockObject, BLACK_BRUSH, HBRUSH};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, RegisterClassW,
        SetWindowDisplayAffinity, SetWindowPos, ShowWindow, HWND_BOTTOM, SWP_NOACTIVATE, SW_HIDE,
        SW_SHOWNA, WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WNDCLASSW, WS_CHILD, WS_CLIPCHILDREN,
        WS_CLIPSIBLINGS, WS_EX_NOPARENTNOTIFY,
    };

    use super::PlayerEngineError;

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
        b'H' as u16,
        b'o' as u16,
        b's' as u16,
        b't' as u16,
        0,
    ];

    unsafe extern "system" fn host_wndproc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }

    fn ensure_class_registered(hinstance: HINSTANCE) {
        REGISTER_CLASS.call_once(|| {
            let wc = WNDCLASSW {
                style: 0,
                lpfnWndProc: Some(host_wndproc),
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

    /// Child Win32 window that hosts `libmpv`'s `gpu-next` swapchain behind transparent WebView2.
    pub struct VideoHostWindow {
        parent_hwnd: isize,
        child_hwnd: isize,
    }

    impl VideoHostWindow {
        /// Creates a hidden child `HWND` inside `parent_hwnd` positioned at `HWND_BOTTOM`.
        pub fn new(parent_hwnd: isize) -> Result<Self, PlayerEngineError> {
            let parent = parent_hwnd as HWND;
            if parent.is_null() {
                return Err(PlayerEngineError::WindowError(
                    "parent HWND is null".to_owned(),
                ));
            }
            let hinstance = unsafe { GetModuleHandleW(ptr::null()) } as HINSTANCE;
            ensure_class_registered(hinstance);

            let mut rect = RECT {
                left: 0,
                top: 0,
                right: 1280,
                bottom: 720,
            };
            unsafe {
                let _ = GetClientRect(parent, &mut rect);
            }
            let w = (rect.right - rect.left).max(1);
            let h = (rect.bottom - rect.top).max(1);

            let child = unsafe {
                CreateWindowExW(
                    WS_EX_NOPARENTNOTIFY,
                    CLASS_NAME_UTF16.as_ptr(),
                    ptr::null(),
                    WS_CHILD | WS_CLIPSIBLINGS | WS_CLIPCHILDREN,
                    0,
                    0,
                    w,
                    h,
                    parent,
                    ptr::null_mut(),
                    hinstance,
                    ptr::null(),
                )
            };
            if child.is_null() {
                return Err(PlayerEngineError::WindowError(
                    "CreateWindowExW failed for libmpv host HWND".to_owned(),
                ));
            }
            unsafe {
                let _ = SetWindowPos(child, HWND_BOTTOM, 0, 0, w, h, SWP_NOACTIVATE);
            }
            Ok(Self {
                parent_hwnd,
                child_hwnd: child as isize,
            })
        }

        pub fn wid(&self) -> i64 {
            self.child_hwnd as i64
        }

        pub fn resize_to_parent(&self) {
            let parent = self.parent_hwnd as HWND;
            let child = self.child_hwnd as HWND;
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            unsafe {
                if GetClientRect(parent, &mut rect) != 0 {
                    let w = (rect.right - rect.left).max(1);
                    let h = (rect.bottom - rect.top).max(1);
                    let _ = SetWindowPos(child, HWND_BOTTOM, 0, 0, w, h, SWP_NOACTIVATE);
                }
            }
        }

        pub fn show_and_fit_parent(&self) {
            self.resize_to_parent();
            unsafe {
                let _ = ShowWindow(self.child_hwnd as HWND, SW_SHOWNA);
            }
        }

        pub fn hide(&self) {
            unsafe {
                let _ = ShowWindow(self.child_hwnd as HWND, SW_HIDE);
            }
        }
    }

    impl Drop for VideoHostWindow {
        fn drop(&mut self) {
            if self.child_hwnd != 0 {
                unsafe {
                    let _ = DestroyWindow(self.child_hwnd as HWND);
                }
                self.child_hwnd = 0;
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
