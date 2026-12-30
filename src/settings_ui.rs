use crate::autostart;
use crate::collectors::ai_tasks::AiHookPayload;
use crate::collectors::todo::{TodoInput, TodoPriority, TodoRepeat};
use crate::collectors::CollectorRuntime;
use crate::config::{
    AppConfig, BarAnchor, DockMode, LayoutMode, PrivacyMode, ScrollStyle, StockColorScheme,
    ThemeMode, TransitionStyle,
};
use crate::model::ModuleId;
use crate::tray::{pick_export_toml, pick_import_toml};
use crate::win_util::{apply_rounded_window_corners, dpi_scale_for_hwnd, from_wide, to_wide};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::ptr;
use std::sync::Arc;
use windows_sys::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreateFontW, CreateSolidBrush, DeleteObject, FillRect, SetBkMode, SetTextColor,
    DEFAULT_CHARSET, DEFAULT_PITCH, FW_BOLD, FW_NORMAL, HBRUSH, HDC, HFONT, OUT_DEFAULT_PRECIS,
    TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetWindowLongPtrW,
    GetWindowTextW, LoadCursorW, MessageBoxW, RegisterClassW, SendMessageW, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowTextW, ShowWindow, BM_GETCHECK, BM_SETCHECK, BS_AUTOCHECKBOX,
    BS_PUSHBUTTON, CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL, CBS_DROPDOWNLIST, CS_HREDRAW,
    CS_VREDRAW, ES_AUTOHSCROLL, ES_MULTILINE, ES_READONLY, GWLP_USERDATA, IDC_ARROW, LB_ADDSTRING,
    LB_GETCURSEL, LB_RESETCONTENT, LB_SETCURSEL, LBS_NOTIFY, MB_ICONINFORMATION, MB_OK, SW_HIDE,
    SW_SHOW, WM_CLOSE, WM_COMMAND, WM_CTLCOLORSTATIC, WM_DESTROY, WM_ERASEBKGND, WM_SETFONT,
    WNDCLASSW, WS_BORDER, WS_CAPTION, WS_CHILD, WS_EX_CLIENTEDGE, WS_OVERLAPPED, WS_SYSMENU,
    WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};

const SETTINGS_CLASS: &str = "RustTaskbarSettingsWnd";
const TAB_COUNT: usize = 6;
const TAB_TITLES: [&str; TAB_COUNT] = [
    "常规与停靠",
    "模块与滚动",
    "歌词与股票",
    "AI 任务监控",
    "微信与通知",
    "待办管理",
];

// Navigation button IDs
const ID_NAV_BASE: usize = 100;

// Tab 0 controls
const ID_T0_DOCK_MODE: usize = 200;
const ID_T0_ANCHOR: usize = 201;
const ID_T0_WIDTH: usize = 202;
const ID_T0_HEIGHT: usize = 203;
const ID_T0_OFFSET_X: usize = 204;
const ID_T0_LAYOUT: usize = 205;
const ID_T0_SLOTS: usize = 206;
const ID_T0_THEME: usize = 207;
const ID_T0_FONT_SIZE: usize = 208;
const ID_T0_BG_ALPHA: usize = 209;
const ID_T0_SHOW_BADGE: usize = 210;
const ID_T0_PAUSE_HOVER: usize = 211;
const ID_T0_HIDE_FS: usize = 212;
const ID_T0_ALLOW_DRAG: usize = 213;
const ID_T0_AUTOSTART: usize = 214;
const ID_T0_APPLY: usize = 215;
const ID_T0_EXPORT: usize = 216;
const ID_T0_IMPORT: usize = 217;

// Tab 1 controls (Modules & Per-Module Scroll)
const ID_T1_CAROUSEL_EN: usize = 300;
const ID_T1_TRANSITION: usize = 301;
const ID_T1_TRANS_MS: usize = 302;
const ID_T1_MOD_LIST: usize = 303;
const ID_T1_MOVE_UP: usize = 304;
const ID_T1_MOVE_DOWN: usize = 305;
const ID_T1_M_ENABLED: usize = 306;
const ID_T1_M_CAROUSEL: usize = 307;
const ID_T1_M_SKIP_EMPTY: usize = 308;
const ID_T1_M_MARQUEE: usize = 309;
const ID_T1_M_SCROLL_STYLE: usize = 310;
const ID_T1_M_DWELL: usize = 311;
const ID_T1_M_SPEED: usize = 312;
const ID_T1_M_PAUSE_MS: usize = 313;
const ID_T1_M_ITEM_CYCLE: usize = 314;
const ID_T1_M_INTR_EN: usize = 315;
const ID_T1_M_INTR_SECS: usize = 316;
const ID_T1_APPLY: usize = 317;

// Tab 2 controls (Lyrics & Stock)
const ID_T2_LRC_TRANS: usize = 400;
const ID_T2_LRC_OFFSET: usize = 401;
const ID_T2_LRC_NETEASE_ONLY: usize = 402;
const ID_T2_LRC_CLEAR_CACHE: usize = 403;
const ID_T2_STK_SYMBOLS: usize = 404;
const ID_T2_STK_ALIASES: usize = 405;
const ID_T2_STK_SCHEME: usize = 406;
const ID_T2_STK_REFRESH: usize = 407;
const ID_T2_APPLY: usize = 408;

// Tab 3 controls (AI Monitor)
const ID_T3_AI_AGY: usize = 500;
const ID_T3_AI_CURSOR: usize = 501;
const ID_T3_AI_QODER: usize = 502;
const ID_T3_AI_DSH: usize = 503;
const ID_T3_AI_IDLE: usize = 504;
const ID_T3_AI_WINDOW: usize = 505;
const ID_T3_API_EN: usize = 506;
const ID_T3_API_PORT: usize = 507;
const ID_T3_API_TOKEN: usize = 508;
const ID_T3_TEST_AI: usize = 509;
const ID_T3_APPLY: usize = 510;

// Tab 4 controls (WeChat)
const ID_T4_WX_PRIVACY: usize = 600;
const ID_T4_WX_MAXCHARS: usize = 601;
const ID_T4_WX_EXPIRE: usize = 602;
const ID_T4_WX_TEST: usize = 603;
const ID_T4_WX_CLEAR: usize = 604;
const ID_T4_APPLY: usize = 605;

// Tab 5 controls (Todo)
const ID_T5_TODO_LIST: usize = 700;
const ID_T5_TODO_TITLE: usize = 701;
const ID_T5_TODO_DUE: usize = 702;
const ID_T5_TODO_PRIO: usize = 703;
const ID_T5_TODO_REPEAT: usize = 704;
const ID_T5_TODO_ADD: usize = 705;
const ID_T5_TODO_DONE: usize = 706;
const ID_T5_TODO_SNOOZE: usize = 707;
const ID_T5_TODO_DEL: usize = 708;
const ID_T5_TODO_SOUND: usize = 709;

pub type ApplyConfigCallback = Box<dyn Fn(AppConfig)>;

struct SettingsState {
    hwnd: HWND,
    cfg: AppConfig,
    data_dir: PathBuf,
    runtime: Arc<CollectorRuntime>,
    on_apply: ApplyConfigCallback,
    on_closed: Box<dyn Fn()>,
    active_tab: usize,
    selected_module: ModuleId,
    ordered_modules: Vec<ModuleId>,
    todo_ids: Vec<String>,
    tab_controls: [Vec<HWND>; TAB_COUNT],
    nav_buttons: Vec<HWND>,
    font_ui: HFONT,
    font_bold: HFONT,
    bg_brush: HBRUSH,
    sidebar_brush: HBRUSH,
    dpi_scale: f32,
}

impl Drop for SettingsState {
    fn drop(&mut self) {
        unsafe {
            if !self.font_ui.is_null() {
                DeleteObject(self.font_ui);
            }
            if !self.font_bold.is_null() {
                DeleteObject(self.font_bold);
            }
            if !self.bg_brush.is_null() {
                DeleteObject(self.bg_brush);
            }
            if !self.sidebar_brush.is_null() {
                DeleteObject(self.sidebar_brush);
            }
        }
    }
}

pub fn open_settings_window(
    initial_tab: usize,
    cfg: AppConfig,
    data_dir: PathBuf,
    runtime: Arc<CollectorRuntime>,
    on_apply: ApplyConfigCallback,
    on_closed: Box<dyn Fn()>,
) -> HWND {
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(ptr::null());
        let cls_w = to_wide(SETTINGS_CLASS);
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(settings_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: ptr::null_mut(),
            hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: cls_w.as_ptr(),
        };
        RegisterClassW(&wc);

        let title_w = to_wide("RustTaskbar 设置中心");
        let hwnd = CreateWindowExW(
            0,
            cls_w.as_ptr(),
            title_w.as_ptr(),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_VISIBLE,
            240,
            140,
            760,
            560,
            ptr::null_mut(),
            ptr::null_mut(),
            hinst,
            ptr::null(),
        );
        if hwnd.is_null() {
            return ptr::null_mut();
        }
        let s = dpi_scale_for_hwnd(hwnd).clamp(0.75, 3.0);
        let win_w = (760.0 * s).round() as i32;
        let win_h = (560.0 * s).round() as i32;
        windows_sys::Win32::UI::WindowsAndMessaging::SetWindowPos(
            hwnd,
            ptr::null_mut(),
            (180.0 * s).round() as i32,
            (100.0 * s).round() as i32,
            win_w,
            win_h,
            windows_sys::Win32::UI::WindowsAndMessaging::SWP_NOZORDER,
        );
        apply_rounded_window_corners(hwnd);

        let font_name = to_wide("Microsoft YaHei UI");
        let font_ui = CreateFontW(
            -(14.0 * s).round() as i32,
            0,
            0,
            0,
            FW_NORMAL as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            0,
            5,
            DEFAULT_PITCH as u32,
            font_name.as_ptr(),
        );
        let font_bold = CreateFontW(
            -(15.0 * s).round() as i32,
            0,
            0,
            0,
            FW_BOLD as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            0,
            5,
            DEFAULT_PITCH as u32,
            font_name.as_ptr(),
        );
        let bg_brush = CreateSolidBrush(0x00F6_F7FA);
        let sidebar_brush = CreateSolidBrush(0x00EA_EDF3);

        let ordered_modules = cfg.ordered_modules();
        let first_mod = ordered_modules.first().copied().unwrap_or(ModuleId::Lyrics);

        let state = Box::new(SettingsState {
            hwnd,
            cfg,
            data_dir,
            runtime,
            on_apply,
            on_closed,
            active_tab: initial_tab.min(TAB_COUNT - 1),
            selected_module: first_mod,
            ordered_modules,
            todo_ids: Vec::new(),
            tab_controls: Default::default(),
            nav_buttons: Vec::new(),
            font_ui,
            font_bold,
            bg_brush,
            sidebar_brush,
            dpi_scale: s,
        });

        let ptr_state = Box::into_raw(state);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr_state as isize);

        build_ui(&mut *ptr_state, hinst);
        switch_tab(&mut *ptr_state, (*ptr_state).active_tab);
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        hwnd
    }
}

unsafe fn build_ui(st: &mut SettingsState, hinst: HINSTANCE) {
    // Sidebar navigation buttons
    for (i, title) in TAB_TITLES.iter().enumerate() {
        let btn = create_button(
            st.hwnd,
            hinst,
            ID_NAV_BASE + i,
            title,
            14,
            20 + (i as i32) * 44,
            136,
            34,
            st.font_bold,
        );
        st.nav_buttons.push(btn);
    }

    build_tab0_general(st, hinst);
    build_tab1_modules(st, hinst);
    build_tab2_lyrics_stock(st, hinst);
    build_tab3_ai(st, hinst);
    build_tab4_wechat(st, hinst);
    build_tab5_todo(st, hinst);
}

unsafe fn build_tab0_general(st: &mut SettingsState, hinst: HINSTANCE) {
    let x = 180;
    let c = &mut st.tab_controls[0];
    c.push(create_label(st.hwnd, hinst, "常规与任务栏停靠设置", x, 18, 300, 24, st.font_bold));

    c.push(create_label(st.hwnd, hinst, "停靠模式:", x, 54, 90, 22, st.font_ui));
    let cb_dock = create_combo(st.hwnd, hinst, ID_T0_DOCK_MODE, x + 95, 50, 210, 120, st.font_ui);
    combo_add_items(cb_dock, &["任务栏内嵌 (SetParent 优先)", "任务栏悬浮覆盖 (Overlay)"]);
    combo_set_sel(
        cb_dock,
        match st.cfg.bar.dock_mode {
            DockMode::Embedded => 0,
            DockMode::Overlay => 1,
        },
    );
    c.push(cb_dock);

    c.push(create_label(st.hwnd, hinst, "对齐锚点:", x + 325, 54, 70, 22, st.font_ui));
    let cb_anchor = create_combo(st.hwnd, hinst, ID_T0_ANCHOR, x + 398, 50, 145, 120, st.font_ui);
    combo_add_items(cb_anchor, &["自动左侧空白", "系统托盘左侧", "自定义拖拽"]);
    combo_set_sel(
        cb_anchor,
        match st.cfg.bar.anchor {
            BarAnchor::LeftAuto => 0,
            BarAnchor::RightBeforeTray => 1,
            BarAnchor::Custom => 2,
        },
    );
    c.push(cb_anchor);

    c.push(create_label(st.hwnd, hinst, "宽度(px):", x, 92, 70, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T0_WIDTH, &st.cfg.bar.width.to_string(), x + 72, 88, 70, 24, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "高度(px):", x + 158, 92, 70, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T0_HEIGHT, &st.cfg.bar.height.to_string(), x + 230, 88, 60, 24, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "水平偏移:", x + 306, 92, 70, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T0_OFFSET_X, &st.cfg.bar.offset_x.to_string(), x + 378, 88, 70, 24, st.font_ui));

    c.push(create_label(st.hwnd, hinst, "展示布局:", x, 130, 75, 22, st.font_ui));
    let cb_layout = create_combo(st.hwnd, hinst, ID_T0_LAYOUT, x + 78, 126, 175, 120, st.font_ui);
    combo_add_items(cb_layout, &["单槽模块化轮播", "多槽并排展示"]);
    combo_set_sel(
        cb_layout,
        match st.cfg.bar.layout_mode {
            LayoutMode::Carousel => 0,
            LayoutMode::MultiSlot => 1,
        },
    );
    c.push(cb_layout);

    c.push(create_label(st.hwnd, hinst, "并排槽位:", x + 270, 130, 70, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T0_SLOTS, &st.cfg.bar.slot_count.to_string(), x + 342, 126, 50, 24, st.font_ui));

    c.push(create_label(st.hwnd, hinst, "主题配色:", x, 168, 75, 22, st.font_ui));
    let cb_theme = create_combo(st.hwnd, hinst, ID_T0_THEME, x + 78, 164, 130, 120, st.font_ui);
    combo_add_items(cb_theme, &["跟随任务栏 (自动)", "深色任务栏", "浅色任务栏"]);
    combo_set_sel(
        cb_theme,
        match st.cfg.appearance.theme {
            ThemeMode::Auto => 0,
            ThemeMode::Dark => 1,
            ThemeMode::Light => 2,
        },
    );
    c.push(cb_theme);

    c.push(create_label(st.hwnd, hinst, "字号:", x + 216, 168, 40, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T0_FONT_SIZE, &format!("{:.0}", st.cfg.appearance.font_size), x + 258, 164, 46, 24, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "背景透明度(0=无背景):", x + 312, 168, 148, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T0_BG_ALPHA, &st.cfg.appearance.bg_opacity.to_string(), x + 462, 164, 52, 24, st.font_ui));

    c.push(create_checkbox(st.hwnd, hinst, ID_T0_SHOW_BADGE, "显示彩色模块徽章标签", x, 208, 220, 24, st.cfg.appearance.show_module_badge, st.font_ui));
    c.push(create_checkbox(st.hwnd, hinst, ID_T0_PAUSE_HOVER, "鼠标悬停时暂停轮播与滚动", x + 240, 208, 240, 24, st.cfg.bar.pause_on_hover, st.font_ui));
    c.push(create_checkbox(st.hwnd, hinst, ID_T0_HIDE_FS, "全屏应用时自动隐藏", x, 240, 220, 24, st.cfg.bar.hide_in_fullscreen, st.font_ui));
    c.push(create_checkbox(st.hwnd, hinst, ID_T0_ALLOW_DRAG, "允许 Alt+左键拖拽微调位置 & 边缘调宽", x + 240, 240, 280, 24, st.cfg.bar.allow_drag, st.font_ui));
    c.push(create_checkbox(st.hwnd, hinst, ID_T0_AUTOSTART, "随 Windows 开机自动启动", x, 272, 240, 24, autostart::is_autostart_enabled(), st.font_ui));

    c.push(create_label(
        st.hwnd,
        hinst,
        "提示：在任务栏信息条上滚动鼠标滚轮可手动切换模块；中键可暂停/恢复轮播；按住 Alt+左键可水平拖动。",
        x,
        320,
        540,
        40,
        st.font_ui,
    ));

    c.push(create_button(st.hwnd, hinst, ID_T0_APPLY, "应用并保存常规设置", x, 460, 175, 34, st.font_bold));
    c.push(create_button(st.hwnd, hinst, ID_T0_EXPORT, "导出配置 TOML...", x + 195, 460, 140, 34, st.font_ui));
    c.push(create_button(st.hwnd, hinst, ID_T0_IMPORT, "导入配置 TOML...", x + 350, 460, 140, 34, st.font_ui));
}

unsafe fn build_tab1_modules(st: &mut SettingsState, hinst: HINSTANCE) {
    let x = 180;
    let c = &mut st.tab_controls[1];
    c.push(create_label(st.hwnd, hinst, "模块展示顺序与独立滚动播放配置", x, 18, 360, 24, st.font_bold));

    c.push(create_checkbox(st.hwnd, hinst, ID_T1_CAROUSEL_EN, "开启全局模块轮播", x, 50, 160, 24, st.cfg.scroll.carousel_enabled, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "切换动效:", x + 175, 54, 65, 22, st.font_ui));
    let cb_tr = create_combo(st.hwnd, hinst, ID_T1_TRANSITION, x + 242, 50, 110, 100, st.font_ui);
    combo_add_items(cb_tr, &["向上滑入", "淡入淡出", "无动画"]);
    combo_set_sel(
        cb_tr,
        match st.cfg.scroll.transition {
            TransitionStyle::SlideUp => 0,
            TransitionStyle::Fade => 1,
            TransitionStyle::None => 2,
        },
    );
    c.push(cb_tr);
    c.push(create_label(st.hwnd, hinst, "时长(ms):", x + 365, 54, 68, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T1_TRANS_MS, &st.cfg.scroll.transition_ms.to_string(), x + 435, 50, 60, 24, st.font_ui));

    // Left: ordered module list
    let s = st.dpi_scale;
    let lb = CreateWindowExW(
        WS_EX_CLIENTEDGE,
        to_wide("LISTBOX").as_ptr(),
        ptr::null(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_VSCROLL | LBS_NOTIFY as u32,
        sc(x, s),
        sc(88, s),
        sc(215, s),
        sc(270, s),
        st.hwnd,
        ID_T1_MOD_LIST as _,
        hinst,
        ptr::null(),
    );
    SendMessageW(lb, WM_SETFONT, st.font_ui as WPARAM, 1);
    c.push(lb);

    c.push(create_button(st.hwnd, hinst, ID_T1_MOVE_UP, "上移排序", x, 366, 100, 30, st.font_ui));
    c.push(create_button(st.hwnd, hinst, ID_T1_MOVE_DOWN, "下移排序", x + 115, 366, 100, 30, st.font_ui));

    // Right: per-module scroll controls
    let rx = x + 235;
    c.push(create_checkbox(st.hwnd, hinst, ID_T1_M_ENABLED, "启用当前模块", rx, 88, 150, 22, true, st.font_bold));
    c.push(create_checkbox(st.hwnd, hinst, ID_T1_M_CAROUSEL, "加入全局轮播队列", rx + 155, 88, 150, 22, true, st.font_ui));
    c.push(create_checkbox(st.hwnd, hinst, ID_T1_M_SKIP_EMPTY, "无内容时自动跳过", rx, 118, 150, 22, true, st.font_ui));
    c.push(create_checkbox(st.hwnd, hinst, ID_T1_M_MARQUEE, "启用横向跑马灯滚动", rx + 155, 118, 160, 22, true, st.font_ui));

    c.push(create_label(st.hwnd, hinst, "滚动模式:", rx, 154, 70, 22, st.font_ui));
    let cb_sc = create_combo(st.hwnd, hinst, ID_T1_M_SCROLL_STYLE, rx + 75, 150, 210, 120, st.font_ui);
    combo_add_items(cb_sc, &["超宽自动跑马灯", "连续走马灯滚动带", "静态截断省略(...)"]);
    c.push(cb_sc);

    c.push(create_label(st.hwnd, hinst, "轮播停留(秒):", rx, 192, 95, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T1_M_DWELL, "10", rx + 100, 188, 65, 24, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "滚动速度(px/s):", rx + 175, 192, 102, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T1_M_SPEED, "38", rx + 278, 188, 52, 24, st.font_ui));

    c.push(create_label(st.hwnd, hinst, "首尾停顿(ms):", rx, 228, 95, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T1_M_PAUSE_MS, "1000", rx + 100, 224, 65, 24, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "条目切换(秒):", rx + 175, 228, 102, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T1_M_ITEM_CYCLE, "5", rx + 278, 224, 52, 24, st.font_ui));

    c.push(create_checkbox(st.hwnd, hinst, ID_T1_M_INTR_EN, "新事件高优抢占展示", rx, 266, 170, 22, false, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "抢占时长(秒):", rx + 175, 268, 95, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T1_M_INTR_SECS, "8", rx + 278, 264, 52, 24, st.font_ui));

    c.push(create_button(st.hwnd, hinst, ID_T1_APPLY, "保存并应用当前模块与滚动配置", x, 460, 240, 34, st.font_bold));

    refresh_module_listbox(st);
    populate_selected_module_fields(st);
}

unsafe fn build_tab2_lyrics_stock(st: &mut SettingsState, hinst: HINSTANCE) {
    let x = 180;
    let c = &mut st.tab_controls[2];
    c.push(create_label(st.hwnd, hinst, "网易云歌词设置", x, 18, 260, 24, st.font_bold));
    c.push(create_checkbox(st.hwnd, hinst, ID_T2_LRC_TRANS, "显示中文翻译歌词（若有）", x, 50, 220, 22, st.cfg.modules.lyrics.show_translation, st.font_ui));
    c.push(create_checkbox(st.hwnd, hinst, ID_T2_LRC_NETEASE_ONLY, "仅监听网易云音乐（忽略浏览器媒体）", x + 230, 50, 280, 22, st.cfg.modules.lyrics.prefer_netease_only, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "时间轴偏移(ms，正数提前):", x, 86, 180, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T2_LRC_OFFSET, &st.cfg.modules.lyrics.lyric_offset_ms.to_string(), x + 185, 82, 80, 24, st.font_ui));
    c.push(create_button(st.hwnd, hinst, ID_T2_LRC_CLEAR_CACHE, "清空本地歌词缓存", x + 285, 80, 145, 28, st.font_ui));

    c.push(create_label(st.hwnd, hinst, "股票行情设置（A股 / 港股 / 美股）", x, 134, 340, 24, st.font_bold));
    c.push(create_label(st.hwnd, hinst, "自选股代码（逗号分隔，如 sh000001,sz399001,hk00700,usNVDA）:", x, 166, 520, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T2_STK_SYMBOLS, &st.cfg.modules.stock.symbols.join(","), x, 190, 535, 26, st.font_ui));

    c.push(create_label(st.hwnd, hinst, "简称别名映射（格式 code=别名，逗号分隔）:", x, 230, 420, 22, st.font_ui));
    let alias_str: Vec<String> = st
        .cfg
        .modules
        .stock
        .aliases
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    c.push(create_edit(st.hwnd, hinst, ID_T2_STK_ALIASES, &alias_str.join(","), x, 254, 535, 26, st.font_ui));

    c.push(create_label(st.hwnd, hinst, "涨跌配色:", x, 298, 70, 22, st.font_ui));
    let cb_sc = create_combo(st.hwnd, hinst, ID_T2_STK_SCHEME, x + 76, 294, 175, 100, st.font_ui);
    combo_add_items(cb_sc, &["红涨绿跌 (A股/港股习惯)", "绿涨红跌 (美股习惯)"]);
    combo_set_sel(
        cb_sc,
        match st.cfg.modules.stock.color_scheme {
            StockColorScheme::Cn => 0,
            StockColorScheme::Us => 1,
        },
    );
    c.push(cb_sc);

    c.push(create_label(st.hwnd, hinst, "刷新间隔(秒):", x + 275, 298, 95, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T2_STK_REFRESH, &st.cfg.modules.stock.refresh_secs.to_string(), x + 375, 294, 65, 24, st.font_ui));

    c.push(create_button(st.hwnd, hinst, ID_T2_APPLY, "保存并应用歌词与股票设置", x, 460, 220, 34, st.font_bold));
}

unsafe fn build_tab3_ai(st: &mut SettingsState, hinst: HINSTANCE) {
    let x = 180;
    let c = &mut st.tab_controls[3];
    c.push(create_label(st.hwnd, hinst, "AI 任务执行过程自动探测", x, 18, 300, 24, st.font_bold));

    let ai = &st.cfg.modules.ai_tasks;
    c.push(create_checkbox(st.hwnd, hinst, ID_T3_AI_AGY, "Antigravity (本地会话/焦点步骤)", x, 50, 250, 22, ai.watch_antigravity, st.font_ui));
    c.push(create_checkbox(st.hwnd, hinst, ID_T3_AI_CURSOR, "Cursor (Agent Worker 活跃监控)", x + 265, 50, 260, 22, ai.watch_cursor, st.font_ui));
    c.push(create_checkbox(st.hwnd, hinst, ID_T3_AI_QODER, "Qoder CN IDE (ChatEditing 监控)", x, 80, 250, 22, ai.watch_qoder, st.font_ui));
    c.push(create_checkbox(st.hwnd, hinst, ID_T3_AI_DSH, "DeepSeek Harness (窗口与操作日志)", x + 265, 80, 260, 22, ai.watch_deepseek_harness, st.font_ui));
    c.push(create_checkbox(st.hwnd, hinst, ID_T3_AI_IDLE, "也展示当前处于空闲状态的已打开 AI 工具", x, 112, 310, 22, ai.show_idle_tools, st.font_ui));

    c.push(create_label(st.hwnd, hinst, "活跃判定窗口(秒):", x, 146, 130, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T3_AI_WINDOW, &ai.active_window_secs.to_string(), x + 135, 142, 70, 24, st.font_ui));

    c.push(create_label(st.hwnd, hinst, "内置本地 HTTP Hook 上报服务（实时精确步骤/进度）", x, 190, 420, 24, st.font_bold));
    c.push(create_checkbox(st.hwnd, hinst, ID_T3_API_EN, "启用本地 HTTP API (127.0.0.1)", x, 222, 230, 22, st.cfg.local_api.enabled, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "端口:", x + 245, 224, 42, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T3_API_PORT, &st.cfg.local_api.port.to_string(), x + 290, 220, 70, 24, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "Token(可选):", x, 258, 90, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T3_API_TOKEN, &st.cfg.local_api.auth_token, x + 95, 254, 265, 24, st.font_ui));

    let sample = format!(
        "PowerShell Hook 示例:\r\nInvoke-RestMethod -Method Post -Uri http://127.0.0.1:{}/api/ai/status `\r\n  -ContentType 'application/json; charset=utf-8' `\r\n  -Body '{{\"tool\":\"cursor\",\"task\":\"重构模块\",\"step\":\"运行 cargo test\",\"status\":\"running\",\"progress\":75}}'",
        st.cfg.local_api.port
    );
    let s = st.dpi_scale;
    let ro_edit = CreateWindowExW(
        WS_EX_CLIENTEDGE,
        to_wide("EDIT").as_ptr(),
        to_wide(&sample).as_ptr(),
        WS_CHILD | WS_VISIBLE | ES_MULTILINE as u32 | ES_READONLY as u32 | WS_VSCROLL,
        sc(x, s),
        sc(294, s),
        sc(535, s),
        sc(110, s),
        st.hwnd,
        0 as _,
        hinst,
        ptr::null(),
    );
    SendMessageW(ro_edit, WM_SETFONT, st.font_ui as WPARAM, 1);
    c.push(ro_edit);

    c.push(create_button(st.hwnd, hinst, ID_T3_APPLY, "保存并应用 AI 设置", x, 460, 170, 34, st.font_bold));
    c.push(create_button(st.hwnd, hinst, ID_T3_TEST_AI, "推送一条模拟 AI 任务测试", x + 190, 460, 200, 34, st.font_ui));
}

unsafe fn build_tab4_wechat(st: &mut SettingsState, hinst: HINSTANCE) {
    let x = 180;
    let c = &mut st.tab_controls[4];
    c.push(create_label(st.hwnd, hinst, "微信系统通知捕获与隐私设置", x, 18, 320, 24, st.font_bold));

    c.push(create_label(st.hwnd, hinst, "隐私显示模式:", x, 56, 95, 22, st.font_ui));
    let cb_p = create_combo(st.hwnd, hinst, ID_T4_WX_PRIVACY, x + 100, 52, 240, 120, st.font_ui);
    combo_add_items(
        cb_p,
        &[
            "完整预览 (发件人: 消息摘要)",
            "仅显示发件人 (隐藏消息正文)",
            "仅显示未读数量 (高度隐私)",
        ],
    );
    combo_set_sel(
        cb_p,
        match st.cfg.modules.wechat.privacy_mode {
            PrivacyMode::Full => 0,
            PrivacyMode::SenderOnly => 1,
            PrivacyMode::CountOnly => 2,
        },
    );
    c.push(cb_p);

    c.push(create_label(st.hwnd, hinst, "正文最大显示字数:", x, 98, 125, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T4_WX_MAXCHARS, &st.cfg.modules.wechat.max_preview_chars.to_string(), x + 130, 94, 70, 24, st.font_ui));

    c.push(create_label(st.hwnd, hinst, "未读自动过期(分钟):", x, 136, 125, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T4_WX_EXPIRE, &st.cfg.modules.wechat.auto_expire_mins.to_string(), x + 130, 132, 70, 24, st.font_ui));

    c.push(create_label(
        st.hwnd,
        hinst,
        "说明：本模块以只读快照方式监听 Windows 系统通知库 (wpndatabase.db)，不触碰微信本地加密数据库。\r\n请确保微信设置中已开启「新消息通知」，点击任务栏微信条将自动置前微信窗口并标记已读。",
        x,
        182,
        530,
        56,
        st.font_ui,
    ));

    c.push(create_button(st.hwnd, hinst, ID_T4_APPLY, "保存并应用微信设置", x, 460, 175, 34, st.font_bold));
    c.push(create_button(st.hwnd, hinst, ID_T4_WX_TEST, "发送一条测试微信通知", x + 195, 460, 175, 34, st.font_ui));
    c.push(create_button(st.hwnd, hinst, ID_T4_WX_CLEAR, "清空未读提示", x + 385, 460, 130, 34, st.font_ui));
}

unsafe fn build_tab5_todo(st: &mut SettingsState, hinst: HINSTANCE) {
    let x = 180;
    let c = &mut st.tab_controls[5];
    c.push(create_label(st.hwnd, hinst, "待办事项与定时提醒管理", x, 18, 280, 24, st.font_bold));
    c.push(create_checkbox(st.hwnd, hinst, ID_T5_TODO_SOUND, "到点提醒时播放提示音", x + 320, 18, 200, 22, st.cfg.modules.todo.play_sound_on_due, st.font_ui));

    let s = st.dpi_scale;
    let lb = CreateWindowExW(
        WS_EX_CLIENTEDGE,
        to_wide("LISTBOX").as_ptr(),
        ptr::null(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_VSCROLL | LBS_NOTIFY as u32,
        sc(x, s),
        sc(50, s),
        sc(535, s),
        sc(215, s),
        st.hwnd,
        ID_T5_TODO_LIST as _,
        hinst,
        ptr::null(),
    );
    SendMessageW(lb, WM_SETFONT, st.font_ui as WPARAM, 1);
    c.push(lb);

    c.push(create_button(st.hwnd, hinst, ID_T5_TODO_DONE, "✔ 标记完成", x, 274, 120, 30, st.font_ui));
    c.push(create_button(st.hwnd, hinst, ID_T5_TODO_SNOOZE, "⏰ 延后 10 分钟", x + 132, 274, 135, 30, st.font_ui));
    c.push(create_button(st.hwnd, hinst, ID_T5_TODO_DEL, "删除选中", x + 279, 274, 100, 30, st.font_ui));

    c.push(create_label(st.hwnd, hinst, "新增待办标题:", x, 326, 95, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T5_TODO_TITLE, "", x + 100, 322, 435, 26, st.font_ui));

    c.push(create_label(st.hwnd, hinst, "提醒时间(选填):", x, 364, 98, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T5_TODO_DUE, "18:00", x + 100, 360, 145, 26, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "(如 18:30 或 2026-12-31 09:00)", x + 252, 364, 240, 22, st.font_ui));

    c.push(create_label(st.hwnd, hinst, "优先级:", x, 402, 55, 22, st.font_ui));
    let cb_pr = create_combo(st.hwnd, hinst, ID_T5_TODO_PRIO, x + 60, 398, 100, 100, st.font_ui);
    combo_add_items(cb_pr, &["普通", "高优先级", "低优先级"]);
    combo_set_sel(cb_pr, 0);
    c.push(cb_pr);

    c.push(create_label(st.hwnd, hinst, "重复周期:", x + 180, 402, 70, 22, st.font_ui));
    let cb_rp = create_combo(st.hwnd, hinst, ID_T5_TODO_REPEAT, x + 254, 398, 120, 100, st.font_ui);
    combo_add_items(cb_rp, &["不重复", "每天重复", "工作日重复"]);
    combo_set_sel(cb_rp, 0);
    c.push(cb_rp);

    c.push(create_button(st.hwnd, hinst, ID_T5_TODO_ADD, "＋ 添加待办事项", x, 460, 170, 34, st.font_bold));

    refresh_todo_listbox(st);
}

unsafe fn switch_tab(st: &mut SettingsState, tab: usize) {
    st.active_tab = tab.min(TAB_COUNT - 1);
    for (idx, ctrls) in st.tab_controls.iter().enumerate() {
        let cmd = if idx == st.active_tab { SW_SHOW } else { SW_HIDE };
        for &h in ctrls {
            ShowWindow(h, cmd);
        }
    }
    if st.active_tab == 5 {
        refresh_todo_listbox(st);
    }
}

unsafe fn refresh_module_listbox(st: &mut SettingsState) {
    let Some(lb) = find_ctrl(st, 1, ID_T1_MOD_LIST) else {
        return;
    };
    SendMessageW(lb, LB_RESETCONTENT, 0, 0);
    st.ordered_modules = st.cfg.ordered_modules();
    let mut sel_idx = 0usize;
    for (i, &m) in st.ordered_modules.iter().enumerate() {
        let pb = st.cfg.playback(m);
        let tag = if pb.enabled { "开" } else { "关" };
        let label = format!("[{tag}] {} ({}s)", m.display_name(), pb.dwell_secs);
        let w = to_wide(&label);
        SendMessageW(lb, LB_ADDSTRING, 0, w.as_ptr() as LPARAM);
        if m == st.selected_module {
            sel_idx = i;
        }
    }
    SendMessageW(lb, LB_SETCURSEL, sel_idx, 0);
}

unsafe fn populate_selected_module_fields(st: &SettingsState) {
    let pb = st.cfg.playback(st.selected_module);
    set_checked(st, 1, ID_T1_M_ENABLED, pb.enabled);
    set_checked(st, 1, ID_T1_M_CAROUSEL, pb.include_in_carousel);
    set_checked(st, 1, ID_T1_M_SKIP_EMPTY, pb.skip_when_empty);
    set_checked(st, 1, ID_T1_M_MARQUEE, pb.marquee_enabled);
    set_checked(st, 1, ID_T1_M_INTR_EN, pb.interrupt_on_event);
    if let Some(cb) = find_ctrl(st, 1, ID_T1_M_SCROLL_STYLE) {
        combo_set_sel(
            cb,
            match pb.scroll_style {
                ScrollStyle::MarqueeIfOverflow => 0,
                ScrollStyle::ContinuousTicker => 1,
                ScrollStyle::StaticEllipsis => 2,
            },
        );
    }
    set_edit_text(st, 1, ID_T1_M_DWELL, &pb.dwell_secs.to_string());
    set_edit_text(st, 1, ID_T1_M_SPEED, &format!("{:.0}", pb.marquee_speed_px_s));
    set_edit_text(st, 1, ID_T1_M_PAUSE_MS, &pb.marquee_pause_ms.to_string());
    set_edit_text(st, 1, ID_T1_M_ITEM_CYCLE, &pb.item_cycle_secs.to_string());
    set_edit_text(st, 1, ID_T1_M_INTR_SECS, &pb.interrupt_secs.to_string());
}

unsafe fn read_selected_module_fields_into_cfg(st: &mut SettingsState) {
    let enabled = get_checked(st, 1, ID_T1_M_ENABLED);
    let carousel = get_checked(st, 1, ID_T1_M_CAROUSEL);
    let skip_empty = get_checked(st, 1, ID_T1_M_SKIP_EMPTY);
    let marquee = get_checked(st, 1, ID_T1_M_MARQUEE);
    let intr_en = get_checked(st, 1, ID_T1_M_INTR_EN);
    let style = match find_ctrl(st, 1, ID_T1_M_SCROLL_STYLE)
        .map(|h| combo_get_sel(h))
        .unwrap_or(0)
    {
        1 => ScrollStyle::ContinuousTicker,
        2 => ScrollStyle::StaticEllipsis,
        _ => ScrollStyle::MarqueeIfOverflow,
    };
    let dwell = get_edit_u32(st, 1, ID_T1_M_DWELL, 10);
    let speed = get_edit_f32(st, 1, ID_T1_M_SPEED, 38.0);
    let pause_ms = get_edit_u32(st, 1, ID_T1_M_PAUSE_MS, 1000);
    let item_cycle = get_edit_u32(st, 1, ID_T1_M_ITEM_CYCLE, 5);
    let intr_secs = get_edit_u32(st, 1, ID_T1_M_INTR_SECS, 8);

    let pb = st.cfg.playback_mut(st.selected_module);
    pb.enabled = enabled;
    pb.include_in_carousel = carousel;
    pb.skip_when_empty = skip_empty;
    pb.marquee_enabled = marquee;
    pb.scroll_style = style;
    pb.dwell_secs = dwell;
    pb.marquee_speed_px_s = speed;
    pb.marquee_pause_ms = pause_ms;
    pb.item_cycle_secs = item_cycle;
    pb.interrupt_on_event = intr_en;
    pb.interrupt_secs = intr_secs;

    st.cfg.scroll.carousel_enabled = get_checked(st, 1, ID_T1_CAROUSEL_EN);
    st.cfg.scroll.transition = match find_ctrl(st, 1, ID_T1_TRANSITION)
        .map(|h| combo_get_sel(h))
        .unwrap_or(0)
    {
        1 => TransitionStyle::Fade,
        2 => TransitionStyle::None,
        _ => TransitionStyle::SlideUp,
    };
    st.cfg.scroll.transition_ms = get_edit_u32(st, 1, ID_T1_TRANS_MS, 240);
}

unsafe fn refresh_todo_listbox(st: &mut SettingsState) {
    let Some(lb) = find_ctrl(st, 5, ID_T5_TODO_LIST) else {
        return;
    };
    SendMessageW(lb, LB_RESETCONTENT, 0, 0);
    st.todo_ids.clear();
    for item in st.runtime.todo_store.list_all() {
        let status = if item.done { "[已完成]" } else { "[待办]" };
        let due = if item.due_at.is_empty() {
            String::new()
        } else {
            format!(" [{}]", item.due_at)
        };
        let rep = match item.repeat {
            TodoRepeat::None => "",
            TodoRepeat::Daily => " (每天)",
            TodoRepeat::Weekdays => " (工作日)",
        };
        let line = format!("{status}{due} {}{rep}", item.title);
        let w = to_wide(&line);
        SendMessageW(lb, LB_ADDSTRING, 0, w.as_ptr() as LPARAM);
        st.todo_ids.push(item.id);
    }
}

unsafe extern "system" fn settings_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SettingsState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let st = &mut *ptr;

    match msg {
        WM_ERASEBKGND => {
            let hdc = wparam as HDC;
            let mut rc = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            GetClientRect(hwnd, &mut rc);
            FillRect(hdc, &rc, st.bg_brush);
            let side_rc = RECT {
                left: 0,
                top: 0,
                right: sc(164, st.dpi_scale),
                bottom: rc.bottom,
            };
            FillRect(hdc, &side_rc, st.sidebar_brush);
            1
        }
        WM_CTLCOLORSTATIC => {
            let hdc = wparam as HDC;
            SetBkMode(hdc, TRANSPARENT as i32);
            SetTextColor(hdc, 0x001E_2430 as COLORREF);
            st.bg_brush as isize
        }
        WM_COMMAND => {
            let id = wparam & 0xFFFF;
            let code = ((wparam >> 16) & 0xFFFF) as u16;
            handle_command(st, id, code);
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            let boxed = Box::from_raw(ptr);
            (boxed.on_closed)();
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn handle_command(st: &mut SettingsState, id: usize, code: u16) {
    if (ID_NAV_BASE..ID_NAV_BASE + TAB_COUNT).contains(&id) {
        switch_tab(st, id - ID_NAV_BASE);
        return;
    }

    match id {
        ID_T0_APPLY => {
            st.cfg.bar.dock_mode = match find_ctrl(st, 0, ID_T0_DOCK_MODE)
                .map(|h| combo_get_sel(h))
                .unwrap_or(0)
            {
                1 => DockMode::Overlay,
                _ => DockMode::Embedded,
            };
            st.cfg.bar.anchor = match find_ctrl(st, 0, ID_T0_ANCHOR)
                .map(|h| combo_get_sel(h))
                .unwrap_or(0)
            {
                1 => BarAnchor::RightBeforeTray,
                2 => BarAnchor::Custom,
                _ => BarAnchor::LeftAuto,
            };
            st.cfg.bar.width = get_edit_i32(st, 0, ID_T0_WIDTH, 380);
            st.cfg.bar.height = get_edit_i32(st, 0, ID_T0_HEIGHT, 32);
            st.cfg.bar.offset_x = get_edit_i32(st, 0, ID_T0_OFFSET_X, 10);
            st.cfg.bar.layout_mode = match find_ctrl(st, 0, ID_T0_LAYOUT)
                .map(|h| combo_get_sel(h))
                .unwrap_or(0)
            {
                1 => LayoutMode::MultiSlot,
                _ => LayoutMode::Carousel,
            };
            st.cfg.bar.slot_count = get_edit_u32(st, 0, ID_T0_SLOTS, 2) as usize;
            st.cfg.appearance.theme = match find_ctrl(st, 0, ID_T0_THEME)
                .map(|h| combo_get_sel(h))
                .unwrap_or(0)
            {
                1 => ThemeMode::Dark,
                2 => ThemeMode::Light,
                _ => ThemeMode::Auto,
            };
            st.cfg.appearance.font_size = get_edit_f32(st, 0, ID_T0_FONT_SIZE, 13.0);
            st.cfg.appearance.bg_opacity = get_edit_u32(st, 0, ID_T0_BG_ALPHA, 150).min(255) as u8;
            st.cfg.appearance.show_module_badge = get_checked(st, 0, ID_T0_SHOW_BADGE);
            st.cfg.bar.pause_on_hover = get_checked(st, 0, ID_T0_PAUSE_HOVER);
            st.cfg.bar.hide_in_fullscreen = get_checked(st, 0, ID_T0_HIDE_FS);
            st.cfg.bar.allow_drag = get_checked(st, 0, ID_T0_ALLOW_DRAG);
            let _ = autostart::set_autostart(get_checked(st, 0, ID_T0_AUTOSTART));
            st.cfg.sanitize();
            (st.on_apply)(st.cfg.clone());
            show_info(st.hwnd, "常规与停靠设置已应用并保存。");
        }
        ID_T0_EXPORT => {
            if let Some(p) = pick_export_toml(st.hwnd) {
                match st.cfg.export_to_path(&p) {
                    Ok(()) => show_info(st.hwnd, "配置导出成功！"),
                    Err(e) => show_info(st.hwnd, &e),
                }
            }
        }
        ID_T0_IMPORT => {
            if let Some(p) = pick_import_toml(st.hwnd) {
                match AppConfig::import_from_path(&p) {
                    Ok(new_cfg) => {
                        st.cfg = new_cfg.clone();
                        (st.on_apply)(new_cfg);
                        refresh_module_listbox(st);
                        populate_selected_module_fields(st);
                        show_info(st.hwnd, "配置已导入并立即生效！");
                    }
                    Err(e) => show_info(st.hwnd, &e),
                }
            }
        }
        ID_T1_MOD_LIST if code == 1 => {
            // LBN_SELCHANGE: save current edits in memory before switching selection
            read_selected_module_fields_into_cfg(st);
            if let Some(lb) = find_ctrl(st, 1, ID_T1_MOD_LIST) {
                let idx = SendMessageW(lb, LB_GETCURSEL, 0, 0) as isize;
                if idx >= 0 && (idx as usize) < st.ordered_modules.len() {
                    st.selected_module = st.ordered_modules[idx as usize];
                    populate_selected_module_fields(st);
                }
            }
        }
        ID_T1_MOVE_UP | ID_T1_MOVE_DOWN => {
            read_selected_module_fields_into_cfg(st);
            if let Some(pos) = st
                .ordered_modules
                .iter()
                .position(|&m| m == st.selected_module)
            {
                let target = if id == ID_T1_MOVE_UP && pos > 0 {
                    Some(pos - 1)
                } else if id == ID_T1_MOVE_DOWN && pos + 1 < st.ordered_modules.len() {
                    Some(pos + 1)
                } else {
                    None
                };
                if let Some(t) = target {
                    st.ordered_modules.swap(pos, t);
                    for (idx, &m) in st.ordered_modules.iter().enumerate() {
                        st.cfg.playback_mut(m).order = (idx + 1) as u32;
                    }
                    refresh_module_listbox(st);
                    (st.on_apply)(st.cfg.clone());
                }
            }
        }
        ID_T1_APPLY => {
            read_selected_module_fields_into_cfg(st);
            st.cfg.sanitize();
            refresh_module_listbox(st);
            (st.on_apply)(st.cfg.clone());
            show_info(st.hwnd, "模块顺序与滚动配置已应用！");
        }
        ID_T2_LRC_CLEAR_CACHE => {
            let cache_dir = st.data_dir.join("lyrics_cache");
            if let Ok(rd) = fs::read_dir(&cache_dir) {
                for ent in rd.flatten() {
                    let _ = fs::remove_file(ent.path());
                }
            }
            show_info(st.hwnd, "已清空本地歌词缓存。");
        }
        ID_T2_APPLY => {
            st.cfg.modules.lyrics.show_translation = get_checked(st, 2, ID_T2_LRC_TRANS);
            st.cfg.modules.lyrics.prefer_netease_only = get_checked(st, 2, ID_T2_LRC_NETEASE_ONLY);
            st.cfg.modules.lyrics.lyric_offset_ms = get_edit_i32(st, 2, ID_T2_LRC_OFFSET, 0) as i64;

            let sym_raw = get_edit_string(st, 2, ID_T2_STK_SYMBOLS);
            st.cfg.modules.stock.symbols = sym_raw
                .split([',', '，', ';', ' '])
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();

            let alias_raw = get_edit_string(st, 2, ID_T2_STK_ALIASES);
            let mut map = BTreeMap::new();
            for pair in alias_raw.split([',', '，', ';']) {
                if let Some((k, v)) = pair.split_once('=') {
                    let kt = k.trim();
                    let vt = v.trim();
                    if !kt.is_empty() && !vt.is_empty() {
                        map.insert(kt.to_string(), vt.to_string());
                    }
                }
            }
            st.cfg.modules.stock.aliases = map;
            st.cfg.modules.stock.color_scheme = match find_ctrl(st, 2, ID_T2_STK_SCHEME)
                .map(|h| combo_get_sel(h))
                .unwrap_or(0)
            {
                1 => StockColorScheme::Us,
                _ => StockColorScheme::Cn,
            };
            st.cfg.modules.stock.refresh_secs = get_edit_u32(st, 2, ID_T2_STK_REFRESH, 5);
            st.cfg.sanitize();
            (st.on_apply)(st.cfg.clone());
            show_info(st.hwnd, "歌词与股票设置已保存！");
        }
        ID_T3_APPLY => {
            st.cfg.modules.ai_tasks.watch_antigravity = get_checked(st, 3, ID_T3_AI_AGY);
            st.cfg.modules.ai_tasks.watch_cursor = get_checked(st, 3, ID_T3_AI_CURSOR);
            st.cfg.modules.ai_tasks.watch_qoder = get_checked(st, 3, ID_T3_AI_QODER);
            st.cfg.modules.ai_tasks.watch_deepseek_harness = get_checked(st, 3, ID_T3_AI_DSH);
            st.cfg.modules.ai_tasks.show_idle_tools = get_checked(st, 3, ID_T3_AI_IDLE);
            st.cfg.modules.ai_tasks.active_window_secs = get_edit_u32(st, 3, ID_T3_AI_WINDOW, 90) as u64;
            st.cfg.local_api.enabled = get_checked(st, 3, ID_T3_API_EN);
            st.cfg.local_api.port = get_edit_u32(st, 3, ID_T3_API_PORT, 17329).clamp(1024, 65535) as u16;
            st.cfg.local_api.auth_token = get_edit_string(st, 3, ID_T3_API_TOKEN).trim().to_string();
            st.cfg.sanitize();
            (st.on_apply)(st.cfg.clone());
            show_info(st.hwnd, "AI 监控设置已保存（修改端口需重启软件生效）。");
        }
        ID_T3_TEST_AI => {
            st.runtime.ai_hooks.upsert(
                AiHookPayload {
                    tool: "deepseek_harness".into(),
                    session_id: "demo".into(),
                    task: "任务栏插件联调".into(),
                    step: "正在执行编译检查".into(),
                    status: "running".into(),
                    progress: Some(72),
                    ttl_secs: 25,
                },
                &st.runtime.hub,
            );
            (st.on_apply)(st.cfg.clone());
        }
        ID_T4_APPLY => {
            st.cfg.modules.wechat.privacy_mode = match find_ctrl(st, 4, ID_T4_WX_PRIVACY)
                .map(|h| combo_get_sel(h))
                .unwrap_or(0)
            {
                1 => PrivacyMode::SenderOnly,
                2 => PrivacyMode::CountOnly,
                _ => PrivacyMode::Full,
            };
            st.cfg.modules.wechat.max_preview_chars = get_edit_u32(st, 4, ID_T4_WX_MAXCHARS, 36) as usize;
            st.cfg.modules.wechat.auto_expire_mins = get_edit_u32(st, 4, ID_T4_WX_EXPIRE, 30);
            st.cfg.sanitize();
            (st.on_apply)(st.cfg.clone());
            show_info(st.hwnd, "微信通知与隐私设置已保存！");
        }
        ID_T4_WX_TEST => {
            st.runtime.wechat_store.push_external(
                "文件传输助手".to_string(),
                "这是一条测试微信通知，支持隐私脱敏与跑马灯滚动！".to_string(),
                &st.runtime.hub,
            );
            (st.on_apply)(st.cfg.clone());
        }
        ID_T4_WX_CLEAR => {
            st.runtime.wechat_store.mark_all_read(&st.runtime.hub);
            (st.on_apply)(st.cfg.clone());
        }
        ID_T5_TODO_SOUND => {
            st.cfg.modules.todo.play_sound_on_due = get_checked(st, 5, ID_T5_TODO_SOUND);
            (st.on_apply)(st.cfg.clone());
        }
        ID_T5_TODO_ADD => {
            let title = get_edit_string(st, 5, ID_T5_TODO_TITLE);
            if title.trim().is_empty() {
                show_info(st.hwnd, "请输入待办标题。");
                return;
            }
            let due_at = get_edit_string(st, 5, ID_T5_TODO_DUE);
            let priority = match find_ctrl(st, 5, ID_T5_TODO_PRIO)
                .map(|h| combo_get_sel(h))
                .unwrap_or(0)
            {
                1 => TodoPriority::High,
                2 => TodoPriority::Low,
                _ => TodoPriority::Normal,
            };
            let repeat = match find_ctrl(st, 5, ID_T5_TODO_REPEAT)
                .map(|h| combo_get_sel(h))
                .unwrap_or(0)
            {
                1 => TodoRepeat::Daily,
                2 => TodoRepeat::Weekdays,
                _ => TodoRepeat::None,
            };
            st.runtime.todo_store.add_todo(
                TodoInput {
                    title,
                    due_at,
                    priority,
                    repeat,
                },
                &st.runtime.hub,
            );
            set_edit_text(st, 5, ID_T5_TODO_TITLE, "");
            refresh_todo_listbox(st);
            (st.on_apply)(st.cfg.clone());
        }
        ID_T5_TODO_DONE | ID_T5_TODO_SNOOZE | ID_T5_TODO_DEL => {
            if let Some(lb) = find_ctrl(st, 5, ID_T5_TODO_LIST) {
                let idx = SendMessageW(lb, LB_GETCURSEL, 0, 0) as isize;
                if idx >= 0 && (idx as usize) < st.todo_ids.len() {
                    let tid = st.todo_ids[idx as usize].clone();
                    if id == ID_T5_TODO_DONE {
                        st.runtime.todo_store.complete_todo(&tid, &st.runtime.hub);
                    } else if id == ID_T5_TODO_SNOOZE {
                        st.runtime.todo_store.snooze_todo(&tid, 10, &st.runtime.hub);
                    } else {
                        st.runtime.todo_store.delete_todo(&tid, &st.runtime.hub);
                    }
                    refresh_todo_listbox(st);
                    (st.on_apply)(st.cfg.clone());
                }
            }
        }
        _ => {}
    }
}

unsafe fn find_ctrl(st: &SettingsState, tab: usize, id: usize) -> Option<HWND> {
    for &h in &st.tab_controls[tab] {
        let cid = windows_sys::Win32::UI::WindowsAndMessaging::GetDlgCtrlID(h) as usize;
        if cid == id {
            return Some(h);
        }
    }
    None
}

#[inline]
fn sc(dip: i32, scale: f32) -> i32 {
    (dip as f32 * scale).round() as i32
}

#[allow(clippy::too_many_arguments)]
unsafe fn create_label(
    parent: HWND,
    hinst: HINSTANCE,
    text: &str,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    font: HFONT,
) -> HWND {
    let s = dpi_scale_for_hwnd(parent);
    let hw = CreateWindowExW(
        0,
        to_wide("STATIC").as_ptr(),
        to_wide(text).as_ptr(),
        WS_CHILD | WS_VISIBLE,
        sc(x, s),
        sc(y, s),
        sc(w, s),
        sc(h, s),
        parent,
        0 as _,
        hinst,
        ptr::null(),
    );
    SendMessageW(hw, WM_SETFONT, font as WPARAM, 1);
    hw
}

#[allow(clippy::too_many_arguments)]
unsafe fn create_button(
    parent: HWND,
    hinst: HINSTANCE,
    id: usize,
    text: &str,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    font: HFONT,
) -> HWND {
    let s = dpi_scale_for_hwnd(parent);
    let hw = CreateWindowExW(
        0,
        to_wide("BUTTON").as_ptr(),
        to_wide(text).as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
        sc(x, s),
        sc(y, s),
        sc(w, s),
        sc(h, s),
        parent,
        id as _,
        hinst,
        ptr::null(),
    );
    SendMessageW(hw, WM_SETFONT, font as WPARAM, 1);
    hw
}

#[allow(clippy::too_many_arguments)]
unsafe fn create_checkbox(
    parent: HWND,
    hinst: HINSTANCE,
    id: usize,
    text: &str,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    checked: bool,
    font: HFONT,
) -> HWND {
    let s = dpi_scale_for_hwnd(parent);
    let hw = CreateWindowExW(
        0,
        to_wide("BUTTON").as_ptr(),
        to_wide(text).as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX as u32,
        sc(x, s),
        sc(y, s),
        sc(w, s),
        sc(h, s),
        parent,
        id as _,
        hinst,
        ptr::null(),
    );
    SendMessageW(hw, WM_SETFONT, font as WPARAM, 1);
    SendMessageW(hw, BM_SETCHECK, if checked { 1 } else { 0 }, 0);
    hw
}

#[allow(clippy::too_many_arguments)]
unsafe fn create_edit(
    parent: HWND,
    hinst: HINSTANCE,
    id: usize,
    text: &str,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    font: HFONT,
) -> HWND {
    let s = dpi_scale_for_hwnd(parent);
    let hw = CreateWindowExW(
        WS_EX_CLIENTEDGE,
        to_wide("EDIT").as_ptr(),
        to_wide(text).as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL as u32,
        sc(x, s),
        sc(y, s),
        sc(w, s),
        sc(h, s),
        parent,
        id as _,
        hinst,
        ptr::null(),
    );
    SendMessageW(hw, WM_SETFONT, font as WPARAM, 1);
    hw
}

#[allow(clippy::too_many_arguments)]
unsafe fn create_combo(
    parent: HWND,
    hinst: HINSTANCE,
    id: usize,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    font: HFONT,
) -> HWND {
    let s = dpi_scale_for_hwnd(parent);
    let hw = CreateWindowExW(
        0,
        to_wide("COMBOBOX").as_ptr(),
        ptr::null(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | CBS_DROPDOWNLIST as u32,
        sc(x, s),
        sc(y, s),
        sc(w, s),
        sc(h, s),
        parent,
        id as _,
        hinst,
        ptr::null(),
    );
    SendMessageW(hw, WM_SETFONT, font as WPARAM, 1);
    hw
}

unsafe fn combo_add_items(cb: HWND, items: &[&str]) {
    for &item in items {
        let w = to_wide(item);
        SendMessageW(cb, CB_ADDSTRING, 0, w.as_ptr() as LPARAM);
    }
}

unsafe fn combo_set_sel(cb: HWND, idx: usize) {
    SendMessageW(cb, CB_SETCURSEL, idx, 0);
}

unsafe fn combo_get_sel(cb: HWND) -> usize {
    SendMessageW(cb, CB_GETCURSEL, 0, 0).max(0) as usize
}

unsafe fn set_checked(st: &SettingsState, tab: usize, id: usize, val: bool) {
    if let Some(h) = find_ctrl(st, tab, id) {
        SendMessageW(h, BM_SETCHECK, if val { 1 } else { 0 }, 0);
    }
}

unsafe fn get_checked(st: &SettingsState, tab: usize, id: usize) -> bool {
    find_ctrl(st, tab, id)
        .map(|h| SendMessageW(h, BM_GETCHECK, 0, 0) != 0)
        .unwrap_or(false)
}

unsafe fn set_edit_text(st: &SettingsState, tab: usize, id: usize, val: &str) {
    if let Some(h) = find_ctrl(st, tab, id) {
        let w = to_wide(val);
        SetWindowTextW(h, w.as_ptr());
    }
}

unsafe fn get_edit_string(st: &SettingsState, tab: usize, id: usize) -> String {
    let Some(h) = find_ctrl(st, tab, id) else {
        return String::new();
    };
    let mut buf = [0u16; 1024];
    let len = GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32);
    if len <= 0 {
        String::new()
    } else {
        from_wide(&buf[..len as usize])
    }
}

unsafe fn get_edit_i32(st: &SettingsState, tab: usize, id: usize, default: i32) -> i32 {
    get_edit_string(st, tab, id).trim().parse::<i32>().unwrap_or(default)
}

unsafe fn get_edit_u32(st: &SettingsState, tab: usize, id: usize, default: u32) -> u32 {
    get_edit_string(st, tab, id).trim().parse::<u32>().unwrap_or(default)
}

unsafe fn get_edit_f32(st: &SettingsState, tab: usize, id: usize, default: f32) -> f32 {
    get_edit_string(st, tab, id).trim().parse::<f32>().unwrap_or(default)
}

unsafe fn show_info(owner: HWND, msg: &str) {
    let title = to_wide("RustTaskbar");
    let body = to_wide(msg);
    MessageBoxW(owner, body.as_ptr(), title.as_ptr(), MB_OK | MB_ICONINFORMATION);
}
