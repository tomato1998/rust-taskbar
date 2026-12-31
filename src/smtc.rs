//! Zero-dependency Windows Runtime (WinRT) SMTC reader via built-in `combase.dll`.
//! Queries `Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager`
//! without pulling in the large `windows` crate.
//!
//! IMPORTANT: Always closes `IAsyncOperation` via `IAsyncInfo::Close` and caches the
//! `SessionManager` per thread, and avoids repeatedly calling `TryGetMediaPropertiesAsync`
//! on NetEase Cloud Music (`cloudmusic.exe`) so background track auto-advance is never
//! interfered with.

use crate::win_util::to_wide;
use std::cell::Cell;
use std::ffi::c_void;
use std::ptr;
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

type Hresult = i32;
type Hstring = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

const IID_SMTC_MANAGER_STATICS: Guid = Guid {
    data1: 0x2050_c4ee,
    data2: 0x11a0,
    data3: 0x57de,
    data4: [0xae, 0xd7, 0xc9, 0x7c, 0x70, 0x33, 0x82, 0x45],
};

const IID_IASYNC_INFO: Guid = Guid {
    data1: 0x0000_0036,
    data2: 0x0000,
    data3: 0x0000,
    data4: [0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
};

type RoInitializeFn = unsafe extern "system" fn(i32) -> Hresult;
type RoGetActivationFactoryFn =
    unsafe extern "system" fn(Hstring, *const Guid, *mut *mut c_void) -> Hresult;
type WindowsCreateStringFn =
    unsafe extern "system" fn(*const u16, u32, *mut Hstring) -> Hresult;
type WindowsDeleteStringFn = unsafe extern "system" fn(Hstring) -> Hresult;
type WindowsGetStringRawBufferFn =
    unsafe extern "system" fn(Hstring, *mut u32) -> *const u16;

struct CombaseApi {
    ro_init: RoInitializeFn,
    ro_get_factory: RoGetActivationFactoryFn,
    win_create_str: WindowsCreateStringFn,
    win_delete_str: WindowsDeleteStringFn,
    win_get_raw_buf: WindowsGetStringRawBufferFn,
}

unsafe impl Send for CombaseApi {}
unsafe impl Sync for CombaseApi {}

static COMBASE: OnceLock<Option<CombaseApi>> = OnceLock::new();

thread_local! {
    static CACHED_MGR: Cell<*mut c_void> = const { Cell::new(ptr::null_mut()) };
}

fn combase() -> Option<&'static CombaseApi> {
    COMBASE
        .get_or_init(|| unsafe {
            let dll = to_wide("combase.dll");
            let h = LoadLibraryW(dll.as_ptr());
            if h.is_null() {
                return None;
            }
            macro_rules! sym {
                ($name:expr, $ty:ty) => {{
                    let p = GetProcAddress(h, $name.as_ptr() as *const u8)?;
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, $ty>(p)
                }};
            }
            Some(CombaseApi {
                ro_init: sym!(c"RoInitialize", RoInitializeFn),
                ro_get_factory: sym!(c"RoGetActivationFactory", RoGetActivationFactoryFn),
                win_create_str: sym!(c"WindowsCreateString", WindowsCreateStringFn),
                win_delete_str: sym!(c"WindowsDeleteString", WindowsDeleteStringFn),
                win_get_raw_buf: sym!(c"WindowsGetStringRawBuffer", WindowsGetStringRawBufferFn),
            })
        })
        .as_ref()
}

#[derive(Debug, Clone)]
pub struct SmtcSessionSnapshot {
    pub app_id: String,
    pub title: String,
    pub artist: String,
    pub is_playing: bool,
    pub position_ms: i64,
}

/// Releases the cached per-thread SessionManager (call on thread exit).
pub fn release_thread_cache() {
    CACHED_MGR.with(|cell| {
        let p = cell.replace(ptr::null_mut());
        if !p.is_null() {
            unsafe {
                com_release(p);
            }
        }
    });
}

unsafe fn get_or_create_manager(api: &CombaseApi) -> *mut c_void {
    let existing = CACHED_MGR.with(|c| c.get());
    if !existing.is_null() {
        return existing;
    }

    let class_name = "Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager";
    let hclass = match create_hstring(api, class_name) {
        Some(h) => h,
        None => return ptr::null_mut(),
    };

    let mut factory: *mut c_void = ptr::null_mut();
    let hr = (api.ro_get_factory)(hclass, &IID_SMTC_MANAGER_STATICS, &mut factory);
    (api.win_delete_str)(hclass);
    if hr < 0 || factory.is_null() {
        return ptr::null_mut();
    }

    // IGlobalSystemMediaTransportControlsSessionManagerStatics::RequestAsync (slot 6)
    let mut op: *mut c_void = ptr::null_mut();
    let req_fn: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hresult =
        vtable_fn(factory, 6);
    let hr_req = req_fn(factory, &mut op);
    com_release(factory);
    if hr_req < 0 || op.is_null() {
        return ptr::null_mut();
    }

    let mgr = match await_async_operation(op, Duration::from_millis(800)) {
        Some(m) => m,
        None => {
            com_release(op);
            return ptr::null_mut();
        }
    };
    com_release(op);
    CACHED_MGR.with(|c| c.set(mgr));
    mgr
}

/// Polls active SMTC sessions.
/// When `fetch_netease_media_props` is `false`, NetEase (`cloudmusic`) sessions ONLY read
/// broker-cached `app_id`, `GetPlaybackInfo` and `GetTimelineProperties` — sending ZERO
/// cross-process `TryGetMediaPropertiesAsync` RPC calls into `cloudmusic.exe`.
pub fn poll_smtc_sessions(fetch_netease_media_props: bool) -> Vec<SmtcSessionSnapshot> {
    let Some(api) = combase() else {
        return Vec::new();
    };
    unsafe {
        let _ = (api.ro_init)(1);

        let mgr = get_or_create_manager(api);
        if mgr.is_null() {
            return Vec::new();
        }

        // IGlobalSystemMediaTransportControlsSessionManager::GetSessions (slot 7)
        let mut sessions_vec: *mut c_void = ptr::null_mut();
        let get_sessions_fn: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hresult =
            vtable_fn(mgr, 7);
        let hr_sess = get_sessions_fn(mgr, &mut sessions_vec);
        if hr_sess < 0 || sessions_vec.is_null() {
            // Broker might have restarted; invalidate cached manager for next poll
            release_thread_cache();
            return Vec::new();
        }

        // IVectorView::get_Size (slot 7), GetAt (slot 6)
        let mut count = 0u32;
        let get_size_fn: unsafe extern "system" fn(*mut c_void, *mut u32) -> Hresult =
            vtable_fn(sessions_vec, 7);
        if get_size_fn(sessions_vec, &mut count) < 0 {
            com_release(sessions_vec);
            return Vec::new();
        }

        let get_at_fn: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> Hresult =
            vtable_fn(sessions_vec, 6);

        let mut out = Vec::new();
        for i in 0..count.min(16) {
            let mut sess: *mut c_void = ptr::null_mut();
            if get_at_fn(sessions_vec, i, &mut sess) >= 0 && !sess.is_null() {
                if let Some(snap) = read_session(api, sess, fetch_netease_media_props) {
                    out.push(snap);
                }
                com_release(sess);
            }
        }

        com_release(sessions_vec);
        out
    }
}

unsafe fn read_session(
    api: &CombaseApi,
    sess: *mut c_void,
    fetch_netease_media_props: bool,
) -> Option<SmtcSessionSnapshot> {
    // [6] get_SourceAppUserModelId (broker-cached)
    let mut app_hstr: Hstring = ptr::null_mut();
    let get_app_fn: unsafe extern "system" fn(*mut c_void, *mut Hstring) -> Hresult =
        vtable_fn(sess, 6);
    let app_id = if get_app_fn(sess, &mut app_hstr) >= 0 {
        let s = hstring_to_string(api, app_hstr);
        if !app_hstr.is_null() {
            (api.win_delete_str)(app_hstr);
        }
        s
    } else {
        String::new()
    };

    // [9] GetPlaybackInfo -> [7] get_PlaybackStatus (4 = Playing, broker-cached)
    let mut is_playing = false;
    let mut pb_info: *mut c_void = ptr::null_mut();
    let get_pb_fn: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hresult =
        vtable_fn(sess, 9);
    if get_pb_fn(sess, &mut pb_info) >= 0 && !pb_info.is_null() {
        let mut status = 0i32;
        let get_status_fn: unsafe extern "system" fn(*mut c_void, *mut i32) -> Hresult =
            vtable_fn(pb_info, 7);
        if get_status_fn(pb_info, &mut status) >= 0 {
            is_playing = status == 4;
        }
        com_release(pb_info);
    }

    // [8] GetTimelineProperties -> [10] get_Position (i64, 100ns), [11] get_LastUpdatedTime (FILETIME 100ns)
    let mut pos_ms = 0i64;
    let mut tl: *mut c_void = ptr::null_mut();
    let get_tl_fn: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hresult =
        vtable_fn(sess, 8);
    if get_tl_fn(sess, &mut tl) >= 0 && !tl.is_null() {
        let mut pos_100ns = 0i64;
        let get_pos_fn: unsafe extern "system" fn(*mut c_void, *mut i64) -> Hresult =
            vtable_fn(tl, 10);
        if get_pos_fn(tl, &mut pos_100ns) >= 0 && pos_100ns > 0 {
            let base_ms = pos_100ns / 10_000;
            let mut extra_ms = 0i64;
            if is_playing {
                let mut last_upd_100ns = 0i64;
                let get_upd_fn: unsafe extern "system" fn(*mut c_void, *mut i64) -> Hresult =
                    vtable_fn(tl, 11);
                if get_upd_fn(tl, &mut last_upd_100ns) >= 0 && last_upd_100ns > 0 {
                    let now_ft = current_filetime_100ns();
                    if now_ft > last_upd_100ns {
                        extra_ms = ((now_ft - last_upd_100ns) / 10_000).clamp(0, 15_000);
                    }
                }
            }
            pos_ms = (base_ms + extra_ms).max(0);
        }
        com_release(tl);
    }

    let low_app = app_id.to_ascii_lowercase();
    let is_netease = low_app.contains("cloudmusic") || low_app.contains("netease");

    // Skip cross-process TryGetMediaPropertiesAsync for NetEase when passive title is available,
    // or for paused non-NetEase sessions!
    if (is_netease && !fetch_netease_media_props) || (!is_netease && !is_playing) {
        return Some(SmtcSessionSnapshot {
            app_id,
            title: String::new(),
            artist: String::new(),
            is_playing,
            position_ms: pos_ms,
        });
    }

    // [7] TryGetMediaPropertiesAsync -> [6] get_Title, [9] get_Artist
    let mut mp_op: *mut c_void = ptr::null_mut();
    let get_mp_fn: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hresult =
        vtable_fn(sess, 7);
    if get_mp_fn(sess, &mut mp_op) < 0 || mp_op.is_null() {
        return Some(SmtcSessionSnapshot {
            app_id,
            title: String::new(),
            artist: String::new(),
            is_playing,
            position_ms: pos_ms,
        });
    }
    let mp = match await_async_operation(mp_op, Duration::from_millis(600)) {
        Some(m) => m,
        None => {
            com_release(mp_op);
            return Some(SmtcSessionSnapshot {
                app_id,
                title: String::new(),
                artist: String::new(),
                is_playing,
                position_ms: pos_ms,
            });
        }
    };
    com_release(mp_op);

    let mut title_h: Hstring = ptr::null_mut();
    let get_title_fn: unsafe extern "system" fn(*mut c_void, *mut Hstring) -> Hresult =
        vtable_fn(mp, 6);
    let title = if get_title_fn(mp, &mut title_h) >= 0 {
        let s = hstring_to_string(api, title_h);
        if !title_h.is_null() {
            (api.win_delete_str)(title_h);
        }
        s
    } else {
        String::new()
    };

    let mut artist_h: Hstring = ptr::null_mut();
    let get_artist_fn: unsafe extern "system" fn(*mut c_void, *mut Hstring) -> Hresult =
        vtable_fn(mp, 9);
    let artist = if get_artist_fn(mp, &mut artist_h) >= 0 {
        let s = hstring_to_string(api, artist_h);
        if !artist_h.is_null() {
            (api.win_delete_str)(artist_h);
        }
        s
    } else {
        String::new()
    };

    com_release(mp);

    Some(SmtcSessionSnapshot {
        app_id,
        title: title.trim().to_string(),
        artist: artist.trim().to_string(),
        is_playing,
        position_ms: pos_ms,
    })
}

unsafe fn await_async_operation(op: *mut c_void, timeout: Duration) -> Option<*mut c_void> {
    // QueryInterface for IAsyncInfo:
    //   slot 6: get_Id
    //   slot 7: get_Status
    //   slot 8: get_ErrorCode
    //   slot 9: Cancel
    //   slot 10: Close
    let mut async_info: *mut c_void = ptr::null_mut();
    let qi_fn: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> Hresult =
        vtable_fn(op, 0);
    if qi_fn(op, &IID_IASYNC_INFO, &mut async_info) < 0 || async_info.is_null() {
        return None;
    }

    let get_status_fn: unsafe extern "system" fn(*mut c_void, *mut i32) -> Hresult =
        vtable_fn(async_info, 7);
    let cancel_fn: unsafe extern "system" fn(*mut c_void) -> Hresult = vtable_fn(async_info, 9);
    let close_fn: unsafe extern "system" fn(*mut c_void) -> Hresult = vtable_fn(async_info, 10);

    let start = Instant::now();
    let mut completed = false;
    while start.elapsed() < timeout {
        let mut status = 0i32;
        if get_status_fn(async_info, &mut status) < 0 {
            break;
        }
        if status == 1 {
            // AsyncStatus::Completed
            completed = true;
            break;
        }
        if status >= 2 {
            // Canceled or Error
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }

    let out = if completed {
        // IAsyncOperation<T>::GetResults (slot 8)
        let mut result: *mut c_void = ptr::null_mut();
        let get_res_fn: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hresult =
            vtable_fn(op, 8);
        if get_res_fn(op, &mut result) >= 0 && !result.is_null() {
            Some(result)
        } else {
            None
        }
    } else {
        let _ = cancel_fn(async_info);
        None
    };

    // Always Close() the IAsyncInfo so cross-process WinRT proxies are released promptly!
    let _ = close_fn(async_info);
    com_release(async_info);
    out
}

fn current_filetime_100ns() -> i64 {
    // Unix epoch (1970-01-01) is 11644473600 seconds after Windows FILETIME epoch (1601-01-01).
    const EPOCH_DIFF_100NS: i64 = 116_444_736_000_000_000;
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| (d.as_nanos() / 100) as i64 + EPOCH_DIFF_100NS)
        .unwrap_or(0)
}

unsafe fn create_hstring(api: &CombaseApi, s: &str) -> Option<Hstring> {
    let wide: Vec<u16> = s.encode_utf16().collect();
    let mut hs: Hstring = ptr::null_mut();
    let hr = (api.win_create_str)(wide.as_ptr(), wide.len() as u32, &mut hs);
    if hr >= 0 && !hs.is_null() {
        Some(hs)
    } else {
        None
    }
}

unsafe fn hstring_to_string(api: &CombaseApi, hs: Hstring) -> String {
    if hs.is_null() {
        return String::new();
    }
    let mut len = 0u32;
    let raw = (api.win_get_raw_buf)(hs, &mut len);
    if raw.is_null() || len == 0 {
        return String::new();
    }
    let slice = std::slice::from_raw_parts(raw, len as usize);
    String::from_utf16_lossy(slice)
}

unsafe fn com_release(obj: *mut c_void) {
    if obj.is_null() {
        return;
    }
    let release_fn: unsafe extern "system" fn(*mut c_void) -> u32 = vtable_fn(obj, 2);
    release_fn(obj);
}

#[inline]
unsafe fn vtable_fn<F: Copy>(obj: *mut c_void, slot: usize) -> F {
    let vtable = *(obj as *const *const *const c_void);
    let fn_ptr = *vtable.add(slot);
    std::mem::transmute_copy(&fn_ptr)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combase_smtc_poll_does_not_crash() {
        let sessions = poll_smtc_sessions(false);
        for s in sessions {
            assert!(s.position_ms >= 0);
        }
        release_thread_cache();
    }
}
