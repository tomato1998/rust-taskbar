use crate::autostart;
use crate::collectors::ai_tasks::AiHookPayload;
use crate::collectors::todo::{TodoInput, TodoPriority, TodoRepeat};
use crate::collectors::CollectorRuntime;
use crate::config::{
    format_hex_rgb, parse_hex_rgb, AppConfig, BarAnchor, DockMode, LayoutMode, ModuleDisplayMode,
    PrivacyMode, ScrollStyle, StockColorScheme, ThemeMode, TransitionStyle,
};
use crate::gdiplus::{
    argb, create_rounded_rect_path, GdipCreateFont, GdipCreateFontFamilyFromName,
    GdipCreateFromHDC, GdipCreatePen1, GdipCreateSolidFill, GdipCreateStringFormat,
    GdipDeleteBrush, GdipDeleteFont, GdipDeleteFontFamily, GdipDeleteGraphics, GdipDeletePath,
    GdipDeletePen, GdipDeleteStringFormat, GdipDrawLine, GdipDrawPath, GdipDrawString,
    GdipFillPath, GdipGetGenericFontFamilySansSerif, GdipSetSmoothingMode,
    GdipSetStringFormatAlign, GdipSetStringFormatLineAlign, GdipSetTextRenderingHint, GpBrush,
    GpFont, GpFontFamily, GpGraphics, GpPen, GpSolidFill, GpStringFormat, RectF, FONT_STYLE_BOLD,
    FONT_STYLE_REGULAR, SMOOTHING_MODE_HIGH_QUALITY, STRING_ALIGNMENT_CENTER,
    STRING_ALIGNMENT_NEAR, STRING_FORMAT_FLAGS_NO_WRAP, TEXT_RENDERING_HINT_ANTI_ALIAS, UNIT_PIXEL,
};
use crate::model::ModuleId;
use crate::tray::{pick_export_toml, pick_import_toml, pick_rgb_color};
use crate::win_util::{apply_rounded_window_corners, dpi_scale_for_hwnd, from_wide, to_wide};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::ptr;
use std::sync::Arc;
use windows_sys::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreateSolidBrush, DeleteObject, EndPaint, FillRect, InvalidateRect,
    SetBkColor, SetBkMode, SetTextColor, DEFAULT_CHARSET, DEFAULT_PITCH, FW_BOLD, FW_NORMAL,
    HBRUSH, HDC, HFONT, OUT_DEFAULT_PRECIS, PAINTSTRUCT, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::DRAWITEMSTRUCT;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetDlgCtrlID, GetWindowLongPtrW,
    GetWindowTextW, LoadCursorW, MessageBoxW, RegisterClassW, SendMessageW, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow, BM_GETCHECK, BM_SETCHECK,
    BS_AUTOCHECKBOX, BS_OWNERDRAW, BS_PUSHBUTTON, CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL,
    CBS_DROPDOWNLIST, CS_HREDRAW, CS_VREDRAW, ES_AUTOHSCROLL, ES_MULTILINE, ES_READONLY,
    GWLP_USERDATA, IDC_ARROW, LB_ADDSTRING, LB_GETCURSEL, LB_RESETCONTENT, LB_SETCURSEL,
    LBS_NOTIFY, MB_ICONINFORMATION, MB_OK, SWP_NOZORDER, SW_HIDE, SW_SHOW, WM_CLOSE, WM_COMMAND,
    WM_CTLCOLORBTN, WM_CTLCOLORSTATIC, WM_DESTROY, WM_DRAWITEM, WM_ERASEBKGND, WM_LBUTTONDOWN,
    WM_MOUSEMOVE, WM_PAINT, WM_SETFONT, WNDCLASSW, WS_BORDER, WS_CAPTION, WS_CHILD,
    WS_EX_CLIENTEDGE, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
    WS_VSCROLL,
};

const SETTINGS_CLASS: &str = "RustTaskbarFluentSettingsWnd";
const TAB_COUNT: usize = 6;
const WIN_W_DIP: i32 = 860;
const WIN_H_DIP: i32 = 640;
const SIDEBAR_W_DIP: i32 = 188;

const TAB_TITLES: [&str; TAB_COUNT] = [
    "常规与停靠",
    "优先级与滚动",
    "股票与歌词",
    "AI 任务监控",
    "微信与通知",
    "待办提醒",
];

const TAB_SUBTITLES: [&str; TAB_COUNT] = [
    "配置任务栏嵌入方式、尺寸、无背景透明融合、空闲自动隐身与开机启动",
    "为每个模块独立设定优先级、展示模式（常驻 / 仅事件通知 / 轮播）、通知时长与跑马灯",
    "配置股票波动预警、长周期定时播报、独立字体与高对比度涨跌配色，以及网易云歌词同步",
    "仅在执行 AI 任务时自动展示思考过程、当前步骤与额度信息，支持本地 HTTP Hook 推送",
    "平时静默不展示，仅在收到新微信通知时按优先级抢占展示，支持三级隐私脱敏",
    "仅在到达提前提醒窗口或到期时触发提示，支持周期重复与快捷延后",
];

const TAB_ICONS: [&str; TAB_COUNT] = ["⚙", "☰", "◈", "✦", "◉", "✓"];

// Palette (Win32 COLORREF is 0x00BBGGRR)
const CANVAS_BGR: u32 = 0x00FC_F8F6; // #F6F8FC
const SIDEBAR_BGR: u32 = 0x00F8_F3EF; // #EFF3F8
const CARD_BGR: u32 = 0x00FF_FFFF; // #FFFFFF
const TEXT_BGR: u32 = 0x003B_291E; // #1E293B

// Tab 0 controls
const ID_T0_DOCK_MODE: usize = 200;
const ID_T0_ANCHOR: usize = 201;
const ID_T0_WIDTH: usize = 202;
const ID_T0_HEIGHT: usize = 203;
const ID_T0_OFFSET_X: usize = 204;
const ID_T0_LAYOUT: usize = 205;
const ID_T0_SLOTS: usize = 206;
const ID_T0_THEME: usize = 207;
const ID_T0_FONT_FAM: usize = 208;
const ID_T0_FONT_SIZE: usize = 209;
const ID_T0_BG_ALPHA: usize = 210;
const ID_T0_SHOW_BADGE: usize = 211;
const ID_T0_HIDE_IDLE: usize = 212;
const ID_T0_PAUSE_HOVER: usize = 213;
const ID_T0_HIDE_FS: usize = 214;
const ID_T0_ALLOW_DRAG: usize = 215;
const ID_T0_AUTOSTART: usize = 216;
const ID_T0_APPLY: usize = 217;
const ID_T0_EXPORT: usize = 218;
const ID_T0_IMPORT: usize = 219;

// Tab 1 controls (Priority, Display Mode & Per-Module Scroll)
const ID_T1_CAROUSEL_EN: usize = 300;
const ID_T1_TRANSITION: usize = 301;
const ID_T1_TRANS_MS: usize = 302;
const ID_T1_MOD_LIST: usize = 303;
const ID_T1_MOVE_UP: usize = 304;
const ID_T1_MOVE_DOWN: usize = 305;
const ID_T1_M_ENABLED: usize = 306;
const ID_T1_M_DISP_MODE: usize = 307;
const ID_T1_M_PRIORITY: usize = 308;
const ID_T1_M_NOTIFY_SECS: usize = 309;
const ID_T1_M_SKIP_EMPTY: usize = 310;
const ID_T1_M_MARQUEE: usize = 311;
const ID_T1_M_SCROLL_STYLE: usize = 312;
const ID_T1_M_DWELL: usize = 313;
const ID_T1_M_SPEED: usize = 314;
const ID_T1_M_PAUSE_MS: usize = 315;
const ID_T1_M_ITEM_CYCLE: usize = 316;
const ID_T1_APPLY: usize = 317;

// Tab 2 controls (Stock Alerts / Colors / Font + Lyrics)
const ID_T2_STK_SYMBOLS: usize = 400;
const ID_T2_STK_ALIASES: usize = 401;
const ID_T2_STK_ALERT_SYMS: usize = 402;
const ID_T2_STK_PERIODIC: usize = 403;
const ID_T2_STK_ABS_PCT: usize = 404;
const ID_T2_STK_DELTA_PCT: usize = 405;
const ID_T2_STK_SCHEME: usize = 406;
const ID_T2_STK_REFRESH: usize = 407;
const ID_T2_STK_FONT_FAM: usize = 408;
const ID_T2_STK_FONT_SIZE: usize = 409;
const ID_T2_STK_UP_COLOR: usize = 410;
const ID_T2_STK_DOWN_COLOR: usize = 411;
const ID_T2_STK_FLAT_COLOR: usize = 412;
const ID_T2_STK_NAME_COLOR: usize = 413;
const ID_T2_STK_PRESET_LIGHT: usize = 414;
const ID_T2_STK_PRESET_DARK: usize = 415;
const ID_T2_LRC_TRANS: usize = 416;
const ID_T2_LRC_NETEASE_ONLY: usize = 417;
const ID_T2_LRC_OFFSET: usize = 418;
const ID_T2_LRC_CLEAR_CACHE: usize = 419;
const ID_T2_APPLY: usize = 420;

// Tab 3 controls (AI Monitor)
const ID_T3_AI_AGY: usize = 500;
const ID_T3_AI_CURSOR: usize = 501;
const ID_T3_AI_QODER: usize = 502;
const ID_T3_AI_DSH: usize = 503;
const ID_T3_AI_THINKING: usize = 504;
const ID_T3_AI_QUOTA: usize = 505;
const ID_T3_AI_IDLE: usize = 506;
const ID_T3_AI_WINDOW: usize = 507;
const ID_T3_API_EN: usize = 508;
const ID_T3_API_PORT: usize = 509;
const ID_T3_API_TOKEN: usize = 510;
const ID_T3_TEST_AI: usize = 511;
const ID_T3_APPLY: usize = 512;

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
const ID_T5_TODO_REMIND_MINS: usize = 710;
const ID_T5_TODO_APPLY: usize = 711;

pub type ApplyConfigCallback = Box<dyn Fn(AppConfig)>;

struct CardDef {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    title: &'static str,
}

struct SettingsState {
    hwnd: HWND,
    cfg: AppConfig,
    data_dir: PathBuf,
    runtime: Arc<CollectorRuntime>,
    on_apply: ApplyConfigCallback,
    on_closed: Box<dyn Fn()>,
    active_tab: usize,
    hover_tab: Option<usize>,
    selected_module: ModuleId,
    ordered_modules: Vec<ModuleId>,
    todo_ids: Vec<String>,
    tab_controls: [Vec<HWND>; TAB_COUNT],
    font_ui: HFONT,
    font_bold: HFONT,
    canvas_brush: HBRUSH,
    card_brush: HBRUSH,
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
            if !self.canvas_brush.is_null() {
                DeleteObject(self.canvas_brush);
            }
            if !self.card_brush.is_null() {
                DeleteObject(self.card_brush);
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
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_VISIBLE,
            200,
            100,
            WIN_W_DIP,
            WIN_H_DIP,
            ptr::null_mut(),
            ptr::null_mut(),
            hinst,
            ptr::null(),
        );
        if hwnd.is_null() {
            return ptr::null_mut();
        }

        let s = dpi_scale_for_hwnd(hwnd).clamp(0.75, 3.0);
        SetWindowPos(
            hwnd,
            ptr::null_mut(),
            sc(140, s),
            sc(70, s),
            sc(WIN_W_DIP, s),
            sc(WIN_H_DIP, s),
            SWP_NOZORDER,
        );
        apply_rounded_window_corners(hwnd);

        let font_name = to_wide("Microsoft YaHei UI");
        let font_ui = CreateFontW(
            -(13.5 * s).round() as i32,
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
            -(14.0 * s).round() as i32,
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
        let canvas_brush = CreateSolidBrush(CANVAS_BGR);
        let card_brush = CreateSolidBrush(CARD_BGR);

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
            hover_tab: None,
            selected_module: first_mod,
            ordered_modules,
            todo_ids: Vec::new(),
            tab_controls: Default::default(),
            font_ui,
            font_bold,
            canvas_brush,
            card_brush,
            dpi_scale: s,
        });

        let ptr_state = Box::into_raw(state);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr_state as isize);

        build_all_tabs(&mut *ptr_state, hinst);
        switch_tab(&mut *ptr_state, (*ptr_state).active_tab);
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        hwnd
    }
}

fn cards_for_tab(tab: usize) -> Vec<CardDef> {
    let x = SIDEBAR_W_DIP + 22;
    let w = WIN_W_DIP - SIDEBAR_W_DIP - 58;
    match tab {
        0 => vec![
            CardDef { x, y: 78, w, h: 158, title: "任务栏停靠与尺寸" },
            CardDef { x, y: 248, w, h: 266, title: "外观、无背景融合与智能行为" },
        ],
        1 => vec![
            CardDef { x, y: 78, w, h: 78, title: "全局轮播与切换动效" },
            CardDef { x, y: 168, w, h: 356, title: "模块优先级、触发模式与独立跑马灯" },
        ],
        2 => vec![
            CardDef { x, y: 78, w, h: 178, title: "股票自选、波动预警与定时播报" },
            CardDef { x, y: 268, w, h: 132, title: "股票独立字体与高对比度涨跌配色" },
            CardDef { x, y: 412, w, h: 112, title: "网易云歌词同步设置" },
        ],
        3 => vec![
            CardDef { x, y: 78, w, h: 156, title: "AI 工具自动探测与思考 / 额度展示" },
            CardDef { x, y: 246, w, h: 278, title: "内置本地 HTTP Hook 上报服务" },
        ],
        4 => vec![
            CardDef { x, y: 78, w, h: 214, title: "微信系统通知捕获与隐私脱敏" },
            CardDef { x, y: 304, w, h: 130, title: "静默策略说明" },
        ],
        5 => vec![
            CardDef { x, y: 78, w, h: 256, title: "待办列表与提前提醒策略" },
            CardDef { x, y: 346, w, h: 176, title: "新增待办提醒" },
        ],
        _ => Vec::new(),
    }
}

unsafe fn build_all_tabs(st: &mut SettingsState, hinst: HINSTANCE) {
    build_tab0_general(st, hinst);
    build_tab1_modules(st, hinst);
    build_tab2_stock_lyrics(st, hinst);
    build_tab3_ai(st, hinst);
    build_tab4_wechat(st, hinst);
    build_tab5_todo(st, hinst);
}

unsafe fn build_tab0_general(st: &mut SettingsState, hinst: HINSTANCE) {
    let x = SIDEBAR_W_DIP + 38;
    let c = &mut st.tab_controls[0];

    // Card 1: Docking & Size (y = 114..226)
    c.push(create_label(st.hwnd, hinst, "停靠模式:", x, 118, 72, 22, st.font_ui));
    let cb_dock = create_combo(st.hwnd, hinst, ID_T0_DOCK_MODE, x + 76, 114, 210, 120, st.font_ui);
    combo_add_items(cb_dock, &["任务栏嵌入 (推荐，无边框融合)", "任务栏悬浮覆盖 (Overlay)"]);
    combo_set_sel(cb_dock, match st.cfg.bar.dock_mode { DockMode::Embedded => 0, DockMode::Overlay => 1 });
    c.push(cb_dock);

    c.push(create_label(st.hwnd, hinst, "停靠锚点:", x + 310, 118, 72, 22, st.font_ui));
    let cb_anchor = create_combo(st.hwnd, hinst, ID_T0_ANCHOR, x + 386, 114, 185, 120, st.font_ui);
    combo_add_items(cb_anchor, &["自动左侧空白区", "系统托盘左侧", "自定义拖拽位置"]);
    combo_set_sel(
        cb_anchor,
        match st.cfg.bar.anchor {
            BarAnchor::LeftAuto => 0,
            BarAnchor::RightBeforeTray => 1,
            BarAnchor::Custom => 2,
        },
    );
    c.push(cb_anchor);

    c.push(create_label(st.hwnd, hinst, "宽度(DIP):", x, 156, 72, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T0_WIDTH, &st.cfg.bar.width.to_string(), x + 76, 152, 70, 24, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "高度(DIP):", x + 165, 156, 72, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T0_HEIGHT, &st.cfg.bar.height.to_string(), x + 240, 152, 62, 24, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "水平偏移:", x + 322, 156, 68, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T0_OFFSET_X, &st.cfg.bar.offset_x.to_string(), x + 394, 152, 66, 24, st.font_ui));

    c.push(create_label(st.hwnd, hinst, "展示布局:", x, 194, 72, 22, st.font_ui));
    let cb_layout = create_combo(st.hwnd, hinst, ID_T0_LAYOUT, x + 76, 190, 210, 120, st.font_ui);
    combo_add_items(cb_layout, &["单槽智能优先级展示", "多槽并排展示"]);
    combo_set_sel(cb_layout, match st.cfg.bar.layout_mode { LayoutMode::Carousel => 0, LayoutMode::MultiSlot => 1 });
    c.push(cb_layout);
    c.push(create_label(st.hwnd, hinst, "并排槽位:", x + 310, 194, 72, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T0_SLOTS, &st.cfg.bar.slot_count.to_string(), x + 386, 190, 56, 24, st.font_ui));

    // Card 2: Appearance & Smart Idle (y = 286..500)
    c.push(create_label(st.hwnd, hinst, "主题配色:", x, 290, 72, 22, st.font_ui));
    let cb_theme = create_combo(st.hwnd, hinst, ID_T0_THEME, x + 76, 286, 160, 120, st.font_ui);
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

    c.push(create_label(st.hwnd, hinst, "背景透明度(0=无背景):", x + 260, 290, 152, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T0_BG_ALPHA, &st.cfg.appearance.bg_opacity.to_string(), x + 416, 286, 62, 24, st.font_ui));

    c.push(create_label(st.hwnd, hinst, "全局字体:", x, 328, 72, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T0_FONT_FAM, &st.cfg.appearance.font_family, x + 76, 324, 195, 24, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "全局字号:", x + 292, 328, 68, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T0_FONT_SIZE, &format!("{:.0}", st.cfg.appearance.font_size), x + 364, 324, 56, 24, st.font_ui));

    c.push(create_checkbox(st.hwnd, hinst, ID_T0_HIDE_IDLE, "所有模块均空闲/无通知时自动隐藏任务栏条（推荐）", x, 368, 420, 22, st.cfg.bar.hide_when_idle, st.font_bold));
    c.push(create_checkbox(st.hwnd, hinst, ID_T0_SHOW_BADGE, "显示左侧彩色模块徽章", x, 400, 220, 22, st.cfg.appearance.show_module_badge, st.font_ui));
    c.push(create_checkbox(st.hwnd, hinst, ID_T0_PAUSE_HOVER, "鼠标悬停时暂停轮播与跑马灯", x + 245, 400, 260, 22, st.cfg.bar.pause_on_hover, st.font_ui));
    c.push(create_checkbox(st.hwnd, hinst, ID_T0_HIDE_FS, "全屏应用时自动避让隐藏", x, 432, 220, 22, st.cfg.bar.hide_in_fullscreen, st.font_ui));
    c.push(create_checkbox(st.hwnd, hinst, ID_T0_ALLOW_DRAG, "允许 Alt+左键拖拽位置与右边缘调宽", x + 245, 432, 290, 22, st.cfg.bar.allow_drag, st.font_ui));
    c.push(create_checkbox(st.hwnd, hinst, ID_T0_AUTOSTART, "随 Windows 开机自动启动", x, 466, 240, 22, autostart::is_autostart_enabled(), st.font_ui));

    // Action bar
    c.push(create_owner_button(st.hwnd, hinst, ID_T0_APPLY, "保存并立即应用", x - 16, 536, 156, 36, st.font_bold));
    c.push(create_button(st.hwnd, hinst, ID_T0_EXPORT, "导出配置 TOML...", x + 158, 536, 145, 36, st.font_ui));
    c.push(create_button(st.hwnd, hinst, ID_T0_IMPORT, "导入配置 TOML...", x + 318, 536, 145, 36, st.font_ui));
}

unsafe fn build_tab1_modules(st: &mut SettingsState, hinst: HINSTANCE) {
    let x = SIDEBAR_W_DIP + 38;
    let c = &mut st.tab_controls[1];

    // Card 1: Global Carousel
    c.push(create_checkbox(st.hwnd, hinst, ID_T1_CAROUSEL_EN, "同优先级模块自动轮播", x, 118, 185, 22, st.cfg.scroll.carousel_enabled, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "切换动效:", x + 200, 120, 68, 22, st.font_ui));
    let cb_tr = create_combo(st.hwnd, hinst, ID_T1_TRANSITION, x + 272, 116, 115, 100, st.font_ui);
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
    c.push(create_label(st.hwnd, hinst, "动效时长(ms):", x + 404, 120, 92, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T1_TRANS_MS, &st.cfg.scroll.transition_ms.to_string(), x + 500, 116, 62, 24, st.font_ui));

    // Card 2: Per-module list + editor
    let s = st.dpi_scale;
    let lb = CreateWindowExW(
        WS_EX_CLIENTEDGE,
        to_wide("LISTBOX").as_ptr(),
        ptr::null(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_VSCROLL | LBS_NOTIFY as u32,
        sc(x, s),
        sc(208, s),
        sc(230, s),
        sc(260, s),
        st.hwnd,
        ID_T1_MOD_LIST as _,
        hinst,
        ptr::null(),
    );
    SendMessageW(lb, WM_SETFONT, st.font_ui as WPARAM, 1);
    c.push(lb);

    c.push(create_button(st.hwnd, hinst, ID_T1_MOVE_UP, "↑ 上移顺序", x, 476, 108, 30, st.font_ui));
    c.push(create_button(st.hwnd, hinst, ID_T1_MOVE_DOWN, "↓ 下移顺序", x + 122, 476, 108, 30, st.font_ui));

    let rx = x + 248;
    c.push(create_checkbox(st.hwnd, hinst, ID_T1_M_ENABLED, "启用当前模块", rx, 208, 130, 22, true, st.font_bold));
    c.push(create_checkbox(st.hwnd, hinst, ID_T1_M_SKIP_EMPTY, "空内容自动隐藏", rx + 148, 208, 150, 22, true, st.font_ui));

    c.push(create_label(st.hwnd, hinst, "展示策略:", rx, 244, 68, 22, st.font_ui));
    let cb_dm = create_combo(st.hwnd, hinst, ID_T1_M_DISP_MODE, rx + 72, 240, 250, 120, st.font_ui);
    combo_add_items(
        cb_dm,
        &[
            "有内容常驻（空时隐藏，如放歌/AI执行）",
            "仅事件触发通知（展示N秒后收起）",
            "参与常规轮播（同优先级轮换）",
        ],
    );
    c.push(cb_dm);

    c.push(create_label(st.hwnd, hinst, "优先级(1-100):", rx, 282, 96, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T1_M_PRIORITY, "50", rx + 100, 278, 56, 24, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "通知时长(秒):", rx + 170, 282, 90, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T1_M_NOTIFY_SECS, "10", rx + 264, 278, 58, 24, st.font_ui));

    c.push(create_checkbox(st.hwnd, hinst, ID_T1_M_MARQUEE, "启用横向跑马灯滚动", rx, 318, 180, 22, true, st.font_ui));

    c.push(create_label(st.hwnd, hinst, "滚动样式:", rx, 352, 68, 22, st.font_ui));
    let cb_sc = create_combo(st.hwnd, hinst, ID_T1_M_SCROLL_STYLE, rx + 72, 348, 250, 120, st.font_ui);
    combo_add_items(cb_sc, &["超宽自动跑马灯", "连续走马灯滚动带", "静态截断省略(...)"]);
    c.push(cb_sc);

    c.push(create_label(st.hwnd, hinst, "轮播停留(秒):", rx, 390, 96, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T1_M_DWELL, "10", rx + 100, 386, 56, 24, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "滚动速度(px/s):", rx + 170, 390, 96, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T1_M_SPEED, "38", rx + 268, 386, 54, 24, st.font_ui));

    c.push(create_label(st.hwnd, hinst, "首尾停顿(ms):", rx, 428, 96, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T1_M_PAUSE_MS, "1000", rx + 100, 424, 56, 24, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "条目切换(秒):", rx + 170, 428, 90, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T1_M_ITEM_CYCLE, "5", rx + 268, 424, 54, 24, st.font_ui));

    c.push(create_label(
        st.hwnd,
        hinst,
        "提示：优先级数值越大越优先（默认 微信95 > 待办90 > AI80 > 股票70 > 歌词50）。",
        rx,
        466,
        335,
        36,
        st.font_ui,
    ));

    c.push(create_owner_button(st.hwnd, hinst, ID_T1_APPLY, "保存并应用优先级与滚动配置", x - 16, 536, 236, 36, st.font_bold));

    refresh_module_listbox(st);
    populate_selected_module_fields(st);
}

unsafe fn build_tab2_stock_lyrics(st: &mut SettingsState, hinst: HINSTANCE) {
    let x = SIDEBAR_W_DIP + 38;
    let c = &mut st.tab_controls[2];
    let stk = &st.cfg.modules.stock;

    // Card 1: Stock symbols & alerts (y = 112..246)
    c.push(create_label(st.hwnd, hinst, "自选代码:", x, 114, 68, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T2_STK_SYMBOLS, &stk.symbols.join(","), x + 72, 110, 245, 24, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "简称别名:", x + 328, 114, 66, 22, st.font_ui));
    let alias_str: Vec<String> = stk.aliases.iter().map(|(k, v)| format!("{k}={v}")).collect();
    c.push(create_edit(st.hwnd, hinst, ID_T2_STK_ALIASES, &alias_str.join(","), x + 398, 110, 178, 24, st.font_ui));

    c.push(create_label(st.hwnd, hinst, "预警代码(空=全选):", x, 148, 122, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T2_STK_ALERT_SYMS, &stk.alert_symbols.join(","), x + 126, 144, 190, 24, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "定时播报(秒,0关):", x + 328, 148, 118, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T2_STK_PERIODIC, &stk.periodic_interval_secs.to_string(), x + 450, 144, 60, 24, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "(180=3分)", x + 514, 148, 66, 22, st.font_ui));

    c.push(create_label(st.hwnd, hinst, "日涨跌预警(%):", x, 182, 98, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T2_STK_ABS_PCT, &format!("{:.1}", stk.alert_abs_pct), x + 102, 178, 52, 24, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "短时异动(%):", x + 166, 182, 86, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T2_STK_DELTA_PCT, &format!("{:.1}", stk.alert_delta_pct), x + 256, 178, 52, 24, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "拉取间隔(秒):", x + 328, 182, 88, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T2_STK_REFRESH, &stk.refresh_secs.to_string(), x + 420, 178, 52, 24, st.font_ui));

    c.push(create_label(st.hwnd, hinst, "涨跌习惯:", x, 216, 68, 22, st.font_ui));
    let cb_sc = create_combo(st.hwnd, hinst, ID_T2_STK_SCHEME, x + 72, 212, 175, 100, st.font_ui);
    combo_add_items(cb_sc, &["红涨绿跌 (A股/港股)", "绿涨红跌 (美股)"]);
    combo_set_sel(cb_sc, match stk.color_scheme { StockColorScheme::Cn => 0, StockColorScheme::Us => 1 });
    c.push(cb_sc);

    // Card 2: Stock Font & Custom Colors (y = 302..392)
    c.push(create_label(st.hwnd, hinst, "股票字体(空=全局):", x, 306, 120, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T2_STK_FONT_FAM, &stk.font_family, x + 124, 302, 155, 24, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "字号(0=全局):", x + 290, 306, 86, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T2_STK_FONT_SIZE, &format!("{:.0}", stk.font_size), x + 378, 302, 48, 24, st.font_ui));
    c.push(create_button(st.hwnd, hinst, ID_T2_STK_PRESET_LIGHT, "浅色高对比", x + 436, 300, 72, 28, st.font_ui));
    c.push(create_button(st.hwnd, hinst, ID_T2_STK_PRESET_DARK, "深色鲜亮", x + 514, 300, 64, 28, st.font_ui));

    c.push(create_owner_button(st.hwnd, hinst, ID_T2_STK_UP_COLOR, "上涨颜色", x, 344, 134, 34, st.font_ui));
    c.push(create_owner_button(st.hwnd, hinst, ID_T2_STK_DOWN_COLOR, "下跌颜色", x + 146, 344, 134, 34, st.font_ui));
    c.push(create_owner_button(st.hwnd, hinst, ID_T2_STK_FLAT_COLOR, "平盘颜色", x + 292, 344, 134, 34, st.font_ui));
    c.push(create_owner_button(st.hwnd, hinst, ID_T2_STK_NAME_COLOR, "名称颜色", x + 438, 344, 134, 34, st.font_ui));

    // Card 3: NetEase Lyrics (y = 446..514)
    c.push(create_checkbox(st.hwnd, hinst, ID_T2_LRC_TRANS, "显示中文翻译歌词", x, 450, 175, 22, st.cfg.modules.lyrics.show_translation, st.font_ui));
    c.push(create_checkbox(st.hwnd, hinst, ID_T2_LRC_NETEASE_ONLY, "仅监听网易云（忽略浏览器媒体）", x + 190, 450, 260, 22, st.cfg.modules.lyrics.prefer_netease_only, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "时间轴偏移(ms):", x, 484, 106, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T2_LRC_OFFSET, &st.cfg.modules.lyrics.lyric_offset_ms.to_string(), x + 110, 480, 72, 24, st.font_ui));
    c.push(create_button(st.hwnd, hinst, ID_T2_LRC_CLEAR_CACHE, "清空本地歌词缓存", x + 204, 478, 145, 28, st.font_ui));

    c.push(create_owner_button(st.hwnd, hinst, ID_T2_APPLY, "保存并应用股票与歌词设置", x - 16, 536, 240, 36, st.font_bold));
}

unsafe fn build_tab3_ai(st: &mut SettingsState, hinst: HINSTANCE) {
    let x = SIDEBAR_W_DIP + 38;
    let c = &mut st.tab_controls[3];
    let ai = &st.cfg.modules.ai_tasks;

    c.push(create_checkbox(st.hwnd, hinst, ID_T3_AI_AGY, "Antigravity (思考/步骤/模型)", x, 114, 240, 22, ai.watch_antigravity, st.font_ui));
    c.push(create_checkbox(st.hwnd, hinst, ID_T3_AI_CURSOR, "Cursor (Agent Worker)", x + 265, 114, 240, 22, ai.watch_cursor, st.font_ui));
    c.push(create_checkbox(st.hwnd, hinst, ID_T3_AI_QODER, "Qoder CN IDE (ChatEditing)", x, 144, 240, 22, ai.watch_qoder, st.font_ui));
    c.push(create_checkbox(st.hwnd, hinst, ID_T3_AI_DSH, "DeepSeek Harness (任务与操作)", x + 265, 144, 260, 22, ai.watch_deepseek_harness, st.font_ui));

    c.push(create_checkbox(st.hwnd, hinst, ID_T3_AI_THINKING, "展示思考过程 / 执行步骤", x, 178, 210, 22, ai.show_thinking, st.font_ui));
    c.push(create_checkbox(st.hwnd, hinst, ID_T3_AI_QUOTA, "展示额度 / 模型信息", x + 215, 178, 175, 22, ai.show_quota, st.font_ui));
    c.push(create_checkbox(st.hwnd, hinst, ID_T3_AI_IDLE, "空闲时也显示", x + 400, 178, 130, 22, ai.show_idle_tools, st.font_ui));

    c.push(create_label(st.hwnd, hinst, "活跃判定窗口(秒):", x, 206, 120, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T3_AI_WINDOW, &ai.active_window_secs.to_string(), x + 124, 202, 65, 24, st.font_ui));

    // Card 2: HTTP Hook API
    c.push(create_checkbox(st.hwnd, hinst, ID_T3_API_EN, "启用本地 HTTP Hook 服务 (127.0.0.1)", x, 284, 265, 22, st.cfg.local_api.enabled, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "端口:", x + 280, 286, 40, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T3_API_PORT, &st.cfg.local_api.port.to_string(), x + 324, 282, 66, 24, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "Token(可选):", x, 318, 86, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T3_API_TOKEN, &st.cfg.local_api.auth_token, x + 90, 314, 300, 24, st.font_ui));

    let sample = format!(
        "PowerShell Hook 示例（支持 thinking 思考与 quota 额度字段）:\r\nInvoke-RestMethod -Method Post -Uri http://127.0.0.1:{}/api/ai/status `\r\n  -ContentType 'application/json; charset=utf-8' `\r\n  -Body '{{\"tool\":\"antigravity\",\"task\":\"重构模块\",\"thinking\":\"分析边界条件\",\"quota\":\"额度 86%\",\"status\":\"thinking\",\"progress\":65}}'",
        st.cfg.local_api.port
    );
    let s = st.dpi_scale;
    let ro_edit = CreateWindowExW(
        WS_EX_CLIENTEDGE,
        to_wide("EDIT").as_ptr(),
        to_wide(&sample).as_ptr(),
        WS_CHILD | WS_VISIBLE | ES_MULTILINE as u32 | ES_READONLY as u32 | WS_VSCROLL,
        sc(x, s),
        sc(352, s),
        sc(570, s),
        sc(150, s),
        st.hwnd,
        0 as _,
        hinst,
        ptr::null(),
    );
    SendMessageW(ro_edit, WM_SETFONT, st.font_ui as WPARAM, 1);
    c.push(ro_edit);

    c.push(create_owner_button(st.hwnd, hinst, ID_T3_APPLY, "保存并应用 AI 设置", x - 16, 536, 176, 36, st.font_bold));
    c.push(create_button(st.hwnd, hinst, ID_T3_TEST_AI, "推送模拟 AI 思考+额度测试", x + 178, 536, 205, 36, st.font_ui));
}

unsafe fn build_tab4_wechat(st: &mut SettingsState, hinst: HINSTANCE) {
    let x = SIDEBAR_W_DIP + 38;
    let c = &mut st.tab_controls[4];

    c.push(create_label(st.hwnd, hinst, "隐私显示模式:", x, 118, 96, 22, st.font_ui));
    let cb_p = create_combo(st.hwnd, hinst, ID_T4_WX_PRIVACY, x + 100, 114, 260, 120, st.font_ui);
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

    c.push(create_label(st.hwnd, hinst, "正文最大显示字数:", x, 158, 126, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T4_WX_MAXCHARS, &st.cfg.modules.wechat.max_preview_chars.to_string(), x + 132, 154, 70, 24, st.font_ui));

    c.push(create_label(st.hwnd, hinst, "历史记录过期(分钟):", x, 198, 126, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T4_WX_EXPIRE, &st.cfg.modules.wechat.auto_expire_mins.to_string(), x + 132, 194, 70, 24, st.font_ui));

    c.push(create_label(
        st.hwnd,
        hinst,
        "• 微信模块默认采用「仅事件触发通知」策略（优先级 95），平时完全不在任务栏占用空间。\r\n• 收到新消息时立即抢占展示（默认 10 秒，可在「优先级与滚动」页调整），超时自动收起。\r\n• 左键点击通知条可快速置前微信并清零未读提示；数据仅从系统通知库只读快照读取。",
        x,
        340,
        565,
        78,
        st.font_ui,
    ));

    c.push(create_owner_button(st.hwnd, hinst, ID_T4_APPLY, "保存微信设置", x - 16, 536, 150, 36, st.font_bold));
    c.push(create_button(st.hwnd, hinst, ID_T4_WX_TEST, "发送一条测试微信通知", x + 150, 536, 175, 36, st.font_ui));
    c.push(create_button(st.hwnd, hinst, ID_T4_WX_CLEAR, "清空所有未读", x + 340, 536, 130, 36, st.font_ui));
}

unsafe fn build_tab5_todo(st: &mut SettingsState, hinst: HINSTANCE) {
    let x = SIDEBAR_W_DIP + 38;
    let c = &mut st.tab_controls[5];

    c.push(create_checkbox(st.hwnd, hinst, ID_T5_TODO_SOUND, "到点提醒时播放提示音", x, 114, 190, 22, st.cfg.modules.todo.play_sound_on_due, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "提前提醒(分钟):", x + 210, 116, 102, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T5_TODO_REMIND_MINS, &st.cfg.modules.todo.remind_before_mins.to_string(), x + 316, 112, 54, 24, st.font_ui));
    c.push(create_button(st.hwnd, hinst, ID_T5_TODO_APPLY, "保存提醒策略", x + 382, 110, 108, 28, st.font_ui));

    let s = st.dpi_scale;
    let lb = CreateWindowExW(
        WS_EX_CLIENTEDGE,
        to_wide("LISTBOX").as_ptr(),
        ptr::null(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_VSCROLL | LBS_NOTIFY as u32,
        sc(x, s),
        sc(148, s),
        sc(570, s),
        sc(138, s),
        st.hwnd,
        ID_T5_TODO_LIST as _,
        hinst,
        ptr::null(),
    );
    SendMessageW(lb, WM_SETFONT, st.font_ui as WPARAM, 1);
    c.push(lb);

    c.push(create_button(st.hwnd, hinst, ID_T5_TODO_DONE, "✔ 标记完成", x, 294, 118, 30, st.font_ui));
    c.push(create_button(st.hwnd, hinst, ID_T5_TODO_SNOOZE, "⏰ 延后 10 分钟", x + 130, 294, 134, 30, st.font_ui));
    c.push(create_button(st.hwnd, hinst, ID_T5_TODO_DEL, "删除选中", x + 276, 294, 98, 30, st.font_ui));

    // Card 2: Add todo
    c.push(create_label(st.hwnd, hinst, "待办标题:", x, 386, 72, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T5_TODO_TITLE, "", x + 76, 382, 492, 26, st.font_ui));

    c.push(create_label(st.hwnd, hinst, "提醒时间:", x, 424, 72, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T5_TODO_DUE, "18:00", x + 76, 420, 155, 26, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "(如 18:30 或 2026-12-31 09:00)", x + 240, 424, 240, 22, st.font_ui));

    c.push(create_label(st.hwnd, hinst, "优先级:", x, 462, 58, 22, st.font_ui));
    let cb_pr = create_combo(st.hwnd, hinst, ID_T5_TODO_PRIO, x + 76, 458, 115, 100, st.font_ui);
    combo_add_items(cb_pr, &["普通", "高优先级", "低优先级"]);
    combo_set_sel(cb_pr, 0);
    c.push(cb_pr);

    c.push(create_label(st.hwnd, hinst, "重复周期:", x + 210, 462, 70, 22, st.font_ui));
    let cb_rp = create_combo(st.hwnd, hinst, ID_T5_TODO_REPEAT, x + 284, 458, 130, 100, st.font_ui);
    combo_add_items(cb_rp, &["不重复", "每天重复", "工作日重复"]);
    combo_set_sel(cb_rp, 0);
    c.push(cb_rp);

    c.push(create_owner_button(st.hwnd, hinst, ID_T5_TODO_ADD, "＋ 添加待办提醒", x - 16, 536, 170, 36, st.font_bold));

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
    InvalidateRect(st.hwnd, ptr::null(), 1);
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
        let mode_s = match pb.display_mode {
            ModuleDisplayMode::AlwaysWhenActive => "常驻",
            ModuleDisplayMode::EventOnly => "事件",
            ModuleDisplayMode::Carousel => "轮播",
        };
        let label = format!("[{tag}] {} · P{} · {mode_s}", m.display_name(), pb.priority);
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
    set_checked(st, 1, ID_T1_M_SKIP_EMPTY, pb.skip_when_empty);
    set_checked(st, 1, ID_T1_M_MARQUEE, pb.marquee_enabled);
    if let Some(cb) = find_ctrl(st, 1, ID_T1_M_DISP_MODE) {
        combo_set_sel(
            cb,
            match pb.display_mode {
                ModuleDisplayMode::AlwaysWhenActive => 0,
                ModuleDisplayMode::EventOnly => 1,
                ModuleDisplayMode::Carousel => 2,
            },
        );
    }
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
    set_edit_text(st, 1, ID_T1_M_PRIORITY, &pb.priority.to_string());
    set_edit_text(st, 1, ID_T1_M_NOTIFY_SECS, &pb.notify_secs.to_string());
    set_edit_text(st, 1, ID_T1_M_DWELL, &pb.dwell_secs.to_string());
    set_edit_text(st, 1, ID_T1_M_SPEED, &format!("{:.0}", pb.marquee_speed_px_s));
    set_edit_text(st, 1, ID_T1_M_PAUSE_MS, &pb.marquee_pause_ms.to_string());
    set_edit_text(st, 1, ID_T1_M_ITEM_CYCLE, &pb.item_cycle_secs.to_string());
}

unsafe fn read_selected_module_fields_into_cfg(st: &mut SettingsState) {
    let enabled = get_checked(st, 1, ID_T1_M_ENABLED);
    let skip_empty = get_checked(st, 1, ID_T1_M_SKIP_EMPTY);
    let marquee = get_checked(st, 1, ID_T1_M_MARQUEE);
    let disp_mode = match find_ctrl(st, 1, ID_T1_M_DISP_MODE)
        .map(|h| combo_get_sel(h))
        .unwrap_or(0)
    {
        1 => ModuleDisplayMode::EventOnly,
        2 => ModuleDisplayMode::Carousel,
        _ => ModuleDisplayMode::AlwaysWhenActive,
    };
    let style = match find_ctrl(st, 1, ID_T1_M_SCROLL_STYLE)
        .map(|h| combo_get_sel(h))
        .unwrap_or(0)
    {
        1 => ScrollStyle::ContinuousTicker,
        2 => ScrollStyle::StaticEllipsis,
        _ => ScrollStyle::MarqueeIfOverflow,
    };
    let priority = get_edit_u32(st, 1, ID_T1_M_PRIORITY, 50);
    let notify_secs = get_edit_u32(st, 1, ID_T1_M_NOTIFY_SECS, 10);
    let dwell = get_edit_u32(st, 1, ID_T1_M_DWELL, 10);
    let speed = get_edit_f32(st, 1, ID_T1_M_SPEED, 38.0);
    let pause_ms = get_edit_u32(st, 1, ID_T1_M_PAUSE_MS, 1000);
    let item_cycle = get_edit_u32(st, 1, ID_T1_M_ITEM_CYCLE, 5);

    let pb = st.cfg.playback_mut(st.selected_module);
    pb.enabled = enabled;
    pb.display_mode = disp_mode;
    pb.include_in_carousel = disp_mode == ModuleDisplayMode::Carousel;
    pb.priority = priority;
    pb.notify_secs = notify_secs;
    pb.interrupt_secs = notify_secs;
    pb.interrupt_on_event = true;
    pb.skip_when_empty = skip_empty;
    pb.marquee_enabled = marquee;
    pb.scroll_style = style;
    pb.dwell_secs = dwell;
    pb.marquee_speed_px_s = speed;
    pb.marquee_pause_ms = pause_ms;
    pb.item_cycle_secs = item_cycle;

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

fn nav_tab_hit_test(x: i32, y: i32, s: f32) -> Option<usize> {
    if x < sc(10, s) || x > sc(SIDEBAR_W_DIP - 10, s) {
        return None;
    }
    let start_y = sc(84, s);
    let step = sc(44, s);
    if y < start_y {
        return None;
    }
    let idx = ((y - start_y) / step) as usize;
    if idx < TAB_COUNT {
        let local_y = (y - start_y) % step;
        if local_y <= sc(38, s) {
            return Some(idx);
        }
    }
    None
}

unsafe fn paint_fluent_chrome(st: &SettingsState, hdc: HDC) {
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    GetClientRect(st.hwnd, &mut rc);
    let s = st.dpi_scale;

    // Base fills
    FillRect(hdc, &rc, st.canvas_brush);
    let side_br = CreateSolidBrush(SIDEBAR_BGR);
    let side_rc = RECT {
        left: 0,
        top: 0,
        right: sc(SIDEBAR_W_DIP, s),
        bottom: rc.bottom,
    };
    FillRect(hdc, &side_rc, side_br);
    DeleteObject(side_br);

    let mut g: *mut GpGraphics = ptr::null_mut();
    if GdipCreateFromHDC(hdc, &mut g) != 0 || g.is_null() {
        return;
    }
    GdipSetSmoothingMode(g, SMOOTHING_MODE_HIGH_QUALITY);
    GdipSetTextRenderingHint(g, TEXT_RENDERING_HINT_ANTI_ALIAS);

    let fam = create_gp_font_family("Microsoft YaHei UI");
    let mut f_brand: *mut GpFont = ptr::null_mut();
    let mut f_sub: *mut GpFont = ptr::null_mut();
    let mut f_nav: *mut GpFont = ptr::null_mut();
    let mut f_nav_b: *mut GpFont = ptr::null_mut();
    let mut f_title: *mut GpFont = ptr::null_mut();
    let mut f_card: *mut GpFont = ptr::null_mut();

    GdipCreateFont(fam, 16.5 * s, FONT_STYLE_BOLD, UNIT_PIXEL, &mut f_brand);
    GdipCreateFont(fam, 11.5 * s, FONT_STYLE_REGULAR, UNIT_PIXEL, &mut f_sub);
    GdipCreateFont(fam, 13.5 * s, FONT_STYLE_REGULAR, UNIT_PIXEL, &mut f_nav);
    GdipCreateFont(fam, 13.5 * s, FONT_STYLE_BOLD, UNIT_PIXEL, &mut f_nav_b);
    GdipCreateFont(fam, 19.0 * s, FONT_STYLE_BOLD, UNIT_PIXEL, &mut f_title);
    GdipCreateFont(fam, 13.0 * s, FONT_STYLE_BOLD, UNIT_PIXEL, &mut f_card);

    let mut fmt_near: *mut GpStringFormat = ptr::null_mut();
    GdipCreateStringFormat(STRING_FORMAT_FLAGS_NO_WRAP, 0, &mut fmt_near);
    if !fmt_near.is_null() {
        GdipSetStringFormatAlign(fmt_near, STRING_ALIGNMENT_NEAR);
        GdipSetStringFormatLineAlign(fmt_near, STRING_ALIGNMENT_CENTER);
    }

    // Sidebar right hairline
    let mut div_pen: *mut GpPen = ptr::null_mut();
    GdipCreatePen1(argb(255, 224, 231, 240), 1.0 * s, UNIT_PIXEL, &mut div_pen);
    if !div_pen.is_null() {
        GdipDrawLine(
            g,
            div_pen,
            SIDEBAR_W_DIP as f32 * s,
            0.0,
            SIDEBAR_W_DIP as f32 * s,
            rc.bottom as f32,
        );
        GdipDeletePen(div_pen);
    }

    // Brand header
    gp_draw_text(
        g,
        "RustTaskbar",
        18.0 * s,
        18.0 * s,
        160.0 * s,
        24.0 * s,
        f_brand,
        fmt_near,
        argb(255, 23, 37, 84),
    );
    gp_draw_text(
        g,
        "v0.2.0 · 任务栏信息条",
        18.0 * s,
        44.0 * s,
        160.0 * s,
        18.0 * s,
        f_sub,
        fmt_near,
        argb(255, 100, 116, 139),
    );

    // Navigation rail items
    for i in 0..TAB_COUNT {
        let active = i == st.active_tab;
        let hovered = st.hover_tab == Some(i);
        let y = (84.0 + i as f32 * 44.0) * s;
        let x = 12.0 * s;
        let w = (SIDEBAR_W_DIP as f32 - 24.0) * s;
        let h = 36.0 * s;

        if active || hovered {
            let pill = create_rounded_rect_path(x, y, w, h, 8.0 * s);
            let mut br: *mut GpSolidFill = ptr::null_mut();
            let col = if active {
                argb(255, 224, 237, 255)
            } else {
                argb(255, 232, 238, 247)
            };
            GdipCreateSolidFill(col, &mut br);
            if !pill.is_null() && !br.is_null() {
                GdipFillPath(g, br as *mut GpBrush, pill);
            }
            if !br.is_null() {
                GdipDeleteBrush(br as *mut GpBrush);
            }
            if !pill.is_null() {
                GdipDeletePath(pill);
            }
        }

        if active {
            let ind = create_rounded_rect_path(x + 2.0 * s, y + 8.0 * s, 3.5 * s, h - 16.0 * s, 2.0 * s);
            let mut br: *mut GpSolidFill = ptr::null_mut();
            GdipCreateSolidFill(argb(255, 37, 99, 235), &mut br);
            if !ind.is_null() && !br.is_null() {
                GdipFillPath(g, br as *mut GpBrush, ind);
            }
            if !br.is_null() {
                GdipDeleteBrush(br as *mut GpBrush);
            }
            if !ind.is_null() {
                GdipDeletePath(ind);
            }
        }

        let label = format!("{}  {}", TAB_ICONS[i], TAB_TITLES[i]);
        gp_draw_text(
            g,
            &label,
            x + 14.0 * s,
            y,
            w - 18.0 * s,
            h,
            if active { f_nav_b } else { f_nav },
            fmt_near,
            if active {
                argb(255, 29, 78, 216)
            } else {
                argb(255, 51, 65, 85)
            },
        );
    }

    // Content header
    let cx = (SIDEBAR_W_DIP + 22) as f32 * s;
    gp_draw_text(
        g,
        TAB_TITLES[st.active_tab],
        cx,
        16.0 * s,
        580.0 * s,
        28.0 * s,
        f_title,
        fmt_near,
        argb(255, 15, 23, 42),
    );
    gp_draw_text(
        g,
        TAB_SUBTITLES[st.active_tab],
        cx,
        46.0 * s,
        620.0 * s,
        20.0 * s,
        f_sub,
        fmt_near,
        argb(255, 100, 116, 139),
    );

    // Elevated white rounded cards for current tab
    for card in cards_for_tab(st.active_tab) {
        let path = create_rounded_rect_path(
            card.x as f32 * s,
            card.y as f32 * s,
            card.w as f32 * s,
            card.h as f32 * s,
            10.0 * s,
        );
        let mut fill: *mut GpSolidFill = ptr::null_mut();
        GdipCreateSolidFill(argb(255, 255, 255, 255), &mut fill);
        if !path.is_null() && !fill.is_null() {
            GdipFillPath(g, fill as *mut GpBrush, path);
        }
        let mut border: *mut GpPen = ptr::null_mut();
        GdipCreatePen1(argb(255, 226, 232, 240), 1.0 * s, UNIT_PIXEL, &mut border);
        if !path.is_null() && !border.is_null() {
            GdipDrawPath(g, border, path);
        }
        if !fill.is_null() {
            GdipDeleteBrush(fill as *mut GpBrush);
        }
        if !border.is_null() {
            GdipDeletePen(border);
        }
        if !path.is_null() {
            GdipDeletePath(path);
        }

        // Card title + subtle underline
        gp_draw_text(
            g,
            card.title,
            (card.x + 16) as f32 * s,
            (card.y + 8) as f32 * s,
            (card.w - 32) as f32 * s,
            22.0 * s,
            f_card,
            fmt_near,
            argb(255, 30, 41, 59),
        );
        let mut line_pen: *mut GpPen = ptr::null_mut();
        GdipCreatePen1(argb(255, 241, 245, 249), 1.0 * s, UNIT_PIXEL, &mut line_pen);
        if !line_pen.is_null() {
            GdipDrawLine(
                g,
                line_pen,
                (card.x + 12) as f32 * s,
                (card.y + 32) as f32 * s,
                (card.x + card.w - 12) as f32 * s,
                (card.y + 32) as f32 * s,
            );
            GdipDeletePen(line_pen);
        }
    }

    // Cleanup GDI+ resources
    for f in [f_brand, f_sub, f_nav, f_nav_b, f_title, f_card] {
        if !f.is_null() {
            GdipDeleteFont(f);
        }
    }
    if !fmt_near.is_null() {
        GdipDeleteStringFormat(fmt_near);
    }
    if !fam.is_null() {
        GdipDeleteFontFamily(fam);
    }
    GdipDeleteGraphics(g);
}

unsafe fn draw_owner_button(st: &SettingsState, dis: &DRAWITEMSTRUCT) {
    let id = dis.CtlID as usize;
    let s = st.dpi_scale;
    let rc = dis.rcItem;
    let w = (rc.right - rc.left) as f32;
    let h = (rc.bottom - rc.top) as f32;
    let pressed = (dis.itemState & 0x0001) != 0;

    // Paint background canvas/card under button corners first
    let bg_br = if matches!(
        id,
        ID_T2_STK_UP_COLOR | ID_T2_STK_DOWN_COLOR | ID_T2_STK_FLAT_COLOR | ID_T2_STK_NAME_COLOR
    ) {
        st.card_brush
    } else {
        st.canvas_brush
    };
    FillRect(dis.hDC, &rc, bg_br);

    let mut g: *mut GpGraphics = ptr::null_mut();
    if GdipCreateFromHDC(dis.hDC, &mut g) != 0 || g.is_null() {
        return;
    }
    GdipSetSmoothingMode(g, SMOOTHING_MODE_HIGH_QUALITY);
    GdipSetTextRenderingHint(g, TEXT_RENDERING_HINT_ANTI_ALIAS);

    let fam = create_gp_font_family("Microsoft YaHei UI");
    let mut fmt_c: *mut GpStringFormat = ptr::null_mut();
    GdipCreateStringFormat(STRING_FORMAT_FLAGS_NO_WRAP, 0, &mut fmt_c);
    if !fmt_c.is_null() {
        GdipSetStringFormatAlign(fmt_c, STRING_ALIGNMENT_CENTER);
        GdipSetStringFormatLineAlign(fmt_c, STRING_ALIGNMENT_CENTER);
    }

    let swatch_hex = match id {
        ID_T2_STK_UP_COLOR => Some(("上涨", st.cfg.modules.stock.up_color.as_str(), (217, 45, 32))),
        ID_T2_STK_DOWN_COLOR => Some(("下跌", st.cfg.modules.stock.down_color.as_str(), (4, 120, 87))),
        ID_T2_STK_FLAT_COLOR => Some(("平盘", st.cfg.modules.stock.flat_color.as_str(), (71, 85, 105))),
        ID_T2_STK_NAME_COLOR => Some(("名称", st.cfg.modules.stock.name_color.as_str(), (17, 24, 39))),
        _ => None,
    };

    if let Some((prefix, hex, fallback)) = swatch_hex {
        let (r, gg, b) = parse_hex_rgb(hex, fallback);
        let p = create_rounded_rect_path(0.5, 0.5, w - 1.0, h - 1.0, 7.0 * s);
        let mut fill: *mut GpSolidFill = ptr::null_mut();
        GdipCreateSolidFill(
            if pressed {
                argb(255, 238, 242, 248)
            } else {
                argb(255, 248, 250, 252)
            },
            &mut fill,
        );
        if !p.is_null() && !fill.is_null() {
            GdipFillPath(g, fill as *mut GpBrush, p);
        }
        let mut pen: *mut GpPen = ptr::null_mut();
        GdipCreatePen1(argb(255, 203, 213, 225), 1.0 * s, UNIT_PIXEL, &mut pen);
        if !p.is_null() && !pen.is_null() {
            GdipDrawPath(g, pen, p);
        }
        if !fill.is_null() {
            GdipDeleteBrush(fill as *mut GpBrush);
        }
        if !pen.is_null() {
            GdipDeletePen(pen);
        }
        if !p.is_null() {
            GdipDeletePath(p);
        }

        // Color swatch pill on left
        let sw = 18.0 * s;
        let sp = create_rounded_rect_path(8.0 * s, (h - sw) * 0.5, sw, sw, 5.0 * s);
        let mut sbr: *mut GpSolidFill = ptr::null_mut();
        GdipCreateSolidFill(argb(255, r, gg, b), &mut sbr);
        if !sp.is_null() && !sbr.is_null() {
            GdipFillPath(g, sbr as *mut GpBrush, sp);
        }
        if !sbr.is_null() {
            GdipDeleteBrush(sbr as *mut GpBrush);
        }
        if !sp.is_null() {
            GdipDeletePath(sp);
        }

        let mut f_sw: *mut GpFont = ptr::null_mut();
        GdipCreateFont(fam, 12.0 * s, FONT_STYLE_BOLD, UNIT_PIXEL, &mut f_sw);
        let label = if hex.trim().is_empty() {
            format!("{prefix}: 自动")
        } else {
            format!("{prefix} {hex}")
        };
        gp_draw_text(
            g,
            &label,
            30.0 * s,
            0.0,
            w - 34.0 * s,
            h,
            f_sw,
            fmt_c,
            argb(255, 30, 41, 59),
        );
        if !f_sw.is_null() {
            GdipDeleteFont(f_sw);
        }
    } else {
        // Primary Fluent Accent CTA Button
        let p = create_rounded_rect_path(0.5, 0.5, w - 1.0, h - 1.0, 8.0 * s);
        let mut fill: *mut GpSolidFill = ptr::null_mut();
        let bg = if pressed {
            argb(255, 29, 78, 216)
        } else {
            argb(255, 37, 99, 235)
        };
        GdipCreateSolidFill(bg, &mut fill);
        if !p.is_null() && !fill.is_null() {
            GdipFillPath(g, fill as *mut GpBrush, p);
        }
        if !fill.is_null() {
            GdipDeleteBrush(fill as *mut GpBrush);
        }
        if !p.is_null() {
            GdipDeletePath(p);
        }

        let caption = match id {
            ID_T0_APPLY => "保存并立即应用".to_string(),
            ID_T1_APPLY => "保存并应用优先级与滚动配置".to_string(),
            ID_T2_APPLY => "保存并应用股票与歌词设置".to_string(),
            ID_T3_APPLY => "保存并应用 AI 设置".to_string(),
            ID_T4_APPLY => "保存微信设置".to_string(),
            ID_T5_TODO_ADD => "＋ 添加待办提醒".to_string(),
            _ => {
                let mut buf = [0u16; 128];
                let len = GetWindowTextW(dis.hwndItem, buf.as_mut_ptr(), buf.len() as i32);
                if len > 0 {
                    from_wide(&buf[..len as usize])
                } else {
                    String::new()
                }
            }
        };
        let mut f_btn: *mut GpFont = ptr::null_mut();
        GdipCreateFont(fam, 13.5 * s, FONT_STYLE_BOLD, UNIT_PIXEL, &mut f_btn);
        gp_draw_text(
            g,
            &caption,
            0.0,
            0.0,
            w,
            h,
            f_btn,
            fmt_c,
            argb(255, 255, 255, 255),
        );
        if !f_btn.is_null() {
            GdipDeleteFont(f_btn);
        }
    }

    if !fmt_c.is_null() {
        GdipDeleteStringFormat(fmt_c);
    }
    if !fam.is_null() {
        GdipDeleteFontFamily(fam);
    }
    GdipDeleteGraphics(g);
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
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            paint_fluent_chrome(st, hdc);
            EndPaint(hwnd, &ps);
            0
        }
        WM_MOUSEMOVE => {
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            let hit = nav_tab_hit_test(x, y, st.dpi_scale);
            if hit != st.hover_tab {
                st.hover_tab = hit;
                let side_rc = RECT {
                    left: 0,
                    top: sc(78, st.dpi_scale),
                    right: sc(SIDEBAR_W_DIP, st.dpi_scale),
                    bottom: sc(380, st.dpi_scale),
                };
                InvalidateRect(hwnd, &side_rc, 0);
            }
            0
        }
        WM_LBUTTONDOWN => {
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            if let Some(tab) = nav_tab_hit_test(x, y, st.dpi_scale) {
                if tab != st.active_tab {
                    switch_tab(st, tab);
                }
            }
            0
        }
        WM_DRAWITEM => {
            let dis = &*(lparam as *const DRAWITEMSTRUCT);
            draw_owner_button(st, dis);
            1
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            let hdc = wparam as HDC;
            SetBkMode(hdc, TRANSPARENT as i32);
            SetBkColor(hdc, CARD_BGR as COLORREF);
            SetTextColor(hdc, TEXT_BGR as COLORREF);
            st.card_brush as isize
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
            st.cfg.bar.height = get_edit_i32(st, 0, ID_T0_HEIGHT, 36);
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
            let fam = get_edit_string(st, 0, ID_T0_FONT_FAM);
            if !fam.trim().is_empty() {
                st.cfg.appearance.font_family = fam.trim().to_string();
            }
            st.cfg.appearance.font_size = get_edit_f32(st, 0, ID_T0_FONT_SIZE, 13.0);
            st.cfg.appearance.bg_opacity = get_edit_u32(st, 0, ID_T0_BG_ALPHA, 0).min(255) as u8;
            st.cfg.appearance.show_module_badge = get_checked(st, 0, ID_T0_SHOW_BADGE);
            st.cfg.bar.hide_when_idle = get_checked(st, 0, ID_T0_HIDE_IDLE);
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
                        InvalidateRect(st.hwnd, ptr::null(), 1);
                        show_info(st.hwnd, "配置已导入并立即生效！");
                    }
                    Err(e) => show_info(st.hwnd, &e),
                }
            }
        }
        ID_T1_MOD_LIST if code == 1 => {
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
            show_info(st.hwnd, "模块优先级、展示策略与滚动配置已应用！");
        }
        ID_T2_STK_UP_COLOR => {
            let init = parse_hex_rgb(&st.cfg.modules.stock.up_color, (217, 45, 32));
            if let Some((r, g, b)) = pick_rgb_color(st.hwnd, init) {
                st.cfg.modules.stock.up_color = format_hex_rgb(r, g, b);
                repaint_ctrl(st, 2, ID_T2_STK_UP_COLOR);
                (st.on_apply)(st.cfg.clone());
            }
        }
        ID_T2_STK_DOWN_COLOR => {
            let init = parse_hex_rgb(&st.cfg.modules.stock.down_color, (4, 120, 87));
            if let Some((r, g, b)) = pick_rgb_color(st.hwnd, init) {
                st.cfg.modules.stock.down_color = format_hex_rgb(r, g, b);
                repaint_ctrl(st, 2, ID_T2_STK_DOWN_COLOR);
                (st.on_apply)(st.cfg.clone());
            }
        }
        ID_T2_STK_FLAT_COLOR => {
            let init = parse_hex_rgb(&st.cfg.modules.stock.flat_color, (71, 85, 105));
            if let Some((r, g, b)) = pick_rgb_color(st.hwnd, init) {
                st.cfg.modules.stock.flat_color = format_hex_rgb(r, g, b);
                repaint_ctrl(st, 2, ID_T2_STK_FLAT_COLOR);
                (st.on_apply)(st.cfg.clone());
            }
        }
        ID_T2_STK_NAME_COLOR => {
            let init = parse_hex_rgb(&st.cfg.modules.stock.name_color, (17, 24, 39));
            if let Some((r, g, b)) = pick_rgb_color(st.hwnd, init) {
                st.cfg.modules.stock.name_color = format_hex_rgb(r, g, b);
                repaint_ctrl(st, 2, ID_T2_STK_NAME_COLOR);
                (st.on_apply)(st.cfg.clone());
            }
        }
        ID_T2_STK_PRESET_LIGHT => {
            st.cfg.modules.stock.up_color = "#C81E1E".to_string();
            st.cfg.modules.stock.down_color = "#047857".to_string();
            st.cfg.modules.stock.flat_color = "#334155".to_string();
            st.cfg.modules.stock.name_color = "#0F172A".to_string();
            for cid in [
                ID_T2_STK_UP_COLOR,
                ID_T2_STK_DOWN_COLOR,
                ID_T2_STK_FLAT_COLOR,
                ID_T2_STK_NAME_COLOR,
            ] {
                repaint_ctrl(st, 2, cid);
            }
            (st.on_apply)(st.cfg.clone());
        }
        ID_T2_STK_PRESET_DARK => {
            st.cfg.modules.stock.up_color = "#FF6B6B".to_string();
            st.cfg.modules.stock.down_color = "#34D399".to_string();
            st.cfg.modules.stock.flat_color = "#CBD5E1".to_string();
            st.cfg.modules.stock.name_color = "#F8FAFC".to_string();
            for cid in [
                ID_T2_STK_UP_COLOR,
                ID_T2_STK_DOWN_COLOR,
                ID_T2_STK_FLAT_COLOR,
                ID_T2_STK_NAME_COLOR,
            ] {
                repaint_ctrl(st, 2, cid);
            }
            (st.on_apply)(st.cfg.clone());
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

            let alert_raw = get_edit_string(st, 2, ID_T2_STK_ALERT_SYMS);
            st.cfg.modules.stock.alert_symbols = alert_raw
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
            st.cfg.modules.stock.periodic_interval_secs = get_edit_u32(st, 2, ID_T2_STK_PERIODIC, 180);
            st.cfg.modules.stock.alert_abs_pct = get_edit_f64(st, 2, ID_T2_STK_ABS_PCT, 2.0);
            st.cfg.modules.stock.alert_delta_pct = get_edit_f64(st, 2, ID_T2_STK_DELTA_PCT, 0.5);
            st.cfg.modules.stock.refresh_secs = get_edit_u32(st, 2, ID_T2_STK_REFRESH, 10);
            st.cfg.modules.stock.font_family = get_edit_string(st, 2, ID_T2_STK_FONT_FAM).trim().to_string();
            st.cfg.modules.stock.font_size = get_edit_f32(st, 2, ID_T2_STK_FONT_SIZE, 0.0);
            st.cfg.modules.stock.color_scheme = match find_ctrl(st, 2, ID_T2_STK_SCHEME)
                .map(|h| combo_get_sel(h))
                .unwrap_or(0)
            {
                1 => StockColorScheme::Us,
                _ => StockColorScheme::Cn,
            };
            st.cfg.sanitize();
            (st.on_apply)(st.cfg.clone());
            show_info(st.hwnd, "股票预警、字体配色与歌词设置已保存！");
        }
        ID_T3_APPLY => {
            st.cfg.modules.ai_tasks.watch_antigravity = get_checked(st, 3, ID_T3_AI_AGY);
            st.cfg.modules.ai_tasks.watch_cursor = get_checked(st, 3, ID_T3_AI_CURSOR);
            st.cfg.modules.ai_tasks.watch_qoder = get_checked(st, 3, ID_T3_AI_QODER);
            st.cfg.modules.ai_tasks.watch_deepseek_harness = get_checked(st, 3, ID_T3_AI_DSH);
            st.cfg.modules.ai_tasks.show_thinking = get_checked(st, 3, ID_T3_AI_THINKING);
            st.cfg.modules.ai_tasks.show_quota = get_checked(st, 3, ID_T3_AI_QUOTA);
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
                    tool: "antigravity".into(),
                    session_id: "demo".into(),
                    task: "设置中心美化".into(),
                    step: "编译验证".into(),
                    thinking: "优化高对比配色与优先级调度".into(),
                    quota: "额度 86%".into(),
                    status: "thinking".into(),
                    progress: Some(75),
                    ttl_secs: 20,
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
                "产品群".to_string(),
                "收到一条测试微信通知，展示完毕后将自动隐藏".to_string(),
                &st.runtime.hub,
            );
            (st.on_apply)(st.cfg.clone());
        }
        ID_T4_WX_CLEAR => {
            st.runtime.wechat_store.mark_all_read(&st.runtime.hub);
            (st.on_apply)(st.cfg.clone());
        }
        ID_T5_TODO_APPLY | ID_T5_TODO_SOUND => {
            st.cfg.modules.todo.play_sound_on_due = get_checked(st, 5, ID_T5_TODO_SOUND);
            st.cfg.modules.todo.remind_before_mins = get_edit_u32(st, 5, ID_T5_TODO_REMIND_MINS, 5);
            st.cfg.sanitize();
            (st.on_apply)(st.cfg.clone());
            if id == ID_T5_TODO_APPLY {
                show_info(st.hwnd, "待办提醒策略已保存！");
            }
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

unsafe fn repaint_ctrl(st: &SettingsState, tab: usize, id: usize) {
    if let Some(h) = find_ctrl(st, tab, id) {
        InvalidateRect(h, ptr::null(), 1);
    }
}

unsafe fn find_ctrl(st: &SettingsState, tab: usize, id: usize) -> Option<HWND> {
    st.tab_controls[tab]
        .iter()
        .find(|&&h| GetDlgCtrlID(h) as usize == id)
        .copied()
}

unsafe fn create_gp_font_family(name: &str) -> *mut GpFontFamily {
    let mut fam: *mut GpFontFamily = ptr::null_mut();
    let wide = to_wide(name);
    if GdipCreateFontFamilyFromName(wide.as_ptr(), ptr::null_mut(), &mut fam) == 0 && !fam.is_null()
    {
        return fam;
    }
    GdipGetGenericFontFamilySansSerif(&mut fam);
    fam
}

#[allow(clippy::too_many_arguments)]
unsafe fn gp_draw_text(
    g: *mut GpGraphics,
    text: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    font: *mut GpFont,
    fmt: *mut GpStringFormat,
    color: u32,
) {
    if text.is_empty() || font.is_null() || fmt.is_null() {
        return;
    }
    let mut br: *mut GpSolidFill = ptr::null_mut();
    GdipCreateSolidFill(color, &mut br);
    if br.is_null() {
        return;
    }
    let wide = to_wide(text);
    let rect = RectF { x, y, width: w, height: h };
    GdipDrawString(
        g,
        wide.as_ptr(),
        (wide.len() - 1) as i32,
        font,
        &rect,
        fmt,
        br as *const GpBrush,
    );
    GdipDeleteBrush(br as *mut GpBrush);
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
unsafe fn create_owner_button(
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
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW as u32,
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

unsafe fn get_edit_f64(st: &SettingsState, tab: usize, id: usize, default: f64) -> f64 {
    get_edit_string(st, tab, id).trim().parse::<f64>().unwrap_or(default)
}

unsafe fn show_info(owner: HWND, msg: &str) {
    let title = to_wide("RustTaskbar");
    let body = to_wide(msg);
    MessageBoxW(owner, body.as_ptr(), title.as_ptr(), MB_OK | MB_ICONINFORMATION);
}
