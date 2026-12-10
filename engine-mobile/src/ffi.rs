//! C ABI implementing include/fsmobile.h — singleton in-process service.
//!
//! `fsm_start` spawns the wire/worker threads; `fsm_send` feeds the in-memory
//! duplex; frames flow out through the host callback (serialized by a write
//! lock, matching desktop_rpc.py's `write_lock`). `fsm_stop` mirrors desktop
//! EOF semantics: cancel everything in flight, wait for workers, return.

use crate::service::{self, FrameSink};
use std::ffi::{c_char, c_void, CStr, CString};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::{Arc, Condvar, Mutex, OnceLock};

/// Frame callback type from fsmobile.h.
type FrameCallback = extern "C" fn(frame: *const c_char, userdata: *mut c_void);

enum LifecycleState {
    Stopped,
    Running(service::Started),
    Stopping,
}

static INSTANCE: OnceLock<(Mutex<LifecycleState>, Condvar)> = OnceLock::new();

fn instance_state() -> &'static (Mutex<LifecycleState>, Condvar) {
    INSTANCE.get_or_init(|| (Mutex::new(LifecycleState::Stopped), Condvar::new()))
}

/// Borrow the running instance for the duration of the guard.
fn with_instance<T>(field_error: &str, read: impl FnOnce(&service::Started) -> T) -> Result<T, ()> {
    let (lock, _) = instance_state();
    let guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    match *guard {
        LifecycleState::Running(ref started) => Ok(read(started)),
        LifecycleState::Stopped | LifecycleState::Stopping => {
            drop(guard);
            set_last_error(field_error);
            Err(())
        }
    }
}

thread_local! {
    static LAST_ERROR: std::cell::RefCell<Option<CString>> =
        const { std::cell::RefCell::new(None) };
}

fn set_last_error(message: &str) {
    let sanitized = message.replace('\0', " ");
    let stored =
        CString::new(sanitized).unwrap_or_else(|_| CString::new("engine-mobile error").unwrap());
    LAST_ERROR.with(|slot| *slot.borrow_mut() = Some(stored));
}

fn clear_last_error() {
    LAST_ERROR.with(|slot| *slot.borrow_mut() = None);
}

fn catch_ffi_status(f: impl FnOnce() -> i32) -> i32 {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(status) => status,
        Err(_) => {
            set_last_error("engine-mobile panicked across FFI boundary");
            -1
        }
    }
}

/// `*mut c_void` is not Send; the callback may fire on worker threads, so the
/// context pointer needs a Send wrapper (calls themselves are serialized).
#[derive(Clone, Copy)]
struct Userdata(*mut c_void);
unsafe impl Send for Userdata {}
unsafe impl Sync for Userdata {}

/// Host callback state kept behind an opaque struct so the wire sink closure
/// captures the whole (Send+Sync) state instead of the raw pointer field.
struct CallbackSink {
    callback: FrameCallback,
    userdata: Userdata,
    /// desktop_rpc.py `write_lock` — at most one frame in flight at a time.
    write_lock: Mutex<()>,
}

impl CallbackSink {
    fn deliver(&self, frame: &str) {
        let Ok(c_frame) = CString::new(frame) else {
            return;
        };
        let _permit = self
            .write_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        (self.callback)(c_frame.as_ptr(), self.userdata.0);
    }
}

fn read_string(pointer: *const c_char, field: &str) -> Result<String, String> {
    if pointer.is_null() {
        return Ok(String::new());
    }
    let bytes = unsafe { CStr::from_ptr(pointer) }.to_bytes();
    std::str::from_utf8(bytes)
        .map(|s| s.trim().to_string())
        .map_err(|_| format!("{field} must be UTF-8"))
}

/// `int fsm_start(...)` — see include/fsmobile.h.
#[no_mangle]
pub extern "C" fn fsm_start(
    workspace_root: *const c_char,
    definitions_path: *const c_char,
    cache_root: *const c_char,
    callback: Option<FrameCallback>,
    userdata: *mut std::ffi::c_void,
) -> i32 {
    catch_ffi_status(|| {
        clear_last_error();
        let fail = |message: &str| -> i32 {
            set_last_error(message);
            -1
        };
        let Some(callback) = callback else {
            return fail("fsm_start requires a frame callback");
        };
        let (lock, condvar) = instance_state();
        let mut guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        while matches!(*guard, LifecycleState::Stopping) {
            guard = condvar
                .wait(guard)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        if matches!(*guard, LifecycleState::Running(_)) {
            drop(guard);
            return fail("engine-mobile service is already running (call fsm_stop first)");
        }
        let workspace = match read_string(workspace_root, "workspace_root") {
            Ok(value) => value,
            Err(message) => {
                drop(guard);
                return fail(&message);
            }
        };
        if workspace.is_empty() {
            drop(guard);
            return fail("workspace_root must not be empty");
        }
        let definitions = match read_string(definitions_path, "definitions_path") {
            Ok(value) => value,
            Err(message) => {
                drop(guard);
                return fail(&message);
            }
        };
        let cache = match read_string(cache_root, "cache_root") {
            Ok(value) => value,
            Err(message) => {
                drop(guard);
                return fail(&message);
            }
        };
        if !definitions.is_empty() {
            // MM0 坑 10：单数变量名，且必须先于引擎初始化（此处锁内且工作线程尚未启动）。
            std::env::set_var("ECCODES_DEFINITION_PATH", &definitions);
        } else {
            std::env::remove_var("ECCODES_DEFINITION_PATH");
        }
        const CACHE_ENV_DIRS: &[(&str, &str)] = &[
            ("FIRESKY_GFS_CACHE_DIR", "gfs"),
            ("FIRESKY_ECMWF_CACHE_DIR", "ecmwf"),
            ("FIRESKY_CAMS_CACHE_DIR", "cams"),
            ("FIRESKY_SATELLITE_CACHE_DIR", "himawari-hsd"),
            ("FIRESKY_SRTM_CACHE_DIR", "srtm"),
            ("FIRESKY_PROFILES_DIR", "profiles"),
            ("FIRESKY_MAP_CACHE_DIR", "map-frames"),
            ("FIRESKY_POINT_CACHE_DIR", "point-forecasts"),
            ("FIRESKY_REGIONAL_CACHE_DIR", "regional-forecasts"),
        ];
        std::env::remove_var("FIRESKY_HSD_CACHE_DIR");
        if !cache.is_empty() {
            // 将全部可重建大体积缓存目录统一导向宿主系统缓存目录（iOS Caches / Android cacheDir），
            // 避免污染 Documents / filesDir 备份；NULL/空则清理旧值以恢复引擎默认工作区布局。
            let root = PathBuf::from(&cache);
            for (env_key, subdir) in CACHE_ENV_DIRS {
                std::env::set_var(env_key, root.join(subdir));
            }
        } else {
            for (env_key, _) in CACHE_ENV_DIRS {
                std::env::remove_var(env_key);
            }
        }
        let sink: FrameSink = {
            let state = Arc::new(CallbackSink {
                callback,
                userdata: Userdata(userdata),
                write_lock: Mutex::new(()),
            });
            Arc::new(move |frame: &str| state.deliver(frame))
        };
        let started = match service::start(Path::new(&workspace), sink) {
            Ok(started) => started,
            Err(message) => {
                drop(guard);
                return fail(&message);
            }
        };
        *guard = LifecycleState::Running(started);
        0
    })
}

/// `int fsm_send(const char *line)` — see include/fsmobile.h.
#[no_mangle]
pub extern "C" fn fsm_send(line: *const c_char) -> i32 {
    catch_ffi_status(|| {
        clear_last_error();
        let fail = |message: &str| -> i32 {
            set_last_error(message);
            -1
        };
        let Some(line) = (unsafe { line.as_ref() }) else {
            return fail("fsm_send requires a frame");
        };
        let bytes = unsafe { CStr::from_ptr(line) }.to_bytes();
        let Ok(text) = std::str::from_utf8(bytes) else {
            return fail("fsm_send frame must be UTF-8");
        };
        // 容忍契约中的结尾换行（含 CRLF）；内嵌换行视为违反单行契约。
        let text = text.strip_suffix('\n').unwrap_or(text);
        let text = text.strip_suffix('\r').unwrap_or(text);
        if text.contains('\n') || text.contains('\r') {
            return fail("fsm_send requires a single-line frame");
        }
        let mut frame = text.as_bytes().to_vec();
        frame.push(b'\n');
        let outcome = with_instance("engine-mobile service is not running", |started| {
            started.send(&frame)
        });
        match outcome {
            Ok(Ok(())) => 0,
            Ok(Err(error)) => fail(&format!("engine-mobile input closed: {error}")),
            Err(()) => -1,
        }
    })
}

/// `int fsm_cancel(const char *request_id)` — see include/fsmobile.h.
#[no_mangle]
pub extern "C" fn fsm_cancel(request_id: *const c_char) -> i32 {
    catch_ffi_status(|| {
        clear_last_error();
        let fail = |message: &str| -> i32 {
            set_last_error(message);
            -1
        };
        let Some(request_id) = (unsafe { request_id.as_ref() }) else {
            return fail("fsm_cancel requires a request id");
        };
        let bytes = unsafe { CStr::from_ptr(request_id) }.to_bytes();
        let Ok(request_id) = std::str::from_utf8(bytes) else {
            return fail("fsm_cancel request_id must be UTF-8");
        };
        if request_id.trim().is_empty()
            || request_id.len() > 128
            || request_id.chars().any(char::is_control)
        {
            return fail(
                "fsm_cancel request_id must be 1..=128 non-whitespace bytes without control characters",
            );
        }
        match with_instance("engine-mobile service is not running", |started| {
            started.cancel(request_id)
        }) {
            Ok(status) => status,
            Err(()) => -1,
        }
    })
}

/// `int fsm_stop(void)` — see include/fsmobile.h.
#[no_mangle]
pub extern "C" fn fsm_stop() -> i32 {
    catch_ffi_status(|| {
        clear_last_error();
        let (lock, condvar) = instance_state();
        let mut started = {
            let mut guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            loop {
                match &*guard {
                    LifecycleState::Stopping => {
                        guard = condvar
                            .wait(guard)
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                    }
                    LifecycleState::Stopped => return 0,
                    LifecycleState::Running(_) => {
                        let prev = std::mem::replace(&mut *guard, LifecycleState::Stopping);
                        match prev {
                            LifecycleState::Running(started) => break started,
                            _ => unreachable!(),
                        }
                    }
                }
            }
        };
        struct ResetStopping<'a>(&'a Mutex<LifecycleState>, &'a Condvar);
        impl Drop for ResetStopping<'_> {
            fn drop(&mut self) {
                let mut guard = self
                    .0
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                *guard = LifecycleState::Stopped;
                drop(guard);
                self.1.notify_all();
            }
        }
        let _reset = ResetStopping(lock, condvar);
        started.stop();
        0
    })
}

/// `const char *fsm_last_error(void)` — see include/fsmobile.h.
#[no_mangle]
pub extern "C" fn fsm_last_error() -> *const c_char {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        LAST_ERROR.with(|slot| {
            slot.borrow()
                .as_ref()
                .map(|text| text.as_ptr())
                .unwrap_or(ptr::null())
        })
    }))
    .unwrap_or(ptr::null())
}
