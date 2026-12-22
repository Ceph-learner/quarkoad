//! Minimal self-contained `libmpv` v2 C FFI loaded dynamically at runtime via `libloading`.
//!
//! Avoids `bindgen`/`libclang` and keeps the LGPL-2.1+ dynamic linking boundary clean and
//! user-replaceable. Struct layouts and enum constants match `include/mpv/client.h` (API v2.x).
//! Design inspired by `abcdlsj/zoet` (MIT).

use std::ffi::{c_char, c_double, c_int, c_ulong, c_void, CStr, CString};
use std::path::Path;
use std::ptr;
use std::sync::Arc;

use libloading::Library;

use crate::error::PlayerEngineError;

/// Opaque `mpv_handle` pointer target.
#[repr(C)]
pub struct MpvHandle {
    _private: [u8; 0],
}

pub const MPV_FORMAT_NONE: c_int = 0;
pub const MPV_FORMAT_STRING: c_int = 1;
pub const MPV_FORMAT_FLAG: c_int = 3;
pub const MPV_FORMAT_INT64: c_int = 4;
pub const MPV_FORMAT_DOUBLE: c_int = 5;

pub const MPV_EVENT_NONE: c_int = 0;
pub const MPV_EVENT_SHUTDOWN: c_int = 1;
pub const MPV_EVENT_END_FILE: c_int = 7;
pub const MPV_EVENT_FILE_LOADED: c_int = 8;
pub const MPV_EVENT_PROPERTY_CHANGE: c_int = 22;

/// Matches `struct mpv_event` in `mpv/client.h` (24 bytes on 64-bit targets).
#[repr(C)]
pub struct MpvEvent {
    pub event_id: c_int,
    pub error: c_int,
    pub reply_userdata: u64,
    pub data: *mut c_void,
}

/// Matches `struct mpv_event_property` in `mpv/client.h` (24 bytes on 64-bit targets).
#[repr(C)]
pub struct MpvEventProperty {
    pub name: *const c_char,
    pub format: c_int,
    pub data: *mut c_void,
}

type FnClientApiVersion = unsafe extern "C" fn() -> c_ulong;
type FnCreate = unsafe extern "C" fn() -> *mut MpvHandle;
type FnInitialize = unsafe extern "C" fn(*mut MpvHandle) -> c_int;
type FnTerminateDestroy = unsafe extern "C" fn(*mut MpvHandle);
type FnSetOption = unsafe extern "C" fn(*mut MpvHandle, *const c_char, c_int, *mut c_void) -> c_int;
type FnSetOptionString =
    unsafe extern "C" fn(*mut MpvHandle, *const c_char, *const c_char) -> c_int;
type FnSetPropertyString =
    unsafe extern "C" fn(*mut MpvHandle, *const c_char, *const c_char) -> c_int;
type FnSetProperty =
    unsafe extern "C" fn(*mut MpvHandle, *const c_char, c_int, *mut c_void) -> c_int;
type FnGetProperty =
    unsafe extern "C" fn(*mut MpvHandle, *const c_char, c_int, *mut c_void) -> c_int;
type FnGetPropertyString = unsafe extern "C" fn(*mut MpvHandle, *const c_char) -> *mut c_char;
type FnCommand = unsafe extern "C" fn(*mut MpvHandle, *const *const c_char) -> c_int;
type FnObserveProperty = unsafe extern "C" fn(*mut MpvHandle, u64, *const c_char, c_int) -> c_int;
type FnWaitEvent = unsafe extern "C" fn(*mut MpvHandle, c_double) -> *mut MpvEvent;
type FnWakeup = unsafe extern "C" fn(*mut MpvHandle);
type FnFree = unsafe extern "C" fn(*mut c_void);
type FnErrorString = unsafe extern "C" fn(c_int) -> *const c_char;

/// Dynamically resolved `libmpv` v2 function table keeping the backing `Library` alive.
pub struct MpvApi {
    _lib: Arc<Library>,
    client_api_version: FnClientApiVersion,
    create: FnCreate,
    initialize: FnInitialize,
    terminate_destroy: FnTerminateDestroy,
    set_option: FnSetOption,
    set_option_string: FnSetOptionString,
    set_property_string: FnSetPropertyString,
    set_property: FnSetProperty,
    get_property: FnGetProperty,
    get_property_string: FnGetPropertyString,
    command: FnCommand,
    observe_property: FnObserveProperty,
    wait_event: FnWaitEvent,
    wakeup: FnWakeup,
    free: FnFree,
    error_string: FnErrorString,
}

impl MpvApi {
    /// Dynamically loads `libmpv-2.dll` (or compatible shared library) from `path`.
    pub fn load(path: &Path) -> Result<Arc<Self>, PlayerEngineError> {
        // SAFETY: The loaded library path is explicitly discovered or user-selected, and all
        // symbols are kept valid by retaining `_lib` for the lifetime of `MpvApi`.
        let lib = Arc::new(unsafe { Library::new(path)? });

        macro_rules! sym {
            ($name:literal, $ty:ty) => {{
                unsafe { *lib.get::<$ty>($name)? }
            }};
        }

        let api = Self {
            _lib: lib.clone(),
            client_api_version: sym!(b"mpv_client_api_version\0", FnClientApiVersion),
            create: sym!(b"mpv_create\0", FnCreate),
            initialize: sym!(b"mpv_initialize\0", FnInitialize),
            terminate_destroy: sym!(b"mpv_terminate_destroy\0", FnTerminateDestroy),
            set_option: sym!(b"mpv_set_option\0", FnSetOption),
            set_option_string: sym!(b"mpv_set_option_string\0", FnSetOptionString),
            set_property_string: sym!(b"mpv_set_property_string\0", FnSetPropertyString),
            set_property: sym!(b"mpv_set_property\0", FnSetProperty),
            get_property: sym!(b"mpv_get_property\0", FnGetProperty),
            get_property_string: sym!(b"mpv_get_property_string\0", FnGetPropertyString),
            command: sym!(b"mpv_command\0", FnCommand),
            observe_property: sym!(b"mpv_observe_property\0", FnObserveProperty),
            wait_event: sym!(b"mpv_wait_event\0", FnWaitEvent),
            wakeup: sym!(b"mpv_wakeup\0", FnWakeup),
            free: sym!(b"mpv_free\0", FnFree),
            error_string: sym!(b"mpv_error_string\0", FnErrorString),
        };

        Ok(Arc::new(api))
    }

    pub fn api_version_string(&self) -> String {
        let raw = unsafe { (self.client_api_version)() };
        format!("{}.{}", raw >> 16, raw & 0xFFFF)
    }

    fn err_msg(&self, code: c_int) -> String {
        let ptr = unsafe { (self.error_string)(code) };
        if ptr.is_null() {
            return "unknown libmpv error".to_owned();
        }
        unsafe { CStr::from_ptr(ptr).to_string_lossy().into_owned() }
    }
}

/// Safe RAII wrapper over a live `mpv_handle`.
///
/// Guarantees `mpv_terminate_destroy` runs before the backing `Arc<Library>` can unload.
pub struct MpvInstance {
    api: Arc<MpvApi>,
    handle: *mut MpvHandle,
}

// SAFETY: libmpv explicitly documents its client handle API as thread-safe for concurrent calls
// (with `mpv_wait_event` driven exclusively by a single dedicated event-loop thread).
unsafe impl Send for MpvInstance {}
unsafe impl Sync for MpvInstance {}

impl MpvInstance {
    pub fn create(api: Arc<MpvApi>) -> Result<Self, PlayerEngineError> {
        let handle = unsafe { (api.create)() };
        if handle.is_null() {
            return Err(PlayerEngineError::MpvError {
                op: "mpv_create",
                code: -1,
                message: "mpv_create returned null".to_owned(),
            });
        }
        Ok(Self { api, handle })
    }

    pub fn api_version(&self) -> String {
        self.api.api_version_string()
    }

    pub fn set_option_int64(&self, name: &str, value: i64) -> Result<(), PlayerEngineError> {
        let c_name = to_cstr(name)?;
        let mut v = value;
        let code = unsafe {
            (self.api.set_option)(
                self.handle,
                c_name.as_ptr(),
                MPV_FORMAT_INT64,
                (&mut v as *mut i64).cast(),
            )
        };
        self.check("mpv_set_option(int64)", code)
    }

    pub fn set_option_string(&self, name: &str, value: &str) -> Result<(), PlayerEngineError> {
        let c_name = to_cstr(name)?;
        let c_val = to_cstr(value)?;
        let code =
            unsafe { (self.api.set_option_string)(self.handle, c_name.as_ptr(), c_val.as_ptr()) };
        self.check("mpv_set_option_string", code)
    }

    pub fn initialize(&self) -> Result<(), PlayerEngineError> {
        let code = unsafe { (self.api.initialize)(self.handle) };
        self.check("mpv_initialize", code)
    }

    pub fn set_property_string(&self, name: &str, value: &str) -> Result<(), PlayerEngineError> {
        let c_name = to_cstr(name)?;
        let c_val = to_cstr(value)?;
        let code =
            unsafe { (self.api.set_property_string)(self.handle, c_name.as_ptr(), c_val.as_ptr()) };
        self.check("mpv_set_property_string", code)
    }

    pub fn set_property_double(&self, name: &str, value: f64) -> Result<(), PlayerEngineError> {
        let c_name = to_cstr(name)?;
        let mut v: c_double = value;
        let code = unsafe {
            (self.api.set_property)(
                self.handle,
                c_name.as_ptr(),
                MPV_FORMAT_DOUBLE,
                (&mut v as *mut c_double).cast(),
            )
        };
        self.check("mpv_set_property(double)", code)
    }

    pub fn set_property_flag(&self, name: &str, value: bool) -> Result<(), PlayerEngineError> {
        let c_name = to_cstr(name)?;
        let mut v: c_int = i32::from(value);
        let code = unsafe {
            (self.api.set_property)(
                self.handle,
                c_name.as_ptr(),
                MPV_FORMAT_FLAG,
                (&mut v as *mut c_int).cast(),
            )
        };
        self.check("mpv_set_property(flag)", code)
    }

    pub fn set_property_int64(&self, name: &str, value: i64) -> Result<(), PlayerEngineError> {
        let c_name = to_cstr(name)?;
        let mut v = value;
        let code = unsafe {
            (self.api.set_property)(
                self.handle,
                c_name.as_ptr(),
                MPV_FORMAT_INT64,
                (&mut v as *mut i64).cast(),
            )
        };
        self.check("mpv_set_property(int64)", code)
    }

    pub fn get_property_double(&self, name: &str) -> Option<f64> {
        let c_name = to_cstr(name).ok()?;
        let mut out: c_double = 0.0;
        let code = unsafe {
            (self.api.get_property)(
                self.handle,
                c_name.as_ptr(),
                MPV_FORMAT_DOUBLE,
                (&mut out as *mut c_double).cast(),
            )
        };
        (code >= 0).then_some(out)
    }

    pub fn get_property_flag(&self, name: &str) -> Option<bool> {
        let c_name = to_cstr(name).ok()?;
        let mut out: c_int = 0;
        let code = unsafe {
            (self.api.get_property)(
                self.handle,
                c_name.as_ptr(),
                MPV_FORMAT_FLAG,
                (&mut out as *mut c_int).cast(),
            )
        };
        (code >= 0).then_some(out != 0)
    }

    pub fn get_property_string(&self, name: &str) -> Option<String> {
        let c_name = to_cstr(name).ok()?;
        let ptr = unsafe { (self.api.get_property_string)(self.handle, c_name.as_ptr()) };
        if ptr.is_null() {
            return None;
        }
        let s = unsafe { CStr::from_ptr(ptr).to_string_lossy().into_owned() };
        unsafe { (self.api.free)(ptr.cast()) };
        Some(s)
    }

    pub fn command(&self, args: &[&str]) -> Result<(), PlayerEngineError> {
        let mut c_args: Vec<CString> = Vec::with_capacity(args.len());
        for a in args {
            c_args.push(to_cstr(a)?);
        }
        let mut ptrs: Vec<*const c_char> = c_args.iter().map(|s| s.as_ptr()).collect();
        ptrs.push(ptr::null());
        let code = unsafe { (self.api.command)(self.handle, ptrs.as_ptr()) };
        self.check("mpv_command", code)
    }

    pub fn observe_property(&self, name: &str, format: c_int) -> Result<(), PlayerEngineError> {
        let c_name = to_cstr(name)?;
        let code = unsafe { (self.api.observe_property)(self.handle, 0, c_name.as_ptr(), format) };
        self.check("mpv_observe_property", code)
    }

    /// Waits for the next libmpv event; must be called from a single dedicated thread.
    pub fn wait_event(&self, timeout_secs: f64) -> Option<&MpvEvent> {
        let ptr = unsafe { (self.api.wait_event)(self.handle, timeout_secs) };
        if ptr.is_null() {
            None
        } else {
            Some(unsafe { &*ptr })
        }
    }

    pub fn wakeup(&self) {
        unsafe { (self.api.wakeup)(self.handle) };
    }

    fn check(&self, op: &'static str, code: c_int) -> Result<(), PlayerEngineError> {
        if code < 0 {
            Err(PlayerEngineError::MpvError {
                op,
                code,
                message: self.api.err_msg(code),
            })
        } else {
            Ok(())
        }
    }
}

impl Drop for MpvInstance {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe { (self.api.terminate_destroy)(self.handle) };
            self.handle = ptr::null_mut();
        }
    }
}

fn to_cstr(s: &str) -> Result<CString, PlayerEngineError> {
    CString::new(s).map_err(|_| PlayerEngineError::InvalidString)
}
