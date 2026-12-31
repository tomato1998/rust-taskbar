use crate::autostart;
use crate::collectors::ai_tasks::AiHookPayload;
use crate::collectors::todo::{TodoInput, TodoPriority, TodoRepeat};
use crate::collectors::CollectorRuntime;
use crate::config::{
    format_hex_rgb, parse_hex_rgb, AppConfig, BarAnchor, DockMode, LayoutMode, ModuleDisplayMode,
    PrivacyMode, ScrollStyle, StockColorScheme, StockWatchItem, ThemeMode, TransitionStyle,
};
use crate::gdiplus::{
    argb, create_programmatic_tray_icon, create_rounded_rect_path, GdipCreateFont,
    GdipCreateFontFamilyFromName,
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
use std::fs;
use std::path::PathBuf;
use std::ptr;
use std::sync::Arc;
use windows_sys::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreateSolidBrush,
    DeleteDC, DeleteObject, EndPaint, FillRect, InvalidateRect, SelectObject, SetBkColor,
    SetBkMode, SetTextColor, UpdateWindow, DEFAULT_CHARSET, DEFAULT_PITCH, FW_BOLD, FW_NORMAL,
    HBRUSH, HDC, HFONT, OPAQUE, OUT_DEFAULT_PRECIS, PAINTSTRUCT, SRCCOPY,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::DRAWITEMSTRUCT;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow, GetClientRect, GetDlgCtrlID,
    GetWindowLongPtrW, GetWindowTextW, LoadCursorW, MessageBoxW, RegisterClassW, SendMessageW,
    SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow, BM_GETCHECK,
    BM_SETCHECK, BS_AUTOCHECKBOX, BS_OWNERDRAW, BS_PUSHBUTTON, CB_ADDSTRING, CB_GETCURSEL,
    CB_SETCURSEL, CBS_DROPDOWNLIST, ES_AUTOHSCROLL, ES_MULTILINE, ES_READONLY, GWLP_USERDATA,
    HICON, ICON_BIG, ICON_SMALL, IDC_ARROW, LB_ADDSTRING, LB_GETCURSEL, LB_RESETCONTENT,
    LB_SETCURSEL, LBS_NOTIFY, MB_ICONINFORMATION, MB_OK, SWP_NOZORDER, SW_HIDE, SW_SHOW, WM_CLOSE,
    WM_COMMAND, WM_CTLCOLORBTN, WM_CTLCOLORSTATIC, WM_DESTROY, WM_DRAWITEM, WM_ERASEBKGND,
    WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_PAINT, WM_SETFONT, WM_SETICON, WNDCLASSW, WS_BORDER,
    WS_CAPTION, WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_CLIENTEDGE, WS_MINIMIZEBOX,
    WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VSCROLL,
};

const SETTINGS_CLASS: &str = "RustTaskbarFluentSettingsWnd";
const WM_MOUSELEAVE: u32 = 0x02A3;
const TAB_COUNT: usize = 7;
const WIN_W_DIP: i32 = 868;
const WIN_H_DIP: i32 = 640;
const SIDEBAR_W_DIP: i32 = 192;

const TAB_TITLES: [&str; TAB_COUNT] = [
    "常规与停靠",
    "模块与优先级",
    "网易云歌词",
    "股票行情",
    "AI 任务监控",
    "微信通知",
    "待办提醒",
];

const TAB_SUBTITLES: [&str; TAB_COUNT] = [
    "配置任务栏嵌入方式、尺寸、无背景透明融合、空闲自动隐身与开机启动",
    "总控管理全部模块：设置优先级、触发策略（常驻 / 仅事件通知 / 轮播）、通知时长与跑马灯",
    "配置网易云实时歌词同步、放歌常驻或仅事件通知、翻译歌词、时间轴偏移与本地缓存",
    "配置自选股、波动预警、定时播报、独立字体与高对比度涨跌配色（支持自定义取色）",
    "仅在执行 AI 任务时自动展示思考过程、当前步骤与额度，支持本地 HTTP Hook 推送",
    "平时静默不展示，仅在收到新微信通知时按优先级抢占展示，支持三级隐私脱敏",
    "仅在到达提前提醒窗口或到期时触发提示，支持周期重复、到点提示音与快捷延后",
];

const TAB_ICONS: [&str; TAB_COUNT] = ["⚙", "☰", "♪", "◈", "✦", "◉", "✓"];

// Palette (Win32 COLORREF is 0x00BBGGRR)
const CANVAS_BGR: u32 = 0x00FC_F8F6; // #F6F8FC
const SIDEBAR_BGR: u32 = 0x00F8_F3EF; // #EFF3F8
const CARD_BGR: u32 = 0x00FF_FFFF; // #FFFFFF
const TEXT_BGR: u32 = 0x003B_291E; // #1E293B

// Tab 0 controls (General & Docking)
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

// Tab 1 controls (Global Module Manager: Priority, Display Mode & Scroll)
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

// Tab 2 controls (NetEase Lyrics - dedicated)
const ID_T2_LRC_MODE: usize = 400;
const ID_T2_LRC_TRANS: usize = 401;
const ID_T2_LRC_NETEASE_ONLY: usize = 402;
const ID_T2_LRC_OFFSET: usize = 403;
const ID_T2_LRC_CLEAR_CACHE: usize = 404;
const ID_T2_APPLY: usize = 405;

// Tab 3 controls (Per-Stock Rules, Market Hours, Batch Paging, Font & Colors)
const ID_T3_STK_LIST: usize = 450;
const ID_T3_STK_ADD: usize = 451;
const ID_T3_STK_DEL: usize = 452;
const ID_T3_W_SYM: usize = 453;
const ID_T3_W_ALIAS: usize = 454;
const ID_T3_W_EN: usize = 455;
const ID_T3_W_ALERT_EN: usize = 469;
const ID_T3_W_WIN: usize = 470;
const ID_T3_W_DELTA: usize = 471;
const ID_T3_W_ABS: usize = 472;
const ID_T3_W_HIGH: usize = 473;
const ID_T3_W_LOW: usize = 474;
const ID_T3_W_UPDATE: usize = 475;
const ID_T3_STK_HIDE_CLOSED: usize = 476;
const ID_T3_STK_SCHEME: usize = 456;
const ID_T3_STK_REFRESH: usize = 457;
const ID_T3_STK_FONT_FAM: usize = 458;
const ID_T3_STK_FONT_SIZE: usize = 459;
const ID_T3_STK_UP_COLOR: usize = 460;
const ID_T3_STK_DOWN_COLOR: usize = 461;
const ID_T3_STK_FLAT_COLOR: usize = 462;
const ID_T3_STK_NAME_COLOR: usize = 463;
const ID_T3_STK_PRESET_LIGHT: usize = 464;
const ID_T3_STK_PRESET_DARK: usize = 465;
const ID_T3_APPLY: usize = 466;
const ID_T3_STK_BATCH_SIZE: usize = 467;
const ID_T3_STK_BATCH_SECS: usize = 468;

// Tab 4 controls (AI Monitor - dedicated)
const ID_T4_AI_AGY: usize = 500;
const ID_T4_AI_CURSOR: usize = 501;
const ID_T4_AI_QODER: usize = 502;
const ID_T4_AI_DSH: usize = 503;
const ID_T4_AI_T3CODE: usize = 513;
const ID_T4_AI_THINKING: usize = 504;
const ID_T4_AI_QUOTA: usize = 505;
const ID_T4_AI_IDLE: usize = 506;
const ID_T4_AI_WINDOW: usize = 507;
const ID_T4_API_EN: usize = 508;
const ID_T4_API_PORT: usize = 509;
const ID_T4_API_TOKEN: usize = 510;
const ID_T4_TEST_AI: usize = 511;
const ID_T4_APPLY: usize = 512;

// Tab 5 controls (WeChat - dedicated)
const ID_T5_WX_PRIVACY: usize = 600;
const ID_T5_WX_MAXCHARS: usize = 601;
const ID_T5_WX_EXPIRE: usize = 602;
const ID_T5_WX_TEST: usize = 603;
const ID_T5_WX_CLEAR: usize = 604;
const ID_T5_APPLY: usize = 605;

// Tab 6 controls (Todo - dedicated)
const ID_T6_TODO_LIST: usize = 700;
const ID_T6_TODO_TITLE: usize = 701;
const ID_T6_TODO_DUE: usize = 702;
const ID_T6_TODO_PRIO: usize = 703;
const ID_T6_TODO_REPEAT: usize = 704;
const ID_T6_TODO_ADD: usize = 705;
const ID_T6_TODO_DONE: usize = 706;
const ID_T6_TODO_SNOOZE: usize = 707;
const ID_T6_TODO_DEL: usize = 708;
const ID_T6_TODO_SOUND: usize = 709;
const ID_T6_TODO_REMIND_MINS: usize = 710;
const ID_T6_TODO_APPLY: usize = 711;
const ID_T6_TODO_PIN: usize = 712;
const ID_T6_TODO_NOTIFY: usize = 713;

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
    tracking_mouse: bool,
    selected_module: ModuleId,
    ordered_modules: Vec<ModuleId>,
    selected_stock_idx: usize,
    todo_ids: Vec<String>,
    tab_controls: [Vec<HWND>; TAB_COUNT],
    font_ui: HFONT,
    font_bold: HFONT,
    canvas_brush: HBRUSH,
    card_brush: HBRUSH,
    window_icon: HICON,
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
            if !self.window_icon.is_null() {
                DestroyIcon(self.window_icon);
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
            style: 0,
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
        // Created hidden + WS_CLIPCHILDREN | WS_CLIPSIBLINGS to eliminate opening flash and mouse-hover flicker.
        let hwnd = CreateWindowExW(
            0,
            cls_w.as_ptr(),
            title_w.as_ptr(),
            WS_OVERLAPPED
                | WS_CAPTION
                | WS_SYSMENU
                | WS_MINIMIZEBOX
                | WS_CLIPCHILDREN
                | WS_CLIPSIBLINGS,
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

        let window_icon = create_programmatic_tray_icon();
        if !window_icon.is_null() {
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL as WPARAM, window_icon as LPARAM);
            SendMessageW(hwnd, WM_SETICON, ICON_BIG as WPARAM, window_icon as LPARAM);
        }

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
            tracking_mouse: false,
            selected_module: first_mod,
            ordered_modules,
            selected_stock_idx: 0,
            todo_ids: Vec::new(),
            tab_controls: Default::default(),
            font_ui,
            font_bold,
            canvas_brush,
            card_brush,
            window_icon,
            dpi_scale: s,
        });

        let ptr_state = Box::into_raw(state);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr_state as isize);

        // Build all child controls hidden first, activate ONLY initial_tab, then reveal window atomically.
        build_all_tabs(&mut *ptr_state, hinst);
        switch_tab(&mut *ptr_state, (*ptr_state).active_tab);
        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);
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
            CardDef { x, y: 168, w, h: 356, title: "全部模块优先级、触发模式与跑马灯总控" },
        ],
        2 => vec![
            CardDef { x, y: 78, w, h: 204, title: "网易云音乐实时歌词与展示策略" },
            CardDef { x, y: 294, w, h: 190, title: "本地歌词缓存与工作方式说明" },
        ],
        3 => vec![
            CardDef { x, y: 78, w, h: 242, title: "单只股票独立监控与时间窗口预警配置" },
            CardDef { x, y: 332, w, h: 192, title: "收市隐藏、分批展示与高对比配色" },
        ],
        4 => vec![
            CardDef { x, y: 78, w, h: 184, title: "AI 工具自动探测与思考 / 额度展示" },
            CardDef { x, y: 274, w, h: 250, title: "内置本地 HTTP Hook 上报服务" },
        ],
        5 => vec![
            CardDef { x, y: 78, w, h: 214, title: "微信系统通知捕获与隐私脱敏" },
            CardDef { x, y: 304, w, h: 146, title: "静默策略说明" },
        ],
        6 => vec![
            CardDef { x, y: 78, w, h: 256, title: "待办列表与提前提醒策略" },
            CardDef { x, y: 346, w, h: 176, title: "新增待办提醒" },
        ],
        _ => Vec::new(),
    }
}

unsafe fn build_all_tabs(st: &mut SettingsState, hinst: HINSTANCE) {
    build_tab0_general(st, hinst);
    build_tab1_modules(st, hinst);
    build_tab2_lyrics(st, hinst);
    build_tab3_stock(st, hinst);
    build_tab4_ai(st, hinst);
    build_tab5_wechat(st, hinst);
    build_tab6_todo(st, hinst);
}

unsafe fn build_tab0_general(st: &mut SettingsState, hinst: HINSTANCE) {
    let x = SIDEBAR_W_DIP + 38;
    let c = &mut st.tab_controls[0];

    // Card 1: Docking & Size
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

    // Card 2: Appearance & Smart Idle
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

    c.push(create_checkbox(st.hwnd, hinst, ID_T0_HIDE_IDLE, "所有模块均空闲/无通知时自动隐藏任务栏条（推荐）", x, 368, 430, 22, st.cfg.bar.hide_when_idle, st.font_bold));
    c.push(create_checkbox(st.hwnd, hinst, ID_T0_SHOW_BADGE, "显示左侧彩色模块徽章", x, 400, 220, 22, st.cfg.appearance.show_module_badge, st.font_ui));
    c.push(create_checkbox(st.hwnd, hinst, ID_T0_PAUSE_HOVER, "鼠标悬停时暂停轮播与跑马灯", x + 245, 400, 260, 22, st.cfg.bar.pause_on_hover, st.font_ui));
    c.push(create_checkbox(st.hwnd, hinst, ID_T0_HIDE_FS, "全屏应用时自动避让隐藏", x, 432, 220, 22, st.cfg.bar.hide_in_fullscreen, st.font_ui));
    c.push(create_checkbox(st.hwnd, hinst, ID_T0_ALLOW_DRAG, "允许 Alt+左键拖拽位置与右边缘调宽", x + 245, 432, 290, 22, st.cfg.bar.allow_drag, st.font_ui));
    c.push(create_checkbox(st.hwnd, hinst, ID_T0_AUTOSTART, "随 Windows 开机自动启动", x, 466, 240, 22, autostart::is_autostart_enabled(), st.font_ui));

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
        WS_CHILD | WS_TABSTOP | WS_VSCROLL | LBS_NOTIFY as u32,
        sc(x, s),
        sc(208, s),
        sc(232, s),
        sc(260, s),
        st.hwnd,
        ID_T1_MOD_LIST as _,
        hinst,
        ptr::null(),
    );
    SendMessageW(lb, WM_SETFONT, st.font_ui as WPARAM, 0);
    c.push(lb);

    c.push(create_button(st.hwnd, hinst, ID_T1_MOVE_UP, "↑ 上移顺序", x, 476, 110, 30, st.font_ui));
    c.push(create_button(st.hwnd, hinst, ID_T1_MOVE_DOWN, "↓ 下移顺序", x + 122, 476, 110, 30, st.font_ui));

    let rx = x + 250;
    c.push(create_checkbox(st.hwnd, hinst, ID_T1_M_ENABLED, "启用当前模块", rx, 208, 130, 22, true, st.font_bold));
    c.push(create_checkbox(st.hwnd, hinst, ID_T1_M_SKIP_EMPTY, "空内容自动隐藏", rx + 148, 208, 150, 22, true, st.font_ui));

    c.push(create_label(st.hwnd, hinst, "展示策略:", rx, 244, 68, 22, st.font_ui));
    let cb_dm = create_combo(st.hwnd, hinst, ID_T1_M_DISP_MODE, rx + 72, 240, 252, 120, st.font_ui);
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
    let cb_sc = create_combo(st.hwnd, hinst, ID_T1_M_SCROLL_STYLE, rx + 72, 348, 252, 120, st.font_ui);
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
        "说明：常驻模块按优先级显示（默认 歌词90 > 股票70 > 待办50），其余折叠到点击弹窗；通知事件不分优先级，触发即通知。",
        rx,
        462,
        340,
        44,
        st.font_ui,
    ));

    c.push(create_owner_button(st.hwnd, hinst, ID_T1_APPLY, "保存并应用模块优先级设置", x - 16, 536, 226, 36, st.font_bold));

    refresh_module_listbox(st);
    populate_selected_module_fields(st);
}

unsafe fn build_tab2_lyrics(st: &mut SettingsState, hinst: HINSTANCE) {
    let x = SIDEBAR_W_DIP + 38;
    let c = &mut st.tab_controls[2];
    let lrc = &st.cfg.modules.lyrics;

    // Card 1: NetEase Lyrics & Display Mode
    c.push(create_label(st.hwnd, hinst, "歌词展示方式:", x, 120, 96, 22, st.font_ui));
    let cb_mode = create_combo(st.hwnd, hinst, ID_T2_LRC_MODE, x + 102, 116, 320, 120, st.font_ui);
    combo_add_items(
        cb_mode,
        &[
            "放歌时常驻展示，暂停/不放歌时自动隐藏（推荐）",
            "仅在切歌或开始播放时事件通知（按通知时长收起）",
            "参与常规轮播（与同优先级模块轮换）",
        ],
    );
    combo_set_sel(
        cb_mode,
        match lrc.playback.display_mode {
            ModuleDisplayMode::AlwaysWhenActive => 0,
            ModuleDisplayMode::EventOnly => 1,
            ModuleDisplayMode::Carousel => 2,
        },
    );
    c.push(cb_mode);

    c.push(create_checkbox(
        st.hwnd,
        hinst,
        ID_T2_LRC_TRANS,
        "优先同时显示中文翻译歌词（外语歌曲适用）",
        x,
        160,
        360,
        22,
        lrc.show_translation,
        st.font_ui,
    ));
    c.push(create_checkbox(
        st.hwnd,
        hinst,
        ID_T2_LRC_NETEASE_ONLY,
        "仅监听网易云音乐（忽略浏览器或其他播放器）",
        x,
        192,
        360,
        22,
        lrc.prefer_netease_only,
        st.font_ui,
    ));

    c.push(create_label(st.hwnd, hinst, "歌词时间轴偏移(ms):", x, 232, 132, 22, st.font_ui));
    c.push(create_edit(
        st.hwnd,
        hinst,
        ID_T2_LRC_OFFSET,
        &lrc.lyric_offset_ms.to_string(),
        x + 138,
        228,
        80,
        24,
        st.font_ui,
    ));
    c.push(create_label(
        st.hwnd,
        hinst,
        "正值提前显示，负值延后显示",
        x + 228,
        232,
        220,
        22,
        st.font_ui,
    ));

    // Card 2: Cache & Tips
    c.push(create_label(
        st.hwnd,
        hinst,
        "• 参考岛仔方案：采用网易云原生增量日志 (cloudmusic.elog) + 严格零 SMTC 隔离，支持拖动进度条实时秒级同步与精确 songId 歌词匹配。\r\n• 内置网易云最小化切歌防冻结守护：自动解除 Windows 11 效率模式与 IDLE 优先级限频（零弹窗、不抢焦点），彻底解决最小化后无法自动切下一首。\r\n• 歌词自动调用网易云完整接口（LRC + [offset] + YRC 逐字兜底）并缓存到本地；若某首歌歌词异常，可清空缓存重新拉取。",
        x,
        334,
        565,
        96,
        st.font_ui,
    ));
    c.push(create_button(
        st.hwnd,
        hinst,
        ID_T2_LRC_CLEAR_CACHE,
        "清空本地歌词缓存",
        x,
        438,
        155,
        30,
        st.font_ui,
    ));

    c.push(create_owner_button(
        st.hwnd,
        hinst,
        ID_T2_APPLY,
        "保存并应用歌词设置",
        x - 16,
        536,
        190,
        36,
        st.font_bold,
    ));
}

unsafe fn build_tab3_stock(st: &mut SettingsState, hinst: HINSTANCE) {
    let x = SIDEBAR_W_DIP + 38;
    let s = st.dpi_scale;
    st.cfg.modules.stock.sync_watch_list();
    let c = &mut st.tab_controls[3];

    // Card 1: Per-stock watch list + independent alert parameters (y = 78..320)
    let lb = CreateWindowExW(
        WS_EX_CLIENTEDGE,
        to_wide("LISTBOX").as_ptr(),
        ptr::null(),
        WS_CHILD | WS_TABSTOP | WS_VSCROLL | LBS_NOTIFY as u32,
        sc(x, s),
        sc(114, s),
        sc(220, s),
        sc(158, s),
        st.hwnd,
        ID_T3_STK_LIST as _,
        hinst,
        ptr::null(),
    );
    SendMessageW(lb, WM_SETFONT, st.font_ui as WPARAM, 0);
    c.push(lb);

    c.push(create_button(st.hwnd, hinst, ID_T3_STK_ADD, "＋ 新增股票", x, 278, 106, 28, st.font_ui));
    c.push(create_button(st.hwnd, hinst, ID_T3_STK_DEL, "删除选中", x + 114, 278, 106, 28, st.font_ui));

    let rx = x + 236;
    c.push(create_label(st.hwnd, hinst, "股票代码:", rx, 118, 66, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T3_W_SYM, "", rx + 68, 114, 106, 24, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "简称:", rx + 184, 118, 40, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T3_W_ALIAS, "", rx + 226, 114, 116, 24, st.font_ui));

    c.push(create_checkbox(st.hwnd, hinst, ID_T3_W_EN, "启用监控", rx, 150, 96, 22, true, st.font_bold));
    c.push(create_checkbox(st.hwnd, hinst, ID_T3_W_ALERT_EN, "触发条件时单独弹出预警通知", rx + 106, 150, 236, 22, true, st.font_ui));

    c.push(create_label(st.hwnd, hinst, "时间窗口(秒):", rx, 184, 88, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T3_W_WIN, "120", rx + 92, 180, 62, 24, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "窗口波动(%):", rx + 168, 184, 86, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T3_W_DELTA, "0.6", rx + 258, 180, 84, 24, st.font_ui));

    c.push(create_label(st.hwnd, hinst, "日涨跌(%):", rx, 218, 88, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T3_W_ABS, "2.5", rx + 92, 214, 62, 24, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "价格上限(0关):", rx + 168, 218, 94, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T3_W_HIGH, "0", rx + 266, 214, 76, 24, st.font_ui));

    c.push(create_label(st.hwnd, hinst, "价格下限(0关):", rx, 252, 94, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T3_W_LOW, "0", rx + 96, 248, 76, 24, st.font_ui));
    c.push(create_button(st.hwnd, hinst, ID_T3_W_UPDATE, "✓ 应用到当前股票", rx + 186, 246, 156, 28, st.font_bold));
    c.push(create_label(st.hwnd, hinst, "代码格式：sh000001 / sz000858 / hk00700 / usNVDA", rx, 284, 345, 22, st.font_ui));

    // Card 2: Market hours, batch paging, independent font & colors (y = 332..524)
    let stk = &st.cfg.modules.stock;
    c.push(create_checkbox(
        st.hwnd,
        hinst,
        ID_T3_STK_HIDE_CLOSED,
        "收市期间不展示(A股/港股/美股)",
        x,
        372,
        228,
        22,
        stk.hide_when_market_closed,
        st.font_bold,
    ));
    c.push(create_label(st.hwnd, hinst, "每次展示(只):", x + 236, 374, 88, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T3_STK_BATCH_SIZE, &stk.display_batch_size.to_string(), x + 328, 370, 40, 24, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "每批(秒):", x + 378, 374, 62, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T3_STK_BATCH_SECS, &stk.playback.item_cycle_secs.to_string(), x + 442, 370, 40, 24, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "拉取(秒):", x + 490, 374, 60, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T3_STK_REFRESH, &stk.refresh_secs.to_string(), x + 550, 370, 36, 24, st.font_ui));

    c.push(create_label(st.hwnd, hinst, "涨跌:", x, 408, 38, 22, st.font_ui));
    let cb_sc = create_combo(st.hwnd, hinst, ID_T3_STK_SCHEME, x + 40, 404, 148, 100, st.font_ui);
    combo_add_items(cb_sc, &["红涨绿跌 (A/港股)", "绿涨红跌 (美股)"]);
    combo_set_sel(cb_sc, match stk.color_scheme { StockColorScheme::Cn => 0, StockColorScheme::Us => 1 });
    c.push(cb_sc);
    c.push(create_label(st.hwnd, hinst, "字体:", x + 198, 408, 38, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T3_STK_FONT_FAM, &stk.font_family, x + 238, 404, 118, 24, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "字号:", x + 364, 408, 38, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T3_STK_FONT_SIZE, &format!("{:.0}", stk.font_size), x + 404, 404, 36, 24, st.font_ui));
    c.push(create_button(st.hwnd, hinst, ID_T3_STK_PRESET_LIGHT, "浅色预设", x + 448, 402, 66, 28, st.font_ui));
    c.push(create_button(st.hwnd, hinst, ID_T3_STK_PRESET_DARK, "深色预设", x + 520, 402, 66, 28, st.font_ui));

    c.push(create_owner_button(st.hwnd, hinst, ID_T3_STK_UP_COLOR, "上涨颜色", x, 446, 136, 36, st.font_ui));
    c.push(create_owner_button(st.hwnd, hinst, ID_T3_STK_DOWN_COLOR, "下跌颜色", x + 148, 446, 136, 36, st.font_ui));
    c.push(create_owner_button(st.hwnd, hinst, ID_T3_STK_FLAT_COLOR, "平盘颜色", x + 296, 446, 136, 36, st.font_ui));
    c.push(create_owner_button(st.hwnd, hinst, ID_T3_STK_NAME_COLOR, "名称颜色", x + 444, 446, 136, 36, st.font_ui));

    c.push(create_label(
        st.hwnd,
        hinst,
        "提示：放歌期间股票折叠至点击弹窗并即点即刷；单股触发预警时无论是否放歌均单独通知。",
        x,
        490,
        580,
        24,
        st.font_ui,
    ));

    c.push(create_owner_button(st.hwnd, hinst, ID_T3_APPLY, "保存并应用股票设置", x - 16, 536, 190, 36, st.font_bold));

    refresh_stock_listbox(st);
    populate_selected_stock_fields(st);
}

unsafe fn build_tab4_ai(st: &mut SettingsState, hinst: HINSTANCE) {
    let x = SIDEBAR_W_DIP + 38;
    let c = &mut st.tab_controls[4];
    let ai = &st.cfg.modules.ai_tasks;

    c.push(create_checkbox(st.hwnd, hinst, ID_T4_AI_AGY, "Antigravity (思考/步骤/模型)", x, 114, 240, 22, ai.watch_antigravity, st.font_ui));
    c.push(create_checkbox(st.hwnd, hinst, ID_T4_AI_CURSOR, "Cursor (Agent Worker)", x + 265, 114, 240, 22, ai.watch_cursor, st.font_ui));
    c.push(create_checkbox(st.hwnd, hinst, ID_T4_AI_QODER, "Qoder CN IDE (ChatEditing)", x, 142, 240, 22, ai.watch_qoder, st.font_ui));
    c.push(create_checkbox(st.hwnd, hinst, ID_T4_AI_DSH, "DeepSeek Harness (任务与操作)", x + 265, 142, 260, 22, ai.watch_deepseek_harness, st.font_ui));
    c.push(create_checkbox(st.hwnd, hinst, ID_T4_AI_T3CODE, "T3 Code (任务执行 / 完成 / 待确认 / 桌面通知)", x, 170, 380, 22, ai.watch_t3code, st.font_bold));

    c.push(create_checkbox(st.hwnd, hinst, ID_T4_AI_THINKING, "附带简短任务摘要(截断)", x, 200, 210, 22, ai.show_thinking, st.font_ui));
    c.push(create_checkbox(st.hwnd, hinst, ID_T4_AI_QUOTA, "展示额度 / 模型信息", x + 215, 200, 175, 22, ai.show_quota, st.font_ui));
    c.push(create_checkbox(st.hwnd, hinst, ID_T4_AI_IDLE, "空闲时也显示", x + 400, 200, 130, 22, ai.show_idle_tools, st.font_ui));

    c.push(create_label(st.hwnd, hinst, "无变化超时归零(秒):", x, 230, 130, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T4_AI_WINDOW, &ai.active_window_secs.to_string(), x + 134, 226, 62, 24, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "（仅真实任务推进时展示，空闲不误报）", x + 204, 230, 280, 22, st.font_ui));

    // Card 2: HTTP Hook API
    c.push(create_checkbox(st.hwnd, hinst, ID_T4_API_EN, "启用本地 HTTP Hook 服务 (127.0.0.1)", x, 312, 265, 22, st.cfg.local_api.enabled, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "端口:", x + 280, 314, 40, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T4_API_PORT, &st.cfg.local_api.port.to_string(), x + 324, 310, 66, 24, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "Token(可选):", x, 344, 86, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T4_API_TOKEN, &st.cfg.local_api.auth_token, x + 90, 340, 300, 24, st.font_ui));

    let sample = format!(
        "PowerShell Hook 示例（支持 thinking 思考与 quota 额度字段）:\r\nInvoke-RestMethod -Method Post -Uri http://127.0.0.1:{}/api/ai/status `\r\n  -ContentType 'application/json; charset=utf-8' `\r\n  -Body '{{\"tool\":\"t3code\",\"task\":\"重构模块\",\"thinking\":\"分析边界条件\",\"quota\":\"额度 86%\",\"status\":\"thinking\",\"progress\":65}}'",
        st.cfg.local_api.port
    );
    let s = st.dpi_scale;
    let ro_edit = CreateWindowExW(
        WS_EX_CLIENTEDGE,
        to_wide("EDIT").as_ptr(),
        to_wide(&sample).as_ptr(),
        WS_CHILD | ES_MULTILINE as u32 | ES_READONLY as u32 | WS_VSCROLL,
        sc(x, s),
        sc(376, s),
        sc(570, s),
        sc(132, s),
        st.hwnd,
        0 as _,
        hinst,
        ptr::null(),
    );
    SendMessageW(ro_edit, WM_SETFONT, st.font_ui as WPARAM, 0);
    c.push(ro_edit);

    c.push(create_owner_button(st.hwnd, hinst, ID_T4_APPLY, "保存并应用 AI 设置", x - 16, 536, 176, 36, st.font_bold));
    c.push(create_button(st.hwnd, hinst, ID_T4_TEST_AI, "推送模拟 AI 思考+额度测试", x + 178, 536, 205, 36, st.font_ui));
}

unsafe fn build_tab5_wechat(st: &mut SettingsState, hinst: HINSTANCE) {
    let x = SIDEBAR_W_DIP + 38;
    let c = &mut st.tab_controls[5];

    c.push(create_label(st.hwnd, hinst, "隐私显示模式:", x, 118, 96, 22, st.font_ui));
    let cb_p = create_combo(st.hwnd, hinst, ID_T5_WX_PRIVACY, x + 100, 114, 260, 120, st.font_ui);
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
    c.push(create_edit(st.hwnd, hinst, ID_T5_WX_MAXCHARS, &st.cfg.modules.wechat.max_preview_chars.to_string(), x + 132, 154, 70, 24, st.font_ui));

    c.push(create_label(st.hwnd, hinst, "历史记录过期(分钟):", x, 198, 126, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T5_WX_EXPIRE, &st.cfg.modules.wechat.auto_expire_mins.to_string(), x + 132, 194, 70, 24, st.font_ui));

    c.push(create_label(
        st.hwnd,
        hinst,
        "• 微信通知默认采用「触发即通知」策略（不分优先级），平时静默不占空间，来新消息立即抢占展示。\r\n• 原生三通道监听：通过 Windows UIA 读取微信 4.x/3.x 会话新消息（自动跳过免打扰群）+ 后台 WAL 变更兜底 + 系统通知库兼容。\r\n• 左键点击通知条可快速置前微信并清零未读提示；完全不触碰加密密钥或注入微信进程。",
        x,
        344,
        565,
        82,
        st.font_ui,
    ));

    c.push(create_owner_button(st.hwnd, hinst, ID_T5_APPLY, "保存微信设置", x - 16, 536, 150, 36, st.font_bold));
    c.push(create_button(st.hwnd, hinst, ID_T5_WX_TEST, "发送一条测试微信通知", x + 150, 536, 175, 36, st.font_ui));
    c.push(create_button(st.hwnd, hinst, ID_T5_WX_CLEAR, "清空所有未读", x + 340, 536, 130, 36, st.font_ui));
}

unsafe fn build_tab6_todo(st: &mut SettingsState, hinst: HINSTANCE) {
    let x = SIDEBAR_W_DIP + 38;
    let c = &mut st.tab_controls[6];

    c.push(create_checkbox(st.hwnd, hinst, ID_T6_TODO_SOUND, "到点提醒时播放提示音", x, 114, 190, 22, st.cfg.modules.todo.play_sound_on_due, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "提前提醒(分钟):", x + 210, 116, 102, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T6_TODO_REMIND_MINS, &st.cfg.modules.todo.remind_before_mins.to_string(), x + 316, 112, 54, 24, st.font_ui));
    c.push(create_button(st.hwnd, hinst, ID_T6_TODO_APPLY, "保存提醒策略", x + 382, 110, 108, 28, st.font_ui));

    let s = st.dpi_scale;
    let lb = CreateWindowExW(
        WS_EX_CLIENTEDGE,
        to_wide("LISTBOX").as_ptr(),
        ptr::null(),
        WS_CHILD | WS_TABSTOP | WS_VSCROLL | LBS_NOTIFY as u32,
        sc(x, s),
        sc(148, s),
        sc(570, s),
        sc(138, s),
        st.hwnd,
        ID_T6_TODO_LIST as _,
        hinst,
        ptr::null(),
    );
    SendMessageW(lb, WM_SETFONT, st.font_ui as WPARAM, 0);
    c.push(lb);

    c.push(create_button(st.hwnd, hinst, ID_T6_TODO_DONE, "✓ 标记完成", x, 294, 118, 30, st.font_ui));
    c.push(create_button(st.hwnd, hinst, ID_T6_TODO_SNOOZE, "延后 10 分钟", x + 130, 294, 126, 30, st.font_ui));
    c.push(create_button(st.hwnd, hinst, ID_T6_TODO_DEL, "删除选中", x + 268, 294, 98, 30, st.font_ui));

    // Card 2: Add todo
    c.push(create_label(st.hwnd, hinst, "待办标题:", x, 386, 72, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T6_TODO_TITLE, "", x + 76, 382, 492, 26, st.font_ui));

    c.push(create_label(st.hwnd, hinst, "提醒时间:", x, 424, 72, 22, st.font_ui));
    c.push(create_edit(st.hwnd, hinst, ID_T6_TODO_DUE, "18:00", x + 76, 420, 155, 26, st.font_ui));
    c.push(create_label(st.hwnd, hinst, "(如 18:30 或 2026-12-31 09:00)", x + 240, 424, 240, 22, st.font_ui));

    c.push(create_label(st.hwnd, hinst, "优先级:", x, 462, 58, 22, st.font_ui));
    let cb_pr = create_combo(st.hwnd, hinst, ID_T6_TODO_PRIO, x + 62, 458, 96, 100, st.font_ui);
    combo_add_items(cb_pr, &["普通", "高优先级", "低优先级"]);
    combo_set_sel(cb_pr, 0);
    c.push(cb_pr);

    c.push(create_label(st.hwnd, hinst, "重复:", x + 168, 462, 40, 22, st.font_ui));
    let cb_rp = create_combo(st.hwnd, hinst, ID_T6_TODO_REPEAT, x + 210, 458, 106, 100, st.font_ui);
    combo_add_items(cb_rp, &["不重复", "每天重复", "工作日重复"]);
    combo_set_sel(cb_rp, 0);
    c.push(cb_rp);

    c.push(create_checkbox(st.hwnd, hinst, ID_T6_TODO_PIN, "常驻展示", x + 332, 462, 92, 22, true, st.font_bold));
    c.push(create_checkbox(st.hwnd, hinst, ID_T6_TODO_NOTIFY, "到点通知", x + 432, 462, 92, 22, true, st.font_bold));

    c.push(create_owner_button(st.hwnd, hinst, ID_T6_TODO_ADD, "＋ 添加待办提醒", x - 16, 536, 170, 36, st.font_bold));

    refresh_todo_listbox(st);
}

unsafe fn switch_tab(st: &mut SettingsState, tab: usize) {
    let target = tab.min(TAB_COUNT - 1);
    // Hide inactive tabs first, then show active tab (prevents momentary overlap).
    for (idx, ctrls) in st.tab_controls.iter().enumerate() {
        if idx != target {
            for &h in ctrls {
                ShowWindow(h, SW_HIDE);
            }
        }
    }
    st.active_tab = target;
    // Sync dynamic views when entering specific tabs.
    match st.active_tab {
        1 => {
            refresh_module_listbox(st);
            populate_selected_module_fields(st);
        }
        2 => {
            if let Some(cb) = find_ctrl(st, 2, ID_T2_LRC_MODE) {
                combo_set_sel(
                    cb,
                    match st.cfg.modules.lyrics.playback.display_mode {
                        ModuleDisplayMode::AlwaysWhenActive => 0,
                        ModuleDisplayMode::EventOnly => 1,
                        ModuleDisplayMode::Carousel => 2,
                    },
                );
            }
        }
        3 => {
            refresh_stock_listbox(st);
            populate_selected_stock_fields(st);
        }
        6 => refresh_todo_listbox(st),
        _ => {}
    }
    for &h in &st.tab_controls[st.active_tab] {
        ShowWindow(h, SW_SHOW);
    }
    InvalidateRect(st.hwnd, ptr::null(), 0);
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

unsafe fn refresh_stock_listbox(st: &mut SettingsState) {
    let Some(lb) = find_ctrl(st, 3, ID_T3_STK_LIST) else {
        return;
    };
    SendMessageW(lb, LB_RESETCONTENT, 0, 0);
    st.cfg.modules.stock.sync_watch_list();
    let list = &st.cfg.modules.stock.watch_list;
    if st.selected_stock_idx >= list.len() {
        st.selected_stock_idx = list.len().saturating_sub(1);
    }
    for w in list {
        let en = if w.enabled { "开" } else { "关" };
        let name = if w.alias.is_empty() {
            w.symbol.as_str()
        } else {
            w.alias.as_str()
        };
        let al = if w.alert_enabled {
            format!("{}s±{:.1}%", w.alert_window_secs, w.alert_delta_pct)
        } else {
            "无预警".to_string()
        };
        let line = format!("[{en}] {} {name} · {al}", w.symbol);
        let wide = to_wide(&line);
        SendMessageW(lb, LB_ADDSTRING, 0, wide.as_ptr() as LPARAM);
    }
    if !list.is_empty() {
        SendMessageW(lb, LB_SETCURSEL, st.selected_stock_idx, 0);
    }
}

unsafe fn populate_selected_stock_fields(st: &SettingsState) {
    let Some(w) = st.cfg.modules.stock.watch_list.get(st.selected_stock_idx) else {
        set_edit_text(st, 3, ID_T3_W_SYM, "");
        set_edit_text(st, 3, ID_T3_W_ALIAS, "");
        return;
    };
    set_edit_text(st, 3, ID_T3_W_SYM, &w.symbol);
    set_edit_text(st, 3, ID_T3_W_ALIAS, &w.alias);
    set_checked(st, 3, ID_T3_W_EN, w.enabled);
    set_checked(st, 3, ID_T3_W_ALERT_EN, w.alert_enabled);
    set_edit_text(st, 3, ID_T3_W_WIN, &w.alert_window_secs.to_string());
    set_edit_text(st, 3, ID_T3_W_DELTA, &format!("{:.1}", w.alert_delta_pct));
    set_edit_text(st, 3, ID_T3_W_ABS, &format!("{:.1}", w.alert_abs_pct));
    set_edit_text(st, 3, ID_T3_W_HIGH, &format!("{:.2}", w.alert_price_high));
    set_edit_text(st, 3, ID_T3_W_LOW, &format!("{:.2}", w.alert_price_low));
}

unsafe fn read_selected_stock_fields_into_cfg(st: &mut SettingsState) {
    let sym = get_edit_string(st, 3, ID_T3_W_SYM).trim().to_string();
    if sym.is_empty() {
        return;
    }
    let alias = get_edit_string(st, 3, ID_T3_W_ALIAS).trim().to_string();
    let enabled = get_checked(st, 3, ID_T3_W_EN);
    let alert_enabled = get_checked(st, 3, ID_T3_W_ALERT_EN);
    let win = get_edit_u32(st, 3, ID_T3_W_WIN, 120);
    let delta = get_edit_f64(st, 3, ID_T3_W_DELTA, 0.6);
    let abs = get_edit_f64(st, 3, ID_T3_W_ABS, 2.5);
    let high = get_edit_f64(st, 3, ID_T3_W_HIGH, 0.0);
    let low = get_edit_f64(st, 3, ID_T3_W_LOW, 0.0);

    if let Some(w) = st.cfg.modules.stock.watch_list.get_mut(st.selected_stock_idx) {
        w.symbol = sym;
        w.alias = alias;
        w.enabled = enabled;
        w.alert_enabled = alert_enabled;
        w.alert_window_secs = win;
        w.alert_delta_pct = delta;
        w.alert_abs_pct = abs;
        w.alert_price_high = high;
        w.alert_price_low = low;
    }
}

unsafe fn refresh_todo_listbox(st: &mut SettingsState) {
    let Some(lb) = find_ctrl(st, 6, ID_T6_TODO_LIST) else {
        return;
    };
    SendMessageW(lb, LB_RESETCONTENT, 0, 0);
    st.todo_ids.clear();
    for item in st.runtime.todo_store.list_all() {
        let status = if item.done {
            "[已完成]"
        } else if item.pin_persistent && item.notify_on_due {
            "[常驻+通知]"
        } else if item.pin_persistent {
            "[常驻]"
        } else {
            "[通知]"
        };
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

fn nav_pill_rect(idx: usize, s: f32) -> RECT {
    let top = sc(84 + idx as i32 * 44 - 2, s);
    RECT {
        left: sc(8, s),
        top,
        right: sc(SIDEBAR_W_DIP - 6, s),
        bottom: top + sc(42, s),
    }
}

unsafe fn paint_double_buffered(st: &SettingsState, screen_dc: HDC, paint_rc: &RECT) {
    let mut client = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    GetClientRect(st.hwnd, &mut client);
    let cw = (client.right - client.left).max(1);
    let ch = (client.bottom - client.top).max(1);

    let mem_dc = CreateCompatibleDC(screen_dc);
    if mem_dc.is_null() {
        paint_fluent_chrome(st, screen_dc, &client);
        return;
    }
    let bmp = CreateCompatibleBitmap(screen_dc, cw, ch);
    if bmp.is_null() {
        DeleteDC(mem_dc);
        paint_fluent_chrome(st, screen_dc, &client);
        return;
    }
    let old = SelectObject(mem_dc, bmp);
    paint_fluent_chrome(st, mem_dc, &client);

    let bx = paint_rc.left.max(0);
    let by = paint_rc.top.max(0);
    let bw = (paint_rc.right - bx).max(0);
    let bh = (paint_rc.bottom - by).max(0);
    if bw > 0 && bh > 0 {
        BitBlt(screen_dc, bx, by, bw, bh, mem_dc, bx, by, SRCCOPY);
    }

    SelectObject(mem_dc, old);
    DeleteObject(bmp);
    DeleteDC(mem_dc);
}

unsafe fn paint_fluent_chrome(st: &SettingsState, hdc: HDC, rc: &RECT) {
    let s = st.dpi_scale;

    // Base fills
    FillRect(hdc, rc, st.canvas_brush);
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
        164.0 * s,
        24.0 * s,
        f_brand,
        fmt_near,
        argb(255, 23, 37, 84),
    );
    gp_draw_text(
        g,
        "v0.4.3 · 任务栏信息条",
        18.0 * s,
        44.0 * s,
        164.0 * s,
        18.0 * s,
        f_sub,
        fmt_near,
        argb(255, 100, 116, 139),
    );

    // Navigation rail items (7 tabs)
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
            let ind = create_rounded_rect_path(
                x + 2.0 * s,
                y + 8.0 * s,
                3.5 * s,
                h - 16.0 * s,
                2.0 * s,
            );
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
        625.0 * s,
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

    let bg_br = if matches!(
        id,
        ID_T3_STK_UP_COLOR | ID_T3_STK_DOWN_COLOR | ID_T3_STK_FLAT_COLOR | ID_T3_STK_NAME_COLOR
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
        ID_T3_STK_UP_COLOR => Some(("上涨", st.cfg.modules.stock.up_color.as_str(), (217, 45, 32))),
        ID_T3_STK_DOWN_COLOR => Some(("下跌", st.cfg.modules.stock.down_color.as_str(), (4, 120, 87))),
        ID_T3_STK_FLAT_COLOR => Some(("平盘", st.cfg.modules.stock.flat_color.as_str(), (71, 85, 105))),
        ID_T3_STK_NAME_COLOR => Some(("名称", st.cfg.modules.stock.name_color.as_str(), (17, 24, 39))),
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
            ID_T1_APPLY => "保存并应用模块优先级设置".to_string(),
            ID_T2_APPLY => "保存并应用歌词设置".to_string(),
            ID_T3_APPLY => "保存并应用股票设置".to_string(),
            ID_T4_APPLY => "保存并应用 AI 设置".to_string(),
            ID_T5_APPLY => "保存微信设置".to_string(),
            ID_T6_TODO_ADD => "＋ 添加待办提醒".to_string(),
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
            paint_double_buffered(st, hdc, &ps.rcPaint);
            EndPaint(hwnd, &ps);
            0
        }
        WM_MOUSEMOVE => {
            if !st.tracking_mouse {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                TrackMouseEvent(&mut tme);
                st.tracking_mouse = true;
            }
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            let hit = nav_tab_hit_test(x, y, st.dpi_scale);
            if hit != st.hover_tab {
                let prev = st.hover_tab;
                st.hover_tab = hit;
                // Only invalidate the exact nav pills that changed (zero flicker on right pane).
                if let Some(p) = prev {
                    let rc = nav_pill_rect(p, st.dpi_scale);
                    InvalidateRect(hwnd, &rc, 0);
                }
                if let Some(n) = hit {
                    let rc = nav_pill_rect(n, st.dpi_scale);
                    InvalidateRect(hwnd, &rc, 0);
                }
            }
            0
        }
        WM_MOUSELEAVE => {
            st.tracking_mouse = false;
            if let Some(prev) = st.hover_tab.take() {
                let rc = nav_pill_rect(prev, st.dpi_scale);
                InvalidateRect(hwnd, &rc, 0);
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
            SetBkMode(hdc, OPAQUE as i32);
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
                        InvalidateRect(st.hwnd, ptr::null(), 0);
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
            show_info(st.hwnd, "全部模块优先级、展示策略与滚动配置已保存！");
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
            let mode = match find_ctrl(st, 2, ID_T2_LRC_MODE)
                .map(|h| combo_get_sel(h))
                .unwrap_or(0)
            {
                1 => ModuleDisplayMode::EventOnly,
                2 => ModuleDisplayMode::Carousel,
                _ => ModuleDisplayMode::AlwaysWhenActive,
            };
            st.cfg.modules.lyrics.playback.display_mode = mode;
            st.cfg.modules.lyrics.playback.include_in_carousel =
                mode == ModuleDisplayMode::Carousel;
            st.cfg.modules.lyrics.show_translation = get_checked(st, 2, ID_T2_LRC_TRANS);
            st.cfg.modules.lyrics.prefer_netease_only = get_checked(st, 2, ID_T2_LRC_NETEASE_ONLY);
            st.cfg.modules.lyrics.lyric_offset_ms = get_edit_i32(st, 2, ID_T2_LRC_OFFSET, 0) as i64;
            st.cfg.sanitize();
            (st.on_apply)(st.cfg.clone());
            show_info(st.hwnd, "网易云歌词设置已保存并立即应用！");
        }
        ID_T3_STK_UP_COLOR => {
            let init = parse_hex_rgb(&st.cfg.modules.stock.up_color, (217, 45, 32));
            if let Some((r, g, b)) = pick_rgb_color(st.hwnd, init) {
                st.cfg.modules.stock.up_color = format_hex_rgb(r, g, b);
                repaint_ctrl(st, 3, ID_T3_STK_UP_COLOR);
                (st.on_apply)(st.cfg.clone());
            }
        }
        ID_T3_STK_DOWN_COLOR => {
            let init = parse_hex_rgb(&st.cfg.modules.stock.down_color, (4, 120, 87));
            if let Some((r, g, b)) = pick_rgb_color(st.hwnd, init) {
                st.cfg.modules.stock.down_color = format_hex_rgb(r, g, b);
                repaint_ctrl(st, 3, ID_T3_STK_DOWN_COLOR);
                (st.on_apply)(st.cfg.clone());
            }
        }
        ID_T3_STK_FLAT_COLOR => {
            let init = parse_hex_rgb(&st.cfg.modules.stock.flat_color, (71, 85, 105));
            if let Some((r, g, b)) = pick_rgb_color(st.hwnd, init) {
                st.cfg.modules.stock.flat_color = format_hex_rgb(r, g, b);
                repaint_ctrl(st, 3, ID_T3_STK_FLAT_COLOR);
                (st.on_apply)(st.cfg.clone());
            }
        }
        ID_T3_STK_NAME_COLOR => {
            let init = parse_hex_rgb(&st.cfg.modules.stock.name_color, (17, 24, 39));
            if let Some((r, g, b)) = pick_rgb_color(st.hwnd, init) {
                st.cfg.modules.stock.name_color = format_hex_rgb(r, g, b);
                repaint_ctrl(st, 3, ID_T3_STK_NAME_COLOR);
                (st.on_apply)(st.cfg.clone());
            }
        }
        ID_T3_STK_PRESET_LIGHT => {
            st.cfg.modules.stock.up_color = "#C81E1E".to_string();
            st.cfg.modules.stock.down_color = "#047857".to_string();
            st.cfg.modules.stock.flat_color = "#334155".to_string();
            st.cfg.modules.stock.name_color = "#0F172A".to_string();
            for cid in [
                ID_T3_STK_UP_COLOR,
                ID_T3_STK_DOWN_COLOR,
                ID_T3_STK_FLAT_COLOR,
                ID_T3_STK_NAME_COLOR,
            ] {
                repaint_ctrl(st, 3, cid);
            }
            (st.on_apply)(st.cfg.clone());
        }
        ID_T3_STK_PRESET_DARK => {
            st.cfg.modules.stock.up_color = "#FF6B6B".to_string();
            st.cfg.modules.stock.down_color = "#34D399".to_string();
            st.cfg.modules.stock.flat_color = "#CBD5E1".to_string();
            st.cfg.modules.stock.name_color = "#F8FAFC".to_string();
            for cid in [
                ID_T3_STK_UP_COLOR,
                ID_T3_STK_DOWN_COLOR,
                ID_T3_STK_FLAT_COLOR,
                ID_T3_STK_NAME_COLOR,
            ] {
                repaint_ctrl(st, 3, cid);
            }
            (st.on_apply)(st.cfg.clone());
        }
        ID_T3_STK_LIST if code == 1 => {
            read_selected_stock_fields_into_cfg(st);
            if let Some(lb) = find_ctrl(st, 3, ID_T3_STK_LIST) {
                let idx = SendMessageW(lb, LB_GETCURSEL, 0, 0) as isize;
                if idx >= 0 && (idx as usize) < st.cfg.modules.stock.watch_list.len() {
                    st.selected_stock_idx = idx as usize;
                    populate_selected_stock_fields(st);
                }
            }
        }
        ID_T3_STK_ADD => {
            read_selected_stock_fields_into_cfg(st);
            st.cfg.modules.stock.watch_list.push(StockWatchItem {
                symbol: "sh600519".to_string(),
                alias: "茅台".to_string(),
                ..Default::default()
            });
            st.selected_stock_idx = st.cfg.modules.stock.watch_list.len().saturating_sub(1);
            refresh_stock_listbox(st);
            populate_selected_stock_fields(st);
        }
        ID_T3_STK_DEL => {
            if st.selected_stock_idx < st.cfg.modules.stock.watch_list.len() {
                st.cfg.modules.stock.watch_list.remove(st.selected_stock_idx);
                if st.selected_stock_idx >= st.cfg.modules.stock.watch_list.len() {
                    st.selected_stock_idx = st.cfg.modules.stock.watch_list.len().saturating_sub(1);
                }
                refresh_stock_listbox(st);
                populate_selected_stock_fields(st);
            }
        }
        ID_T3_W_UPDATE => {
            read_selected_stock_fields_into_cfg(st);
            st.cfg.sanitize();
            refresh_stock_listbox(st);
            populate_selected_stock_fields(st);
            (st.on_apply)(st.cfg.clone());
        }
        ID_T3_APPLY => {
            read_selected_stock_fields_into_cfg(st);
            st.cfg.modules.stock.hide_when_market_closed =
                get_checked(st, 3, ID_T3_STK_HIDE_CLOSED);
            st.cfg.modules.stock.refresh_secs = get_edit_u32(st, 3, ID_T3_STK_REFRESH, 10);
            st.cfg.modules.stock.display_batch_size =
                get_edit_u32(st, 3, ID_T3_STK_BATCH_SIZE, 2) as usize;
            st.cfg.modules.stock.playback.item_cycle_secs =
                get_edit_u32(st, 3, ID_T3_STK_BATCH_SECS, 5);
            st.cfg.modules.stock.font_family =
                get_edit_string(st, 3, ID_T3_STK_FONT_FAM).trim().to_string();
            st.cfg.modules.stock.font_size = get_edit_f32(st, 3, ID_T3_STK_FONT_SIZE, 0.0);
            st.cfg.modules.stock.color_scheme = match find_ctrl(st, 3, ID_T3_STK_SCHEME)
                .map(|h| combo_get_sel(h))
                .unwrap_or(0)
            {
                1 => StockColorScheme::Us,
                _ => StockColorScheme::Cn,
            };
            st.cfg.sanitize();
            refresh_stock_listbox(st);
            populate_selected_stock_fields(st);
            (st.on_apply)(st.cfg.clone());
            show_info(st.hwnd, "单股监控规则、收市隐藏与配色设置已保存！");
        }
        ID_T4_APPLY => {
            st.cfg.modules.ai_tasks.watch_antigravity = get_checked(st, 4, ID_T4_AI_AGY);
            st.cfg.modules.ai_tasks.watch_cursor = get_checked(st, 4, ID_T4_AI_CURSOR);
            st.cfg.modules.ai_tasks.watch_qoder = get_checked(st, 4, ID_T4_AI_QODER);
            st.cfg.modules.ai_tasks.watch_deepseek_harness = get_checked(st, 4, ID_T4_AI_DSH);
            st.cfg.modules.ai_tasks.watch_t3code = get_checked(st, 4, ID_T4_AI_T3CODE);
            st.cfg.modules.ai_tasks.show_thinking = get_checked(st, 4, ID_T4_AI_THINKING);
            st.cfg.modules.ai_tasks.show_quota = get_checked(st, 4, ID_T4_AI_QUOTA);
            st.cfg.modules.ai_tasks.show_idle_tools = get_checked(st, 4, ID_T4_AI_IDLE);
            st.cfg.modules.ai_tasks.active_window_secs =
                get_edit_u32(st, 4, ID_T4_AI_WINDOW, 15) as u64;
            st.cfg.local_api.enabled = get_checked(st, 4, ID_T4_API_EN);
            st.cfg.local_api.port =
                get_edit_u32(st, 4, ID_T4_API_PORT, 17329).clamp(1024, 65535) as u16;
            st.cfg.local_api.auth_token =
                get_edit_string(st, 4, ID_T4_API_TOKEN).trim().to_string();
            st.cfg.sanitize();
            (st.on_apply)(st.cfg.clone());
            show_info(st.hwnd, "AI 监控设置已保存（修改端口需重启软件生效）。");
        }
        ID_T4_TEST_AI => {
            st.runtime.ai_hooks.upsert(
                AiHookPayload {
                    tool: "antigravity".into(),
                    session_id: "demo".into(),
                    task: "设置中心重构".into(),
                    step: "编译验证".into(),
                    thinking: "校验7页签布局与双缓冲渲染".into(),
                    quota: "额度 86%".into(),
                    status: "thinking".into(),
                    progress: Some(75),
                    ttl_secs: 20,
                },
                &st.runtime.hub,
            );
            (st.on_apply)(st.cfg.clone());
        }
        ID_T5_APPLY => {
            st.cfg.modules.wechat.privacy_mode = match find_ctrl(st, 5, ID_T5_WX_PRIVACY)
                .map(|h| combo_get_sel(h))
                .unwrap_or(0)
            {
                1 => PrivacyMode::SenderOnly,
                2 => PrivacyMode::CountOnly,
                _ => PrivacyMode::Full,
            };
            st.cfg.modules.wechat.max_preview_chars =
                get_edit_u32(st, 5, ID_T5_WX_MAXCHARS, 36) as usize;
            st.cfg.modules.wechat.auto_expire_mins = get_edit_u32(st, 5, ID_T5_WX_EXPIRE, 30);
            st.cfg.sanitize();
            (st.on_apply)(st.cfg.clone());
            show_info(st.hwnd, "微信通知与隐私设置已保存！");
        }
        ID_T5_WX_TEST => {
            st.runtime.wechat_store.push_external(
                "产品群".to_string(),
                "收到一条测试微信通知，展示完毕后将自动隐藏".to_string(),
                &st.runtime.hub,
            );
            (st.on_apply)(st.cfg.clone());
        }
        ID_T5_WX_CLEAR => {
            st.runtime.wechat_store.mark_all_read(&st.runtime.hub);
            (st.on_apply)(st.cfg.clone());
        }
        ID_T6_TODO_APPLY | ID_T6_TODO_SOUND => {
            st.cfg.modules.todo.play_sound_on_due = get_checked(st, 6, ID_T6_TODO_SOUND);
            st.cfg.modules.todo.remind_before_mins =
                get_edit_u32(st, 6, ID_T6_TODO_REMIND_MINS, 5);
            st.cfg.sanitize();
            (st.on_apply)(st.cfg.clone());
            if id == ID_T6_TODO_APPLY {
                show_info(st.hwnd, "待办提醒策略已保存！");
            }
        }
        ID_T6_TODO_ADD => {
            let title = get_edit_string(st, 6, ID_T6_TODO_TITLE);
            if title.trim().is_empty() {
                show_info(st.hwnd, "请输入待办标题。");
                return;
            }
            let due_at = get_edit_string(st, 6, ID_T6_TODO_DUE);
            let priority = match find_ctrl(st, 6, ID_T6_TODO_PRIO)
                .map(|h| combo_get_sel(h))
                .unwrap_or(0)
            {
                1 => TodoPriority::High,
                2 => TodoPriority::Low,
                _ => TodoPriority::Normal,
            };
            let repeat = match find_ctrl(st, 6, ID_T6_TODO_REPEAT)
                .map(|h| combo_get_sel(h))
                .unwrap_or(0)
            {
                1 => TodoRepeat::Daily,
                2 => TodoRepeat::Weekdays,
                _ => TodoRepeat::None,
            };
            let pin_persistent = get_checked(st, 6, ID_T6_TODO_PIN);
            let notify_on_due = get_checked(st, 6, ID_T6_TODO_NOTIFY);
            st.runtime.todo_store.add_todo(
                TodoInput {
                    title,
                    due_at,
                    priority,
                    repeat,
                    pin_persistent,
                    notify_on_due,
                },
                &st.runtime.hub,
            );
            set_edit_text(st, 6, ID_T6_TODO_TITLE, "");
            refresh_todo_listbox(st);
            (st.on_apply)(st.cfg.clone());
        }
        ID_T6_TODO_DONE | ID_T6_TODO_SNOOZE | ID_T6_TODO_DEL => {
            if let Some(lb) = find_ctrl(st, 6, ID_T6_TODO_LIST) {
                let idx = SendMessageW(lb, LB_GETCURSEL, 0, 0) as isize;
                if idx >= 0 && (idx as usize) < st.todo_ids.len() {
                    let tid = st.todo_ids[idx as usize].clone();
                    if id == ID_T6_TODO_DONE {
                        st.runtime.todo_store.complete_todo(&tid, &st.runtime.hub);
                    } else if id == ID_T6_TODO_SNOOZE {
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
        InvalidateRect(h, ptr::null(), 0);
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
        WS_CHILD,
        sc(x, s),
        sc(y, s),
        sc(w, s),
        sc(h, s),
        parent,
        0 as _,
        hinst,
        ptr::null(),
    );
    SendMessageW(hw, WM_SETFONT, font as WPARAM, 0);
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
        WS_CHILD | WS_TABSTOP | BS_PUSHBUTTON as u32,
        sc(x, s),
        sc(y, s),
        sc(w, s),
        sc(h, s),
        parent,
        id as _,
        hinst,
        ptr::null(),
    );
    SendMessageW(hw, WM_SETFONT, font as WPARAM, 0);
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
        WS_CHILD | WS_TABSTOP | BS_OWNERDRAW as u32,
        sc(x, s),
        sc(y, s),
        sc(w, s),
        sc(h, s),
        parent,
        id as _,
        hinst,
        ptr::null(),
    );
    SendMessageW(hw, WM_SETFONT, font as WPARAM, 0);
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
        WS_CHILD | WS_TABSTOP | BS_AUTOCHECKBOX as u32,
        sc(x, s),
        sc(y, s),
        sc(w, s),
        sc(h, s),
        parent,
        id as _,
        hinst,
        ptr::null(),
    );
    SendMessageW(hw, WM_SETFONT, font as WPARAM, 0);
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
        WS_CHILD | WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL as u32,
        sc(x, s),
        sc(y, s),
        sc(w, s),
        sc(h, s),
        parent,
        id as _,
        hinst,
        ptr::null(),
    );
    SendMessageW(hw, WM_SETFONT, font as WPARAM, 0);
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
        WS_CHILD | WS_TABSTOP | CBS_DROPDOWNLIST as u32,
        sc(x, s),
        sc(y, s),
        sc(w, s),
        sc(h, s),
        parent,
        id as _,
        hinst,
        ptr::null(),
    );
    SendMessageW(hw, WM_SETFONT, font as WPARAM, 0);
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
