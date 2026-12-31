use crate::config::AppConfig;
use crate::model::{
    DisplayItem, InterruptEvent, ModuleId, ModuleSnapshot, SpanTone, StateHub, TextSpan,
};
use crate::sqlite_ro;
use crate::win_util::{enumerate_titled_windows, epoch_secs, get_tick_ms, TopLevelWindowInfo};
use serde::Deserialize;
use std::collections::HashMap;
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
    Thinking,
    Running,
    Done,
    Error,
    Idle,
}

impl AiRunState {
    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "thinking" | "reasoning" | "planning" => Self::Thinking,
            "running" | "active" | "working" | "executing" => Self::Running,
            "done" | "completed" | "finished" | "success" => Self::Done,
            "error" | "failed" | "fail" => Self::Error,
            _ => Self::Idle,
        }
    }

    pub fn zh_label(self) -> &'static str {
        match self {
            Self::Thinking => "思考中",
            Self::Running => "执行中",
            Self::Done => "已完成",
            Self::Error => "失败",
            Self::Idle => "空闲",
        }
    }

    pub fn is_busy(self) -> bool {
        matches!(self, Self::Thinking | Self::Running)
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
                badge: "AI".to_string(),
                badge_color: if status == AiRunState::Error {
                    0xFFEF_4444
                } else if status == AiRunState::Done {
                    0xFF10_B981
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

            if ai_cfg.watch_antigravity && !hooked_tools.iter().any(|t| t == "Antigravity") {
                if let Some(e) = detect_antigravity(&windows, &mut tracker, win_secs, ai_cfg.show_idle_tools) {
                    merged.push(e);
                }
            }
            if ai_cfg.watch_deepseek_harness && !hooked_tools.iter().any(|t| t == "DeepSeek") {
                if let Some(e) = detect_deepseek_harness(&windows, &mut tracker, win_secs, ai_cfg.show_idle_tools) {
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

            // Active/Thinking tasks first; hide idle tools unless explicitly enabled
            if !ai_cfg.show_idle_tools {
                merged.retain(|e| e.status.is_busy() || e.status == AiRunState::Error);
            }
            merged.sort_by_key(|e| match e.status {
                AiRunState::Thinking => 0,
                AiRunState::Running => 1,
                AiRunState::Error => 2,
                AiRunState::Done => 3,
                AiRunState::Idle => 4,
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

    // Keep AI bar ultra-concise: only append a strictly truncated detail when opted in.
    if show_thinking {
        let raw_detail = if !entry.thinking.is_empty() {
            entry.thinking.as_str()
        } else if !entry.step.is_empty() {
            entry.step.as_str()
        } else {
            entry.task.as_str()
        };
        if !raw_detail.trim().is_empty() {
            spans.push(TextSpan::secondary(" · "));
            spans.push(TextSpan::primary(truncate_chars(raw_detail.trim(), 12)));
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

fn detect_deepseek_harness(
    windows: &[TopLevelWindowInfo],
    tracker: &mut ActivityTracker,
    active_window_secs: u64,
    show_idle: bool,
) -> Option<AiTaskEntry> {
    let win_title = find_window_title(windows, "deepseek harness");
    let appdata = std::env::var("APPDATA").ok()?;
    let dsh_dir = PathBuf::from(appdata).join("@deepseek-ai").join("dsh-desktop");
    let ops_path = dsh_dir.join("plugin-operations").join("operations.jsonl");

    // Only track real plugin-operations log changes (ignore noisy Chromium DIPS-wal!)
    let ops_sig = file_change_signature(&ops_path);
    let is_running = tracker.observe("deepseek_harness", ops_sig, active_window_secs);

    if !is_running && (!show_idle || win_title.is_none()) {
        return None;
    }

    let task_name = win_title
        .as_deref()
        .map(|t| {
            t.replace("— DeepSeek Harness", "")
                .replace("- DeepSeek Harness", "")
                .trim()
                .to_string()
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Harness 工作区".to_string());

    let step = parse_deepseek_ops_tail(&ops_path).unwrap_or_default();

    Some(AiTaskEntry {
        key: "auto::DeepSeek".to_string(),
        tool_label: "DeepSeek".to_string(),
        tool_color: 0xFF60_A5FA,
        process_name: "DeepSeek Harness".to_string(),
        task: truncate_chars(&task_name, 26),
        step,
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

fn parse_deepseek_ops_tail(path: &Path) -> Option<String> {
    let tail = read_file_tail(path, 4096)?;
    for line in tail.lines().rev() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) {
            for key in ["operation", "action", "type", "tool", "name", "status"] {
                if let Some(s) = v.get(key).and_then(|x| x.as_str()) {
                    if !s.trim().is_empty() {
                        return Some(truncate_chars(s.trim(), 28));
                    }
                }
            }
        }
    }
    None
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
}
