use crate::config::{AppConfig, PrivacyMode};
use crate::model::{
    DisplayItem, InterruptEvent, ModuleId, ModuleSnapshot, SpanTone, StateHub, TextSpan,
};
use crate::sqlite_ro;
use crate::uia_wechat::{self, WeChatSessionEntry};
use crate::win_util::{epoch_secs, get_tick_ms, is_foreground_process};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone)]
pub struct WeChatNotice {
    pub id: String,
    pub sender: String,
    pub message: String,
    pub received_epoch: u64,
}

pub struct WeChatStore {
    cfg: Arc<RwLock<AppConfig>>,
    notices: RwLock<Vec<WeChatNotice>>,
}

impl WeChatStore {
    pub fn new(cfg: Arc<RwLock<AppConfig>>) -> Self {
        Self {
            cfg,
            notices: RwLock::new(Vec::new()),
        }
    }

    pub fn push_external(&self, sender: String, message: String, hub: &StateHub) {
        let notice = WeChatNotice {
            id: format!("ext-{}", get_tick_ms()),
            sender: sender.trim().to_string(),
            message: message.trim().to_string(),
            received_epoch: epoch_secs(),
        };
        self.record_and_notify(notice, hub);
    }

    pub fn record_and_notify(&self, notice: WeChatNotice, hub: &StateHub) {
        {
            let Ok(mut guard) = self.notices.write() else {
                return;
            };
            if guard.iter().any(|n| n.id == notice.id) {
                return;
            }
            guard.insert(0, notice.clone());
            if guard.len() > 20 {
                guard.truncate(20);
            }
        }
        self.refresh_snapshot(hub);

        let (privacy, max_chars, intr_secs) = self
            .cfg
            .read()
            .map(|c| {
                (
                    c.modules.wechat.privacy_mode,
                    c.modules.wechat.max_preview_chars,
                    c.modules.wechat.playback.notify_secs,
                )
            })
            .unwrap_or((PrivacyMode::Full, 36, 10));

        let unread = self.unread_count();
        let item = format_notice_item(&notice, privacy, max_chars, unread);
        hub.push_interrupt(InterruptEvent {
            module: ModuleId::WeChat,
            badge: "微信新消息".to_string(),
            badge_color: ModuleId::WeChat.default_badge_color(),
            item,
            items: Vec::new(),
            duration_secs: intr_secs,
            priority_override: 0,
            play_sound: false,
        });
    }

    pub fn mark_all_read(&self, hub: &StateHub) {
        if let Ok(mut guard) = self.notices.write() {
            guard.clear();
        }
        self.refresh_snapshot(hub);
    }

    pub fn unread_count(&self) -> u32 {
        self.notices.read().map(|g| g.len() as u32).unwrap_or(0)
    }

    pub fn prune_expired(&self, hub: &StateHub) {
        let expire_mins = self
            .cfg
            .read()
            .map(|c| c.modules.wechat.auto_expire_mins as u64)
            .unwrap_or(30);
        let cutoff = epoch_secs().saturating_sub(expire_mins * 60);
        let changed = if let Ok(mut guard) = self.notices.write() {
            let before = guard.len();
            guard.retain(|n| n.received_epoch >= cutoff);
            guard.len() != before
        } else {
            false
        };
        if changed {
            self.refresh_snapshot(hub);
        }
    }

    pub fn refresh_snapshot(&self, hub: &StateHub) {
        let (privacy, max_chars) = self
            .cfg
            .read()
            .map(|c| (c.modules.wechat.privacy_mode, c.modules.wechat.max_preview_chars))
            .unwrap_or((PrivacyMode::Full, 36));

        let list = self.notices.read().map(|g| g.clone()).unwrap_or_default();
        if list.is_empty() {
            hub.update_snapshot(ModuleSnapshot::empty(ModuleId::WeChat));
            return;
        }
        let unread = list.len() as u32;
        let items = match privacy {
            PrivacyMode::CountOnly => vec![format_notice_item(&list[0], privacy, max_chars, unread)],
            _ => list
                .iter()
                .take(8)
                .map(|n| format_notice_item(n, privacy, max_chars, unread))
                .collect(),
        };
        let snap = ModuleSnapshot {
            module: ModuleId::WeChat,
            badge: if unread > 1 {
                format!("微信({unread})")
            } else {
                "微信".to_string()
            },
            badge_color: ModuleId::WeChat.default_badge_color(),
            items,
            has_active_work: false,
            unread_count: unread,
            updated_at_ms: get_tick_ms(),
        };
        hub.update_snapshot(snap);
    }
}

pub fn spawn_wechat_collector(
    cfg: Arc<RwLock<AppConfig>>,
    hub: Arc<StateHub>,
    store: Arc<WeChatStore>,
    stop: Arc<AtomicBool>,
    on_updated: Arc<dyn Fn() + Send + Sync>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let wpn_db = resolve_wpn_db_path();
        let mut last_seen_wpn_id: i64 = wpn_db
            .as_deref()
            .and_then(query_max_wechat_notif_id)
            .unwrap_or(0);
        let mut last_wpn_mtime: Option<SystemTime> = None;

        // Channel 1 & 2 baselines for WeChat 4.x (`Weixin.exe`) & 3.x (`WeChat.exe`)
        let xwechat_dirs = discover_xwechat_db_dirs();
        let mut last_wal_sig = compute_xwechat_wal_sig(&xwechat_dirs);
        let mut known_sessions: HashMap<String, WeChatSessionEntry> = HashMap::new();
        let mut uia_seeded = false;
        if let Some(entries) = uia_wechat::poll_wechat_sessions() {
            for e in entries {
                known_sessions.insert(e.sender.clone(), e);
            }
            uia_seeded = true;
        }
        let mut last_uia_poll = Instant::now();
        let mut last_fallback_alert: Option<Instant> = None;

        while !stop.load(Ordering::Relaxed) {
            let enabled = cfg
                .read()
                .map(|c| c.modules.wechat.playback.enabled)
                .unwrap_or(true);

            if !enabled {
                sleep_ms(&stop, 1500);
                continue;
            }

            store.prune_expired(&hub);

            let mut got_any = false;
            let wx_foreground =
                is_foreground_process("Weixin") || is_foreground_process("WeChat");

            // 1. Check WeChat 4.x local DB WAL change (instant zero-CPU trigger)
            let cur_wal_sig = compute_xwechat_wal_sig(&xwechat_dirs);
            let wal_changed = cur_wal_sig != 0 && cur_wal_sig != last_wal_sig;
            if wal_changed {
                last_wal_sig = cur_wal_sig;
            }

            // 2. Poll WeChat 4.x/3.x UIA session_list immediately on WAL change, or gently every 2.5s
            if wal_changed || last_uia_poll.elapsed() >= Duration::from_millis(2500) {
                last_uia_poll = Instant::now();
                if let Some(entries) = uia_wechat::poll_wechat_sessions() {
                    if !uia_seeded {
                        for e in entries {
                            known_sessions.insert(e.sender.clone(), e);
                        }
                        uia_seeded = true;
                    } else {
                        for e in entries {
                            let prev = known_sessions.get(&e.sender);
                            let is_new_msg = match prev {
                                None => !e.muted && e.unread_count > 0,
                                Some(old) => {
                                    if e.muted {
                                        false
                                    } else if e.unread_count > old.unread_count {
                                        true
                                    } else {
                                        !wx_foreground
                                            && e.raw_sig != old.raw_sig
                                            && !e.preview.is_empty()
                                            && e.preview != old.preview
                                    }
                                }
                            };
                            if is_new_msg {
                                let msg = if e.preview.is_empty() {
                                    format!("{} 条未读消息", e.unread_count.max(1))
                                } else {
                                    e.preview.clone()
                                };
                                store.record_and_notify(
                                    WeChatNotice {
                                        id: format!("uia-{}-{}", e.sender, get_tick_ms()),
                                        sender: e.sender.clone(),
                                        message: msg,
                                        received_epoch: epoch_secs(),
                                    },
                                    &hub,
                                );
                                got_any = true;
                            }
                            known_sessions.insert(e.sender.clone(), e);
                        }
                    }
                } else if wal_changed && !wx_foreground {
                    // Fallback when WeChat is minimized to tray and Qt5 doesn't expose UIA rows:
                    // notify cleanly with a 4s debounce so no message is ever missed!
                    let cooled = last_fallback_alert
                        .is_none_or(|t| t.elapsed() >= Duration::from_secs(4));
                    if cooled {
                        last_fallback_alert = Some(Instant::now());
                        store.record_and_notify(
                            WeChatNotice {
                                id: format!("wal-{}", get_tick_ms()),
                                sender: "微信".to_string(),
                                message: "收到新消息（点击查看）".to_string(),
                                received_epoch: epoch_secs(),
                            },
                            &hub,
                        );
                        got_any = true;
                    }
                }
            }

            // 3. Also monitor Windows Toast Notification DB (`wpndatabase.db`) for Phone Link / WXWork / UWP
            if let Some(ref db_path) = wpn_db {
                let cur_mtime = latest_db_mtime(db_path);
                if cur_mtime.is_some() && cur_mtime != last_wpn_mtime {
                    last_wpn_mtime = cur_mtime;
                    if let Some(new_items) =
                        query_new_wechat_notifications(db_path, last_seen_wpn_id)
                    {
                        for (id, payload_xml) in new_items {
                            if id > last_seen_wpn_id {
                                last_seen_wpn_id = id;
                            }
                            let (sender, msg) = parse_toast_xml(&payload_xml);
                            if !sender.is_empty() || !msg.is_empty() {
                                store.record_and_notify(
                                    WeChatNotice {
                                        id: format!("wpn-{id}"),
                                        sender: if sender.is_empty() {
                                            "微信".to_string()
                                        } else {
                                            sender
                                        },
                                        message: msg,
                                        received_epoch: epoch_secs(),
                                    },
                                    &hub,
                                );
                                got_any = true;
                            }
                        }
                    }
                }
            }

            if got_any {
                on_updated();
            }

            sleep_ms(&stop, 1200);
        }
    })
}

fn discover_xwechat_db_dirs() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Ok(home) = std::env::var("USERPROFILE") {
        roots.push(PathBuf::from(&home).join("Documents").join("xwechat_files"));
        roots.push(PathBuf::from(&home).join("Documents").join("WeChat Files"));
    }
    let mut out = Vec::new();
    for root in roots {
        if let Ok(rd) = fs::read_dir(&root) {
            for ent in rd.flatten() {
                let p = ent.path();
                let db4 = p.join("db_storage");
                if db4.is_dir() {
                    out.push(db4);
                }
                let db3 = p.join("Msg");
                if db3.is_dir() {
                    out.push(db3);
                }
            }
        }
    }
    out
}

fn compute_xwechat_wal_sig(db_dirs: &[PathBuf]) -> u64 {
    let mut sig = 0u64;
    for dir in db_dirs {
        // WeChat 4.x: db_storage/session/session.db-wal & db_storage/message/message_*.db-wal
        for sub in ["session", "message"] {
            let sub_dir = dir.join(sub);
            if let Ok(rd) = fs::read_dir(&sub_dir) {
                for ent in rd.flatten() {
                    let name = ent.file_name().to_string_lossy().to_ascii_lowercase();
                    if name.ends_with(".db-wal")
                        && (name.starts_with("session") || name.starts_with("message_"))
                        && !name.contains("fts")
                        && !name.contains("resource")
                    {
                        if let Ok(m) = ent.metadata() {
                            let ms = m
                                .modified()
                                .ok()
                                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                                .map(|d| d.as_millis() as u64)
                                .unwrap_or(0);
                            sig = sig.wrapping_add(ms.wrapping_mul(31).wrapping_add(m.len()));
                        }
                    }
                }
            }
        }
    }
    sig
}

fn sleep_ms(stop: &AtomicBool, ms: u64) {
    let mut left = ms;
    while left > 0 && !stop.load(Ordering::Relaxed) {
        let step = left.min(250);
        std::thread::sleep(Duration::from_millis(step));
        left -= step;
    }
}

fn resolve_wpn_db_path() -> Option<PathBuf> {
    let local = std::env::var("LOCALAPPDATA").ok()?;
    Some(
        PathBuf::from(local)
            .join("Microsoft")
            .join("Windows")
            .join("Notifications")
            .join("wpndatabase.db"),
    )
}

fn latest_db_mtime(db: &Path) -> Option<SystemTime> {
    let mut best = fs::metadata(db).ok().and_then(|m| m.modified().ok());
    let mut wal_s = db.as_os_str().to_os_string();
    wal_s.push("-wal");
    if let Ok(m) = fs::metadata(PathBuf::from(wal_s)) {
        if let Ok(mt) = m.modified() {
            best = Some(match best {
                Some(b) if b > mt => b,
                _ => mt,
            });
        }
    }
    best
}

fn query_max_wechat_notif_id(db: &Path) -> Option<i64> {
    let sql = "SELECT COALESCE(MAX(Id), 0) FROM Notification";
    let rows = sqlite_ro::query_snapshot_rows(db, "wpn_max", sql).ok()?;
    rows.first()?
        .first()?
        .as_deref()?
        .parse::<i64>()
        .ok()
}

fn query_new_wechat_notifications(db: &Path, after_id: i64) -> Option<Vec<(i64, String)>> {
    let sql = format!(
        "SELECT DISTINCT n.Id, n.Payload FROM Notification n \
         JOIN NotificationHandler h ON n.HandlerId = h.RecordId \
         LEFT JOIN HandlerAssets a ON a.HandlerId = h.RecordId AND a.AssetKey = 'DisplayName' \
         WHERE n.Id > {after_id} AND (\
             LOWER(h.PrimaryId) LIKE '%wechat%' OR \
             LOWER(h.PrimaryId) LIKE '%weixin%' OR \
             LOWER(h.PrimaryId) LIKE '%wxwork%' OR \
             LOWER(h.PrimaryId) LIKE '%tencent.mm%' OR \
             a.AssetValue LIKE '%微信%'\
         ) ORDER BY n.Id ASC LIMIT 10"
    );
    let rows = sqlite_ro::query_snapshot_rows(db, "wpn_wx", &sql).ok()?;
    let mut out = Vec::new();
    for r in rows {
        if r.len() >= 2 {
            let id = r[0].as_deref().and_then(|s| s.parse::<i64>().ok());
            let payload = r[1].clone().unwrap_or_default();
            if let Some(id) = id {
                out.push((id, payload));
            }
        }
    }
    Some(out)
}

/// Extracts `(sender, message)` from a Windows Toast XML payload without external XML crates.
pub fn parse_toast_xml(xml: &str) -> (String, String) {
    let mut texts = Vec::new();
    let mut rest = xml;
    while let Some(start_tag) = rest.find("<text") {
        let after_open = &rest[start_tag + 5..];
        let Some(gt) = after_open.find('>') else {
            break;
        };
        let content_start = &after_open[gt + 1..];
        let Some(close_tag) = content_start.find("</text>") else {
            break;
        };
        let raw_text = &content_start[..close_tag];
        let clean = unescape_xml(raw_text).trim().replace('\n', " ");
        if !clean.is_empty() {
            texts.push(clean);
        }
        rest = &content_start[close_tag + 7..];
    }

    match texts.len() {
        0 => (String::new(), String::new()),
        1 => ("微信".to_string(), texts[0].clone()),
        _ => (texts[0].clone(), texts[1..].join(" ")),
    }
}

fn unescape_xml(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

pub fn format_notice_item(
    n: &WeChatNotice,
    privacy: PrivacyMode,
    max_chars: usize,
    unread_count: u32,
) -> DisplayItem {
    let spans = match privacy {
        PrivacyMode::CountOnly => vec![TextSpan::bold(
            format!("收到 {unread_count} 条新消息"),
            SpanTone::Primary,
        )],
        PrivacyMode::SenderOnly => vec![
            TextSpan::bold(&n.sender, SpanTone::Custom(0xFF07_C160)),
            TextSpan::primary(" 发来新消息"),
        ],
        PrivacyMode::Full => {
            let preview = truncate_chars(&n.message, max_chars);
            if preview.is_empty() {
                vec![TextSpan::primary(&n.sender)]
            } else {
                vec![
                    TextSpan::bold(format!("{}: ", n.sender), SpanTone::Custom(0xFF07_C160)),
                    TextSpan::primary(preview),
                ]
            }
        }
    };
    DisplayItem {
        id: n.id.clone(),
        spans,
        click_process: Some("Weixin".to_string()),
        alert: true,
    }
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_toast_xml_and_applies_privacy_modes() {
        let xml = r#"<toast><visual><binding template="ToastGeneric"><text id="1">产品群</text><text id="2">今晚 8 点 &amp; 评审会</text></binding></visual></toast>"#;
        let (sender, msg) = parse_toast_xml(xml);
        assert_eq!(sender, "产品群");
        assert_eq!(msg, "今晚 8 点 & 评审会");

        let n = WeChatNotice {
            id: "1".into(),
            sender,
            message: msg,
            received_epoch: 100,
        };
        assert_eq!(
            format_notice_item(&n, PrivacyMode::Full, 36, 2).plain_text(),
            "产品群: 今晚 8 点 & 评审会"
        );
        assert_eq!(
            format_notice_item(&n, PrivacyMode::SenderOnly, 36, 2).plain_text(),
            "产品群 发来新消息"
        );
        assert_eq!(
            format_notice_item(&n, PrivacyMode::CountOnly, 36, 2).plain_text(),
            "收到 2 条新消息"
        );
    }
}
