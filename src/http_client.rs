use crate::win_util::{decode_gbk, to_wide};
use std::ptr;
use windows_sys::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
};

#[derive(Debug, Clone)]
struct ParsedUrl {
    https: bool,
    host: String,
    port: u16,
    path_and_query: String,
}

fn parse_url(url: &str) -> Result<ParsedUrl, String> {
    let (https, rest) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(format!("不支持的 URL 协议: {url}"));
    };

    let (authority, path_and_query) = match rest.find('/') {
        Some(idx) => (&rest[..idx], rest[idx..].to_string()),
        None => (rest, "/".to_string()),
    };

    let (host, port) = match authority.rfind(':') {
        Some(idx) if authority[idx + 1..].chars().all(|c| c.is_ascii_digit()) => {
            let p = authority[idx + 1..]
                .parse::<u16>()
                .unwrap_or(if https { 443 } else { 80 });
            (authority[..idx].to_string(), p)
        }
        _ => (authority.to_string(), if https { 443 } else { 80 }),
    };

    if host.is_empty() {
        return Err("URL 主机名为空".to_string());
    }

    Ok(ParsedUrl {
        https,
        host,
        port,
        path_and_query,
    })
}

/// Performs an HTTP/HTTPS GET request via Windows built-in `winhttp.dll`.
/// Automatically uses Windows system proxy settings when configured.
pub fn http_get_bytes(url: &str, extra_headers: &[(&str, &str)], timeout_ms: i32) -> Result<Vec<u8>, String> {
    let parsed = parse_url(url)?;
    let ua = to_wide("Mozilla/5.0 (Windows NT 10.0; Win64; x64) RustTaskbar/0.1");
    let host_w = to_wide(&parsed.host);
    let path_w = to_wide(&parsed.path_and_query);
    let method_w = to_wide("GET");

    let mut header_str = String::new();
    for (k, v) in extra_headers {
        header_str.push_str(k);
        header_str.push_str(": ");
        header_str.push_str(v);
        header_str.push_str("\r\n");
    }
    let headers_w = if header_str.is_empty() {
        None
    } else {
        Some(to_wide(&header_str))
    };

    unsafe {
        let session = WinHttpOpen(
            ua.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            ptr::null(),
            ptr::null(),
            0,
        );
        if session.is_null() {
            return Err("WinHttpOpen 失败".to_string());
        }

        let _ = WinHttpSetTimeouts(session, timeout_ms, timeout_ms, timeout_ms, timeout_ms);

        let connect = WinHttpConnect(session, host_w.as_ptr(), parsed.port, 0);
        if connect.is_null() {
            WinHttpCloseHandle(session);
            return Err(format!("WinHttpConnect 失败: {}", parsed.host));
        }

        let flags = if parsed.https { WINHTTP_FLAG_SECURE } else { 0 };
        let request = WinHttpOpenRequest(
            connect,
            method_w.as_ptr(),
            path_w.as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            flags,
        );
        if request.is_null() {
            WinHttpCloseHandle(connect);
            WinHttpCloseHandle(session);
            return Err("WinHttpOpenRequest 失败".to_string());
        }

        let (hdr_ptr, hdr_len) = match headers_w {
            Some(ref w) => (w.as_ptr(), (w.len() - 1) as u32),
            None => (ptr::null(), 0),
        };

        let sent = WinHttpSendRequest(request, hdr_ptr, hdr_len, ptr::null(), 0, 0, 0);
        if sent == 0 {
            WinHttpCloseHandle(request);
            WinHttpCloseHandle(connect);
            WinHttpCloseHandle(session);
            return Err(format!("WinHttpSendRequest 失败: {url}"));
        }

        let recv = WinHttpReceiveResponse(request, ptr::null_mut());
        if recv == 0 {
            WinHttpCloseHandle(request);
            WinHttpCloseHandle(connect);
            WinHttpCloseHandle(session);
            return Err(format!("WinHttpReceiveResponse 失败: {url}"));
        }

        let mut body = Vec::new();
        const MAX_BODY: usize = 2 * 1024 * 1024;
        loop {
            let mut avail = 0u32;
            if WinHttpQueryDataAvailable(request, &mut avail) == 0 || avail == 0 {
                break;
            }
            let to_read = (avail as usize).min(65536);
            if body.len() + to_read > MAX_BODY {
                break;
            }
            let start = body.len();
            body.resize(start + to_read, 0);
            let mut read_len = 0u32;
            if WinHttpReadData(
                request,
                body[start..].as_mut_ptr() as *mut _,
                to_read as u32,
                &mut read_len,
            ) == 0
                || read_len == 0
            {
                body.truncate(start);
                break;
            }
            body.truncate(start + read_len as usize);
        }

        WinHttpCloseHandle(request);
        WinHttpCloseHandle(connect);
        WinHttpCloseHandle(session);
        Ok(body)
    }
}

pub fn http_get_utf8(url: &str, extra_headers: &[(&str, &str)], timeout_ms: i32) -> Result<String, String> {
    let bytes = http_get_bytes(url, extra_headers, timeout_ms)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

pub fn http_get_gbk(url: &str, extra_headers: &[(&str, &str)], timeout_ms: i32) -> Result<String, String> {
    let bytes = http_get_bytes(url, extra_headers, timeout_ms)?;
    Ok(decode_gbk(&bytes))
}

/// Minimal percent-encoding for URL query parameters.
pub fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => {
                out.push_str(&format!("%{:02X}", b));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_http_and_https_urls() {
        let u = parse_url("https://qt.gtimg.cn/q=sh000001").unwrap();
        assert!(u.https);
        assert_eq!(u.host, "qt.gtimg.cn");
        assert_eq!(u.port, 443);
        assert_eq!(u.path_and_query, "/q=sh000001");

        let u2 = parse_url("http://127.0.0.1:17329/api/status").unwrap();
        assert!(!u2.https);
        assert_eq!(u2.host, "127.0.0.1");
        assert_eq!(u2.port, 17329);
        assert_eq!(u2.path_and_query, "/api/status");
    }

    #[test]
    fn url_encodes_utf8() {
        assert_eq!(url_encode("晴天 周杰伦"), "%E6%99%B4%E5%A4%A9%20%E5%91%A8%E6%9D%B0%E4%BC%A6");
    }
}
