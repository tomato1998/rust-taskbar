use crate::config::DockMode;
use crate::model::ModuleId;
use crate::win_util::{from_wide, to_wide};
use std::path::PathBuf;
use std::ptr;
use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::UI::Controls::Dialogs::{
    ChooseColorW, GetOpenFileNameW, GetSaveFileNameW, CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW,
    OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos, PostMessageW,
    SetForegroundWindow, TrackPopupMenuEx, HICON, MF_CHECKED, MF_SEPARATOR, MF_STRING,
    TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_NULL,
};

pub const WM_TRAYICON: u32 = WM_APP + 1;

pub const CMD_SWITCH_LYRICS: u32 = 1001;
pub const CMD_SWITCH_STOCK: u32 = 1002;
pub const CMD_SWITCH_AI: u32 = 1003;
pub const CMD_SWITCH_WECHAT: u32 = 1004;
pub const CMD_SWITCH_TODO: u32 = 1005;

pub const CMD_TOGGLE_PAUSE: u32 = 1020;
pub const CMD_TOGGLE_DOCK_MODE: u32 = 1021;
pub const CMD_QUICK_ADD_TODO: u32 = 1022;
pub const CMD_COMPLETE_ACTIVE_TODO: u32 = 1023;
pub const CMD_SNOOZE_ACTIVE_TODO: u32 = 1024;
pub const CMD_MARK_WECHAT_READ: u32 = 1025;
pub const CMD_TOGGLE_AUTOSTART: u32 = 1026;

pub const CMD_OPEN_SETTINGS: u32 = 2000;
pub const CMD_RESTART: u32 = 2098;
pub const CMD_EXIT: u32 = 2099;

pub struct TrayIcon {
    hwnd: HWND,
    hicon: HICON,
    added: bool,
}

impl TrayIcon {
    pub fn add(hwnd: HWND, hicon: HICON, tooltip: &str) -> Self {
        let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        nid.uCallbackMessage = WM_TRAYICON;
        nid.hIcon = hicon;

        let tip_w = to_wide(tooltip);
        let copy_len = tip_w.len().min(nid.szTip.len());
        nid.szTip[..copy_len].copy_from_slice(&tip_w[..copy_len]);
        if let Some(last) = nid.szTip.last_mut() {
            *last = 0;
        }

        let added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) != 0 };
        Self { hwnd, hicon, added }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        if self.added {
            let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = self.hwnd;
            nid.uID = 1;
            unsafe {
                Shell_NotifyIconW(NIM_DELETE, &nid);
            }
            self.added = false;
        }
        if !self.hicon.is_null() {
            unsafe { DestroyIcon(self.hicon) };
            self.hicon = ptr::null_mut();
        }
    }
}

pub fn show_bar_menu(
    hwnd: HWND,
    active_module: ModuleId,
    paused: bool,
    dock_mode: DockMode,
    autostart_on: bool,
    has_active_todo: bool,
    has_unread_wechat: bool,
) -> u32 {
    unsafe {
        let hmenu = CreatePopupMenu();
        if hmenu.is_null() {
            return 0;
        }

        append_item(
            hmenu,
            CMD_SWITCH_LYRICS,
            "♪ 切换到：网易云歌词",
            active_module == ModuleId::Lyrics,
        );
        append_item(
            hmenu,
            CMD_SWITCH_STOCK,
            "📈 切换到：股票行情",
            active_module == ModuleId::Stock,
        );
        append_item(
            hmenu,
            CMD_SWITCH_AI,
            "🤖 切换到：AI 任务进度",
            active_module == ModuleId::AiTasks,
        );
        append_item(
            hmenu,
            CMD_SWITCH_WECHAT,
            "💬 切换到：微信通知",
            active_module == ModuleId::WeChat,
        );
        append_item(
            hmenu,
            CMD_SWITCH_TODO,
            "✅ 切换到：待办提醒",
            active_module == ModuleId::Todo,
        );

        AppendMenuW(hmenu, MF_SEPARATOR, 0, ptr::null());

        if has_active_todo {
            append_item(hmenu, CMD_COMPLETE_ACTIVE_TODO, "✔ 完成当前待办", false);
            append_item(hmenu, CMD_SNOOZE_ACTIVE_TODO, "⏰ 延后当前待办 10 分钟", false);
        }
        if has_unread_wechat {
            append_item(hmenu, CMD_MARK_WECHAT_READ, "清空微信未读提示", false);
        }
        append_item(hmenu, CMD_QUICK_ADD_TODO, "＋ 快速添加待办...", false);

        AppendMenuW(hmenu, MF_SEPARATOR, 0, ptr::null());

        append_item(
            hmenu,
            CMD_TOGGLE_PAUSE,
            if paused {
                "▶ 继续轮播滚动"
            } else {
                "⏸ 暂停轮播（固定当前模块）"
            },
            paused,
        );
        append_item(
            hmenu,
            CMD_TOGGLE_DOCK_MODE,
            match dock_mode {
                DockMode::Embedded => "切换为：任务栏悬浮覆盖模式",
                DockMode::Overlay => "切换为：任务栏内嵌模式 (SetParent)",
            },
            false,
        );
        append_item(hmenu, CMD_TOGGLE_AUTOSTART, "开机自动启动", autostart_on);

        AppendMenuW(hmenu, MF_SEPARATOR, 0, ptr::null());
        append_item(hmenu, CMD_OPEN_SETTINGS, "打开设置中心 (&S)", false);
        append_item(hmenu, CMD_RESTART, "重新启动 (&R)", false);
        append_item(hmenu, CMD_EXIT, "退出 (&X)", false);

        track_and_destroy(hwnd, hmenu)
    }
}

pub fn show_tray_menu(hwnd: HWND, paused: bool, autostart_on: bool) -> u32 {
    unsafe {
        let hmenu = CreatePopupMenu();
        if hmenu.is_null() {
            return 0;
        }
        append_item(hmenu, CMD_OPEN_SETTINGS, "打开设置中心 (&S)", false);
        append_item(hmenu, CMD_QUICK_ADD_TODO, "快速添加待办 (&T)", false);
        append_item(
            hmenu,
            CMD_TOGGLE_PAUSE,
            if paused { "继续轮播 (&P)" } else { "暂停轮播 (&P)" },
            paused,
        );
        append_item(hmenu, CMD_TOGGLE_AUTOSTART, "开机自动启动 (&A)", autostart_on);
        AppendMenuW(hmenu, MF_SEPARATOR, 0, ptr::null());
        append_item(hmenu, CMD_RESTART, "重新启动 (&R)", false);
        append_item(hmenu, CMD_EXIT, "退出 (&X)", false);
        track_and_destroy(hwnd, hmenu)
    }
}

unsafe fn append_item(hmenu: *mut core::ffi::c_void, id: u32, text: &str, checked: bool) {
    let wide = to_wide(text);
    let flags = MF_STRING | if checked { MF_CHECKED } else { 0 };
    AppendMenuW(hmenu, flags, id as usize, wide.as_ptr());
}

unsafe fn track_and_destroy(hwnd: HWND, hmenu: *mut core::ffi::c_void) -> u32 {
    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenuEx(
        hmenu,
        TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
        pt.x,
        pt.y,
        hwnd,
        ptr::null(),
    );
    PostMessageW(hwnd, WM_NULL, 0, 0);
    DestroyMenu(hmenu);
    cmd as u32
}

pub fn pick_export_toml(owner: HWND) -> Option<PathBuf> {
    let mut file_buf = [0u16; 1024];
    let default_name = to_wide("rust-taskbar-config.toml");
    file_buf[..default_name.len()].copy_from_slice(&default_name);
    let filter: Vec<u16> = "TOML 配置文件 (*.toml)\0*.toml\0所有文件 (*.*)\0*.*\0\0"
        .encode_utf16()
        .collect();
    let def_ext = to_wide("toml");
    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.hwndOwner = owner;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.lpstrFile = file_buf.as_mut_ptr();
    ofn.nMaxFile = file_buf.len() as u32;
    ofn.lpstrDefExt = def_ext.as_ptr();
    ofn.Flags = OFN_OVERWRITEPROMPT | OFN_NOCHANGEDIR;
    if unsafe { GetSaveFileNameW(&mut ofn) } != 0 {
        let s = from_wide(&file_buf);
        if !s.is_empty() {
            return Some(PathBuf::from(s));
        }
    }
    None
}

pub fn pick_import_toml(owner: HWND) -> Option<PathBuf> {
    let mut file_buf = [0u16; 1024];
    let filter: Vec<u16> = "TOML 配置文件 (*.toml)\0*.toml\0所有文件 (*.*)\0*.*\0\0"
        .encode_utf16()
        .collect();
    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.hwndOwner = owner;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.lpstrFile = file_buf.as_mut_ptr();
    ofn.nMaxFile = file_buf.len() as u32;
    ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
    if unsafe { GetOpenFileNameW(&mut ofn) } != 0 {
        let s = from_wide(&file_buf);
        if !s.is_empty() {
            return Some(PathBuf::from(s));
        }
    }
    None
}

/// Opens the native Windows color picker dialog (`ChooseColorW`) and returns `(r, g, b)`.
pub fn pick_rgb_color(owner: HWND, initial: (u8, u8, u8)) -> Option<(u8, u8, u8)> {
    let mut custom_colors: [u32; 16] = [
        0x0020_2DD9, // #D92D20 Red
        0x0057_7804, // #047857 Emerald
        0x0066_60FF, // #FF6066 Light Red
        0x0099_D334, // #34D399 Mint Green
        0x00EB_6325, // #2563EB Blue
        0x000B_9EF5, // #F59E0B Amber
        0x0069_5547, // #475569 Slate
        0x0027_1811, // #111827 Ink
        0x00FF_FFFF,
        0x00E2_E8F0,
        0x00D8_B4FE,
        0x0060_C107,
        0x00F6_823B,
        0x0044_44EF,
        0x0081_B910,
        0x0000_0000,
    ];
    let init_bgr = (initial.0 as u32) | ((initial.1 as u32) << 8) | ((initial.2 as u32) << 16);
    let mut cc: CHOOSECOLORW = unsafe { std::mem::zeroed() };
    cc.lStructSize = std::mem::size_of::<CHOOSECOLORW>() as u32;
    cc.hwndOwner = owner;
    cc.rgbResult = init_bgr;
    cc.lpCustColors = custom_colors.as_mut_ptr();
    cc.Flags = CC_FULLOPEN | CC_RGBINIT;
    if unsafe { ChooseColorW(&mut cc) } != 0 {
        let r = (cc.rgbResult & 0xFF) as u8;
        let g = ((cc.rgbResult >> 8) & 0xFF) as u8;
        let b = ((cc.rgbResult >> 16) & 0xFF) as u8;
        Some((r, g, b))
    } else {
        None
    }
}
