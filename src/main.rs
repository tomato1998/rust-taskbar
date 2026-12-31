#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio_session;
mod autostart;
mod collectors;
mod config;
mod engine;
mod flyout;
mod gdiplus;
mod http_client;
mod icons;
mod local_api;
mod model;
mod netease_elog;
mod render;
mod settings_ui;
mod smtc;
mod sqlite_ro;
mod taskbar;
mod tray;
mod uia_wechat;
mod win_util;
mod window;

use config::{resolve_config_path, resolve_data_dir, AppConfig};
use gdiplus::GdiPlusGuard;
use std::path::PathBuf;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use win_util::to_wide;
use window::TaskbarApp;
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
use windows_sys::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, TranslateMessage, MSG,
};

static RELAUNCH_REQUESTED: AtomicBool = AtomicBool::new(false);

pub fn request_relaunch() {
    RELAUNCH_REQUESTED.store(true, Ordering::SeqCst);
}

struct CliArgs {
    config_path: Option<PathBuf>,
    export_path: Option<PathBuf>,
    import_path: Option<PathBuf>,
}

fn parse_args() -> CliArgs {
    let mut args = std::env::args().skip(1);
    let mut out = CliArgs {
        config_path: None,
        export_path: None,
        import_path: None,
    };

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--config" => {
                if let Some(val) = args.next() {
                    out.config_path = Some(PathBuf::from(val));
                }
            }
            "--export-config" => {
                if let Some(val) = args.next() {
                    out.export_path = Some(PathBuf::from(val));
                }
            }
            "--import-config" => {
                if let Some(val) = args.next() {
                    out.import_path = Some(PathBuf::from(val));
                }
            }
            _ => {}
        }
    }
    out
}

fn main() {
    let cli = parse_args();
    let cfg_path = resolve_config_path(cli.config_path.as_deref());
    let data_dir = resolve_data_dir(cli.config_path.as_deref());

    if let Some(export_path) = cli.export_path {
        let cfg = AppConfig::load_or_create(&cfg_path);
        if cfg.export_to_path(&export_path).is_err() {
            std::process::exit(1);
        }
        return;
    }
    if let Some(import_path) = cli.import_path {
        match AppConfig::import_from_path(&import_path) {
            Ok(cfg) => {
                if cfg.save_to_path(&cfg_path).is_err() {
                    std::process::exit(1);
                }
            }
            Err(_) => std::process::exit(1),
        }
        return;
    }

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    win_util::enable_visual_styles();

    let mutex_name = to_wide(r"Local\RustTaskbarSingleInstance");
    let mutex = unsafe { CreateMutexW(ptr::null(), 1, mutex_name.as_ptr()) };
    if !mutex.is_null() && unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        unsafe { CloseHandle(mutex) };
        return;
    }

    let com_hr = unsafe { CoInitializeEx(ptr::null(), COINIT_APARTMENTTHREADED as u32) };
    let _gdiplus = match GdiPlusGuard::new() {
        Ok(guard) => guard,
        Err(e) => {
            log_startup_error(&data_dir, &e);
            if com_hr >= 0 {
                unsafe { CoUninitialize() };
            }
            if !mutex.is_null() {
                unsafe { CloseHandle(mutex) };
            }
            return;
        }
    };

    let cfg = AppConfig::load_or_create(&cfg_path);
    let app = match TaskbarApp::create(cfg, cfg_path, data_dir.clone()) {
        Ok(a) => a,
        Err(e) => {
            log_startup_error(&data_dir, &e);
            if com_hr >= 0 {
                unsafe { CoUninitialize() };
            }
            if !mutex.is_null() {
                unsafe { CloseHandle(mutex) };
            }
            return;
        }
    };

    let mut msg: MSG = unsafe { std::mem::zeroed() };
    unsafe {
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    app.shutdown();
    drop(app);
    drop(_gdiplus);

    if com_hr >= 0 {
        unsafe { CoUninitialize() };
    }
    if !mutex.is_null() {
        unsafe { CloseHandle(mutex) };
    }

    if RELAUNCH_REQUESTED.load(Ordering::SeqCst) {
        if let Ok(exe) = std::env::current_exe() {
            let args: Vec<String> = std::env::args().skip(1).collect();
            let _ = std::process::Command::new(exe).args(args).spawn();
        }
    }
}

fn log_startup_error(data_dir: &std::path::Path, msg: &str) {
    let _ = std::fs::create_dir_all(data_dir);
    let _ = std::fs::write(data_dir.join("last_error.log"), msg);
}
