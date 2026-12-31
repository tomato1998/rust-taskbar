//! Pure Windows Core Audio (WASAPI) audio session detector via `ole32.dll`.
//! Queries the OS audio mixer (`AudioSrv`) directly to check whether a given process
//! (e.g. `cloudmusic`) is currently playing audio, with ZERO WinRT / SMTC / cross-process
//! UI thread interaction so background players like NetEase Cloud Music are never interfered with.

use crate::win_util::get_process_name;
use std::ffi::c_void;
use std::ptr;

type Hresult = i32;

#[repr(C)]
#[derive(Clone, Copy)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

const CLSID_MM_DEVICE_ENUMERATOR: Guid = Guid {
    data1: 0xBCDE_0395,
    data2: 0xE52F,
    data3: 0x467C,
    data4: [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E],
};

const IID_IMM_DEVICE_ENUMERATOR: Guid = Guid {
    data1: 0xA956_64D2,
    data2: 0x9614,
    data3: 0x4F35,
    data4: [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6],
};

const IID_IAUDIO_SESSION_MANAGER2: Guid = Guid {
    data1: 0x77AA_99A0,
    data2: 0x1BD6,
    data3: 0x484F,
    data4: [0x8B, 0xC7, 0x2C, 0x65, 0x4C, 0x9A, 0x9B, 0x6F],
};

const IID_IAUDIO_SESSION_CONTROL2: Guid = Guid {
    data1: 0xBFB7_FF88,
    data2: 0x7239,
    data3: 0x4FC9,
    data4: [0x8F, 0xA2, 0x07, 0xC9, 0x50, 0xBE, 0x9C, 0x6D],
};

const IID_IAUDIO_METER_INFORMATION: Guid = Guid {
    data1: 0xC022_16F6,
    data2: 0x8C67,
    data3: 0x4B5B,
    data4: [0x9D, 0x00, 0xD0, 0x08, 0xE7, 0x3E, 0x00, 0x64],
};

const CLSCTX_ALL: u32 = 0x17;
const E_RENDER: i32 = 0;
const DEVICE_STATE_ACTIVE: u32 = 0x0000_0001;
const AUDIO_SESSION_STATE_ACTIVE: i32 = 1;

#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(pv_reserved: *mut c_void, dw_co_init: u32) -> Hresult;
    fn CoCreateInstance(
        rclsid: *const Guid,
        p_unk_outer: *mut c_void,
        dw_cls_context: u32,
        riid: *const Guid,
        ppv: *mut *mut c_void,
    ) -> Hresult;
}

/// Probes whether any process matching `proc_name_exact` (case-insensitive, without `.exe`)
/// currently has an active WASAPI audio session on the default playback device.
/// Returns `Some((session_active, has_peak_sound))` from the OS audio mixer (`AudioSrv`),
/// with ZERO WinRT / SMTC / cross-process interaction with the target app.
pub fn probe_process_audio(proc_name_exact: &str) -> Option<(bool, bool)> {
    unsafe {
        // COINIT_MULTITHREADED = 0
        let _ = CoInitializeEx(ptr::null_mut(), 0);

        let mut enumerator: *mut c_void = ptr::null_mut();
        let hr = CoCreateInstance(
            &CLSID_MM_DEVICE_ENUMERATOR,
            ptr::null_mut(),
            CLSCTX_ALL,
            &IID_IMM_DEVICE_ENUMERATOR,
            &mut enumerator,
        );
        if hr < 0 || enumerator.is_null() {
            return None;
        }

        // IMMDeviceEnumerator::EnumAudioEndpoints (slot 3) -> check ALL active output devices
        // (supports headphones, USB DACs, Bluetooth, and custom per-app output devices).
        let mut dev_coll: *mut c_void = ptr::null_mut();
        let enum_fn: unsafe extern "system" fn(
            *mut c_void,
            i32,
            u32,
            *mut *mut c_void,
        ) -> Hresult = vtable_fn(enumerator, 3);
        let hr_coll = enum_fn(enumerator, E_RENDER, DEVICE_STATE_ACTIVE, &mut dev_coll);
        com_release(enumerator);
        if hr_coll < 0 || dev_coll.is_null() {
            return None;
        }

        // IMMDeviceCollection::GetCount (slot 3), Item (slot 4)
        let mut dev_count = 0u32;
        let get_dev_cnt: unsafe extern "system" fn(*mut c_void, *mut u32) -> Hresult =
            vtable_fn(dev_coll, 3);
        if get_dev_cnt(dev_coll, &mut dev_count) < 0 {
            com_release(dev_coll);
            return None;
        }
        let get_dev_item: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> Hresult =
            vtable_fn(dev_coll, 4);

        let mut any_active = false;
        let mut any_peak = false;

        for d_idx in 0..dev_count.min(16) {
            let mut device: *mut c_void = ptr::null_mut();
            if get_dev_item(dev_coll, d_idx, &mut device) < 0 || device.is_null() {
                continue;
            }
            if let Some((act, pk)) = probe_device_sessions(device, proc_name_exact) {
                any_active |= act;
                any_peak |= pk;
            }
            com_release(device);
            if any_active && any_peak {
                break;
            }
        }

        com_release(dev_coll);
        Some((any_active, any_peak))
    }
}

unsafe fn probe_device_sessions(device: *mut c_void, proc_name_exact: &str) -> Option<(bool, bool)> {
    // IMMDevice::Activate (slot 3) -> IAudioSessionManager2
    let mut mgr2: *mut c_void = ptr::null_mut();
    let activate_fn: unsafe extern "system" fn(
        *mut c_void,
        *const Guid,
        u32,
        *mut c_void,
        *mut *mut c_void,
    ) -> Hresult = vtable_fn(device, 3);
    let hr_act = activate_fn(
        device,
        &IID_IAUDIO_SESSION_MANAGER2,
        CLSCTX_ALL,
        ptr::null_mut(),
        &mut mgr2,
    );
    if hr_act < 0 || mgr2.is_null() {
        return None;
    }

    // IAudioSessionManager2::GetSessionEnumerator (slot 5)
    let mut sess_enum: *mut c_void = ptr::null_mut();
    let get_enum_fn: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hresult =
        vtable_fn(mgr2, 5);
    let hr_en = get_enum_fn(mgr2, &mut sess_enum);
    com_release(mgr2);
    if hr_en < 0 || sess_enum.is_null() {
        return None;
    }

    // IAudioSessionEnumerator::GetCount (slot 3), GetSession (slot 4)
    let mut count = 0i32;
    let get_count_fn: unsafe extern "system" fn(*mut c_void, *mut i32) -> Hresult =
        vtable_fn(sess_enum, 3);
    if get_count_fn(sess_enum, &mut count) < 0 {
        com_release(sess_enum);
        return None;
    }

    let get_sess_fn: unsafe extern "system" fn(*mut c_void, i32, *mut *mut c_void) -> Hresult =
        vtable_fn(sess_enum, 4);

    let mut any_active = false;
    let mut any_peak = false;
    for i in 0..count.clamp(0, 64) {
        let mut ctrl: *mut c_void = ptr::null_mut();
        if get_sess_fn(sess_enum, i, &mut ctrl) < 0 || ctrl.is_null() {
            continue;
        }

        // IAudioSessionControl::GetState (slot 3)
        let mut state = 0i32;
        let get_state_fn: unsafe extern "system" fn(*mut c_void, *mut i32) -> Hresult =
            vtable_fn(ctrl, 3);
        let is_active_state =
            get_state_fn(ctrl, &mut state) >= 0 && state == AUDIO_SESSION_STATE_ACTIVE;

        if is_active_state {
            // QueryInterface -> IAudioSessionControl2 -> GetProcessId (slot 14)
            let mut ctrl2: *mut c_void = ptr::null_mut();
            let qi_fn: unsafe extern "system" fn(
                *mut c_void,
                *const Guid,
                *mut *mut c_void,
            ) -> Hresult = vtable_fn(ctrl, 0);
            if qi_fn(ctrl, &IID_IAUDIO_SESSION_CONTROL2, &mut ctrl2) >= 0 && !ctrl2.is_null() {
                let mut pid = 0u32;
                let get_pid_fn: unsafe extern "system" fn(*mut c_void, *mut u32) -> Hresult =
                    vtable_fn(ctrl2, 14);
                if get_pid_fn(ctrl2, &mut pid) >= 0 && pid != 0 {
                    if let Some(pname) = get_process_name(pid) {
                        if pname.eq_ignore_ascii_case(proc_name_exact) {
                            any_active = true;
                            let mut meter: *mut c_void = ptr::null_mut();
                            if qi_fn(ctrl, &IID_IAUDIO_METER_INFORMATION, &mut meter) >= 0
                                && !meter.is_null()
                            {
                                let mut peak = 0.0f32;
                                let peak_fn: unsafe extern "system" fn(*mut c_void, *mut f32) -> Hresult =
                                    vtable_fn(meter, 3);
                                if peak_fn(meter, &mut peak) >= 0 {
                                    if peak > 0.0002 {
                                        any_peak = true;
                                    }
                                } else {
                                    any_peak = true;
                                }
                                com_release(meter);
                            } else {
                                any_peak = true;
                            }
                        }
                    }
                }
                com_release(ctrl2);
            }
        }

        com_release(ctrl);
        if any_active && any_peak {
            break;
        }
    }

    com_release(sess_enum);
    Some((any_active, any_peak))
}

unsafe fn com_release(obj: *mut c_void) {
    if obj.is_null() {
        return;
    }
    let release_fn: unsafe extern "system" fn(*mut c_void) -> u32 = vtable_fn(obj, 2);
    release_fn(obj);
}

#[inline]
unsafe fn vtable_fn<F: Copy>(obj: *mut c_void, slot: usize) -> F {
    let vtable = *(obj as *const *const *const c_void);
    let fn_ptr = *vtable.add(slot);
    std::mem::transmute_copy(&fn_ptr)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wasapi_audio_session_probe_does_not_crash() {
        let _ = probe_process_audio("cloudmusic");
    }
}
