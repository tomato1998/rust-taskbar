use crate::autostart;
use crate::collectors::CollectorRuntime;
use crate::config::{AppConfig, BarAnchor, DockMode};
use crate::engine::DisplayEngine;
use crate::gdiplus::create_programmatic_tray_icon;
use crate::model::ModuleId;
use crate::render::BarRenderer;
use crate::request_relaunch;
use crate::settings_ui::open_settings_window;
use crate::taskbar::{
    apply_bar_position, apply_dock_mode, compute_placement, probe_taskbar, BarPlacement,
};
use crate::tray::{
    show_bar_menu, show_tray_menu, TrayIcon, CMD_COMPLETE_ACTIVE_TODO, CMD_EXIT,
    CMD_MARK_WECHAT_READ, CMD_OPEN_SETTINGS, CMD_QUICK_ADD_TODO, CMD_RESTART,
    CMD_SNOOZE_ACTIVE_TODO, CMD_SWITCH_AI, CMD_SWITCH_LYRICS, CMD_SWITCH_STOCK, CMD_SWITCH_TODO,
    CMD_SWITCH_WECHAT, CMD_TOGGLE_AUTOSTART, CMD_TOGGLE_DOCK_MODE, CMD_TOGGLE_PAUSE, WM_TRAYICON,
};
use crate::win_util::{
    activate_window_by_process, get_time_sec, is_alt_down, is_foreground_fullscreen_covering,
    send_media_play_pause, to_wide, trim_working_set,
};
use std::cell::RefCell;
use std::path::PathBuf;
use std::ptr;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, GetWindowLongPtrW, KillTimer,
    LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW,
    SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, CS_HREDRAW,
    CS_VREDRAW, GWLP_USERDATA, HWND_TOPMOST, IDC_ARROW, IDC_SIZEWE, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SW_HIDE, SW_SHOWNOACTIVATE, WM_APP, WM_DESTROY, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONUP, WM_SETCURSOR, WM_TIMER, WNDCLASSW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

const WM_MOUSELEAVE: u32 = 0x02A3;

const BAR_CLASS: &str = "RustTaskbarBarWnd";
const TIMER_ANIM: usize = 1;
const TIMER_MAINT: usize = 2;

pub const WM_APP_DATA_UPDATED: u32 = WM_APP + 10;

static WM_TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DragKind {
    None,
    MoveBar,
    ResizeRight,
}

struct BarState {
    hwnd: HWND,
    cfg_path: PathBuf,
    data_dir: PathBuf,
    cfg: AppConfig,
    engine: DisplayEngine,
    renderer: BarRenderer,
    runtime: Arc<CollectorRuntime>,
    tray: Option<TrayIcon>,
    settings_hwnd: HWND,
    placement: BarPlacement,
    embedded_active: bool,
    visible: bool,
    anim_timer_running: bool,
    last_tick_sec: f64,
    tracking_mouse: bool,
    drag_kind: DragKind,
    drag_start_cursor_x: i32,
    drag_start_offset_x: i32,
    drag_start_width: i32,
    tray_hwnd_cached: HWND,
}

pub struct TaskbarApp {
    state: Rc<RefCell<BarState>>,
}

impl TaskbarApp {
    pub fn create(cfg: AppConfig, cfg_path: PathBuf, data_dir: PathBuf) -> Result<Self, String> {
        unsafe {
            let hinst: HINSTANCE = GetModuleHandleW(ptr::null());
            let cls_w = to_wide(BAR_CLASS);
            let wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(bar_wnd_proc),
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

            // Always create as top-level WS_POPUP first (Win32 rejects cross-process
            // Shell_TrayWnd as hWndParent in CreateWindowExW for custom WS_CHILD classes),
            // then embed via SetParent in apply_dock_mode.
            let title_w = to_wide("RustTaskbar");
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
                cls_w.as_ptr(),
                title_w.as_ptr(),
                WS_POPUP | WS_VISIBLE,
                16,
                1000,
                cfg.bar.width,
                cfg.bar.height,
                ptr::null_mut(),
                ptr::null_mut(),
                hinst,
                ptr::null(),
            );
            if hwnd.is_null() {
                let err = windows_sys::Win32::Foundation::GetLastError();
                return Err(format!("创建任务栏主窗口失败 (GetLastError={err})"));
            }

            let wm_tc = RegisterWindowMessageW(to_wide("TaskbarCreated").as_ptr());
            WM_TASKBAR_CREATED.store(wm_tc, Ordering::Relaxed);

            let hwnd_num = hwnd as isize;
            let notify_cb: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                PostMessageW(hwnd_num as HWND, WM_APP_DATA_UPDATED, 0, 0);
            });

            let runtime = Arc::new(CollectorRuntime::start(
                cfg.clone(),
                data_dir.clone(),
                notify_cb,
            ));

            let icon = create_programmatic_tray_icon();
            let tray = Some(TrayIcon::add(hwnd, icon, "RustTaskbar 任务栏信息条"));

            let mut engine = DisplayEngine::new(&cfg);
            engine.sync_snapshots(runtime.hub.snapshot_all());

            let geom = probe_taskbar();
            let tray_hwnd = geom.map_or(ptr::null_mut(), |g| g.tray_hwnd);
            let embedded_active = apply_dock_mode(hwnd, tray_hwnd, cfg.bar.dock_mode);
            let placement = geom
                .map(|g| compute_placement(&g, &cfg.bar, embedded_active))
                .unwrap_or(BarPlacement {
                    x: 16,
                    y: 1000,
                    screen_x: 16,
                    screen_y: 1000,
                    width: cfg.bar.width,
                    height: cfg.bar.height,
                    dpi_scale: 1.0,
                    embedded: false,
                });
            apply_bar_position(hwnd, &placement);

            let state = Rc::new(RefCell::new(BarState {
                hwnd,
                cfg_path,
                data_dir,
                cfg,
                engine,
                renderer: BarRenderer::new(),
                runtime,
                tray,
                settings_hwnd: ptr::null_mut(),
                placement,
                embedded_active,
                visible: true,
                anim_timer_running: false,
                last_tick_sec: get_time_sec(),
                tracking_mouse: false,
                drag_kind: DragKind::None,
                drag_start_cursor_x: 0,
                drag_start_offset_x: 0,
                drag_start_width: 380,
                tray_hwnd_cached: tray_hwnd,
            }));

            let raw_ptr = Rc::into_raw(state.clone());
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw_ptr as isize);

            // Start 1s maintenance timer for taskbar tracking & idle carousel ticks
            SetTimer(hwnd, TIMER_MAINT, 1000, None);

            {
                let mut st = state.borrow_mut();
                paint_bar(&mut st);
                sync_anim_timer(&mut st);
            }

            Ok(Self { state })
        }
    }

    pub fn shutdown(&self) {
        let mut st = self.state.borrow_mut();
        st.tray = None;
        if !st.settings_hwnd.is_null() {
            unsafe { DestroyWindow(st.settings_hwnd) };
            st.settings_hwnd = ptr::null_mut();
        }
        unsafe {
            KillTimer(st.hwnd, TIMER_ANIM);
            KillTimer(st.hwnd, TIMER_MAINT);
        }
    }
}

unsafe fn paint_bar(st: &mut BarState) {
    if !st.visible {
        return;
    }
    let w = st.placement.width.max(120);
    let h = st.placement.height.max(20);
    let drew = st
        .renderer
        .render(w, h, st.placement.dpi_scale, &st.cfg, &mut st.engine);
    // Commit either the drawn content or a clean 0-alpha surface when all modules are idle
    let alpha = if drew { 255 } else { 0 };
    st.renderer
        .surface
        .commit_to_window(st.hwnd, Some((st.placement.x, st.placement.y)), alpha);
}

unsafe fn sync_anim_timer(st: &mut BarState) {
    let want = st.visible && st.engine.needs_animation_timer(&st.cfg);
    if want && !st.anim_timer_running {
        let interval = (1000 / st.cfg.bar.fps.clamp(15, 60)).max(16);
        SetTimer(st.hwnd, TIMER_ANIM, interval, None);
        st.anim_timer_running = true;
    } else if !want && st.anim_timer_running {
        KillTimer(st.hwnd, TIMER_ANIM);
        st.anim_timer_running = false;
        trim_working_set();
    }
}

unsafe fn refresh_taskbar_geometry(st: &mut BarState, force_reattach: bool) {
    let Some(geom) = probe_taskbar() else {
        return;
    };

    // Re-attach if Explorer restarted or dock mode changed
    if force_reattach || geom.tray_hwnd != st.tray_hwnd_cached {
        st.tray_hwnd_cached = geom.tray_hwnd;
        st.embedded_active = apply_dock_mode(st.hwnd, geom.tray_hwnd, st.cfg.bar.dock_mode);
    }

    // Fullscreen hide logic (especially important for Overlay mode)
    let monitor_rect = (
        geom.tray_rect.left,
        0,
        geom.tray_rect.right,
        geom.tray_rect.bottom,
    );
    let hide_fs = st.cfg.bar.hide_in_fullscreen
        && (!geom.is_visible || is_foreground_fullscreen_covering(monitor_rect, st.hwnd));

    if hide_fs && st.visible {
        st.visible = false;
        ShowWindow(st.hwnd, SW_HIDE);
        sync_anim_timer(st);
        return;
    } else if !hide_fs && !st.visible {
        st.visible = true;
        ShowWindow(st.hwnd, SW_SHOWNOACTIVATE);
    }

    let new_pl = compute_placement(&geom, &st.cfg.bar, st.embedded_active);
    let moved = new_pl != st.placement;
    if moved || force_reattach {
        st.placement = new_pl;
        apply_bar_position(st.hwnd, &st.placement);
        paint_bar(st);
    } else if st.embedded_active && st.visible {
        // Keep embedded child above ReBarWindow32 inside Shell_TrayWnd
        apply_bar_position(st.hwnd, &st.placement);
    } else if !st.embedded_active && st.visible {
        SetWindowPos(
            st.hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

fn open_settings(state_rc: &Rc<RefCell<BarState>>, initial_tab: usize) {
    let existing = state_rc.borrow().settings_hwnd;
    if !existing.is_null() {
        unsafe { SetForegroundWindow(existing) };
        return;
    }

    let (cfg, data_dir, runtime) = {
        let st = state_rc.borrow();
        (st.cfg.clone(), st.data_dir.clone(), st.runtime.clone())
    };

    let apply_rc = state_rc.clone();
    let close_rc = state_rc.clone();

    let hwnd = open_settings_window(
        initial_tab,
        cfg,
        data_dir,
        runtime,
        Box::new(move |new_cfg| {
            let mut st = apply_rc.borrow_mut();
            let mode_changed = st.cfg.bar.dock_mode != new_cfg.bar.dock_mode;
            st.cfg = new_cfg.clone();
            let _ = st.cfg.save_to_path(&st.cfg_path);
            st.runtime.update_config(new_cfg);
            let snaps = st.runtime.hub.snapshot_all();
            st.engine.sync_snapshots(snaps);
            let intrs = st.runtime.hub.drain_interrupts();
            let cfg_clone = st.cfg.clone();
            for ev in intrs {
                st.engine.push_interrupt(ev, &cfg_clone);
            }
            unsafe {
                refresh_taskbar_geometry(&mut st, mode_changed);
                paint_bar(&mut st);
                sync_anim_timer(&mut st);
            }
        }),
        Box::new(move || {
            close_rc.borrow_mut().settings_hwnd = ptr::null_mut();
            trim_working_set();
        }),
    );
    state_rc.borrow_mut().settings_hwnd = hwnd;
}

unsafe fn handle_menu_cmd(state_rc: &Rc<RefCell<BarState>>, cmd: u32) {
    match cmd {
        CMD_SWITCH_LYRICS => {
            let mut st = state_rc.borrow_mut();
            st.engine.jump_to_module(ModuleId::Lyrics);
            paint_bar(&mut st);
            sync_anim_timer(&mut st);
        }
        CMD_SWITCH_STOCK => {
            let mut st = state_rc.borrow_mut();
            st.engine.jump_to_module(ModuleId::Stock);
            paint_bar(&mut st);
            sync_anim_timer(&mut st);
        }
        CMD_SWITCH_AI => {
            let mut st = state_rc.borrow_mut();
            st.engine.jump_to_module(ModuleId::AiTasks);
            paint_bar(&mut st);
            sync_anim_timer(&mut st);
        }
        CMD_SWITCH_WECHAT => {
            let mut st = state_rc.borrow_mut();
            st.engine.jump_to_module(ModuleId::WeChat);
            paint_bar(&mut st);
            sync_anim_timer(&mut st);
        }
        CMD_SWITCH_TODO => {
            let mut st = state_rc.borrow_mut();
            st.engine.jump_to_module(ModuleId::Todo);
            paint_bar(&mut st);
            sync_anim_timer(&mut st);
        }
        CMD_TOGGLE_PAUSE => {
            let mut st = state_rc.borrow_mut();
            st.engine.toggle_manual_pause();
            paint_bar(&mut st);
            sync_anim_timer(&mut st);
        }
        CMD_TOGGLE_DOCK_MODE => {
            let mut st = state_rc.borrow_mut();
            st.cfg.bar.dock_mode = match st.cfg.bar.dock_mode {
                DockMode::Embedded => DockMode::Overlay,
                DockMode::Overlay => DockMode::Embedded,
            };
            let _ = st.cfg.save_to_path(&st.cfg_path);
            refresh_taskbar_geometry(&mut st, true);
            paint_bar(&mut st);
        }
        CMD_TOGGLE_AUTOSTART => {
            let cur = autostart::is_autostart_enabled();
            let _ = autostart::set_autostart(!cur);
        }
        CMD_QUICK_ADD_TODO => {
            open_settings(state_rc, 5);
        }
        CMD_COMPLETE_ACTIVE_TODO => {
            let mut st = state_rc.borrow_mut();
            if let Some(id) = st.runtime.todo_store.first_active_id() {
                st.runtime.todo_store.complete_todo(&id, &st.runtime.hub);
                st.engine.clear_interrupt();
                let snaps = st.runtime.hub.snapshot_all();
                st.engine.sync_snapshots(snaps);
                paint_bar(&mut st);
            }
        }
        CMD_SNOOZE_ACTIVE_TODO => {
            let mut st = state_rc.borrow_mut();
            if let Some(id) = st.runtime.todo_store.first_active_id() {
                st.runtime.todo_store.snooze_todo(&id, 10, &st.runtime.hub);
                st.engine.clear_interrupt();
                let snaps = st.runtime.hub.snapshot_all();
                st.engine.sync_snapshots(snaps);
                paint_bar(&mut st);
            }
        }
        CMD_MARK_WECHAT_READ => {
            let mut st = state_rc.borrow_mut();
            st.runtime.wechat_store.mark_all_read(&st.runtime.hub);
            st.engine.clear_module_notification(ModuleId::WeChat);
            let snaps = st.runtime.hub.snapshot_all();
            st.engine.sync_snapshots(snaps);
            paint_bar(&mut st);
        }
        CMD_OPEN_SETTINGS => {
            open_settings(state_rc, 0);
        }
        CMD_RESTART => {
            request_relaunch();
            let hwnd = state_rc.borrow().hwnd;
            DestroyWindow(hwnd);
        }
        CMD_EXIT => {
            let hwnd = state_rc.borrow().hwnd;
            DestroyWindow(hwnd);
        }
        _ => {}
    }
}

unsafe fn handle_left_click(state_rc: &Rc<RefCell<BarState>>) {
    let mut open_todo_tab = false;
    {
        let mut st = state_rc.borrow_mut();
        let frames = st.engine.resolve_frames(&st.cfg);
        if let Some(frame) = frames.first() {
            match frame.module {
                ModuleId::Lyrics => {
                    send_media_play_pause();
                }
                ModuleId::Stock => {
                    st.engine.step_item_in_slot(0);
                    paint_bar(&mut st);
                }
                ModuleId::AiTasks => {
                    if let Some(ref proc_name) = frame.click_process {
                        let _ = activate_window_by_process(proc_name);
                    }
                    st.engine.clear_interrupt();
                    paint_bar(&mut st);
                }
                ModuleId::WeChat => {
                    let _ = activate_window_by_process("weixin");
                    st.runtime.wechat_store.mark_all_read(&st.runtime.hub);
                    st.engine.clear_interrupt();
                    let snaps = st.runtime.hub.snapshot_all();
                    st.engine.sync_snapshots(snaps);
                    paint_bar(&mut st);
                }
                ModuleId::Todo => {
                    st.engine.clear_interrupt();
                    open_todo_tab = true;
                }
            }
        }
    }
    if open_todo_tab {
        open_settings(state_rc, 5);
    }
}

unsafe extern "system" fn bar_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<BarState>;
    if raw.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }

    // Check registered TaskbarCreated via lock-free atomic (never borrow RefCell on arbitrary
    // synchronous Win32 notifications like WM_WINDOWPOSCHANGED / WM_SIZE / WM_STYLECHANGED!).
    let taskbar_created_msg = WM_TASKBAR_CREATED.load(Ordering::Relaxed);
    if taskbar_created_msg != 0 && msg == taskbar_created_msg {
        Rc::increment_strong_count(raw);
        let state_rc = Rc::from_raw(raw);
        if let Ok(mut st) = state_rc.try_borrow_mut() {
            refresh_taskbar_geometry(&mut st, true);
            paint_bar(&mut st);
        }
        return 0;
    }

    // Fast-path unhandled messages straight to DefWindowProcW without borrowing RefCell.
    if !matches!(
        msg,
        WM_APP_DATA_UPDATED
            | WM_TIMER
            | WM_MOUSEMOVE
            | WM_MOUSELEAVE
            | WM_SETCURSOR
            | WM_LBUTTONDOWN
            | WM_LBUTTONUP
            | WM_MBUTTONUP
            | WM_MOUSEWHEEL
            | WM_RBUTTONUP
            | WM_TRAYICON
            | WM_DESTROY
    ) {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }

    Rc::increment_strong_count(raw);
    let state_rc = Rc::from_raw(raw);

    match msg {
        WM_APP_DATA_UPDATED => {
            if let Ok(mut st) = state_rc.try_borrow_mut() {
                let snaps = st.runtime.hub.snapshot_all();
                st.engine.sync_snapshots(snaps);
                let intrs = st.runtime.hub.drain_interrupts();
                let cfg_clone = st.cfg.clone();
                for ev in intrs {
                    st.engine.push_interrupt(ev, &cfg_clone);
                }
                paint_bar(&mut st);
                sync_anim_timer(&mut st);
            }
            0
        }
        WM_TIMER => {
            if let Ok(mut st) = state_rc.try_borrow_mut() {
                let now = get_time_sec();
                let dt = (now - st.last_tick_sec).clamp(0.0, 0.25);
                st.last_tick_sec = now;

                if wparam == TIMER_MAINT {
                    refresh_taskbar_geometry(&mut st, false);
                    let cfg_clone = st.cfg.clone();
                    let s = st.placement.dpi_scale;
                    if st.engine.tick_scaled(dt.max(0.2), s, &cfg_clone) {
                        paint_bar(&mut st);
                    }
                    sync_anim_timer(&mut st);
                } else if wparam == TIMER_ANIM {
                    let cfg_clone = st.cfg.clone();
                    let s = st.placement.dpi_scale;
                    if st.engine.tick_scaled(dt, s, &cfg_clone) {
                        paint_bar(&mut st);
                    }
                    sync_anim_timer(&mut st);
                }
            }
            0
        }
        WM_MOUSEMOVE => {
            if let Ok(mut st) = state_rc.try_borrow_mut() {
                if !st.tracking_mouse {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    TrackMouseEvent(&mut tme);
                    st.tracking_mouse = true;
                    st.engine.hovered = true;
                    paint_bar(&mut st);
                }

                if st.drag_kind != DragKind::None {
                    let mut pt = POINT { x: 0, y: 0 };
                    GetCursorPos(&mut pt);
                    let s = st.placement.dpi_scale.max(0.75);
                    let dx_dip = ((pt.x - st.drag_start_cursor_x) as f32 / s).round() as i32;
                    match st.drag_kind {
                        DragKind::MoveBar => {
                            st.cfg.bar.anchor = BarAnchor::Custom;
                            st.cfg.bar.offset_x = (st.drag_start_offset_x + dx_dip).max(0);
                        }
                        DragKind::ResizeRight => {
                            st.cfg.bar.width = (st.drag_start_width + dx_dip).clamp(160, 1200);
                        }
                        DragKind::None => {}
                    }
                    refresh_taskbar_geometry(&mut st, false);
                    paint_bar(&mut st);
                }
            }
            0
        }
        WM_MOUSELEAVE => {
            if let Ok(mut st) = state_rc.try_borrow_mut() {
                st.tracking_mouse = false;
                st.engine.hovered = false;
                paint_bar(&mut st);
            }
            0
        }
        WM_SETCURSOR => {
            if let Ok(st) = state_rc.try_borrow() {
                let mut pt = POINT { x: 0, y: 0 };
                GetCursorPos(&mut pt);
                let local_x = pt.x - st.placement.screen_x;
                let edge_px = (8.0 * st.placement.dpi_scale.max(0.75)) as i32;
                if st.cfg.bar.allow_drag && local_x >= st.placement.width - edge_px {
                    windows_sys::Win32::UI::WindowsAndMessaging::SetCursor(LoadCursorW(
                        ptr::null_mut(),
                        IDC_SIZEWE,
                    ));
                    return 1;
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_LBUTTONDOWN => {
            if let Ok(mut st) = state_rc.try_borrow_mut() {
                let mut pt = POINT { x: 0, y: 0 };
                GetCursorPos(&mut pt);
                let s = st.placement.dpi_scale.max(0.75);
                let local_x = pt.x - st.placement.screen_x;
                let edge_px = (8.0 * s) as i32;
                if st.cfg.bar.allow_drag && local_x >= st.placement.width - edge_px {
                    st.drag_kind = DragKind::ResizeRight;
                    st.drag_start_cursor_x = pt.x;
                    st.drag_start_width = (st.placement.width as f32 / s).round() as i32;
                    SetCapture(hwnd);
                } else if st.cfg.bar.allow_drag && is_alt_down() {
                    st.drag_kind = DragKind::MoveBar;
                    st.drag_start_cursor_x = pt.x;
                    let cur_px =
                        st.placement.screen_x - probe_taskbar().map_or(0, |g| g.tray_rect.left);
                    st.drag_start_offset_x = (cur_px as f32 / s).round() as i32;
                    SetCapture(hwnd);
                }
            }
            0
        }
        WM_LBUTTONUP => {
            let was_drag = if let Ok(mut st) = state_rc.try_borrow_mut() {
                if st.drag_kind != DragKind::None {
                    st.drag_kind = DragKind::None;
                    ReleaseCapture();
                    let _ = st.cfg.save_to_path(&st.cfg_path);
                    true
                } else {
                    false
                }
            } else {
                true
            };
            if !was_drag {
                handle_left_click(&state_rc);
            }
            0
        }
        WM_MBUTTONUP => {
            if let Ok(mut st) = state_rc.try_borrow_mut() {
                st.engine.toggle_manual_pause();
                paint_bar(&mut st);
                sync_anim_timer(&mut st);
            }
            0
        }
        WM_MOUSEWHEEL => {
            if let Ok(mut st) = state_rc.try_borrow_mut() {
                let delta = ((wparam >> 16) as i16) as i32;
                let cfg_clone = st.cfg.clone();
                st.engine
                    .step_module(&cfg_clone, if delta > 0 { -1 } else { 1 });
                paint_bar(&mut st);
                sync_anim_timer(&mut st);
            }
            0
        }
        WM_RBUTTONUP => {
            let menu_state = state_rc.try_borrow().ok().map(|st| {
                let active = st
                    .engine
                    .slots
                    .first()
                    .map(|s| s.current_module)
                    .unwrap_or(ModuleId::Lyrics);
                (
                    active,
                    st.engine.manual_paused,
                    st.cfg.bar.dock_mode,
                    st.runtime.todo_store.first_active_id().is_some(),
                    st.runtime.wechat_store.unread_count() > 0,
                )
            });
            if let Some((active_mod, paused, dock_mode, has_todo, has_wx)) = menu_state {
                let cmd = show_bar_menu(
                    hwnd,
                    active_mod,
                    paused,
                    dock_mode,
                    autostart::is_autostart_enabled(),
                    has_todo,
                    has_wx,
                );
                handle_menu_cmd(&state_rc, cmd);
            }
            0
        }
        WM_TRAYICON => {
            let ev = (lparam & 0xFFFF) as u32;
            if ev == WM_RBUTTONUP {
                let paused = state_rc
                    .try_borrow()
                    .map(|st| st.engine.manual_paused)
                    .unwrap_or(false);
                let cmd = show_tray_menu(hwnd, paused, autostart::is_autostart_enabled());
                handle_menu_cmd(&state_rc, cmd);
            } else if ev == WM_LBUTTONUP {
                open_settings(&state_rc, 0);
            }
            0
        }
        WM_DESTROY => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            let _ = Rc::from_raw(raw);
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
