use std::ffi::c_void;
use std::ptr;
use windows_sys::Win32::Foundation::{BOOL, CloseHandle, HWND, LPARAM, RECT};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::ProcessStatus::K32GetModuleBaseNameW;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, SetProcessWorkingSetSize, PROCESS_QUERY_INFORMATION,
    PROCESS_VM_READ,
};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, keybd_event, KEYEVENTF_KEYUP, VK_MEDIA_PLAY_PAUSE, VK_MENU,
};
use windows_sys::Win32::UI::Shell::{
    SHQueryUserNotificationState, QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetForegroundWindow, GetWindowRect, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetForegroundWindow, ShowWindow,
    MB_ICONASTERISK, SW_RESTORE,
};

pub fn to_wide(s: &str) -> Vec<u16> {
    let mut v: Vec<u16> = s.encode_utf16().collect();
    v.push(0);
    v
}

pub fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// Decodes Windows GBK (CP936) byte slices into UTF-8 using built-in `kernel32.dll`
/// `MultiByteToWideChar` (zero external encoding crate needed).
pub fn decode_gbk(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    extern "system" {
        fn MultiByteToWideChar(
            code_page: u32,
            dw_flags: u32,
            lp_multi_byte_str: *const u8,
            cb_multi_byte: i32,
            lp_wide_char_str: *mut u16,
            cch_wide_char: i32,
        ) -> i32;
    }
    const CP_GBK: u32 = 936;
    unsafe {
        let len = MultiByteToWideChar(
            CP_GBK,
            0,
            bytes.as_ptr(),
            bytes.len() as i32,
            ptr::null_mut(),
            0,
        );
        if len <= 0 {
            return String::from_utf8_lossy(bytes).into_owned();
        }
        let mut buf = vec![0u16; len as usize];
        let written = MultiByteToWideChar(
            CP_GBK,
            0,
            bytes.as_ptr(),
            bytes.len() as i32,
            buf.as_mut_ptr(),
            len,
        );
        if written <= 0 {
            return String::from_utf8_lossy(bytes).into_owned();
        }
        String::from_utf16_lossy(&buf[..written as usize])
    }
}

pub fn is_alt_down() -> bool {
    unsafe { (GetAsyncKeyState(VK_MENU as i32) as u16 & 0x8000) != 0 }
}

pub fn send_media_play_pause() {
    unsafe {
        keybd_event(VK_MEDIA_PLAY_PAUSE as u8, 0, 0, 0);
        keybd_event(VK_MEDIA_PLAY_PAUSE as u8, 0, KEYEVENTF_KEYUP, 0);
    }
}

pub fn play_notification_chime() {
    extern "system" {
        fn MessageBeep(u_type: u32) -> i32;
    }
    unsafe {
        MessageBeep(MB_ICONASTERISK);
    }
}

pub fn get_dpi_for_hwnd(hwnd: HWND) -> u32 {
    if !hwnd.is_null() {
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        if dpi >= 72 {
            return dpi;
        }
    }
    96
}

pub fn dpi_scale_for_hwnd(hwnd: HWND) -> f32 {
    get_dpi_for_hwnd(hwnd) as f32 / 96.0
}

/// Returns `true` if Windows 10/11 taskbar uses Light Theme (`SystemUsesLightTheme == 1`).
pub fn is_taskbar_light_theme() -> bool {
    let subkey = to_wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let value_name = to_wide("SystemUsesLightTheme");
    let mut hkey: HKEY = ptr::null_mut();
    let status =
        unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey) };
    if status != 0 {
        return false;
    }
    let mut val = 0u32;
    let mut val_size = std::mem::size_of::<u32>() as u32;
    let mut val_type = 0u32;
    let rc = unsafe {
        RegQueryValueExW(
            hkey,
            value_name.as_ptr(),
            ptr::null(),
            &mut val_type,
            &mut val as *mut u32 as *mut u8,
            &mut val_size,
        )
    };
    unsafe { RegCloseKey(hkey) };
    rc == 0 && val == 1
}

pub fn trim_working_set() {
    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

pub fn is_fullscreen_app_active() -> bool {
    let mut state = 0i32;
    let hr = unsafe { SHQueryUserNotificationState(&mut state) };
    if hr < 0 {
        return false;
    }
    state == QUNS_BUSY || state == QUNS_RUNNING_D3D_FULL_SCREEN || state == QUNS_PRESENTATION_MODE
}

pub fn is_foreground_fullscreen_covering(monitor_rect: (i32, i32, i32, i32), own_hwnd: HWND) -> bool {
    if is_fullscreen_app_active() {
        return true;
    }
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_null() || fg == own_hwnd || IsWindowVisible(fg) == 0 || IsIconic(fg) != 0 {
            return false;
        }
        let mut cls_buf = [0u16; 64];
        let clen = GetClassNameW(fg, cls_buf.as_mut_ptr(), cls_buf.len() as i32);
        if clen > 0 {
            let cls = from_wide(&cls_buf[..clen as usize]);
            if matches!(
                cls.as_str(),
                "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
            ) {
                return false;
            }
        }
        let mut rc = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if GetWindowRect(fg, &mut rc) == 0 {
            return false;
        }
        let (ml, mt, mr, mb) = monitor_rect;
        rc.left <= ml + 2 && rc.top <= mt + 2 && rc.right >= mr - 2 && rc.bottom >= mb - 2
    }
}

#[derive(Debug, Clone)]
pub struct TopLevelWindowInfo {
    pub hwnd: isize,
    pub process_name: String,
    pub title: String,
}

/// Enumerates visible top-level windows with non-empty titles along with their process name.
pub fn enumerate_titled_windows() -> Vec<TopLevelWindowInfo> {
    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let mut title_buf = [0u16; 512];
        let tlen = GetWindowTextW(hwnd, title_buf.as_mut_ptr(), title_buf.len() as i32);
        if tlen <= 0 {
            return 1;
        }
        let title = from_wide(&title_buf[..tlen as usize]);
        if title.trim().is_empty() {
            return 1;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        let process_name = get_process_name(pid).unwrap_or_default();
        let list = &mut *(lparam as *mut Vec<TopLevelWindowInfo>);
        list.push(TopLevelWindowInfo {
            hwnd: hwnd as isize,
            process_name,
            title,
        });
        1
    }

    let mut out = Vec::new();
    unsafe {
        EnumWindows(Some(enum_cb), &mut out as *mut _ as LPARAM);
    }
    out
}

/// Passively reads top-level window titles for a specific process (INCLUDING hidden /
/// minimized-to-tray windows). On Windows, `GetWindowTextW` on another process reads the
/// kernel window-text buffer directly without sending `WM_GETTEXT`, so it never blocks or
/// interferes with the target app's UI/audio thread.
pub fn find_process_window_title_any(proc_name_exact: &str) -> Option<String> {
    struct Ctx {
        needle: String,
        candidates: Vec<(String, String)>,
    }

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let mut title_buf = [0u16; 512];
        let tlen = GetWindowTextW(hwnd, title_buf.as_mut_ptr(), title_buf.len() as i32);
        if tlen <= 0 {
            return 1;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        let ctx = &mut *(lparam as *mut Ctx);
        if let Some(pname) = get_process_name(pid) {
            if pname.eq_ignore_ascii_case(&ctx.needle) {
                let title = from_wide(&title_buf[..tlen as usize]).trim().to_string();
                if !title.is_empty() {
                    let mut cls_buf = [0u16; 128];
                    let clen = GetClassNameW(hwnd, cls_buf.as_mut_ptr(), cls_buf.len() as i32);
                    let cls = if clen > 0 {
                        from_wide(&cls_buf[..clen as usize])
                    } else {
                        String::new()
                    };
                    ctx.candidates.push((cls, title));
                }
            }
        }
        1
    }

    let mut ctx = Ctx {
        needle: proc_name_exact.to_string(),
        candidates: Vec::new(),
    };
    unsafe {
        EnumWindows(Some(enum_cb), &mut ctx as *mut _ as LPARAM);
    }
    pick_best_player_window_title(&ctx.candidates)
}

/// Passively checks whether any top-level window belongs to `proc_name_exact`
/// (including hidden / minimized / untitled windows), with zero cross-process messages.
pub fn has_process_window(proc_name_exact: &str) -> bool {
    struct Ctx {
        needle: String,
        found: bool,
    }

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        let ctx = &mut *(lparam as *mut Ctx);
        if let Some(pname) = get_process_name(pid) {
            if pname.eq_ignore_ascii_case(&ctx.needle) {
                ctx.found = true;
                return 0;
            }
        }
        1
    }

    let mut ctx = Ctx {
        needle: proc_name_exact.to_string(),
        found: false,
    };
    unsafe {
        EnumWindows(Some(enum_cb), &mut ctx as *mut _ as LPARAM);
    }
    ctx.found
}

fn is_ignored_helper_window(cls: &str, title: &str) -> bool {
    let cl = cls.to_ascii_lowercase();
    let tl = title.to_ascii_lowercase();
    if tl.contains("mediaplayer smtc")
        || cl.contains("mediaplayer smtc")
        || tl.starts_with("gdi+ window")
        || cl.contains("gdi+ hook")
    {
        return true;
    }
    if matches!(
        cls,
        "DesktopLyrics" | "MiniPlayer" | "MSCTFIME UI" | "IME"
    ) {
        return true;
    }
    matches!(
        title,
        "网易云音乐" | "CloudMusic" | "桌面歌词" | "迷你播放器" | "Default IME" | "MSCTFIME UI"
    )
}

fn pick_best_player_window_title(candidates: &[(String, String)]) -> Option<String> {
    let filtered: Vec<&(String, String)> = candidates
        .iter()
        .filter(|(c, t)| !is_ignored_helper_window(c, t))
        .collect();

    // 1. Strongly prefer NetEase main player window (`OrpheusBrowserHost`) or tray window (`icon`)
    for pref_cls in ["OrpheusBrowserHost", "icon"] {
        if let Some((_, t)) = filtered
            .iter()
            .find(|(c, t)| c.eq_ignore_ascii_case(pref_cls) && t.contains(" - "))
        {
            return Some(t.clone());
        }
    }
    // 2. Next prefer any non-helper window with "Song - Artist" format
    if let Some((_, t)) = filtered.iter().find(|(_, t)| t.contains(" - ")) {
        return Some(t.clone());
    }
    // 3. Fallback to OrpheusBrowserHost / first non-helper titled window
    filtered
        .iter()
        .find(|(c, _)| c.eq_ignore_ascii_case("OrpheusBrowserHost"))
        .or_else(|| filtered.first())
        .map(|(_, t)| t.clone())
}

/// Finds the first top-level window HWND belonging to `proc_name_exact` (including hidden/minimized),
/// strongly preferring `preferred_class` when non-empty.
pub fn find_process_window_hwnd_any(proc_name_exact: &str, preferred_class: &str) -> Option<HWND> {
    struct Ctx {
        needle: String,
        pref_cls: String,
        exact_hit: HWND,
        fallback_hit: HWND,
    }

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        let ctx = &mut *(lparam as *mut Ctx);
        if let Some(pname) = get_process_name(pid) {
            if pname.eq_ignore_ascii_case(&ctx.needle) {
                let mut cls_buf = [0u16; 128];
                let clen = GetClassNameW(hwnd, cls_buf.as_mut_ptr(), cls_buf.len() as i32);
                let cls = if clen > 0 {
                    from_wide(&cls_buf[..clen as usize])
                } else {
                    String::new()
                };
                if !ctx.pref_cls.is_empty() && cls.eq_ignore_ascii_case(&ctx.pref_cls) {
                    ctx.exact_hit = hwnd;
                    return 0;
                }
                if ctx.fallback_hit.is_null() {
                    let mut tb = [0u16; 64];
                    if GetWindowTextW(hwnd, tb.as_mut_ptr(), tb.len() as i32) > 0 {
                        ctx.fallback_hit = hwnd;
                    }
                }
            }
        }
        1
    }

    let mut ctx = Ctx {
        needle: proc_name_exact.to_string(),
        pref_cls: preferred_class.to_string(),
        exact_hit: ptr::null_mut(),
        fallback_hit: ptr::null_mut(),
    };
    unsafe {
        EnumWindows(Some(enum_cb), &mut ctx as *mut _ as LPARAM);
    }
    if !ctx.exact_hit.is_null() {
        Some(ctx.exact_hit)
    } else if !ctx.fallback_hit.is_null() {
        Some(ctx.fallback_hit)
    } else {
        None
    }
}

/// Returns `true` if the current foreground window belongs to `proc_name_exact`.
pub fn is_foreground_process(proc_name_exact: &str) -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_null() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, &mut pid);
        get_process_name(pid)
            .is_some_and(|p| p.eq_ignore_ascii_case(proc_name_exact))
    }
}

pub fn get_process_name(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = [0u16; 260];
        let len = K32GetModuleBaseNameW(h, ptr::null_mut(), buf.as_mut_ptr(), buf.len() as u32);
        CloseHandle(h);
        if len == 0 {
            return None;
        }
        let name = from_wide(&buf[..len as usize]);
        Some(name.trim_end_matches(".exe").trim_end_matches(".EXE").to_string())
    }
}

/// Brings the first visible window whose process name matches `target` (case-insensitive substring)
/// to the foreground.
pub fn activate_window_by_process(target: &str) -> bool {
    let needle = target.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return false;
    }
    for win in enumerate_titled_windows() {
        if win.process_name.to_ascii_lowercase().contains(&needle) {
            let hwnd = win.hwnd as HWND;
            unsafe {
                if IsIconic(hwnd) != 0 {
                    ShowWindow(hwnd, SW_RESTORE);
                }
                SetForegroundWindow(hwnd);
            }
            return true;
        }
    }
    false
}

/// Activates ComCtl32 v6 visual styles via `shell32.dll` resource #124.
pub fn enable_visual_styles() {
    #[repr(C)]
    struct ActCtxW {
        cb_size: u32,
        dw_flags: u32,
        lp_source: *const u16,
        w_processor_architecture: u16,
        w_lang_id: u16,
        lp_assembly_directory: *const u16,
        lp_resource_name: *const u16,
        lp_application_name: *const u16,
        h_module: *mut c_void,
    }

    const ACTCTX_FLAG_RESOURCE_NAME_VALID: u32 = 0x008;
    const ACTCTX_FLAG_ASSEMBLY_DIRECTORY_VALID: u32 = 0x004;

    extern "system" {
        fn CreateActCtxW(p_act_ctx: *const ActCtxW) -> *mut c_void;
        fn ActivateActCtx(h_act_ctx: *mut c_void, lp_cookie: *mut usize) -> i32;
        fn GetSystemDirectoryW(lp_buffer: *mut u16, u_size: u32) -> u32;
    }

    unsafe {
        let mut sys_dir = [0u16; 260];
        let len = GetSystemDirectoryW(sys_dir.as_mut_ptr(), sys_dir.len() as u32);
        if len == 0 {
            return;
        }
        let source = to_wide("shell32.dll");
        let ctx = ActCtxW {
            cb_size: std::mem::size_of::<ActCtxW>() as u32,
            dw_flags: ACTCTX_FLAG_RESOURCE_NAME_VALID | ACTCTX_FLAG_ASSEMBLY_DIRECTORY_VALID,
            lp_source: source.as_ptr(),
            w_processor_architecture: 0,
            w_lang_id: 0,
            lp_assembly_directory: sys_dir.as_ptr(),
            lp_resource_name: 124usize as *const u16,
            lp_application_name: ptr::null(),
            h_module: ptr::null_mut(),
        };
        let handle = CreateActCtxW(&ctx);
        if handle as isize != -1 && !handle.is_null() {
            let mut cookie = 0usize;
            let _ = ActivateActCtx(handle, &mut cookie);
        }
    }
}

pub fn apply_rounded_window_corners(hwnd: HWND) {
    type DwmSetWindowAttributeFn =
        unsafe extern "system" fn(HWND, u32, *const c_void, u32) -> i32;
    const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
    const DWMWCP_ROUND: i32 = 2;

    unsafe {
        let dll = to_wide("dwmapi.dll");
        let module = LoadLibraryW(dll.as_ptr());
        if module.is_null() {
            return;
        }
        let proc = GetProcAddress(module, c"DwmSetWindowAttribute".as_ptr() as *const u8);
        if let Some(f) = proc {
            let set_attr: DwmSetWindowAttributeFn = std::mem::transmute(f);
            let pref = DWMWCP_ROUND;
            let _ = set_attr(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &pref as *const _ as *const c_void,
                std::mem::size_of::<i32>() as u32,
            );
        }
    }
}

pub fn get_time_sec() -> f64 {
    static INV_FREQ: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
    let inv_freq = *INV_FREQ.get_or_init(|| {
        let mut freq = 0i64;
        unsafe {
            windows_sys::Win32::System::Performance::QueryPerformanceFrequency(&mut freq);
        }
        if freq > 0 {
            1.0 / freq as f64
        } else {
            0.0
        }
    });
    if inv_freq > 0.0 {
        let mut count = 0i64;
        unsafe {
            windows_sys::Win32::System::Performance::QueryPerformanceCounter(&mut count);
        }
        count as f64 * inv_freq
    } else {
        get_tick_ms() as f64 * 0.001
    }
}

pub fn get_tick_ms() -> u64 {
    unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() }
}

pub fn epoch_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn local_now_ymd_hm() -> (i32, u32, u32, u32, u32, u32) {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    let mut st = SYSTEMTIME {
        wYear: 0,
        wMonth: 0,
        wDayOfWeek: 0,
        wDay: 0,
        wHour: 0,
        wMinute: 0,
        wSecond: 0,
        wMilliseconds: 0,
    };
    unsafe { GetLocalTime(&mut st) };
    (
        st.wYear as i32,
        st.wMonth as u32,
        st.wDay as u32,
        st.wHour as u32,
        st.wMinute as u32,
        st.wDayOfWeek as u32,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_netease_smtc_helper_window_and_picks_real_song_title() {
        let candidates = vec![
            (
                "MediaPlayer SMTC window - {4A11F3AD-553D-47E1-9456-CBCB14C2834D}".to_string(),
                "MediaPlayer SMTC window - {4A11F3AD-553D-47E1-9456-CBCB14C2834D}".to_string(),
            ),
            ("DesktopLyrics".to_string(), "桌面歌词".to_string()),
            ("OrpheusBrowserHost".to_string(), "潮汐 - 敬思啊".to_string()),
            ("icon".to_string(), "潮汐 - 敬思啊".to_string()),
        ];
        assert_eq!(
            pick_best_player_window_title(&candidates).as_deref(),
            Some("潮汐 - 敬思啊")
        );

        let only_helper = vec![(
            "MediaPlayer SMTC window - {4A11F3AD-553D-47E1-9456-CBCB14C2834D}".to_string(),
            "MediaPlayer SMTC window - {4A11F3AD-553D-47E1-9456-CBCB14C2834D}".to_string(),
        )];
        assert_eq!(pick_best_player_window_title(&only_helper), None);
    }
}
