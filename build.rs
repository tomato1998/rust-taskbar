use std::path::Path;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/rust-taskbar.ico");

    if !Path::new("assets/app.rc").exists() || !Path::new("assets/rust-taskbar.ico").exists() {
        return;
    }

    let out_dir = match std::env::var("OUT_DIR") {
        Ok(v) => v,
        Err(_) => return,
    };
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    let res_obj = format!("{}/app_rc.o", out_dir);
    let windres_candidates = ["x86_64-w64-mingw32-windres", "windres"];
    for windres in windres_candidates {
        if let Ok(status) = Command::new(windres)
            .args(["assets/app.rc", "-O", "coff", "-o", &res_obj])
            .status()
        {
            if status.success() {
                println!("cargo:rustc-link-arg={}", res_obj);
                return;
            }
        }
    }
}
