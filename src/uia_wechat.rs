//! Zero-dependency Windows UI Automation (`IUIAutomation`) reader for WeChat 4.x (`Weixin.exe`)
//! and WeChat 3.x (`WeChat.exe`).
//! Reads the `session_list` ("会话") rows passively via official OS accessibility COM APIs
//! (`ole32.dll` + `oleaut32.dll`) to detect new incoming messages (sender + preview + unread count)
//! without touching encrypted databases or injecting into WeChat.

use crate::win_util::find_process_window_hwnd_any;
use std::ffi::c_void;
use std::ptr;
use windows_sys::Win32::Foundation::HWND;

type Hresult = i32;
type Bstr = *mut u16;

#[repr(C)]
#[derive(Clone, Copy)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

const CLSID_CUI_AUTOMATION: Guid = Guid {
    data1: 0xFF48_DBA4,
    data2: 0x60EF,
    data3: 0x4201,
    data4: [0xAA, 0x87, 0x54, 0x10, 0x3E, 0xEF, 0x59, 0x4E],
};

const IID_IUI_AUTOMATION: Guid = Guid {
    data1: 0x30CB_E57D,
    data2: 0xD9D0,
    data3: 0x452A,
    data4: [0xAB, 0x13, 0x7A, 0xC5, 0xAC, 0x48, 0x25, 0xEE],
};

const CLSCTX_INPROC_SERVER: u32 = 0x1;
const TREE_SCOPE_CHILDREN: i32 = 2;
const TREE_SCOPE_DESCENDANTS: i32 = 4;
const UIA_AUTOMATION_ID_PROPERTY_ID: i32 = 30011;
const UIA_NAME_PROPERTY_ID: i32 = 30005;
const VT_BSTR: u16 = 8;

#[repr(C)]
#[derive(Clone, Copy)]
struct Variant {
    vt: u16,
    reserved1: u16,
    reserved2: u16,
    reserved3: u16,
    ptr_val: *mut c_void,
    pad: usize,
}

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

#[link(name = "oleaut32")]
extern "system" {
    fn SysAllocStringLen(str_in: *const u16, ui: u32) -> Bstr;
    fn SysStringLen(bstr: Bstr) -> u32;
    fn SysFreeString(bstr: Bstr);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeChatSessionEntry {
    pub sender: String,
    pub preview: String,
    pub time_str: String,
    pub unread_count: u32,
    pub muted: bool,
    pub raw_sig: String,
}

/// Reads the top session rows from running WeChat 4.x (`Weixin.exe`) or WeChat 3.x (`WeChat.exe`).
/// Returns `None` if WeChat is not running or its UIA list is unavailable (e.g. hidden/occluded).
pub fn poll_wechat_sessions() -> Option<Vec<WeChatSessionEntry>> {
    let hwnd = find_process_window_hwnd_any("Weixin", "Qt51514QWindowIcon")
        .or_else(|| find_process_window_hwnd_any("WeChat", "WeChatMainWndForPC"))?;

    unsafe {
        let _ = CoInitializeEx(ptr::null_mut(), 0);

        let mut uia: *mut c_void = ptr::null_mut();
        let hr = CoCreateInstance(
            &CLSID_CUI_AUTOMATION,
            ptr::null_mut(),
            CLSCTX_INPROC_SERVER,
            &IID_IUI_AUTOMATION,
            &mut uia,
        );
        if hr < 0 || uia.is_null() {
            return None;
        }

        // IUIAutomation::ElementFromHandle (slot 6)
        let mut root: *mut c_void = ptr::null_mut();
        let from_hwnd: unsafe extern "system" fn(*mut c_void, HWND, *mut *mut c_void) -> Hresult =
            vtable_fn(uia, 6);
        let hr_el = from_hwnd(uia, hwnd, &mut root);
        if hr_el < 0 || root.is_null() {
            com_release(uia);
            return None;
        }

        // Find `session_list` by AutomationId (WeChat 4.x), fallback to Name="会话" (WeChat 3.x)
        let list_el = find_descendant_by_str_prop(uia, root, UIA_AUTOMATION_ID_PROPERTY_ID, "session_list")
            .or_else(|| find_descendant_by_str_prop(uia, root, UIA_NAME_PROPERTY_ID, "会话"));
        com_release(root);

        let Some(list_el) = list_el else {
            com_release(uia);
            return None;
        };

        // CreateTrueCondition (slot 21) -> FindAll(TreeScope_Children, true_cond) (slot 6)
        let mut true_cond: *mut c_void = ptr::null_mut();
        let create_true: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hresult =
            vtable_fn(uia, 21);
        let hr_tc = create_true(uia, &mut true_cond);
        com_release(uia);
        if hr_tc < 0 || true_cond.is_null() {
            com_release(list_el);
            return None;
        }

        let mut arr: *mut c_void = ptr::null_mut();
        let find_all: unsafe extern "system" fn(
            *mut c_void,
            i32,
            *mut c_void,
            *mut *mut c_void,
        ) -> Hresult = vtable_fn(list_el, 6);
        let hr_fa = find_all(list_el, TREE_SCOPE_CHILDREN, true_cond, &mut arr);
        com_release(true_cond);
        com_release(list_el);
        if hr_fa < 0 || arr.is_null() {
            return None;
        }

        // IUIAutomationElementArray::get_Length (slot 3), GetElement (slot 4)
        let mut len = 0i32;
        let get_len: unsafe extern "system" fn(*mut c_void, *mut i32) -> Hresult =
            vtable_fn(arr, 3);
        let get_el: unsafe extern "system" fn(*mut c_void, i32, *mut *mut c_void) -> Hresult =
            vtable_fn(arr, 4);

        let mut out = Vec::new();
        if get_len(arr, &mut len) >= 0 {
            for i in 0..len.clamp(0, 20) {
                let mut item: *mut c_void = ptr::null_mut();
                if get_el(arr, i, &mut item) >= 0 && !item.is_null() {
                    // IUIAutomationElement::get_CurrentName (slot 23)
                    let mut bstr: Bstr = ptr::null_mut();
                    let get_name: unsafe extern "system" fn(*mut c_void, *mut Bstr) -> Hresult =
                        vtable_fn(item, 23);
                    if get_name(item, &mut bstr) >= 0 && !bstr.is_null() {
                        let raw = bstr_to_string(bstr);
                        SysFreeString(bstr);
                        if let Some(entry) = parse_session_item_name(&raw) {
                            out.push(entry);
                        }
                    }
                    com_release(item);
                }
            }
        }
        com_release(arr);

        if out.is_empty() {
            None
        } else {
            Some(out)
        }
    }
}

unsafe fn find_descendant_by_str_prop(
    uia: *mut c_void,
    root: *mut c_void,
    prop_id: i32,
    val: &str,
) -> Option<*mut c_void> {
    let wide: Vec<u16> = val.encode_utf16().collect();
    let bstr = SysAllocStringLen(wide.as_ptr(), wide.len() as u32);
    if bstr.is_null() {
        return None;
    }
    let var = Variant {
        vt: VT_BSTR,
        reserved1: 0,
        reserved2: 0,
        reserved3: 0,
        ptr_val: bstr as *mut c_void,
        pad: 0,
    };

    // IUIAutomation::CreatePropertyCondition (slot 23)
    let mut cond: *mut c_void = ptr::null_mut();
    let create_prop: unsafe extern "system" fn(
        *mut c_void,
        i32,
        Variant,
        *mut *mut c_void,
    ) -> Hresult = vtable_fn(uia, 23);
    let hr_c = create_prop(uia, prop_id, var, &mut cond);
    SysFreeString(bstr);
    if hr_c < 0 || cond.is_null() {
        return None;
    }

    // IUIAutomationElement::FindFirst (slot 5)
    let mut found: *mut c_void = ptr::null_mut();
    let find_first: unsafe extern "system" fn(
        *mut c_void,
        i32,
        *mut c_void,
        *mut *mut c_void,
    ) -> Hresult = vtable_fn(root, 5);
    let hr_f = find_first(root, TREE_SCOPE_DESCENDANTS, cond, &mut found);
    com_release(cond);
    if hr_f >= 0 && !found.is_null() {
        Some(found)
    } else {
        None
    }
}

/// Parses a WeChat 4.x / 3.x `session_list` ListItem `Name` string into structured fields.
pub fn parse_session_item_name(raw: &str) -> Option<WeChatSessionEntry> {
    let lines: Vec<&str> = raw
        .lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .collect();
    if lines.is_empty() {
        return None;
    }

    let sender = lines[0].to_string();
    if sender.is_empty() {
        return None;
    }

    let mut muted = is_collapsed_chat_folder(&sender);
    let mut unread_count = 0u32;
    let mut time_str = String::new();
    let mut preview_parts: Vec<&str> = Vec::new();

    for &line in &lines[1..] {
        if line == "消息免打扰" {
            muted = true;
            continue;
        }
        if line == "已置顶" {
            continue;
        }
        if let Some(n) = parse_unread_badge(line) {
            unread_count = unread_count.max(n);
            continue;
        }
        if is_time_token(line) {
            time_str = line.to_string();
            continue;
        }
        preview_parts.push(line);
    }

    let preview = preview_parts.join(" ");
    let raw_sig = format!("{unread_count}|{time_str}|{preview}");
    Some(WeChatSessionEntry {
        sender,
        preview,
        time_str,
        unread_count,
        muted,
        raw_sig,
    })
}

fn is_collapsed_chat_folder(sender: &str) -> bool {
    let s = sender.trim();
    matches!(s, "折叠的聊天" | "折叠置顶聊天" | "折叠的群聊")
        || s.starts_with("折叠的聊天")
        || s.starts_with("折叠置顶聊天")
}

fn parse_unread_badge(line: &str) -> Option<u32> {
    if let Some(prefix) = line.strip_suffix("条未读") {
        let digits: String = prefix.chars().filter(|c| c.is_ascii_digit()).collect();
        return digits.parse::<u32>().ok().or(Some(1));
    }
    if let Some(prefix) = line.strip_suffix("条新消息") {
        let digits: String = prefix.chars().filter(|c| c.is_ascii_digit()).collect();
        return digits.parse::<u32>().ok().or(Some(1));
    }
    if line.starts_with('[') && line.ends_with("条]") {
        let digits: String = line.chars().filter(|c| c.is_ascii_digit()).collect();
        return digits.parse::<u32>().ok().or(Some(1));
    }
    if line == "未读" || line == "[未读]" {
        return Some(1);
    }
    None
}

fn is_time_token(line: &str) -> bool {
    let b = line.as_bytes();
    // "HH:MM" or "H:MM"
    if (b.len() == 4 || b.len() == 5) && line.contains(':') {
        if let Some((h, m)) = line.split_once(':') {
            if h.chars().all(|c| c.is_ascii_digit())
                && m.len() == 2
                && m.chars().all(|c| c.is_ascii_digit())
            {
                return true;
            }
        }
    }
    if line == "昨天" || line == "刚刚" || line.starts_with("星期") {
        return true;
    }
    // "26/12/31" or "12/31"
    if line.contains('/')
        && line.len() <= 10
        && line.chars().all(|c| c.is_ascii_digit() || c == '/')
    {
        return true;
    }
    false
}

unsafe fn bstr_to_string(bstr: Bstr) -> String {
    if bstr.is_null() {
        return String::new();
    }
    let len = SysStringLen(bstr) as usize;
    if len == 0 {
        return String::new();
    }
    let slice = std::slice::from_raw_parts(bstr, len);
    String::from_utf16_lossy(slice)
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
    fn parses_wechat4_session_list_item_with_unread_and_mute() {
        let raw1 = "张三\n2条未读\n下午3点开会别忘了\n14:32\n";
        let e1 = parse_session_item_name(raw1).unwrap();
        assert_eq!(e1.sender, "张三");
        assert_eq!(e1.unread_count, 2);
        assert_eq!(e1.preview, "下午3点开会别忘了");
        assert_eq!(e1.time_str, "14:32");
        assert!(!e1.muted);

        let raw2 = "技术交流群\n15条未读\n李四: 好的\n14:30\n消息免打扰\n";
        let e2 = parse_session_item_name(raw2).unwrap();
        assert_eq!(e2.sender, "技术交流群");
        assert_eq!(e2.unread_count, 15);
        assert!(e2.muted);

        let raw3 = "折叠的聊天\n3条未读\n某群: 收到\n15:34\n";
        let e3 = parse_session_item_name(raw3).unwrap();
        assert_eq!(e3.sender, "折叠的聊天");
        assert!(e3.muted);
    }

    #[test]
    fn uia_wechat_poll_does_not_crash() {
        let _ = poll_wechat_sessions();
    }
}
