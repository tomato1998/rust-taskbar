//! Native Windows 11 Fluent Popover Flyout shown directly above the taskbar bar on left-click.
//! Displays ALL folded persistent information (currently playing song/lyrics, all watched stocks
//! with instant live refresh, persistent todos with click-to-complete, and active AI tasks).

use crate::collectors::CollectorRuntime;
use crate::config::{parse_hex_rgb, AppConfig, StockColorScheme, ThemeMode};
use crate::gdiplus::{
    argb, create_rounded_rect_path, GdipCreateFont, GdipCreateFontFamilyFromName,
    GdipCreateFromHDC, GdipCreatePen1, GdipCreateSolidFill, GdipCreateStringFormat,
    GdipDeleteBrush, GdipDeleteFont, GdipDeleteFontFamily, GdipDeleteGraphics, GdipDeletePath,
    GdipDeletePen, GdipDeleteStringFormat, GdipDrawLine, GdipDrawPath, GdipDrawString,
    GdipFillPath, GdipGetGenericFontFamilySansSerif, GdipSetSmoothingMode,
    GdipSetStringFormatAlign, GdipSetStringFormatLineAlign, GdipSetTextRenderingHint, GpBrush,
    GpFont, GpFontFamily, GpGraphics, GpPen, GpSolidFill, GpStringFormat, RectF, FONT_STYLE_BOLD,
    FONT_STYLE_REGULAR, SMOOTHING_MODE_HIGH_QUALITY, STRING_ALIGNMENT_CENTER,
    STRING_ALIGNMENT_FAR, STRING_ALIGNMENT_NEAR, STRING_FORMAT_FLAGS_NO_WRAP,
    TEXT_RENDERING_HINT_ANTI_ALIAS, UNIT_PIXEL,
};
use crate::model::ModuleId;
use crate::taskbar::{probe_taskbar, BarPlacement};
use crate::win_util::{
    apply_rounded_window_corners, is_taskbar_light_theme, send_media_play_pause, to_wide,
};
use std::ptr;
use std::sync::Arc;
use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject,
    EndPaint, InvalidateRect, SelectObject, UpdateWindow, HDC, PAINTSTRUCT, SRCCOPY,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetWindowLongPtrW, LoadCursorW,
    RegisterClassW, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    GWLP_USERDATA, HWND_TOPMOST, IDC_ARROW, SWP_NOACTIVATE, SW_SHOW, WA_INACTIVE,
    WM_ACTIVATE, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_PAINT,
    WNDCLASSW, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

const VK_ESCAPE: u16 = 0x1B;

const FLYOUT_CLASS: &str = "RustTaskbarFluentFlyoutWnd";
const FLYOUT_W_DIP: i32 = 388;

#[derive(Clone)]
enum HitAction {
    RefreshStocks,
    TogglePlayPause,
    CompleteTodo(String),
    OpenSettings(usize),
    Close,
}

struct HitBox {
    rect: RECT,
    action: HitAction,
}

struct FlyoutState {
    hwnd: HWND,
    runtime: Arc<CollectorRuntime>,
    placement: BarPlacement,
    on_open_settings: Box<dyn Fn(usize)>,
    on_closed: Box<dyn Fn()>,
    hit_boxes: Vec<HitBox>,
    dpi_scale: f32,
}

/// Opens the Fluent Overview Flyout above the taskbar bar and triggers an immediate stock refresh.
pub fn open_flyout_window(
    placement: BarPlacement,
    runtime: Arc<CollectorRuntime>,
    on_open_settings: Box<dyn Fn(usize)>,
    on_closed: Box<dyn Fn()>,
) -> HWND {
    // Immediately trigger live stock refresh upon opening the flyout!
    runtime.stock_store.request_immediate_refresh();

    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(ptr::null());
        let cls_w = to_wide(FLYOUT_CLASS);
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(flyout_wnd_proc),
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

        let s = placement.dpi_scale.clamp(0.75, 3.0);
        let (fw, fh) = compute_flyout_size(&runtime, s);
        let (fx, fy) = compute_flyout_origin(&placement, fw, fh, s);

        let title_w = to_wide("RustTaskbar 信息总览");
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            cls_w.as_ptr(),
            title_w.as_ptr(),
            WS_POPUP | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
            fx,
            fy,
            fw,
            fh,
            ptr::null_mut(),
            ptr::null_mut(),
            hinst,
            ptr::null(),
        );
        if hwnd.is_null() {
            return ptr::null_mut();
        }

        apply_rounded_window_corners(hwnd);

        let state = Box::new(FlyoutState {
            hwnd,
            runtime,
            placement,
            on_open_settings,
            on_closed,
            hit_boxes: Vec::new(),
            dpi_scale: s,
        });
        let ptr_state = Box::into_raw(state);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr_state as isize);

        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);
        SetForegroundWindow(hwnd);
        hwnd
    }
}

/// Refreshes an already-open Flyout (e.g. when fresh stock quotes arrive after click).
pub fn refresh_flyout_window(hwnd: HWND) {
    if hwnd.is_null() {
        return;
    }
    unsafe {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut FlyoutState;
        if ptr.is_null() {
            return;
        }
        let st = &mut *ptr;
        let (fw, fh) = compute_flyout_size(&st.runtime, st.dpi_scale);
        let (fx, fy) = compute_flyout_origin(&st.placement, fw, fh, st.dpi_scale);
        SetWindowPos(hwnd, HWND_TOPMOST, fx, fy, fw, fh, SWP_NOACTIVATE);
        InvalidateRect(hwnd, ptr::null(), 0);
    }
}

fn sc(dip: i32, s: f32) -> i32 {
    (dip as f32 * s).round() as i32
}

fn compute_flyout_size(runtime: &CollectorRuntime, s: f32) -> (i32, i32) {
    let snaps = runtime.hub.snapshot_all();
    let has_lyrics = snaps
        .get(&ModuleId::Lyrics)
        .is_some_and(|sn| !sn.is_empty());
    let has_ai = snaps
        .get(&ModuleId::AiTasks)
        .is_some_and(|sn| !sn.is_empty());
    let (quotes, _, _) = runtime.stock_store.snapshot();
    let todos: Vec<_> = runtime
        .todo_store
        .list_all()
        .into_iter()
        .filter(|t| !t.done && t.pin_persistent)
        .collect();

    let mut h_dip = 50; // Header
    if has_lyrics {
        h_dip += 62;
    }
    // Stocks section
    let stock_rows = quotes.len().clamp(1, 8) as i32;
    h_dip += 32 + stock_rows * 26 + 12;
    // Persistent todos section
    let todo_rows = todos.len().clamp(1, 5) as i32;
    h_dip += 32 + todo_rows * 25 + 12;
    if has_ai {
        h_dip += 52;
    }
    h_dip += 42; // Footer
    h_dip = h_dip.clamp(210, 560);

    (sc(FLYOUT_W_DIP, s), sc(h_dip, s))
}

fn compute_flyout_origin(placement: &BarPlacement, fw: i32, fh: i32, s: f32) -> (i32, i32) {
    let (ml, mt, mr, mb) = probe_taskbar()
        .map(|g| (g.tray_rect.left, 0, g.tray_rect.right, g.tray_rect.bottom))
        .unwrap_or((0, 0, 1920, 1080));
    let center_x = placement.screen_x + placement.width / 2;
    let mut fx = center_x - fw / 2;
    let pad = sc(8, s);
    if fx < ml + pad {
        fx = ml + pad;
    }
    if fx + fw > mr - pad {
        fx = (mr - pad - fw).max(ml + pad);
    }
    let mut fy = placement.screen_y - fh - sc(10, s);
    if fy < mt + pad {
        fy = (mb - fh - sc(56, s)).max(mt + pad);
    }
    (fx, fy)
}

unsafe extern "system" fn flyout_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut FlyoutState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let st = &mut *ptr;

    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            paint_flyout_double_buffered(st, hdc);
            EndPaint(hwnd, &ps);
            0
        }
        WM_ACTIVATE => {
            let active = (wparam & 0xFFFF) as u32;
            if active == WA_INACTIVE {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_KEYDOWN => {
            if wparam as u16 == VK_ESCAPE {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_LBUTTONDOWN => {
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            let clicked = st
                .hit_boxes
                .iter()
                .find(|hb| {
                    x >= hb.rect.left
                        && x <= hb.rect.right
                        && y >= hb.rect.top
                        && y <= hb.rect.bottom
                })
                .map(|hb| hb.action.clone());

            if let Some(act) = clicked {
                match act {
                    HitAction::RefreshStocks => {
                        st.runtime.stock_store.request_immediate_refresh();
                        InvalidateRect(hwnd, ptr::null(), 0);
                    }
                    HitAction::TogglePlayPause => {
                        send_media_play_pause();
                    }
                    HitAction::CompleteTodo(tid) => {
                        st.runtime.todo_store.complete_todo(&tid, &st.runtime.hub);
                        refresh_flyout_window(hwnd);
                    }
                    HitAction::OpenSettings(tab) => {
                        (st.on_open_settings)(tab);
                        DestroyWindow(hwnd);
                    }
                    HitAction::Close => {
                        DestroyWindow(hwnd);
                    }
                }
            }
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

unsafe fn paint_flyout_double_buffered(st: &mut FlyoutState, screen_dc: HDC) {
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    GetClientRect(st.hwnd, &mut rc);
    let cw = (rc.right - rc.left).max(1);
    let ch = (rc.bottom - rc.top).max(1);

    let mem_dc = CreateCompatibleDC(screen_dc);
    if mem_dc.is_null() {
        paint_flyout_content(st, screen_dc, cw as f32, ch as f32);
        return;
    }
    let bmp = CreateCompatibleBitmap(screen_dc, cw, ch);
    if bmp.is_null() {
        DeleteDC(mem_dc);
        paint_flyout_content(st, screen_dc, cw as f32, ch as f32);
        return;
    }
    let old = SelectObject(mem_dc, bmp);
    paint_flyout_content(st, mem_dc, cw as f32, ch as f32);
    BitBlt(screen_dc, 0, 0, cw, ch, mem_dc, 0, 0, SRCCOPY);
    SelectObject(mem_dc, old);
    DeleteObject(bmp);
    DeleteDC(mem_dc);
}

unsafe fn paint_flyout_content(st: &mut FlyoutState, hdc: HDC, w: f32, h: f32) {
    st.hit_boxes.clear();
    let s = st.dpi_scale;
    let cfg: AppConfig = st.runtime.cfg.read().map(|g| g.clone()).unwrap_or_default();
    let is_dark = match cfg.appearance.theme {
        ThemeMode::Auto => !is_taskbar_light_theme(),
        ThemeMode::Dark => true,
        ThemeMode::Light => false,
    };

    let bg_col = if is_dark {
        argb(255, 28, 32, 42)
    } else {
        argb(255, 248, 250, 253)
    };
    let card_col = if is_dark {
        argb(255, 38, 44, 58)
    } else {
        argb(255, 255, 255, 255)
    };
    let border_col = if is_dark {
        argb(255, 62, 70, 88)
    } else {
        argb(255, 222, 228, 238)
    };
    let text_primary = if is_dark {
        argb(255, 241, 245, 249)
    } else {
        argb(255, 15, 23, 42)
    };
    let text_muted = if is_dark {
        argb(255, 148, 163, 184)
    } else {
        argb(255, 100, 116, 139)
    };
    let accent_col = argb(255, 37, 99, 235);

    let mut g: *mut GpGraphics = ptr::null_mut();
    if GdipCreateFromHDC(hdc, &mut g) != 0 || g.is_null() {
        return;
    }
    GdipSetSmoothingMode(g, SMOOTHING_MODE_HIGH_QUALITY);
    GdipSetTextRenderingHint(g, TEXT_RENDERING_HINT_ANTI_ALIAS);

    // Background + outer border
    fill_rounded(g, 0.0, 0.0, w, h, 0.0, bg_col);
    stroke_rounded(g, 0.5, 0.5, w - 1.0, h - 1.0, 8.0 * s, border_col, 1.0 * s);

    let fam = create_gp_fam("Microsoft YaHei UI");
    let mut f_hdr: *mut GpFont = ptr::null_mut();
    let mut f_sec: *mut GpFont = ptr::null_mut();
    let mut f_row: *mut GpFont = ptr::null_mut();
    let mut f_row_b: *mut GpFont = ptr::null_mut();
    let mut f_sm: *mut GpFont = ptr::null_mut();
    GdipCreateFont(fam, 14.5 * s, FONT_STYLE_BOLD, UNIT_PIXEL, &mut f_hdr);
    GdipCreateFont(fam, 12.0 * s, FONT_STYLE_BOLD, UNIT_PIXEL, &mut f_sec);
    GdipCreateFont(fam, 12.5 * s, FONT_STYLE_REGULAR, UNIT_PIXEL, &mut f_row);
    GdipCreateFont(fam, 12.5 * s, FONT_STYLE_BOLD, UNIT_PIXEL, &mut f_row_b);
    GdipCreateFont(fam, 11.0 * s, FONT_STYLE_REGULAR, UNIT_PIXEL, &mut f_sm);

    let fmt_l = make_fmt(STRING_ALIGNMENT_NEAR);
    let fmt_r = make_fmt(STRING_ALIGNMENT_FAR);
    let fmt_c = make_fmt(STRING_ALIGNMENT_CENTER);

    let snaps = st.runtime.hub.snapshot_all();
    let (quotes, last_hm, refreshing) = st.runtime.stock_store.snapshot();
    let todos: Vec<_> = st
        .runtime
        .todo_store
        .list_all()
        .into_iter()
        .filter(|t| !t.done && t.pin_persistent)
        .collect();

    let pad = 14.0 * s;
    let cw = w - pad * 2.0;

    // 1. Header
    draw_str(g, "常驻信息总览", pad, 12.0 * s, 140.0 * s, 24.0 * s, f_hdr, fmt_l, text_primary);
    let status_txt = if refreshing {
        "正在刷新行情...".to_string()
    } else if last_hm.is_empty() {
        "实时行情".to_string()
    } else {
        format!("行情 {last_hm}")
    };
    draw_str(g, &status_txt, pad + 125.0 * s, 14.0 * s, cw - 195.0 * s, 22.0 * s, f_sm, fmt_r, text_muted);

    let btn_rx = w - pad - 60.0 * s;
    let btn_ry = 12.0 * s;
    let btn_rw = 60.0 * s;
    let btn_rh = 24.0 * s;
    fill_rounded(g, btn_rx, btn_ry, btn_rw, btn_rh, 6.0 * s, card_col);
    stroke_rounded(g, btn_rx, btn_ry, btn_rw, btn_rh, 6.0 * s, border_col, 1.0 * s);
    draw_str(g, "↻ 刷新", btn_rx, btn_ry, btn_rw, btn_rh, f_sm, fmt_c, accent_col);
    st.hit_boxes.push(HitBox {
        rect: rect_from_f(btn_rx, btn_ry, btn_rw, btn_rh),
        action: HitAction::RefreshStocks,
    });

    let mut y = 46.0 * s;

    // 2. Playing Music section (when active)
    if let Some(lrc) = snaps.get(&ModuleId::Lyrics).filter(|sn| !sn.is_empty()) {
        let ch_card = 52.0 * s;
        fill_rounded(g, pad, y, cw, ch_card, 8.0 * s, card_col);
        stroke_rounded(g, pad, y, cw, ch_card, 8.0 * s, border_col, 1.0 * s);
        draw_str(g, "♪ 正在播放", pad + 10.0 * s, y + 6.0 * s, 120.0 * s, 18.0 * s, f_sec, fmt_l, argb(255, 225, 29, 72));
        let txt = lrc.items.first().map(|i| i.plain_text()).unwrap_or_default();
        draw_str(g, &txt, pad + 10.0 * s, y + 25.0 * s, cw - 88.0 * s, 20.0 * s, f_row, fmt_l, text_primary);

        let px = pad + cw - 72.0 * s;
        let py = y + 14.0 * s;
        let pw = 62.0 * s;
        let ph = 24.0 * s;
        fill_rounded(g, px, py, pw, ph, 6.0 * s, bg_col);
        stroke_rounded(g, px, py, pw, ph, 6.0 * s, border_col, 1.0 * s);
        draw_str(g, "播放/暂停", px, py, pw, ph, f_sm, fmt_c, text_primary);
        st.hit_boxes.push(HitBox {
            rect: rect_from_f(px, py, pw, ph),
            action: HitAction::TogglePlayPause,
        });
        y += ch_card + 10.0 * s;
    }

    // 3. Stock Quotes section (ALL configured stocks with live colors & open/closed tag)
    let stk_rows = quotes.len().clamp(1, 8);
    let stk_h = (32.0 + stk_rows as f32 * 26.0) * s;
    fill_rounded(g, pad, y, cw, stk_h, 8.0 * s, card_col);
    stroke_rounded(g, pad, y, cw, stk_h, 8.0 * s, border_col, 1.0 * s);
    draw_str(g, "◈ 自选股票行情", pad + 10.0 * s, y + 7.0 * s, 180.0 * s, 20.0 * s, f_sec, fmt_l, argb(255, 217, 119, 6));

    let (up_rgb, down_rgb, flat_rgb, name_rgb) = resolve_stock_palette(&cfg, is_dark);
    if quotes.is_empty() {
        draw_str(g, "暂无行情数据（点击右上角刷新）", pad + 10.0 * s, y + 32.0 * s, cw - 20.0 * s, 22.0 * s, f_row, fmt_l, text_muted);
    } else {
        for (i, cq) in quotes.iter().take(8).enumerate() {
            let ry = y + (30.0 + i as f32 * 26.0) * s;
            let pct = cq.quote.change_pct;
            let val_col = if pct > 0.0001 {
                up_rgb
            } else if pct < -0.0001 {
                down_rgb
            } else {
                flat_rgb
            };
            let sign = if pct > 0.0 { "+" } else { "" };
            let name_label = if cq.market_open {
                cq.display_name.clone()
            } else {
                format!("{} (已收市)", cq.display_name)
            };
            draw_str(g, &name_label, pad + 10.0 * s, ry, 165.0 * s, 22.0 * s, f_row_b, fmt_l, name_rgb);
            draw_str(
                g,
                &format!("{:.2}", cq.quote.price),
                pad + 175.0 * s,
                ry,
                82.0 * s,
                22.0 * s,
                f_row,
                fmt_r,
                val_col,
            );
            draw_str(
                g,
                &format!("{sign}{pct:.2}%"),
                pad + 260.0 * s,
                ry,
                cw - 270.0 * s,
                22.0 * s,
                f_row_b,
                fmt_r,
                val_col,
            );
        }
    }
    y += stk_h + 10.0 * s;

    // 4. Persistent Todos section (click any row to complete!)
    let todo_rows = todos.len().clamp(1, 5);
    let todo_h = (32.0 + todo_rows as f32 * 25.0) * s;
    fill_rounded(g, pad, y, cw, todo_h, 8.0 * s, card_col);
    stroke_rounded(g, pad, y, cw, todo_h, 8.0 * s, border_col, 1.0 * s);
    draw_str(g, "✓ 常驻待办（点击可标记完成）", pad + 10.0 * s, y + 7.0 * s, 240.0 * s, 20.0 * s, f_sec, fmt_l, argb(255, 16, 185, 129));
    if todos.is_empty() {
        draw_str(g, "暂无常驻待办事项", pad + 10.0 * s, y + 32.0 * s, cw - 20.0 * s, 22.0 * s, f_row, fmt_l, text_muted);
    } else {
        for (i, t) in todos.iter().take(5).enumerate() {
            let ry = y + (30.0 + i as f32 * 25.0) * s;
            let due_part = if t.due_at.is_empty() {
                String::new()
            } else {
                format!(" [{}]", t.due_at)
            };
            draw_str(g, &format!("☐  {}", t.title), pad + 10.0 * s, ry, cw - 110.0 * s, 22.0 * s, f_row, fmt_l, text_primary);
            if !due_part.is_empty() {
                draw_str(g, &due_part, pad + cw - 102.0 * s, ry, 92.0 * s, 22.0 * s, f_sm, fmt_r, text_muted);
            }
            st.hit_boxes.push(HitBox {
                rect: rect_from_f(pad + 6.0 * s, ry, cw - 12.0 * s, 23.0 * s),
                action: HitAction::CompleteTodo(t.id.clone()),
            });
        }
    }
    y += todo_h + 10.0 * s;

    // 5. Optional Active AI section
    if let Some(ai) = snaps.get(&ModuleId::AiTasks).filter(|sn| !sn.is_empty()) {
        let ai_h = 44.0 * s;
        fill_rounded(g, pad, y, cw, ai_h, 8.0 * s, card_col);
        stroke_rounded(g, pad, y, cw, ai_h, 8.0 * s, border_col, 1.0 * s);
        let summary: String = ai
            .items
            .iter()
            .map(|i| i.plain_text())
            .collect::<Vec<_>>()
            .join("  |  ");
        draw_str(g, "✦ AI", pad + 10.0 * s, y + 11.0 * s, 46.0 * s, 22.0 * s, f_sec, fmt_l, argb(255, 2, 132, 199));
        draw_str(g, &summary, pad + 56.0 * s, y + 11.0 * s, cw - 66.0 * s, 22.0 * s, f_row_b, fmt_l, text_primary);
    }

    // 6. Footer action bar
    let fy = h - 34.0 * s;
    let mut div_pen: *mut GpPen = ptr::null_mut();
    GdipCreatePen1(border_col, 1.0 * s, UNIT_PIXEL, &mut div_pen);
    if !div_pen.is_null() {
        GdipDrawLine(g, div_pen, pad, fy - 4.0 * s, w - pad, fy - 4.0 * s);
        GdipDeletePen(div_pen);
    }
    draw_str(g, "⚙ 打开设置中心", pad, fy, 115.0 * s, 24.0 * s, f_sm, fmt_l, accent_col);
    st.hit_boxes.push(HitBox {
        rect: rect_from_f(pad, fy, 115.0 * s, 26.0 * s),
        action: HitAction::OpenSettings(0),
    });
    draw_str(g, "＋ 添加待办", pad + 125.0 * s, fy, 88.0 * s, 24.0 * s, f_sm, fmt_l, accent_col);
    st.hit_boxes.push(HitBox {
        rect: rect_from_f(pad + 125.0 * s, fy, 88.0 * s, 26.0 * s),
        action: HitAction::OpenSettings(6),
    });
    draw_str(g, "关闭", w - pad - 48.0 * s, fy, 48.0 * s, 24.0 * s, f_sm, fmt_r, text_muted);
    st.hit_boxes.push(HitBox {
        rect: rect_from_f(w - pad - 54.0 * s, fy, 54.0 * s, 26.0 * s),
        action: HitAction::Close,
    });

    for f in [f_hdr, f_sec, f_row, f_row_b, f_sm] {
        if !f.is_null() {
            GdipDeleteFont(f);
        }
    }
    for fm in [fmt_l, fmt_r, fmt_c] {
        if !fm.is_null() {
            GdipDeleteStringFormat(fm);
        }
    }
    if !fam.is_null() {
        GdipDeleteFontFamily(fam);
    }
    GdipDeleteGraphics(g);
}

fn resolve_stock_palette(cfg: &AppConfig, is_dark: bool) -> (u32, u32, u32, u32) {
    let stk = &cfg.modules.stock;
    let default_up = if is_dark { (255, 107, 107) } else { (200, 30, 30) };
    let default_dn = if is_dark { (52, 211, 153) } else { (4, 120, 87) };
    let default_fl = if is_dark { (180, 195, 215) } else { (71, 85, 105) };
    let default_nm = if is_dark { (244, 247, 252) } else { (15, 23, 42) };
    let (ur, ug, ub) = parse_hex_rgb(&stk.up_color, default_up);
    let (dr, dg, db) = parse_hex_rgb(&stk.down_color, default_dn);
    let (fr, fg, fb) = parse_hex_rgb(&stk.flat_color, default_fl);
    let (nr, ng, nb) = parse_hex_rgb(&stk.name_color, default_nm);
    match stk.color_scheme {
        StockColorScheme::Cn => (
            argb(255, ur, ug, ub),
            argb(255, dr, dg, db),
            argb(255, fr, fg, fb),
            argb(255, nr, ng, nb),
        ),
        StockColorScheme::Us => (
            argb(255, dr, dg, db),
            argb(255, ur, ug, ub),
            argb(255, fr, fg, fb),
            argb(255, nr, ng, nb),
        ),
    }
}

fn rect_from_f(x: f32, y: f32, w: f32, h: f32) -> RECT {
    RECT {
        left: x.round() as i32,
        top: y.round() as i32,
        right: (x + w).round() as i32,
        bottom: (y + h).round() as i32,
    }
}

unsafe fn create_gp_fam(name: &str) -> *mut GpFontFamily {
    let mut fam: *mut GpFontFamily = ptr::null_mut();
    let w = to_wide(name);
    if GdipCreateFontFamilyFromName(w.as_ptr(), ptr::null_mut(), &mut fam) == 0 && !fam.is_null() {
        return fam;
    }
    GdipGetGenericFontFamilySansSerif(&mut fam);
    fam
}

unsafe fn make_fmt(align: i32) -> *mut GpStringFormat {
    let mut fmt: *mut GpStringFormat = ptr::null_mut();
    GdipCreateStringFormat(STRING_FORMAT_FLAGS_NO_WRAP, 0, &mut fmt);
    if !fmt.is_null() {
        GdipSetStringFormatAlign(fmt, align);
        GdipSetStringFormatLineAlign(fmt, STRING_ALIGNMENT_CENTER);
    }
    fmt
}

unsafe fn fill_rounded(g: *mut GpGraphics, x: f32, y: f32, w: f32, h: f32, r: f32, col: u32) {
    let p = create_rounded_rect_path(x, y, w, h, r);
    let mut br: *mut GpSolidFill = ptr::null_mut();
    GdipCreateSolidFill(col, &mut br);
    if !p.is_null() && !br.is_null() {
        GdipFillPath(g, br as *mut GpBrush, p);
    }
    if !br.is_null() {
        GdipDeleteBrush(br as *mut GpBrush);
    }
    if !p.is_null() {
        GdipDeletePath(p);
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn stroke_rounded(
    g: *mut GpGraphics,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    col: u32,
    width: f32,
) {
    let p = create_rounded_rect_path(x, y, w, h, r);
    let mut pen: *mut GpPen = ptr::null_mut();
    GdipCreatePen1(col, width, UNIT_PIXEL, &mut pen);
    if !p.is_null() && !pen.is_null() {
        GdipDrawPath(g, pen, p);
    }
    if !pen.is_null() {
        GdipDeletePen(pen);
    }
    if !p.is_null() {
        GdipDeletePath(p);
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_str(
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
