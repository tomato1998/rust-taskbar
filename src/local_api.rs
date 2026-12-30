use crate::collectors::ai_tasks::{AiHookPayload, AiHookStore};
use crate::collectors::todo::{TodoInput, TodoStore};
use crate::collectors::wechat::WeChatStore;
use crate::config::LocalApiConfig;
use crate::model::StateHub;
use serde::Deserialize;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Deserialize)]
struct NotifyPayload {
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub sender: String,
    #[serde(default)]
    pub message: String,
}

#[derive(Debug, Deserialize)]
struct TodoActionPayload {
    pub id: String,
    #[serde(default)]
    pub snooze_mins: Option<u32>,
}

pub struct LocalApiContext {
    pub hub: Arc<StateHub>,
    pub ai_hooks: Arc<AiHookStore>,
    pub wechat_store: Arc<WeChatStore>,
    pub todo_store: Arc<TodoStore>,
    pub on_data_updated: Arc<dyn Fn() + Send + Sync>,
}

pub fn spawn_local_api(
    cfg: LocalApiConfig,
    ctx: Arc<LocalApiContext>,
    stop: Arc<AtomicBool>,
) -> Option<std::thread::JoinHandle<()>> {
    if !cfg.enabled {
        return None;
    }
    let addr = format!("{}:{}", cfg.host, cfg.port);
    let listener = match TcpListener::bind(&addr) {
        Ok(l) => l,
        Err(_) => return None,
    };
    let _ = listener.set_nonblocking(true);

    Some(std::thread::spawn(move || {
        while !stop.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                    handle_connection(&mut stream, &cfg.auth_token, &ctx);
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(80));
                }
                Err(_) => {
                    std::thread::sleep(Duration::from_millis(200));
                }
            }
        }
    }))
}

#[derive(Debug, PartialEq, Eq)]
pub struct ParsedHttpRequest {
    pub method: String,
    pub path: String,
    pub auth_header: Option<String>,
    pub body: String,
}

pub fn parse_http_request(raw: &[u8]) -> Option<ParsedHttpRequest> {
    let text = String::from_utf8_lossy(raw);
    let (head, body) = match text.find("\r\n\r\n") {
        Some(idx) => (&text[..idx], text[idx + 4..].to_string()),
        None => (text.as_ref(), String::new()),
    };
    let mut lines = head.lines();
    let req_line = lines.next()?;
    let mut parts = req_line.split_whitespace();
    let method = parts.next()?.to_ascii_uppercase();
    let full_path = parts.next()?;
    let path = full_path
        .split('?')
        .next()
        .unwrap_or(full_path)
        .to_string();

    let mut auth_header = None;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("authorization") {
                auth_header = Some(v.trim().to_string());
            }
        }
    }

    Some(ParsedHttpRequest {
        method,
        path,
        auth_header,
        body,
    })
}

fn check_auth(req: &ParsedHttpRequest, token: &str) -> bool {
    let expected = token.trim();
    if expected.is_empty() {
        return true;
    }
    match req.auth_header.as_deref() {
        Some(hdr) => {
            let val = hdr.strip_prefix("Bearer ").unwrap_or(hdr).trim();
            val == expected
        }
        None => false,
    }
}

fn handle_connection(stream: &mut TcpStream, auth_token: &str, ctx: &LocalApiContext) {
    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 2048];
    let mut content_len: Option<usize> = None;
    let mut header_end: Option<usize> = None;

    for _ in 0..32 {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if header_end.is_none() {
                    if let Some(pos) = find_header_end(&buf) {
                        header_end = Some(pos);
                        content_len = extract_content_length(&buf[..pos]);
                    }
                }
                if let Some(he) = header_end {
                    let body_have = buf.len().saturating_sub(he);
                    if body_have >= content_len.unwrap_or(0) {
                        break;
                    }
                }
                if buf.len() > 128 * 1024 {
                    break;
                }
            }
            Err(_) => break,
        }
    }

    let Some(req) = parse_http_request(&buf) else {
        write_response(stream, 400, r#"{"ok":false,"error":"bad request"}"#);
        return;
    };

    if req.method == "OPTIONS" {
        write_response(stream, 200, r#"{"ok":true}"#);
        return;
    }

    if !check_auth(&req, auth_token) {
        write_response(stream, 401, r#"{"ok":false,"error":"unauthorized"}"#);
        return;
    }

    let (status, resp_body) = dispatch_request(&req, ctx);
    write_response(stream, status, &resp_body);
}

fn dispatch_request(req: &ParsedHttpRequest, ctx: &LocalApiContext) -> (u16, String) {
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/api/health") => (200, r#"{"ok":true,"app":"rust-taskbar"}"#.to_string()),
        ("GET", "/api/status") => {
            let snaps = ctx.hub.snapshot_all();
            let json = serde_json::to_string(&snaps).unwrap_or_else(|_| "{}".to_string());
            (200, json)
        }
        ("POST", "/api/ai/status") => match serde_json::from_str::<AiHookPayload>(&req.body) {
            Ok(payload) => {
                ctx.ai_hooks.upsert(payload, &ctx.hub);
                (ctx.on_data_updated)();
                (200, r#"{"ok":true}"#.to_string())
            }
            Err(e) => (
                400,
                format!(r#"{{"ok":false,"error":"invalid ai status json: {e}"}}"#),
            ),
        },
        ("POST", "/api/notify") => match serde_json::from_str::<NotifyPayload>(&req.body) {
            Ok(payload) => {
                let sender = if payload.sender.trim().is_empty() {
                    if payload.source.trim().is_empty() {
                        "通知".to_string()
                    } else {
                        payload.source
                    }
                } else {
                    payload.sender
                };
                ctx.wechat_store.push_external(sender, payload.message, &ctx.hub);
                (ctx.on_data_updated)();
                (200, r#"{"ok":true}"#.to_string())
            }
            Err(e) => (
                400,
                format!(r#"{{"ok":false,"error":"invalid notify json: {e}"}}"#),
            ),
        },
        ("GET", "/api/todos") => {
            let list = ctx.todo_store.list_all();
            let json = serde_json::to_string(&list).unwrap_or_else(|_| "[]".to_string());
            (200, json)
        }
        ("POST", "/api/todos") => match serde_json::from_str::<TodoInput>(&req.body) {
            Ok(input) => {
                let item = ctx.todo_store.add_todo(input, &ctx.hub);
                (ctx.on_data_updated)();
                let json = serde_json::to_string(&item).unwrap_or_else(|_| "{}".to_string());
                (200, json)
            }
            Err(e) => (
                400,
                format!(r#"{{"ok":false,"error":"invalid todo json: {e}"}}"#),
            ),
        },
        ("POST", "/api/todos/complete") => match serde_json::from_str::<TodoActionPayload>(&req.body) {
            Ok(act) => {
                let ok = ctx.todo_store.complete_todo(&act.id, &ctx.hub);
                (ctx.on_data_updated)();
                (200, format!(r#"{{"ok":{ok}}}"#))
            }
            Err(e) => (
                400,
                format!(r#"{{"ok":false,"error":"invalid payload: {e}"}}"#),
            ),
        },
        ("POST", "/api/todos/snooze") => match serde_json::from_str::<TodoActionPayload>(&req.body) {
            Ok(act) => {
                let mins = act.snooze_mins.unwrap_or(10);
                let ok = ctx.todo_store.snooze_todo(&act.id, mins, &ctx.hub);
                (ctx.on_data_updated)();
                (200, format!(r#"{{"ok":{ok}}}"#))
            }
            Err(e) => (
                400,
                format!(r#"{{"ok":false,"error":"invalid payload: {e}"}}"#),
            ),
        },
        _ => (404, r#"{"ok":false,"error":"not found"}"#.to_string()),
    }
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n").map(|p| p + 4)
}

fn extract_content_length(header_bytes: &[u8]) -> Option<usize> {
    let text = String::from_utf8_lossy(header_bytes);
    for line in text.lines() {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                return v.trim().parse::<usize>().ok();
            }
        }
    }
    None
}

fn write_response(stream: &mut TcpStream, status: u16, body: &str) {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        _ => "Error",
    };
    let resp = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_post_json_and_bearer_auth() {
        let raw = b"POST /api/ai/status?foo=1 HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer secret123\r\nContent-Length: 17\r\n\r\n{\"tool\":\"cursor\"}";
        let req = parse_http_request(raw).expect("parse");
        assert_eq!(req.method, "POST");
        assert_eq!(req.path, "/api/ai/status");
        assert_eq!(req.body, "{\"tool\":\"cursor\"}");
        assert!(check_auth(&req, "secret123"));
        assert!(!check_auth(&req, "wrong"));
        assert!(check_auth(&req, ""));
    }
}
