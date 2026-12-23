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
pub const MPV_FORMAT_NODE_MAP: c_int = 8;
pub const MPV_FORMAT_BYTE_ARRAY: c_int = 9;

/// Matches `struct mpv_byte_array` in `mpv/client.h`.
#[repr(C)]
pub struct MpvByteArray {
    pub data: *mut c_void,
    pub size: usize,
}

/// Matches `struct mpv_node_list` in `mpv/client.h`.
#[repr(C)]
pub struct MpvNodeList {
    pub num: c_int,
    pub values: *mut MpvNode,
    pub keys: *mut *mut c_char,
}

/// Matches union `u` inside `struct mpv_node` in `mpv/client.h`.
#[repr(C)]
pub union MpvNodeValue {
    pub string: *mut c_char,
    pub flag: c_int,
    pub int64: i64,
    pub double_: c_double,
    pub list: *mut MpvNodeList,
    pub ba: *mut MpvByteArray,
}

/// Matches `struct mpv_node` in `mpv/client.h`.
#[repr(C)]
pub struct MpvNode {
    pub u: MpvNodeValue,
    pub format: c_int,
}

/// Raw video frame copied safely out of `screenshot-raw` before freeing `mpv_node`.
#[derive(Debug, Clone)]
pub struct RawVideoFrame {
    pub width: u32,
    pub height: u32,
    pub stride: i64,
    pub format: String,
    pub bytes: Vec<u8>,
}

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
type FnCommandRet =
    unsafe extern "C" fn(*mut MpvHandle, *const *const c_char, *mut MpvNode) -> c_int;
type FnFreeNodeContents = unsafe extern "C" fn(*mut MpvNode);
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
    command_ret: FnCommandRet,
    free_node_contents: FnFreeNodeContents,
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
            command_ret: sym!(b"mpv_command_ret\0", FnCommandRet),
            free_node_contents: sym!(b"mpv_free_node_contents\0", FnFreeNodeContents),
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

    /// Captures the current video frame via `screenshot-raw video` and copies bytes into Rust memory.
    pub fn capture_raw_frame(&self) -> Option<RawVideoFrame> {
        let args = [to_cstr("screenshot-raw").ok()?, to_cstr("video").ok()?];
        let ptrs = [args[0].as_ptr(), args[1].as_ptr(), ptr::null()];
        let mut node = MpvNode {
            u: MpvNodeValue { int64: 0 },
            format: MPV_FORMAT_NONE,
        };
        let code = unsafe { (self.api.command_ret)(self.handle, ptrs.as_ptr(), &mut node) };
        if code < 0 {
            return None;
        }
        struct NodeGuard<'a> {
            free: FnFreeNodeContents,
            node: &'a mut MpvNode,
        }
        impl Drop for NodeGuard<'_> {
            fn drop(&mut self) {
                unsafe { (self.free)(self.node) };
            }
        }
        let guard = NodeGuard {
            free: self.api.free_node_contents,
            node: &mut node,
        };

        if guard.node.format != MPV_FORMAT_NODE_MAP {
            return None;
        }
        let list_ptr = unsafe { guard.node.u.list };
        if list_ptr.is_null() {
            return None;
        }
        let list = unsafe { &*list_ptr };
        if list.num <= 0 || list.values.is_null() || list.keys.is_null() {
            return None;
        }

        let mut width: Option<u32> = None;
        let mut height: Option<u32> = None;
        let mut stride: Option<i64> = None;
        let mut format: Option<String> = None;
        let mut bytes: Option<Vec<u8>> = None;

        for idx in 0..(list.num as usize) {
            let key_ptr = unsafe { *list.keys.add(idx) };
            if key_ptr.is_null() {
                continue;
            }
            let key = unsafe { CStr::from_ptr(key_ptr).to_string_lossy() };
            let val = unsafe { &*list.values.add(idx) };
            match key.as_ref() {
                "w" if val.format == MPV_FORMAT_INT64 => {
                    let v = unsafe { val.u.int64 };
                    if v > 0 {
                        width = u32::try_from(v).ok();
                    }
                }
                "h" if val.format == MPV_FORMAT_INT64 => {
                    let v = unsafe { val.u.int64 };
                    if v > 0 {
                        height = u32::try_from(v).ok();
                    }
                }
                "stride" if val.format == MPV_FORMAT_INT64 => {
                    stride = Some(unsafe { val.u.int64 });
                }
                "format" if val.format == MPV_FORMAT_STRING => {
                    let s_ptr = unsafe { val.u.string };
                    if !s_ptr.is_null() {
                        format =
                            Some(unsafe { CStr::from_ptr(s_ptr).to_string_lossy().into_owned() });
                    }
                }
                "data" if val.format == MPV_FORMAT_BYTE_ARRAY => {
                    let ba_ptr = unsafe { val.u.ba };
                    if !ba_ptr.is_null() {
                        let ba = unsafe { &*ba_ptr };
                        if !ba.data.is_null() && ba.size > 0 && ba.size <= 64 * 1024 * 1024 {
                            let slice = unsafe {
                                std::slice::from_raw_parts(ba.data as *const u8, ba.size)
                            };
                            bytes = Some(slice.to_vec());
                        }
                    }
                }
                _ => {}
            }
        }

        Some(RawVideoFrame {
            width: width?,
            height: height?,
            stride: stride?,
            format: format?,
            bytes: bytes?,
        })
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
