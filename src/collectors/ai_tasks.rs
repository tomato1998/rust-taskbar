use crate::collectors::wechat::parse_toast_xml;
use crate::config::AppConfig;
use crate::model::{
    DisplayItem, InterruptEvent, ModuleId, ModuleSnapshot, SpanTone, StateHub, TextSpan,
};
use crate::sqlite_ro;
use crate::win_util::{enumerate_titled_windows, epoch_secs, get_tick_ms, TopLevelWindowInfo};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Deserialize)]
pub struct AiHookPayload {
    pub tool: String,
    #[serde(default = "default_session")]
    pub session_id: String,
    #[serde(default)]
    pub task: String,
    #[serde(default)]
    pub step: String,
    /// Optional live thinking / reasoning summary.
    #[serde(default)]
    pub thinking: String,
    /// Optional quota / usage summary (e.g., "额度 82%", "45k tok").
    #[serde(default)]
    pub quota: String,
    /// "running" | "thinking" | "done" | "error" | "idle"
    #[serde(default = "default_status")]
    pub status: String,
    #[serde(default)]
    pub progress: Option<u8>,
    #[serde(default = "default_ttl")]
    pub ttl_secs: u64,
}

fn default_session() -> String {
    "default".to_string()
}

fn default_status() -> String {
    "running".to_string()
}

fn default_ttl() -> u64 {
    60
}

#[derive(Debug, Clone)]
pub struct AiTaskEntry {
    pub key: String,
    pub tool_label: String,
    pub tool_color: u32,
    pub process_name: String,
    pub task: String,
    pub step: String,
    pub thinking: String,
    pub quota: String,
    pub status: AiRunState,
    pub progress: Option<u8>,
    pub expires_at_epoch: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiRunState {
    WaitingApproval,
    Thinking,
    Running,
    Done,
    Error,
    Idle,
}

impl AiRunState {
    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "waiting" | "approval" | "pending" | "input" | "awaiting_input"
            | "waiting_approval" => Self::WaitingApproval,
            "thinking" | "reasoning" | "planning" => Self::Thinking,
            "running" | "active" | "working" | "executing" | "queued" | "in_progress" => {
                Self::Running
            }
            "done" | "completed" | "finished" | "success" | "succeeded" => Self::Done,
            "error" | "failed" | "fail" => Self::Error,
            _ => Self::Idle,
        }
    }

    pub fn zh_label(self) -> &'static str {
        match self {
            Self::WaitingApproval => "待确认",
            Self::Thinking => "思考中",
            Self::Running => "执行中",
            Self::Done => "已完成",
            Self::Error => "失败",
            Self::Idle => "空闲",
        }
    }

    pub fn is_busy(self) -> bool {
        matches!(self, Self::WaitingApproval | Self::Thinking | Self::Running)
    }
}

pub struct AiHookStore {
    cfg: Arc<RwLock<AppConfig>>,
    entries: RwLock<HashMap<String, AiTaskEntry>>,
}

impl AiHookStore {
    pub fn new(cfg: Arc<RwLock<AppConfig>>) -> Self {
        Self {
            cfg,
            entries: RwLock::new(HashMap::new()),
        }
    }

    pub fn upsert(&self, payload: AiHookPayload, hub: &StateHub) {
        let now = epoch_secs();
        let (label, color, proc_name) = normalize_tool_meta(&payload.tool);
        let status = AiRunState::from_str(&payload.status);
        let key = format!("{}::{}", label, payload.session_id);
        let ttl = payload.ttl_secs.clamp(5, 3600);

        let entry = AiTaskEntry {
            key: key.clone(),
            tool_label: label.clone(),
            tool_color: color,
            process_name: proc_name.clone(),
            task: payload.task.trim().to_string(),
            step: payload.step.trim().to_string(),
            thinking: payload.thinking.trim().to_string(),
            quota: payload.quota.trim().to_string(),
            status,
            progress: payload.progress.map(|p| p.min(100)),
            expires_at_epoch: now + ttl,
        };

        let should_interrupt = {
            let mut guard = self.entries.write().unwrap();
            let prev_state = guard.get(&key).map(|e| e.status);
            guard.insert(key, entry.clone());
            status != AiRunState::Idle && prev_state != Some(status)
        };

        if should_interrupt {
            let (intr_secs, show_t, show_q) = self
                .cfg
                .read()
                .map(|c| {
                    (
                        c.modules.ai_tasks.playback.notify_secs,
                        c.modules.ai_tasks.show_thinking,
                        c.modules.ai_tasks.show_quota,
                    )
                })
                .unwrap_or((15, false, false));
            hub.push_interrupt(InterruptEvent {
                module: ModuleId::AiTasks,
                badge: if status == AiRunState::WaitingApproval {
                    "AI 待确认".to_string()
                } else {
                    "AI".to_string()
                },
                badge_color: if status == AiRunState::Error {
                    0xFFEF_4444
                } else if status == AiRunState::Done {
                    0xFF10_B981
                } else if status == AiRunState::WaitingApproval {
                    0xFFF5_9E0B
                } else {
                    ModuleId::AiTasks.default_badge_color()
                },
                item: format_ai_item(&entry, show_t, show_q),
                items: Vec::new(),
                duration_secs: intr_secs,
                priority_override: 0,
                play_sound: false,
            });
        }
    }

    pub fn active_entries(&self) -> Vec<AiTaskEntry> {
        let now = epoch_secs();
        let Ok(mut guard) = self.entries.write() else {
            return Vec::new();
        };
        guard.retain(|_, e| e.expires_at_epoch >= now);
        guard.values().cloned().collect()
    }
}

pub fn normalize_tool_meta(tool: &str) -> (String, u32, String) {
    let t = tool.trim().to_ascii_lowercase();
    if t.contains("antigravity") || t == "agy" {
        ("Antigravity".to_string(), 0xFF38_BDF8, "Antigravity".to_string())
    } else if t.contains("cursor") {
        ("Cursor".to_string(), 0xFFA7_8BFA, "Cursor".to_string())
    } else if t.contains("qoder") {
        ("Qoder".to_string(), 0xFF10_B981, "Qoder CN IDE".to_string())
    } else if t.contains("deepseek") || t.contains("harness") || t == "dsh" {
        (
            "DeepSeek".to_string(),
            0xFF60_A5FA,
            "DeepSeek Harness".to_string(),
        )
    } else if t.contains("t3code") || t.contains("t3 code") || t.contains("t3-code") || t == "t3" {
        ("T3 Code".to_string(), 0xFF8B_5CF6, "T3 Code".to_string())
    } else if t.contains("claude") {
        ("Claude".to_string(), 0xFFF5_9E0B, "claude".to_string())
    } else if t.contains("codex") {
        ("Codex".to_string(), 0xFF34_D399, "codex".to_string())
    } else {
        (
            if tool.trim().is_empty() {
                "AI".to_string()
            } else {
                tool.trim().to_string()
            },
            0xFF38_BDF8,
            tool.trim().to_string(),
        )
    }
}

/// Tracks per-tool file-change baselines so merely having an IDE open idle never triggers
/// a false-positive "AI running" banner. Only genuine file writes AFTER startup activate a tool.
#[derive(Default)]
struct ActivityTracker {
    entries: HashMap<&'static str, (u64, Option<Instant>)>,
}

impl ActivityTracker {
    fn observe(&mut self, tool_key: &'static str, sig: u64, active_window_secs: u64) -> bool {
        if sig == 0 {
            return false;
        }
        let now = Instant::now();
        match self.entries.get_mut(tool_key) {
            None => {
                // Seed initial baseline on startup without falsely reporting active work
                self.entries.insert(tool_key, (sig, None));
                false
            }
            Some((prev_sig, last_change)) => {
                if *prev_sig != sig {
                    *prev_sig = sig;
                    *last_change = Some(now);
                    true
                } else {
                    last_change.is_some_and(|t| t.elapsed() <= Duration::from_secs(active_window_secs))
                }
            }
        }
    }
}

pub fn spawn_ai_collector(
    cfg: Arc<RwLock<AppConfig>>,
    hub: Arc<StateHub>,
    hooks: Arc<AiHookStore>,
    stop: Arc<AtomicBool>,
    on_updated: Arc<dyn Fn() + Send + Sync>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut last_sig = String::new();
        let mut tracker = ActivityTracker::default();
        let mut t3_monitor = T3CodeMonitor::new();
        let mut dsh_monitor = DeepSeekHarnessMonitor::new();
        while !stop.load(Ordering::Relaxed) {
            let ai_cfg = cfg
                .read()
                .ok()
                .map(|c| c.modules.ai_tasks.clone())
                .unwrap_or_default();

            if !ai_cfg.playback.enabled {
                sleep_ms(&stop, 1200);
                continue;
            }

            let windows = enumerate_titled_windows();
            let mut merged: Vec<AiTaskEntry> = hooks.active_entries();
            let hooked_tools: Vec<String> = merged.iter().map(|e| e.tool_label.clone()).collect();
            let win_secs = ai_cfg.active_window_secs.clamp(5, 180);
            let mut pushed_direct_event = false;

            if ai_cfg.watch_antigravity && !hooked_tools.iter().any(|t| t == "Antigravity") {
                if let Some(e) = detect_antigravity(&windows, &mut tracker, win_secs, ai_cfg.show_idle_tools) {
                    merged.push(e);
                }
            }
            if ai_cfg.watch_deepseek_harness && !hooked_tools.iter().any(|t| t == "DeepSeek") {
                let (dsh_entry, dsh_events) = dsh_monitor.poll(
                    &windows,
                    win_secs,
                    ai_cfg.show_idle_tools,
                    ai_cfg.playback.notify_secs,
                    ai_cfg.show_thinking,
                    ai_cfg.show_quota,
                );
                for ev in dsh_events {
                    hub.push_interrupt(ev);
                    pushed_direct_event = true;
                }
                if let Some(e) = dsh_entry {
                    merged.push(e);
                }
            }
            if ai_cfg.watch_qoder && !hooked_tools.iter().any(|t| t == "Qoder") {
                if let Some(e) = detect_qoder(&windows, &mut tracker, win_secs, ai_cfg.show_idle_tools) {
                    merged.push(e);
                }
            }
            if ai_cfg.watch_cursor && !hooked_tools.iter().any(|t| t == "Cursor") {
                if let Some(e) = detect_cursor(&windows, &mut tracker, win_secs, ai_cfg.show_idle_tools) {
                    merged.push(e);
                }
            }
            if ai_cfg.watch_t3code && !hooked_tools.iter().any(|t| t == "T3 Code") {
                let (t3_entry, t3_events) = t3_monitor.poll(
                    &windows,
                    win_secs,
                    ai_cfg.show_idle_tools,
                    ai_cfg.playback.notify_secs,
                    ai_cfg.show_thinking,
                    ai_cfg.show_quota,
                );
                for ev in t3_events {
                    hub.push_interrupt(ev);
                    pushed_direct_event = true;
                }
                if let Some(e) = t3_entry {
                    merged.push(e);
                }
            }

            // Active/Thinking/Waiting tasks first; hide idle tools unless explicitly enabled
            if !ai_cfg.show_idle_tools {
                merged.retain(|e| e.status.is_busy() || e.status == AiRunState::Error);
            }
            merged.sort_by_key(|e| match e.status {
                AiRunState::WaitingApproval => 0,
                AiRunState::Thinking => 1,
                AiRunState::Running => 2,
                AiRunState::Error => 3,
                AiRunState::Done => 4,
                AiRunState::Idle => 5,
            });

            let has_running = merged.iter().any(|e| e.status.is_busy());
            let items: Vec<DisplayItem> = merged
                .iter()
                .map(|e| format_ai_item(e, ai_cfg.show_thinking, ai_cfg.show_quota))
                .collect();
            let sig: String = items.iter().map(|i| i.plain_text()).collect::<Vec<_>>().join("||");

            if sig != last_sig {
                last_sig = sig;
                let badge = if has_running {
                    let running_cnt = merged.iter().filter(|e| e.status.is_busy()).count();
                    if running_cnt > 1 {
                        format!("AI ({running_cnt})")
                    } else {
                        "AI".to_string()
                    }
                } else {
                    "AI".to_string()
                };
                let snap = ModuleSnapshot {
                    module: ModuleId::AiTasks,
                    badge: badge.clone(),
                    badge_color: ModuleId::AiTasks.default_badge_color(),
                    items: items.clone(),
                    has_active_work: has_running,
                    unread_count: 0,
                    updated_at_ms: get_tick_ms(),
                };
                hub.update_snapshot(snap);
                // In the two-tier model, AI task execution triggers a notification immediately!
                if has_running {
                    if let Some(first) = items.first().cloned() {
                        hub.push_interrupt(InterruptEvent {
                            module: ModuleId::AiTasks,
                            badge,
                            badge_color: ModuleId::AiTasks.default_badge_color(),
                            item: first,
                            items: if items.len() > 1 { items } else { Vec::new() },
                            duration_secs: ai_cfg.playback.notify_secs,
                            priority_override: 0,
                            play_sound: false,
                        });
                    }
                }
                on_updated();
            } else if pushed_direct_event {
                on_updated();
            }

            sleep_ms(&stop, 2000);
        }
    })
}

fn sleep_ms(stop: &AtomicBool, ms: u64) {
    let mut left = ms;
    while left > 0 && !stop.load(Ordering::Relaxed) {
        let step = left.min(250);
        std::thread::sleep(Duration::from_millis(step));
        left -= step;
    }
}

fn format_ai_item(entry: &AiTaskEntry, show_thinking: bool, show_quota: bool) -> DisplayItem {
    let mut spans = Vec::new();
    spans.push(TextSpan::bold(
        entry.tool_label.clone(),
        SpanTone::Custom(entry.tool_color),
    ));

    let status_tone = match entry.status {
        AiRunState::WaitingApproval => SpanTone::Warning,
        AiRunState::Thinking => SpanTone::Warning,
        AiRunState::Running => SpanTone::Accent,
        AiRunState::Done => SpanTone::Custom(0xFF10_B981),
        AiRunState::Error => SpanTone::Custom(0xFFEF_4444),
        AiRunState::Idle => SpanTone::Secondary,
    };

    spans.push(TextSpan::secondary(" · "));
    if let Some(pct) = entry.progress {
        spans.push(TextSpan::bold(
            format!("{} {pct}%", entry.status.zh_label()),
            status_tone,
        ));
    } else {
        spans.push(TextSpan::bold(entry.status.zh_label(), status_tone));
    }

    // Keep running AI bar concise; always include short summary for terminal/approval notifications
    // (Done / Error / WaitingApproval) or when `show_thinking` is explicitly enabled.
    let show_detail = show_thinking
        || matches!(
            entry.status,
            AiRunState::WaitingApproval | AiRunState::Done | AiRunState::Error
        );
    if show_detail {
        let raw_detail = if !entry.thinking.is_empty() {
            entry.thinking.as_str()
        } else if !entry.step.is_empty() {
            entry.step.as_str()
        } else {
            entry.task.as_str()
        };
        if !raw_detail.trim().is_empty() {
            spans.push(TextSpan::secondary(" · "));
            spans.push(TextSpan::primary(truncate_chars(raw_detail.trim(), 16)));
        }
    }
    if show_quota && !entry.quota.is_empty() {
        spans.push(TextSpan::secondary(" · "));
        spans.push(TextSpan::bold(
            truncate_chars(&entry.quota, 12),
            SpanTone::Accent,
        ));
    }

    DisplayItem {
        id: entry.key.clone(),
        spans,
        click_process: Some(entry.process_name.clone()),
        alert: entry.status == AiRunState::Error,
    }
}

fn detect_antigravity(
    windows: &[TopLevelWindowInfo],
    tracker: &mut ActivityTracker,
    active_window_secs: u64,
    show_idle: bool,
) -> Option<AiTaskEntry> {
    let win_title = find_window_title(windows, "antigravity");
    let home = std::env::var("USERPROFILE").ok()?;
    let agy_dir = PathBuf::from(home).join(".gemini").join("antigravity");

    let presence_dir = agy_dir.join("presence");
    let mut latest_conv: Option<(String, u64)> = None;
    if let Ok(rd) = fs::read_dir(&presence_dir) {
        for ent in rd.flatten() {
            let p = ent.path();
            if p.extension().and_then(|s| s.to_str()) == Some("lock") {
                if let Some(age) = file_age_secs(&p) {
                    if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                        if latest_conv.as_ref().is_none_or(|(_, a)| age < *a) {
                            latest_conv = Some((stem.to_string(), age));
                        }
                    }
                }
            }
        }
    }

    let mut conv_title = win_title.clone().unwrap_or_default();
    let mut step = String::new();
    let mut thinking = String::new();
    let mut transcript_sig = 0u64;

    if let Some((ref conv_id, _)) = latest_conv {
        let transcript = agy_dir
            .join("brain")
            .join(conv_id)
            .join(".system_generated")
            .join("logs")
            .join("transcript.jsonl");
        transcript_sig = file_change_signature(&transcript);
        if transcript_sig != 0 {
            if let Some((is_thought, text)) = parse_antigravity_transcript_tail(&transcript) {
                if is_thought {
                    thinking = text;
                } else {
                    step = text;
                }
            }
        }
        if conv_title.is_empty() {
            let db = agy_dir.join("conversation_summaries.db");
            if let Some(t) = lookup_antigravity_title(&db, conv_id) {
                conv_title = t;
            }
        }
    }

    let is_running = tracker.observe("antigravity", transcript_sig, active_window_secs);
    if !is_running && (!show_idle || win_title.is_none()) {
        return None;
    }

    let quota = read_antigravity_model_tag(&agy_dir).unwrap_or_default();

    Some(AiTaskEntry {
        key: "auto::Antigravity".to_string(),
        tool_label: "Antigravity".to_string(),
        tool_color: 0xFF02_84C7,
        process_name: "Antigravity".to_string(),
        task: if conv_title.is_empty() {
            "Agent 会话".to_string()
        } else {
            truncate_chars(&conv_title, 26)
        },
        step,
        thinking: thinking.clone(),
        quota,
        status: if is_running {
            if !thinking.is_empty() {
                AiRunState::Thinking
            } else {
                AiRunState::Running
            }
        } else {
            AiRunState::Idle
        },
        progress: None,
        expires_at_epoch: epoch_secs() + 10,
    })
}

fn read_antigravity_model_tag(agy_dir: &Path) -> Option<String> {
    let raw = fs::read_to_string(agy_dir.join("antigravity_state.pbtxt")).ok()?;
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("last_selected_agent_model:") {
            let val = rest.trim().trim_matches('"');
            if !val.is_empty() {
                let short = val.strip_prefix("MODEL_PLACEHOLDER_").unwrap_or(val);
                return Some(format!("模型:{short}"));
            }
        }
    }
    None
}

fn parse_antigravity_transcript_tail(path: &Path) -> Option<(bool, String)> {
    let tail = read_file_tail(path, 16384)?;
    for line in tail.lines().rev() {
        if let Some(found) = extract_focus_from_transcript_line(line) {
            return Some(found);
        }
    }
    None
}

fn extract_focus_from_transcript_line(line: &str) -> Option<(bool, String)> {
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(line) {
        if let Some(s) = find_json_string_key(&val, "thought")
            .or_else(|| find_json_string_key(&val, "thinking"))
        {
            let clean = s.trim();
            if !clean.is_empty() && clean != "\\" {
                return Some((true, truncate_chars(clean, 30)));
            }
        }
        if let Some(s) = find_json_string_key(&val, "focus")
            .or_else(|| find_json_string_key(&val, "toolSummary"))
        {
            let clean = s.trim();
            if !clean.is_empty() && clean != "\\" {
                return Some((false, truncate_chars(clean, 30)));
            }
        }
    }
    None
}

fn find_json_string_key<'a>(val: &'a serde_json::Value, key: &str) -> Option<&'a str> {
    match val {
        serde_json::Value::Object(map) => {
            if let Some(s) = map.get(key).and_then(|v| v.as_str()) {
                if !s.trim().is_empty() {
                    return Some(s);
                }
            }
            for v in map.values() {
                if let Some(found) = find_json_string_key(v, key) {
                    return Some(found);
                }
            }
            None
        }
        serde_json::Value::Array(arr) => {
            for v in arr.iter().rev() {
                if let Some(found) = find_json_string_key(v, key) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

fn lookup_antigravity_title(db: &Path, conv_id: &str) -> Option<String> {
    if !conv_id.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        return None;
    }
    let sql = format!(
        "SELECT title FROM conversation_summaries WHERE id = '{conv_id}' LIMIT 1"
    );
    let rows = sqlite_ro::query_snapshot_rows(db, "agy_sum", &sql).ok()?;
    rows.first()
        .and_then(|r| r.first())
        .and_then(|c| c.clone())
        .filter(|s| !s.trim().is_empty())
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DshSessionState {
    session_id: String,
    title: String,
    model: String,
    turn_open: bool,
    last_turn: u64,
    pending_questions: usize,
}

#[derive(Debug, Clone)]
struct DshDiff {
    active_entry: Option<AiTaskEntry>,
    notifications: Vec<AiTaskEntry>,
}

/// Pure-logic state diff tracker for DeepSeek Harness `~/.dsh` sessions.
/// Seeds on startup without false alerts, then detects running / waiting-approval / completed turns.
#[derive(Default)]
struct DeepSeekTracker {
    seeded: bool,
    known: HashMap<String, (bool, u64, usize)>,
}

impl DeepSeekTracker {
    fn ingest(
        &mut self,
        sessions: &[DshSessionState],
        stream_active: bool,
        fallback_title: &str,
    ) -> DshDiff {
        if !self.seeded {
            self.seeded = true;
            for s in sessions {
                self.known.insert(
                    s.session_id.clone(),
                    (s.turn_open, s.last_turn, s.pending_questions),
                );
            }
            return DshDiff {
                active_entry: None,
                notifications: Vec::new(),
            };
        }

        let mut notifications = Vec::new();
        let mut active_entry = None;

        for s in sessions {
            let prev = self.known.get(&s.session_id).copied();
            match prev {
                None => {
                    if s.pending_questions > 0 {
                        notifications.push(make_dsh_entry(
                            &format!("dsh::ask::{}", s.session_id),
                            AiRunState::WaitingApproval,
                            &s.title,
                            &s.model,
                        ));
                    } else if s.turn_open {
                        notifications.push(make_dsh_entry(
                            &format!("dsh::run::{}", s.session_id),
                            AiRunState::Running,
                            &s.title,
                            &s.model,
                        ));
                    } else if s.last_turn > 0 {
                        notifications.push(make_dsh_entry(
                            &format!("dsh::done::{}::{}", s.session_id, s.last_turn),
                            AiRunState::Done,
                            &s.title,
                            &s.model,
                        ));
                    }
                }
                Some((old_open, old_turn, old_q)) => {
                    if s.pending_questions > old_q {
                        notifications.push(make_dsh_entry(
                            &format!("dsh::ask::{}", s.session_id),
                            AiRunState::WaitingApproval,
                            &s.title,
                            &s.model,
                        ));
                    } else if !old_open && s.turn_open {
                        notifications.push(make_dsh_entry(
                            &format!("dsh::run::{}", s.session_id),
                            AiRunState::Running,
                            &s.title,
                            &s.model,
                        ));
                    } else if (old_open && !s.turn_open)
                        || (!s.turn_open && s.last_turn > old_turn)
                    {
                        notifications.push(make_dsh_entry(
                            &format!("dsh::done::{}::{}", s.session_id, s.last_turn),
                            AiRunState::Done,
                            &s.title,
                            &s.model,
                        ));
                    }
                }
            }
            self.known.insert(
                s.session_id.clone(),
                (s.turn_open, s.last_turn, s.pending_questions),
            );

            if s.pending_questions > 0 && active_entry.is_none() {
                active_entry = Some(make_dsh_entry(
                    "auto::DeepSeek",
                    AiRunState::WaitingApproval,
                    &s.title,
                    &s.model,
                ));
            } else if s.turn_open && active_entry.is_none() {
                active_entry = Some(make_dsh_entry(
                    "auto::DeepSeek",
                    AiRunState::Running,
                    &s.title,
                    &s.model,
                ));
            }
        }

        // If the compressed `session.v4.jsonl.zstd` stream is actively being written even before
        // `session_projcache` flushes, report Running immediately!
        if active_entry.is_none() && stream_active {
            let best = sessions.first();
            let title = best
                .map(|s| s.title.as_str())
                .filter(|t| !t.trim().is_empty())
                .unwrap_or(fallback_title);
            let model = best.map(|s| s.model.as_str()).unwrap_or("");
            active_entry = Some(make_dsh_entry(
                "auto::DeepSeek",
                AiRunState::Running,
                title,
                model,
            ));
        }

        DshDiff {
            active_entry,
            notifications,
        }
    }
}

fn make_dsh_entry(key: &str, status: AiRunState, title: &str, model: &str) -> AiTaskEntry {
    let clean_title = title.trim();
    let task = if clean_title.is_empty() {
        "Harness 工作区".to_string()
    } else {
        truncate_chars(clean_title, 26)
    };
    let quota = if model.trim().is_empty() {
        String::new()
    } else {
        truncate_chars(model.trim(), 14)
    };
    AiTaskEntry {
        key: key.to_string(),
        tool_label: "DeepSeek".to_string(),
        tool_color: 0xFF3B_82F6,
        process_name: "DeepSeek Harness".to_string(),
        task,
        step: String::new(),
        thinking: String::new(),
        quota,
        status,
        progress: None,
        expires_at_epoch: epoch_secs() + 15,
    }
}

/// Live DeepSeek Harness monitor watching:
/// 1. `~/.dsh/storages/session_projcache/sessions/session-*.json` (structured turn/approval/question state)
/// 2. `~/.dsh/sessions/*/*/session.v4.jsonl.zstd` (instant streaming activity trigger)
/// 3. Legacy `%APPDATA%\@deepseek-ai\dsh-desktop\plugin-operations\operations.jsonl`
struct DeepSeekHarnessMonitor {
    dsh_home: Option<PathBuf>,
    legacy_ops: Option<PathBuf>,
    last_proj_sig: u64,
    last_stream_sig: u64,
    last_stream_change: Option<Instant>,
    tracker: DeepSeekTracker,
    cached_active: Option<AiTaskEntry>,
}

impl DeepSeekHarnessMonitor {
    fn new() -> Self {
        let dsh_home = std::env::var("USERPROFILE")
            .ok()
            .map(|h| PathBuf::from(h).join(".dsh"));
        let legacy_ops = std::env::var("APPDATA").ok().map(|a| {
            PathBuf::from(a)
                .join("@deepseek-ai")
                .join("dsh-desktop")
                .join("plugin-operations")
                .join("operations.jsonl")
        });

        let mut m = Self {
            dsh_home,
            legacy_ops,
            last_proj_sig: 0,
            last_stream_sig: 0,
            last_stream_change: None,
            tracker: DeepSeekTracker::default(),
            cached_active: None,
        };

        // Seed baselines silently on startup
        let (proj_sig, stream_sig) = m.compute_sigs();
        m.last_proj_sig = proj_sig;
        m.last_stream_sig = stream_sig;
        let sessions = m.read_recent_sessions();
        let _ = m.tracker.ingest(&sessions, false, "");
        m
    }

    fn compute_sigs(&self) -> (u64, u64) {
        let mut proj_sig = 0u64;
        let mut stream_sig = 0u64;
        if let Some(ref home) = self.dsh_home {
            let proj_dir = home.join("storages").join("session_projcache").join("sessions");
            proj_sig = dir_change_signature(&proj_dir);
            stream_sig = dsh_sessions_stream_signature(&home.join("sessions"));
        }
        if let Some(ref ops) = self.legacy_ops {
            stream_sig = stream_sig.wrapping_add(file_change_signature(ops).wrapping_mul(7));
        }
        (proj_sig, stream_sig)
    }

    fn read_recent_sessions(&self) -> Vec<DshSessionState> {
        let Some(ref home) = self.dsh_home else {
            return Vec::new();
        };
        let proj_dir = home.join("storages").join("session_projcache").join("sessions");
        let Ok(rd) = fs::read_dir(&proj_dir) else {
            return Vec::new();
        };
        let mut files: Vec<(SystemTime, PathBuf)> = Vec::new();
        for ent in rd.flatten() {
            let p = ent.path();
            if p.extension().and_then(|e| e.to_str()) == Some("json") {
                if let Ok(mt) = ent.metadata().and_then(|m| m.modified()) {
                    files.push((mt, p));
                }
            }
        }
        // Only inspect the 6 most recently touched sessions to keep CPU near zero
        files.sort_by_key(|a| std::cmp::Reverse(a.0));
        files
            .into_iter()
            .take(6)
            .filter_map(|(_, p)| parse_dsh_projcache_file(&p))
            .collect()
    }

    fn poll(
        &mut self,
        windows: &[TopLevelWindowInfo],
        active_window_secs: u64,
        show_idle: bool,
        notify_secs: u32,
        show_thinking: bool,
        show_quota: bool,
    ) -> (Option<AiTaskEntry>, Vec<InterruptEvent>) {
        let mut events = Vec::new();
        let (proj_sig, stream_sig) = self.compute_sigs();

        let proj_changed = proj_sig != 0 && proj_sig != self.last_proj_sig;
        if proj_changed {
            self.last_proj_sig = proj_sig;
        }
        let stream_changed = stream_sig != 0 && stream_sig != self.last_stream_sig;
        if stream_changed {
            self.last_stream_sig = stream_sig;
            self.last_stream_change = Some(Instant::now());
        }

        let stream_active = self
            .last_stream_change
            .is_some_and(|t| t.elapsed() <= Duration::from_secs(active_window_secs));

        let win_title = find_window_title(windows, "deepseek harness");
        let clean_win_title = win_title
            .as_deref()
            .map(|t| {
                t.replace("— DeepSeek Harness", "")
                    .replace("- DeepSeek Harness", "")
                    .trim()
                    .to_string()
            })
            .unwrap_or_default();

        if proj_changed || stream_changed {
            let sessions = self.read_recent_sessions();
            let diff = self.tracker.ingest(&sessions, stream_active, &clean_win_title);
            self.cached_active = diff.active_entry;
            for notif in diff.notifications {
                events.push(build_agent_interrupt(
                    &notif,
                    notify_secs,
                    show_thinking,
                    show_quota,
                ));
            }
        } else if !stream_active {
            // If neither stream nor projcache updated recently, clear purely stream-inferred running state
            if let Some(ref act) = self.cached_active {
                if act.status == AiRunState::Running {
                    let still_open = self
                        .tracker
                        .known
                        .values()
                        .any(|(open, _, _)| *open);
                    if !still_open {
                        self.cached_active = None;
                    }
                }
            }
        }

        let entry = if let Some(ref active) = self.cached_active {
            Some(active.clone())
        } else if show_idle && win_title.is_some() {
            Some(make_dsh_entry(
                "auto::DeepSeek",
                AiRunState::Idle,
                &clean_win_title,
                "",
            ))
        } else {
            None
        };

        (entry, events)
    }
}

fn dsh_sessions_stream_signature(sessions_root: &Path) -> u64 {
    let Ok(rd) = fs::read_dir(sessions_root) else {
        return 0;
    };
    let mut acc = 0u64;
    for ws in rd.flatten() {
        let ws_path = ws.path();
        if !ws_path.is_dir() {
            continue;
        }
        if let Ok(srd) = fs::read_dir(&ws_path) {
            for sess in srd.flatten() {
                let sp = sess.path();
                if sp.is_dir() {
                    let zstd = sp.join("session.v4.jsonl.zstd");
                    if zstd.exists() {
                        acc = acc.wrapping_add(file_change_signature(&zstd));
                    } else {
                        acc = acc.wrapping_add(dir_change_signature(&sp));
                    }
                } else {
                    acc = acc.wrapping_add(file_change_signature(&sp));
                }
            }
        }
    }
    acc
}

fn parse_dsh_projcache_file(path: &Path) -> Option<DshSessionState> {
    let raw = fs::read_to_string(path).ok()?;
    let sid = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("dsh")
        .to_string();
    parse_dsh_projcache_json(&sid, &raw)
}

fn parse_dsh_projcache_json(session_id: &str, raw: &str) -> Option<DshSessionState> {
    let v: serde_json::Value = serde_json::from_str(raw).ok()?;
    let rows = v.get("record")?.get("rows")?;

    let title = rows
        .get("title")
        .and_then(|t| t.get("val"))
        .and_then(|s| s.as_str())
        .unwrap_or("")
        .trim()
        .to_string();

    let model = rows
        .get("modelSelection")
        .and_then(|m| m.get("val"))
        .and_then(|m| m.get("lastUsed"))
        .and_then(|l| l.get("model"))
        .and_then(|s| s.as_str())
        .unwrap_or("")
        .trim()
        .to_string();

    let tb_val = rows.get("turnBoundary").and_then(|t| t.get("val"));
    let open_turn_seq = tb_val
        .and_then(|v| v.get("openTurnStartSeq"))
        .is_some_and(|v| !v.is_null());
    let last_turn = tb_val
        .and_then(|v| v.get("lastTurn"))
        .and_then(|n| n.as_u64())
        .unwrap_or(0);

    let approval_open = rows
        .get("approvalState")
        .and_then(|a| a.get("val"))
        .and_then(|v| v.get("turnOpen"))
        .and_then(|b| b.as_bool())
        .unwrap_or(false);

    let stats_val = rows.get("sessionStats").and_then(|s| s.get("val"));
    let open_step = stats_val
        .and_then(|v| v.get("openStep"))
        .is_some_and(|v| !v.is_null());
    let has_pending_calls = stats_val
        .and_then(|v| v.get("pendingCalls"))
        .and_then(|v| v.as_object())
        .is_some_and(|m| !m.is_empty());

    let active_questions = rows
        .get("userQuestions")
        .and_then(|q| q.get("val"))
        .and_then(|v| v.get("questions"))
        .and_then(|q| q.get("active"))
        .and_then(|a| a.as_array())
        .map(|a| a.len())
        .unwrap_or(0);

    let pending_cards = rows
        .get("actionCards")
        .and_then(|c| c.get("val"))
        .and_then(|v| v.get("pendingStatus"))
        .and_then(|p| p.as_object())
        .map(|m| m.len())
        .unwrap_or(0);

    Some(DshSessionState {
        session_id: session_id.to_string(),
        title,
        model,
        turn_open: open_turn_seq || approval_open || open_step || has_pending_calls,
        last_turn,
        pending_questions: active_questions + pending_cards,
    })
}

fn build_agent_interrupt(
    entry: &AiTaskEntry,
    notify_secs: u32,
    show_thinking: bool,
    show_quota: bool,
) -> InterruptEvent {
    let (badge, badge_color) = match entry.status {
        AiRunState::WaitingApproval => ("AI 待确认".to_string(), 0xFFF5_9E0B),
        AiRunState::Done => ("AI 完成".to_string(), 0xFF10_B981),
        AiRunState::Error => ("AI 失败".to_string(), 0xFFEF_4444),
        _ => ("AI".to_string(), ModuleId::AiTasks.default_badge_color()),
    };
    InterruptEvent {
        module: ModuleId::AiTasks,
        badge,
        badge_color,
        item: format_ai_item(entry, show_thinking, show_quota),
        items: Vec::new(),
        duration_secs: notify_secs,
        priority_override: 0,
        play_sound: false,
    }
}

fn detect_qoder(
    windows: &[TopLevelWindowInfo],
    tracker: &mut ActivityTracker,
    active_window_secs: u64,
    show_idle: bool,
) -> Option<AiTaskEntry> {
    let win_title = find_window_title(windows, "qoder");
    let appdata = std::env::var("APPDATA").ok()?;

    // Only track real chatEditingSessions file writes (ignore noisy vector indexer chat.db-wal!)
    let mut chat_sig = 0u64;
    let ws_root = PathBuf::from(&appdata)
        .join("QoderCN")
        .join("User")
        .join("workspaceStorage");
    if let Ok(rd) = fs::read_dir(&ws_root) {
        for ent in rd.flatten() {
            let chat_dir = ent.path().join("chatEditingSessions");
            chat_sig = chat_sig.wrapping_add(dir_change_signature(&chat_dir));
        }
    }

    let is_running = tracker.observe("qoder", chat_sig, active_window_secs);
    if !is_running && (!show_idle || win_title.is_none()) {
        return None;
    }

    let clean_title = win_title
        .as_deref()
        .map(|t| {
            t.replace(" - Qoder CN IDE", "")
                .replace(" - Qoder", "")
                .trim()
                .to_string()
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Qoder IDE".to_string());

    Some(AiTaskEntry {
        key: "auto::Qoder".to_string(),
        tool_label: "Qoder".to_string(),
        tool_color: 0xFF10_B981,
        process_name: "Qoder CN IDE".to_string(),
        task: truncate_chars(&clean_title, 26),
        step: if is_running {
            "AI 正在编辑".to_string()
        } else {
            String::new()
        },
        thinking: String::new(),
        quota: String::new(),
        status: if is_running {
            AiRunState::Running
        } else {
            AiRunState::Idle
        },
        progress: None,
        expires_at_epoch: epoch_secs() + 10,
    })
}

fn detect_cursor(
    windows: &[TopLevelWindowInfo],
    tracker: &mut ActivityTracker,
    active_window_secs: u64,
    show_idle: bool,
) -> Option<AiTaskEntry> {
    let win_title = find_window_title(windows, "cursor");
    let appdata = std::env::var("APPDATA").ok()?;
    let gs = PathBuf::from(&appdata)
        .join("Cursor")
        .join("User")
        .join("globalStorage");

    // Only track real cursor-agent-worker writes (ignore noisy UI state.vscdb-wal!)
    let worker_sig = dir_change_signature(&gs.join("anysphere.cursor-agent-worker"));
    let is_running = tracker.observe("cursor", worker_sig, active_window_secs);

    if !is_running && (!show_idle || win_title.is_none()) {
        return None;
    }

    let clean_title = win_title
        .as_deref()
        .map(|t| t.replace(" - Cursor", "").trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Cursor Agent".to_string());

    Some(AiTaskEntry {
        key: "auto::Cursor".to_string(),
        tool_label: "Cursor".to_string(),
        tool_color: 0xFFA7_8BFA,
        process_name: "Cursor".to_string(),
        task: truncate_chars(&clean_title, 26),
        step: if is_running {
            "Agent 执行中".to_string()
        } else {
            String::new()
        },
        thinking: String::new(),
        quota: String::new(),
        status: if is_running {
            AiRunState::Running
        } else {
            AiRunState::Idle
        },
        progress: None,
        expires_at_epoch: epoch_secs() + 10,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct T3RunRow {
    run_id: String,
    status: String,
    title: String,
    provider: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct T3ReqRow {
    req_id: String,
    kind: String,
    title: String,
}

#[derive(Debug, Clone)]
struct T3CodeDiff {
    active_entry: Option<AiTaskEntry>,
    notifications: Vec<AiTaskEntry>,
}

/// Pure-logic state tracker for T3 Code runs and pending approval/input requests.
/// Separates state diffing from filesystem/SQLite I/O for deterministic unit testing.
#[derive(Default)]
struct T3CodeTracker {
    seeded: bool,
    known_run_status: HashMap<String, String>,
    known_pending_reqs: HashSet<String>,
}

impl T3CodeTracker {
    fn ingest(
        &mut self,
        runs: &[T3RunRow],
        reqs: &[T3ReqRow],
        recent_write: bool,
    ) -> T3CodeDiff {
        if !self.seeded {
            self.seeded = true;
            for r in runs {
                self.known_run_status
                    .insert(r.run_id.clone(), normalize_t3_status(&r.status));
            }
            for q in reqs {
                self.known_pending_reqs.insert(q.req_id.clone());
            }
            return T3CodeDiff {
                active_entry: None,
                notifications: Vec::new(),
            };
        }

        let mut notifications = Vec::new();
        let mut active_entry = None;

        // 1. Check newly arrived pending runtime requests (approvals / questions)
        let current_req_ids: HashSet<String> = reqs.iter().map(|q| q.req_id.clone()).collect();
        for q in reqs {
            if !self.known_pending_reqs.contains(&q.req_id) {
                let kind_zh = t3_request_kind_zh(&q.kind);
                let detail = if q.title.trim().is_empty() {
                    kind_zh.to_string()
                } else {
                    format!("{kind_zh}: {}", q.title.trim())
                };
                notifications.push(make_t3_entry(
                    &format!("t3::req::{}", q.req_id),
                    AiRunState::WaitingApproval,
                    &detail,
                    "",
                ));
            }
        }
        self.known_pending_reqs = current_req_ids;

        if let Some(q) = reqs.first() {
            let kind_zh = t3_request_kind_zh(&q.kind);
            let detail = if q.title.trim().is_empty() {
                kind_zh.to_string()
            } else {
                q.title.trim().to_string()
            };
            active_entry = Some(make_t3_entry(
                "auto::T3Code",
                AiRunState::WaitingApproval,
                &detail,
                kind_zh,
            ));
        }

        // 2. Check run status transitions (new run started / completed / failed)
        for r in runs {
            let norm = normalize_t3_status(&r.status);
            let prev = self.known_run_status.get(&r.run_id).map(|s| s.as_str());
            let changed = prev != Some(norm.as_str());
            if changed {
                match norm.as_str() {
                    "completed" => {
                        notifications.push(make_t3_entry(
                            &format!("t3::done::{}", r.run_id),
                            AiRunState::Done,
                            &r.title,
                            &r.provider,
                        ));
                    }
                    "failed" => {
                        notifications.push(make_t3_entry(
                            &format!("t3::err::{}", r.run_id),
                            AiRunState::Error,
                            &r.title,
                            &r.provider,
                        ));
                    }
                    "running" => {
                        notifications.push(make_t3_entry(
                            &format!("t3::run::{}", r.run_id),
                            AiRunState::Running,
                            &r.title,
                            &r.provider,
                        ));
                    }
                    _ => {}
                }
                self.known_run_status.insert(r.run_id.clone(), norm.clone());
            }
            if active_entry.is_none() && norm == "running" && (changed || recent_write) {
                active_entry = Some(make_t3_entry(
                    "auto::T3Code",
                    AiRunState::Running,
                    &r.title,
                    &r.provider,
                ));
            }
        }

        T3CodeDiff {
            active_entry,
            notifications,
        }
    }
}

fn normalize_t3_status(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "running" | "queued" | "in_progress" | "active" | "starting" => "running".to_string(),
        "completed" | "done" | "succeeded" | "success" | "finished" => "completed".to_string(),
        "failed" | "error" | "errored" => "failed".to_string(),
        "canceled" | "cancelled" | "aborted" | "interrupted" => "canceled".to_string(),
        other => other.to_string(),
    }
}

fn t3_request_kind_zh(kind: &str) -> &'static str {
    let k = kind.trim().to_ascii_lowercase();
    if k.contains("approv") || k.contains("perm") || k.contains("command") {
        "等待授权"
    } else if k.contains("question") || k.contains("input") || k.contains("user") {
        "等待回复"
    } else {
        "需要确认"
    }
}

fn make_t3_entry(key: &str, status: AiRunState, title: &str, provider: &str) -> AiTaskEntry {
    let clean_title = title.trim();
    let task = if clean_title.is_empty() {
        "T3 Code 任务".to_string()
    } else {
        truncate_chars(clean_title, 26)
    };
    let quota = if provider.trim().is_empty() {
        String::new()
    } else {
        truncate_chars(provider.trim(), 12)
    };
    AiTaskEntry {
        key: key.to_string(),
        tool_label: "T3 Code".to_string(),
        tool_color: 0xFF8B_5CF6,
        process_name: "T3 Code".to_string(),
        task,
        step: String::new(),
        thinking: String::new(),
        quota,
        status,
        progress: None,
        expires_at_epoch: epoch_secs() + 15,
    }
}

fn build_t3_interrupt(
    entry: &AiTaskEntry,
    notify_secs: u32,
    show_thinking: bool,
    show_quota: bool,
) -> InterruptEvent {
    let (badge, badge_color) = match entry.status {
        AiRunState::WaitingApproval => ("AI 待确认".to_string(), 0xFFF5_9E0B),
        AiRunState::Done => ("AI 完成".to_string(), 0xFF10_B981),
        AiRunState::Error => ("AI 失败".to_string(), 0xFFEF_4444),
        _ => ("AI".to_string(), ModuleId::AiTasks.default_badge_color()),
    };
    InterruptEvent {
        module: ModuleId::AiTasks,
        badge,
        badge_color,
        item: format_ai_item(entry, show_thinking, show_quota),
        items: Vec::new(),
        duration_secs: notify_secs,
        priority_override: 0,
        play_sound: false,
    }
}

/// Dual-channel T3 Code monitor:
/// 1. Native `~/.t3/userdata/statev2.sqlite` projection watcher (works even when OS notifications are off).
/// 2. Windows Toast Notification DB (`wpndatabase.db`) watcher for T3 Code desktop notifications.
struct T3CodeMonitor {
    db_path: Option<PathBuf>,
    last_db_sig: u64,
    last_db_change: Option<Instant>,
    pending_snapshot: bool,
    last_snapshot_at: Option<Instant>,
    tracker: T3CodeTracker,
    cached_active: Option<AiTaskEntry>,
    wpn_db: Option<PathBuf>,
    last_wpn_mtime: Option<SystemTime>,
    last_wpn_id: i64,
}

impl T3CodeMonitor {
    fn new() -> Self {
        let db_path = std::env::var("USERPROFILE").ok().map(|home| {
            PathBuf::from(home)
                .join(".t3")
                .join("userdata")
                .join("statev2.sqlite")
        });
        let wpn_db = std::env::var("LOCALAPPDATA").ok().map(|local| {
            PathBuf::from(local)
                .join("Microsoft")
                .join("Windows")
                .join("Notifications")
                .join("wpndatabase.db")
        });
        let last_wpn_id = wpn_db
            .as_deref()
            .and_then(query_wpn_max_id)
            .unwrap_or(0);
        let last_wpn_mtime = wpn_db.as_deref().and_then(latest_db_mtime);

        let mut m = Self {
            db_path,
            last_db_sig: 0,
            last_db_change: None,
            pending_snapshot: false,
            last_snapshot_at: None,
            tracker: T3CodeTracker::default(),
            cached_active: None,
            wpn_db,
            last_wpn_mtime,
            last_wpn_id,
        };
        // Seed baseline on startup so historical runs never emit false alerts
        if let Some(ref p) = m.db_path {
            if p.exists() {
                m.last_db_sig = sqlite_with_wal_sig(p);
                if let Some((runs, reqs)) = query_t3_state(p) {
                    let _ = m.tracker.ingest(&runs, &reqs, false);
                }
                m.last_snapshot_at = Some(Instant::now());
            }
        }
        m
    }

    fn poll(
        &mut self,
        windows: &[TopLevelWindowInfo],
        active_window_secs: u64,
        show_idle: bool,
        notify_secs: u32,
        show_thinking: bool,
        show_quota: bool,
    ) -> (Option<AiTaskEntry>, Vec<InterruptEvent>) {
        let mut events = Vec::new();

        // Channel 1: `~/.t3/userdata/statev2.sqlite` + `-wal`
        if let Some(ref db_path) = self.db_path {
            if db_path.exists() {
                let cur_sig = sqlite_with_wal_sig(db_path);
                if cur_sig != 0 && cur_sig != self.last_db_sig {
                    self.last_db_sig = cur_sig;
                    self.last_db_change = Some(Instant::now());
                    self.pending_snapshot = true;
                }

                let should_query = !self.tracker.seeded
                    || (self.pending_snapshot
                        && (self
                            .last_snapshot_at
                            .is_none_or(|t| t.elapsed() >= Duration::from_secs(3))
                            || self
                                .last_db_change
                                .is_some_and(|t| t.elapsed() >= Duration::from_millis(1500))));

                if should_query {
                    self.pending_snapshot = false;
                    self.last_snapshot_at = Some(Instant::now());
                    let recent_write = self.last_db_change.is_some_and(|t| {
                        t.elapsed() <= Duration::from_secs(active_window_secs)
                    });
                    if let Some((runs, reqs)) = query_t3_state(db_path) {
                        let diff = self.tracker.ingest(&runs, &reqs, recent_write);
                        self.cached_active = diff.active_entry;
                        for notif in diff.notifications {
                            events.push(build_t3_interrupt(
                                &notif,
                                notify_secs,
                                show_thinking,
                                show_quota,
                            ));
                        }
                    }
                }
            }
        }

        // Expire stale running status if WAL has been completely quiet past `active_window_secs`
        if let Some(ref active) = self.cached_active {
            if active.status == AiRunState::Running
                && !self
                    .last_db_change
                    .is_some_and(|t| t.elapsed() <= Duration::from_secs(active_window_secs))
            {
                self.cached_active = None;
            }
        }

        // Channel 2: Windows Toast Notification DB (`wpndatabase.db`) for T3 Code desktop toasts
        if let Some(ref wpn_path) = self.wpn_db {
            let cur_mtime = latest_db_mtime(wpn_path);
            if cur_mtime.is_some() && cur_mtime != self.last_wpn_mtime {
                self.last_wpn_mtime = cur_mtime;
                if let Some(toasts) = query_new_t3_toast_notifications(wpn_path, self.last_wpn_id) {
                    for (id, payload_xml) in toasts {
                        if id > self.last_wpn_id {
                            self.last_wpn_id = id;
                        }
                        if let Some(entry) = parse_t3_toast_entry(id, &payload_xml) {
                            events.push(build_t3_interrupt(
                                &entry,
                                notify_secs,
                                true,
                                show_quota,
                            ));
                        }
                    }
                }
            }
        }

        let entry = if let Some(ref active) = self.cached_active {
            Some(active.clone())
        } else if show_idle {
            find_window_title(windows, "t3 code")
                .map(|title| make_t3_entry("auto::T3Code", AiRunState::Idle, &title, ""))
        } else {
            None
        };

        (entry, events)
    }
}

fn sqlite_with_wal_sig(db: &Path) -> u64 {
    let mut s = db.as_os_str().to_os_string();
    s.push("-wal");
    let wal = PathBuf::from(s);
    file_change_signature(db).wrapping_add(file_change_signature(&wal).wrapping_mul(13))
}

fn query_t3_state(db: &Path) -> Option<(Vec<T3RunRow>, Vec<T3ReqRow>)> {
    let sql = "SELECT 'run', r.run_id, COALESCE(r.status, ''), COALESCE(t.title, ''), COALESCE(r.provider, '') \
               FROM (SELECT run_id, thread_id, status, provider, rowid FROM orchestration_v2_projection_runs ORDER BY rowid DESC LIMIT 8) r \
               LEFT JOIN orchestration_v2_projection_threads t ON t.thread_id = r.thread_id \
               UNION ALL \
               SELECT 'req', q.runtime_request_id, COALESCE(q.kind, ''), COALESCE(t.title, ''), COALESCE(q.status, '') \
               FROM orchestration_v2_projection_runtime_requests q \
               LEFT JOIN orchestration_v2_projection_threads t ON t.thread_id = q.thread_id \
               WHERE q.resolved_at IS NULL \
                 AND LOWER(COALESCE(q.status, 'pending')) NOT IN ('resolved', 'completed', 'canceled', 'cancelled', 'dismissed')";
    let rows = sqlite_ro::query_snapshot_rows(db, "t3_state", sql).ok()?;
    let mut runs = Vec::new();
    let mut reqs = Vec::new();
    for r in rows {
        if r.len() < 5 {
            continue;
        }
        let kind = r[0].as_deref().unwrap_or("");
        let id = r[1].clone().unwrap_or_default();
        if id.is_empty() {
            continue;
        }
        let col2 = r[2].clone().unwrap_or_default();
        let col3 = r[3].clone().unwrap_or_default();
        let col4 = r[4].clone().unwrap_or_default();
        if kind == "run" {
            runs.push(T3RunRow {
                run_id: id,
                status: col2,
                title: col3,
                provider: col4,
            });
        } else if kind == "req" {
            reqs.push(T3ReqRow {
                req_id: id,
                kind: col2,
                title: col3,
            });
        }
    }
    Some((runs, reqs))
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

fn query_wpn_max_id(db: &Path) -> Option<i64> {
    let rows = sqlite_ro::query_snapshot_rows(
        db,
        "wpn_t3_max",
        "SELECT COALESCE(MAX(Id), 0) FROM Notification",
    )
    .ok()?;
    rows.first()?
        .first()?
        .as_deref()?
        .parse::<i64>()
        .ok()
}

fn query_new_t3_toast_notifications(db: &Path, after_id: i64) -> Option<Vec<(i64, String)>> {
    let sql = format!(
        "SELECT DISTINCT n.Id, n.Payload FROM Notification n \
         JOIN NotificationHandler h ON n.HandlerId = h.RecordId \
         LEFT JOIN HandlerAssets a ON a.HandlerId = h.RecordId AND a.AssetKey = 'DisplayName' \
         WHERE n.Id > {after_id} AND (\
             LOWER(h.PrimaryId) LIKE '%t3code%' OR \
             LOWER(h.PrimaryId) LIKE '%t3 code%' OR \
             LOWER(h.PrimaryId) LIKE '%t3tools%' OR \
             LOWER(COALESCE(a.AssetValue, '')) LIKE '%t3 code%' OR \
             LOWER(COALESCE(a.AssetValue, '')) LIKE '%t3code%'\
         ) ORDER BY n.Id ASC LIMIT 8"
    );
    let rows = sqlite_ro::query_snapshot_rows(db, "wpn_t3", &sql).ok()?;
    let mut out = Vec::new();
    for r in rows {
        if r.len() >= 2 {
            if let Some(id) = r[0].as_deref().and_then(|s| s.parse::<i64>().ok()) {
                out.push((id, r[1].clone().unwrap_or_default()));
            }
        }
    }
    Some(out)
}

fn parse_t3_toast_entry(id: i64, xml: &str) -> Option<AiTaskEntry> {
    let (head, body) = parse_toast_xml(xml);
    let combined = format!("{head} {body}").trim().to_string();
    if combined.is_empty() {
        return None;
    }
    let low = combined.to_ascii_lowercase();
    let status = if low.contains("approv")
        || low.contains("permission")
        || low.contains("question")
        || low.contains("input")
        || combined.contains("授权")
        || combined.contains("确认")
        || combined.contains("回答")
    {
        AiRunState::WaitingApproval
    } else if low.contains("fail") || low.contains("error") || combined.contains("失败") {
        AiRunState::Error
    } else if low.contains("done")
        || low.contains("finish")
        || low.contains("complete")
        || low.contains("ready")
        || combined.contains("完成")
    {
        AiRunState::Done
    } else {
        AiRunState::Running
    };
    let summary = if !body.trim().is_empty() {
        body.trim()
    } else {
        head.trim()
    };
    Some(make_t3_entry(&format!("t3::wpn::{id}"), status, summary, ""))
}

fn find_window_title(windows: &[TopLevelWindowInfo], proc_needle: &str) -> Option<String> {
    let n = proc_needle.to_ascii_lowercase();
    windows
        .iter()
        .find(|w| w.process_name.to_ascii_lowercase().contains(&n) && !w.title.trim().is_empty())
        .map(|w| w.title.trim().to_string())
}

fn file_age_secs(path: &Path) -> Option<u64> {
    let meta = fs::metadata(path).ok()?;
    let mtime = meta.modified().ok()?;
    let now = SystemTime::now();
    now.duration_since(mtime).ok().map(|d| d.as_secs())
}

fn file_change_signature(path: &Path) -> u64 {
    let Ok(meta) = fs::metadata(path) else {
        return 0;
    };
    let len = meta.len();
    let mtime_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    mtime_ms.wrapping_mul(31).wrapping_add(len).max(1)
}

fn dir_change_signature(dir: &Path) -> u64 {
    let Ok(rd) = fs::read_dir(dir) else {
        return 0;
    };
    let mut acc = 0u64;
    for ent in rd.flatten() {
        if let Ok(meta) = ent.metadata() {
            let len = meta.len();
            let mt = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            acc = acc.wrapping_add(mt.wrapping_mul(17).wrapping_add(len));
        }
    }
    acc
}

fn read_file_tail(path: &Path, max_bytes: u64) -> Option<String> {
    let mut f = fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let start = len.saturating_sub(max_bytes);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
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

#[allow(dead_code)]
fn _system_time_epoch(st: SystemTime) -> u64 {
    st.duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hook_upsert_emits_interrupt_on_completion() {
        let cfg = Arc::new(RwLock::new(AppConfig::default()));
        let hub = StateHub::new();
        let store = AiHookStore::new(cfg);

        store.upsert(
            AiHookPayload {
                tool: "cursor".into(),
                session_id: "s1".into(),
                task: "重构认证".into(),
                step: "运行测试".into(),
                thinking: "分析 Token 刷新边界".into(),
                quota: "额度 82%".into(),
                status: "thinking".into(),
                progress: Some(50),
                ttl_secs: 30,
            },
            &hub,
        );
        assert_eq!(hub.drain_interrupts().len(), 1);
        assert_eq!(store.active_entries().len(), 1);

        store.upsert(
            AiHookPayload {
                tool: "cursor".into(),
                session_id: "s1".into(),
                task: "重构认证".into(),
                step: "全部通过".into(),
                thinking: String::new(),
                quota: "额度 81%".into(),
                status: "done".into(),
                progress: Some(100),
                ttl_secs: 30,
            },
            &hub,
        );
        let intrs = hub.drain_interrupts();
        assert_eq!(intrs.len(), 1);
        assert_eq!(intrs[0].module, ModuleId::AiTasks);
    }

    #[test]
    fn extracts_focus_cleanly_from_transcript_json() {
        let line = r#"{"toolCalls":[{"name":"update_focus","args":{"focus":"Running live tests"}}]}"#;
        assert_eq!(
            extract_focus_from_transcript_line(line),
            Some((false, "Running live tests".to_string()))
        );
    }

    #[test]
    fn t3code_tracker_seeds_silently_then_emits_done_error_and_approval() {
        let mut tr = T3CodeTracker::default();
        let initial_runs = vec![
            T3RunRow {
                run_id: "r1".into(),
                status: "running".into(),
                title: "本地启动 harness".into(),
                provider: "antigravity".into(),
            },
            T3RunRow {
                run_id: "r0".into(),
                status: "completed".into(),
                title: "旧任务".into(),
                provider: "codex".into(),
            },
        ];
        // Startup baseline must NOT fire notifications for existing rows
        let seed = tr.ingest(&initial_runs, &[], false);
        assert!(seed.notifications.is_empty());
        assert!(seed.active_entry.is_none());

        // Pending approval request appears -> immediate WaitingApproval notification
        let reqs = vec![T3ReqRow {
            req_id: "req1".into(),
            kind: "command_approval".into(),
            title: "本地启动 harness".into(),
        }];
        let d1 = tr.ingest(&initial_runs, &reqs, true);
        assert_eq!(d1.notifications.len(), 1);
        assert_eq!(d1.notifications[0].status, AiRunState::WaitingApproval);
        assert_eq!(d1.notifications[0].tool_label, "T3 Code");
        assert_eq!(d1.active_entry.as_ref().unwrap().status, AiRunState::WaitingApproval);

        // Run finishes -> immediate Done notification
        let finished_runs = vec![
            T3RunRow {
                run_id: "r1".into(),
                status: "completed".into(),
                title: "本地启动 harness".into(),
                provider: "antigravity".into(),
            },
            T3RunRow {
                run_id: "r0".into(),
                status: "completed".into(),
                title: "旧任务".into(),
                provider: "codex".into(),
            },
        ];
        let d2 = tr.ingest(&finished_runs, &[], true);
        assert_eq!(d2.notifications.len(), 1);
        assert_eq!(d2.notifications[0].status, AiRunState::Done);
        assert!(d2.active_entry.is_none());
    }

    #[test]
    fn t3code_toast_xml_and_meta_normalize_correctly() {
        let (label, _, proc_name) = normalize_tool_meta("t3code");
        assert_eq!(label, "T3 Code");
        assert_eq!(proc_name, "T3 Code");

        let xml = r#"<toast><visual><binding template="ToastGeneric"><text>T3 Code</text><text>Task completed: 重构配置模块</text></binding></visual></toast>"#;
        let entry = parse_t3_toast_entry(42, xml).unwrap();
        assert_eq!(entry.tool_label, "T3 Code");
        assert_eq!(entry.status, AiRunState::Done);
        assert!(entry.task.contains("重构配置模块"));
    }

    #[test]
    fn deepseek_harness_projcache_tracks_running_waiting_and_done_transitions() {
        let idle_json = r#"{"version":7,"record":{"rows":{
            "title":{"val":"NGA 插件开发"},
            "turnBoundary":{"val":{"openTurnStartSeq":null,"lastTurn":10}},
            "approvalState":{"val":{"turnOpen":false}},
            "sessionStats":{"val":{"openStep":null,"pendingCalls":{}}},
            "userQuestions":{"val":{"questions":{"active":[]}}},
            "actionCards":{"val":{"pendingStatus":{}}},
            "modelSelection":{"val":{"lastUsed":{"model":"deepseek-flash"}}}
        }}}"#;
        let s0 = parse_dsh_projcache_json("s1", idle_json).unwrap();
        assert!(!s0.turn_open);
        assert_eq!(s0.last_turn, 10);
        assert_eq!(s0.title, "NGA 插件开发");

        let mut tr = DeepSeekTracker::default();
        // Startup baseline must NOT emit alerts
        let seed = tr.ingest(std::slice::from_ref(&s0), false, "");
        assert!(seed.notifications.is_empty());

        // Turn opens -> Running notification
        let mut s_run = s0.clone();
        s_run.turn_open = true;
        let d1 = tr.ingest(&[s_run], true, "");
        assert_eq!(d1.notifications.len(), 1);
        assert_eq!(d1.notifications[0].status, AiRunState::Running);
        assert_eq!(d1.active_entry.as_ref().unwrap().status, AiRunState::Running);

        // Turn finishes -> Done notification
        let mut s_done = s0;
        s_done.last_turn = 11;
        let d2 = tr.ingest(&[s_done], false, "");
        assert_eq!(d2.notifications.len(), 1);
        assert_eq!(d2.notifications[0].status, AiRunState::Done);
        assert!(d2.active_entry.is_none());
    }
}
