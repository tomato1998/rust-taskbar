use crate::config::{BarAnchor, BarConfig, DockMode};
use crate::win_util::{dpi_scale_for_hwnd, from_wide, to_wide};
use std::ptr;
use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, FindWindowW, GetAncestor, GetClassNameW, GetWindowLongPtrW, GetWindowRect,
    IsWindowVisible, SetParent, SetWindowLongPtrW, SetWindowPos, GA_PARENT, GWL_EXSTYLE, GWL_STYLE,
    HWND_TOP, HWND_TOPMOST, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_SHOWWINDOW, WS_CHILD, WS_CLIPSIBLINGS, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

#[derive(Clone, Copy)]
pub struct TaskbarGeometry {
    pub tray_hwnd: HWND,
    pub tray_rect: RECT,
    pub start_left: Option<i32>,
    pub tray_notify_left: Option<i32>,
    pub dpi_scale: f32,
    pub is_visible: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BarPlacement {
    /// Coordinates in the coordinate space appropriate for `embedded`:
    /// - When `embedded == true`: client-relative physical pixels inside `Shell_TrayWnd`
    /// - When `embedded == false`: screen physical pixels
    pub x: i32,
    pub y: i32,
    /// Always screen physical pixels for hit-testing / dragging reference.
    pub screen_x: i32,
    pub screen_y: i32,
    /// Physical pixel width and height.
    pub width: i32,
    pub height: i32,
    pub dpi_scale: f32,
    pub embedded: bool,
}

pub fn probe_taskbar() -> Option<TaskbarGeometry> {
    let cls = to_wide("Shell_TrayWnd");
    let tray_hwnd = unsafe { FindWindowW(cls.as_ptr(), ptr::null()) };
    if tray_hwnd.is_null() {
        return None;
    }
    let mut tray_rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    if unsafe { GetWindowRect(tray_hwnd, &mut tray_rect) } == 0 {
        return None;
    }
    let dpi_scale = dpi_scale_for_hwnd(tray_hwnd);
    let is_visible = unsafe { IsWindowVisible(tray_hwnd) != 0 }
        && (tray_rect.right - tray_rect.left) > 100
        && (tray_rect.bottom - tray_rect.top) >= 24;

    struct ChildProbe {
        start_left: Option<i32>,
        tray_notify_left: Option<i32>,
    }

    unsafe extern "system" fn child_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let mut buf = [0u16; 64];
        let len = GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if len <= 0 {
            return 1;
        }
        let cls = from_wide(&buf[..len as usize]);
        let mut rc = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if GetWindowRect(hwnd, &mut rc) == 0 {
            return 1;
        }
        let probe = &mut *(lparam as *mut ChildProbe);
        match cls.as_str() {
            "Start" if rc.right > rc.left => {
                probe.start_left = Some(probe.start_left.map_or(rc.left, |cur| cur.min(rc.left)));
            }
            "TrayNotifyWnd" if rc.right > rc.left => {
                probe.tray_notify_left =
                    Some(probe.tray_notify_left.map_or(rc.left, |cur| cur.min(rc.left)));
            }
            _ => {}
        }
        1
    }

    let mut cp = ChildProbe {
        start_left: None,
        tray_notify_left: None,
    };
    unsafe {
        EnumChildWindows(tray_hwnd, Some(child_cb), &mut cp as *mut _ as LPARAM);
    }

    Some(TaskbarGeometry {
        tray_hwnd,
        tray_rect,
        start_left: cp.start_left,
        tray_notify_left: cp.tray_notify_left,
        dpi_scale,
        is_visible,
    })
}

#[inline]
fn dip_to_px(dip: i32, scale: f32) -> i32 {
    (dip as f32 * scale).round() as i32
}

pub fn compute_placement(geom: &TaskbarGeometry, cfg: &BarConfig, embedded: bool) -> BarPlacement {
    let s = geom.dpi_scale.clamp(0.75, 4.0);
    let tb_w = (geom.tray_rect.right - geom.tray_rect.left).max(200);
    let tb_h = (geom.tray_rect.bottom - geom.tray_rect.top).max(28);

    let desired_w = dip_to_px(cfg.width, s);
    let desired_h = dip_to_px(cfg.height, s);
    let offset_px = dip_to_px(cfg.offset_x, s);
    let margin = dip_to_px(8, s);
    let min_w = dip_to_px(160, s);

    let height = desired_h.min(tb_h - dip_to_px(2, s)).max(dip_to_px(24, s));

    let start_local_x = geom
        .start_left
        .map(|sx| sx - geom.tray_rect.left)
        .unwrap_or(0);
    let tray_local_x = geom
        .tray_notify_left
        .map(|tx| tx - geom.tray_rect.left)
        .unwrap_or(tb_w - dip_to_px(220, s));

    let (local_x, width) = match cfg.anchor {
        BarAnchor::LeftAuto => {
            if start_local_x >= dip_to_px(200, s) {
                let avail = (start_local_x - offset_px - margin).max(min_w);
                let w = desired_w.min(avail);
                (offset_px.max(dip_to_px(4, s)), w)
            } else {
                let w = desired_w.min((tray_local_x - dip_to_px(120, s)).max(min_w));
                let lx = (tray_local_x - w - offset_px.max(margin)).max(margin);
                (lx, w)
            }
        }
        BarAnchor::RightBeforeTray => {
            let max_w = (tray_local_x - dip_to_px(60, s)).max(min_w);
            let w = desired_w.min(max_w);
            let lx = (tray_local_x - w - offset_px.max(dip_to_px(4, s))).max(dip_to_px(4, s));
            (lx, w)
        }
        BarAnchor::Custom => {
            let w = desired_w.min(tb_w - margin).max(min_w);
            let lx = offset_px.clamp(0, (tb_w - w).max(0));
            (lx, w)
        }
    };

    let local_y = ((tb_h - height) / 2).max(0);
    let screen_x = geom.tray_rect.left + local_x;
    let screen_y = geom.tray_rect.top + local_y;

    let (x, y) = if embedded {
        (local_x, local_y)
    } else {
        (screen_x, screen_y)
    };

    BarPlacement {
        x,
        y,
        screen_x,
        screen_y,
        width,
        height,
        dpi_scale: s,
        embedded,
    }
}

/// Applies either `DockMode::Embedded` (true `WS_CHILD` embedded into `Shell_TrayWnd` via
/// `SetParent`, placed at `HWND_TOP` above `ReBarWindow32`) or `DockMode::Overlay` (topmost popup).
pub fn apply_dock_mode(hwnd: HWND, tray_hwnd: HWND, desired: DockMode) -> bool {
    unsafe {
        match desired {
            DockMode::Embedded if !tray_hwnd.is_null() => {
                // Reset WS_EX_LAYERED across SetParent so DWM creates a clean child layered surface
                let mut ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
                ex &= !(WS_EX_TOPMOST | WS_EX_LAYERED);
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex as isize);

                // Win32 rule: call SetParent BEFORE switching WS_POPUP -> WS_CHILD
                let _ = SetParent(hwnd, tray_hwnd);
                let ok = GetAncestor(hwnd, GA_PARENT) == tray_hwnd;
                if ok {
                    let mut style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
                    style &= !WS_POPUP;
                    style |= WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS;
                    SetWindowLongPtrW(hwnd, GWL_STYLE, style as isize);

                    ex |= WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex as isize);

                    SetWindowPos(
                        hwnd,
                        HWND_TOP,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED | SWP_SHOWWINDOW,
                    );
                    true
                } else {
                    apply_dock_mode(hwnd, ptr::null_mut(), DockMode::Overlay)
                }
            }
            _ => {
                SetParent(hwnd, ptr::null_mut());
                let mut style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
                style &= !(WS_CHILD | WS_CLIPSIBLINGS);
                style |= WS_POPUP | WS_VISIBLE;
                SetWindowLongPtrW(hwnd, GWL_STYLE, style as isize);

                let mut ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
                ex |= WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST;
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex as isize);

                SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED | SWP_SHOWWINDOW,
                );
                false
            }
        }
    }
}

/// Positions the bar window and keeps its z-order right (above `ReBarWindow32` when embedded
/// inside `Shell_TrayWnd`, or `HWND_TOPMOST` when in overlay mode).
pub fn apply_bar_position(hwnd: HWND, pl: &BarPlacement) {
    unsafe {
        if pl.embedded {
            SetWindowPos(
                hwnd,
                HWND_TOP,
                pl.x,
                pl.y,
                pl.width,
                pl.height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        } else {
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                pl.x,
                pl.y,
                pl.width,
                pl.height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }
}
