use crate::config::AppConfig;
use crate::model::{
    DisplayItem, InterruptEvent, ModuleId, ModuleSnapshot, SpanTone, StateHub, TextSpan,
};
use crate::win_util::{epoch_secs, get_tick_ms, local_now_ymd_hm, play_notification_chime};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TodoPriority {
    Low,
    #[default]
    Normal,
    High,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TodoRepeat {
    #[default]
    None,
    Daily,
    Weekdays,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TodoItem {
    pub id: String,
    pub title: String,
    /// Optional due timestamp in local time: `"YYYY-MM-DD HH:MM"` or `"HH:MM"` (today).
    #[serde(default)]
    pub due_at: String,
    #[serde(default)]
    pub priority: TodoPriority,
    #[serde(default)]
    pub repeat: TodoRepeat,
    /// Show in persistent taskbar / click flyout list ("常驻展示").
    #[serde(default = "default_true")]
    pub pin_persistent: bool,
    /// Fire a timed notification when approaching/reaching `due_at` ("通知事项").
    #[serde(default = "default_true")]
    pub notify_on_due: bool,
    #[serde(default)]
    pub done: bool,
    #[serde(default)]
    pub snoozed_until_epoch: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TodoInput {
    pub title: String,
    #[serde(default)]
    pub due_at: String,
    #[serde(default)]
    pub priority: TodoPriority,
    #[serde(default)]
    pub repeat: TodoRepeat,
    #[serde(default = "default_true")]
    pub pin_persistent: bool,
    #[serde(default = "default_true")]
    pub notify_on_due: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct TodoFile {
    #[serde(default)]
    items: Vec<TodoItem>,
}

pub struct TodoStore {
    file_path: PathBuf,
    cfg: Arc<RwLock<AppConfig>>,
    items: RwLock<Vec<TodoItem>>,
    notified_ids: RwLock<HashSet<String>>,
}

impl TodoStore {
    pub fn load_or_create(file_path: PathBuf, cfg: Arc<RwLock<AppConfig>>) -> Self {
        let items = if let Ok(raw) = fs::read_to_string(&file_path) {
            toml::from_str::<TodoFile>(&raw)
                .map(|f| f.items)
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        Self {
            file_path,
            cfg,
            items: RwLock::new(items),
            notified_ids: RwLock::new(HashSet::new()),
        }
    }

    fn save_locked(&self, list: &[TodoItem]) {
        if let Some(p) = self.file_path.parent() {
            let _ = fs::create_dir_all(p);
        }
        let doc = TodoFile {
            items: list.to_vec(),
        };
        if let Ok(text) = toml::to_string_pretty(&doc) {
            let _ = fs::write(&self.file_path, text);
        }
    }

    pub fn list_all(&self) -> Vec<TodoItem> {
        self.items.read().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn add_todo(&self, input: TodoInput, hub: &StateHub) -> TodoItem {
        let item = TodoItem {
            id: format!("t{}", get_tick_ms()),
            title: input.title.trim().to_string(),
            due_at: input.due_at.trim().to_string(),
            priority: input.priority,
            repeat: input.repeat,
            pin_persistent: input.pin_persistent,
            notify_on_due: input.notify_on_due,
            done: false,
            snoozed_until_epoch: 0,
        };
        if let Ok(mut guard) = self.items.write() {
            guard.push(item.clone());
            self.save_locked(&guard);
        }
        self.refresh_snapshot(hub);
        item
    }

    pub fn delete_todo(&self, id: &str, hub: &StateHub) -> bool {
        let removed = if let Ok(mut guard) = self.items.write() {
            let before = guard.len();
            guard.retain(|t| t.id != id);
            if guard.len() != before {
                self.save_locked(&guard);
                true
            } else {
                false
            }
        } else {
            false
        };
        if removed {
            self.refresh_snapshot(hub);
        }
        removed
    }

    pub fn complete_todo(&self, id: &str, hub: &StateHub) -> bool {
        let changed = if let Ok(mut guard) = self.items.write() {
            if let Some(item) = guard.iter_mut().find(|t| t.id == id) {
                match item.repeat {
                    TodoRepeat::None => {
                        item.done = true;
                        item.snoozed_until_epoch = 0;
                    }
                    TodoRepeat::Daily | TodoRepeat::Weekdays => {
                        item.due_at = advance_repeat_due(&item.due_at, item.repeat);
                        item.snoozed_until_epoch = 0;
                        if let Ok(mut n) = self.notified_ids.write() {
                            n.remove(&item.id);
                        }
                    }
                }
                self.save_locked(&guard);
                true
            } else {
                false
            }
        } else {
            false
        };
        if changed {
            self.refresh_snapshot(hub);
        }
        changed
    }

    pub fn snooze_todo(&self, id: &str, mins: u32, hub: &StateHub) -> bool {
        let changed = if let Ok(mut guard) = self.items.write() {
            if let Some(item) = guard.iter_mut().find(|t| t.id == id) {
                item.snoozed_until_epoch = epoch_secs() + (mins.max(1) as u64) * 60;
                if let Ok(mut n) = self.notified_ids.write() {
                    n.remove(&item.id);
                }
                self.save_locked(&guard);
                true
            } else {
                false
            }
        } else {
            false
        };
        if changed {
            self.refresh_snapshot(hub);
        }
        changed
    }

    pub fn check_due_and_refresh(&self, hub: &StateHub) -> bool {
        let now_tuple = local_now_ymd_hm();
        let now_ep = epoch_secs();
        let (play_sound, intr_secs, remind_before) = self
            .cfg
            .read()
            .map(|c| {
                (
                    c.modules.todo.play_sound_on_due,
                    c.modules.todo.playback.notify_secs,
                    c.modules.todo.remind_before_mins,
                )
            })
            .unwrap_or((true, 20, 5));

        let mut triggered = false;
        let list = self.list_all();
        for item in &list {
            if item.done || !item.notify_on_due || item.due_at.trim().is_empty() {
                continue;
            }
            if item.snoozed_until_epoch > now_ep {
                continue;
            }
            let due = is_due_now(&item.due_at, now_tuple);
            let approaching = !due
                && remind_before > 0
                && is_within_remind_window(&item.due_at, now_tuple, remind_before);

            if due {
                let key = format!("due::{}", item.id);
                let first_time = self
                    .notified_ids
                    .write()
                    .map(|mut s| s.insert(key))
                    .unwrap_or(false);
                if first_time {
                    triggered = true;
                    if play_sound {
                        play_notification_chime();
                    }
                    hub.push_interrupt(InterruptEvent {
                        module: ModuleId::Todo,
                        badge: "待办到期".to_string(),
                        badge_color: 0xFFEF_4444,
                        item: format_todo_display(item, true),
                        items: Vec::new(),
                        duration_secs: intr_secs,
                        priority_override: 0,
                        play_sound,
                    });
                }
            } else if approaching {
                let key = format!("pre::{}", item.id);
                let first_time = self
                    .notified_ids
                    .write()
                    .map(|mut s| s.insert(key))
                    .unwrap_or(false);
                if first_time {
                    triggered = true;
                    hub.push_interrupt(InterruptEvent {
                        module: ModuleId::Todo,
                        badge: "即将到期".to_string(),
                        badge_color: 0xFFF5_9E0B,
                        item: format_todo_display(item, false),
                        items: Vec::new(),
                        duration_secs: intr_secs,
                        priority_override: 0,
                        play_sound: false,
                    });
                }
            }
        }

        self.refresh_snapshot(hub);
        triggered
    }

    pub fn refresh_snapshot(&self, hub: &StateHub) {
        let (show_completed, remind_before, event_only) = self
            .cfg
            .read()
            .map(|c| {
                (
                    c.modules.todo.show_completed,
                    c.modules.todo.remind_before_mins,
                    c.modules.todo.playback.display_mode
                        == crate::config::ModuleDisplayMode::EventOnly,
                )
            })
            .unwrap_or((false, 5, true));
        let now_tuple = local_now_ymd_hm();
        let now_ep = epoch_secs();

        let mut list = self.list_all();
        if !show_completed {
            list.retain(|t| !t.done);
        }
        // Persistent taskbar view ONLY surfaces items marked `pin_persistent` (常驻展示).
        // Items with only `notify_on_due` stay hidden until their due reminder notification fires!
        if event_only {
            list.retain(|t| {
                !t.done
                    && t.notify_on_due
                    && t.snoozed_until_epoch <= now_ep
                    && (is_due_now(&t.due_at, now_tuple)
                        || (remind_before > 0
                            && is_within_remind_window(&t.due_at, now_tuple, remind_before)))
            });
        } else {
            list.retain(|t| t.pin_persistent);
        }

        // Due items first, then high priority, then earliest due_at
        list.sort_by(|a, b| {
            let ad = !a.done && is_due_now(&a.due_at, now_tuple) && a.snoozed_until_epoch <= now_ep;
            let bd = !b.done && is_due_now(&b.due_at, now_tuple) && b.snoozed_until_epoch <= now_ep;
            bd.cmp(&ad)
                .then_with(|| priority_rank(b.priority).cmp(&priority_rank(a.priority)))
                .then_with(|| a.due_at.cmp(&b.due_at))
        });

        let due_count = list
            .iter()
            .filter(|t| !t.done && is_due_now(&t.due_at, now_tuple) && t.snoozed_until_epoch <= now_ep)
            .count() as u32;

        let items: Vec<DisplayItem> = list
            .iter()
            .map(|t| {
                let is_due = !t.done && is_due_now(&t.due_at, now_tuple) && t.snoozed_until_epoch <= now_ep;
                format_todo_display(t, is_due)
            })
            .collect();

        let snap = ModuleSnapshot {
            module: ModuleId::Todo,
            badge: if due_count > 0 {
                format!("待办({due_count})")
            } else {
                "待办".to_string()
            },
            badge_color: if due_count > 0 {
                0xFFEF_4444
            } else {
                ModuleId::Todo.default_badge_color()
            },
            items,
            has_active_work: due_count > 0,
            unread_count: due_count,
            updated_at_ms: get_tick_ms(),
        };
        hub.update_snapshot(snap);
    }
}

pub fn spawn_todo_collector(
    cfg: Arc<RwLock<AppConfig>>,
    hub: Arc<StateHub>,
    store: Arc<TodoStore>,
    stop: Arc<AtomicBool>,
    on_updated: Arc<dyn Fn() + Send + Sync>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        while !stop.load(Ordering::Relaxed) {
            let enabled = cfg
                .read()
                .map(|c| c.modules.todo.playback.enabled)
                .unwrap_or(true);
            if enabled && store.check_due_and_refresh(&hub) {
                on_updated();
            }
            let mut left = 10_000u64;
            while left > 0 && !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(250));
                left = left.saturating_sub(250);
            }
        }
    })
}

fn priority_rank(p: TodoPriority) -> u8 {
    match p {
        TodoPriority::High => 2,
        TodoPriority::Normal => 1,
        TodoPriority::Low => 0,
    }
}

fn format_todo_display(item: &TodoItem, is_due: bool) -> DisplayItem {
    let mut spans = Vec::new();
    if item.done {
        spans.push(TextSpan::secondary(format!("✔ {}", item.title)));
    } else if is_due {
        spans.push(TextSpan::bold("已到期 ", SpanTone::Warning));
        spans.push(TextSpan::primary(&item.title));
    } else {
        if !item.due_at.trim().is_empty() {
            let short_time = item
                .due_at
                .split_whitespace()
                .last()
                .unwrap_or(&item.due_at);
            spans.push(TextSpan::bold(format!("[{short_time}] "), SpanTone::Accent));
        } else if item.priority == TodoPriority::High {
            spans.push(TextSpan::bold("★ ", SpanTone::Warning));
        }
        spans.push(TextSpan::primary(&item.title));
    }

    DisplayItem {
        id: item.id.clone(),
        spans,
        click_process: None,
        alert: is_due,
    }
}

/// Evaluates whether `due_at` (`"YYYY-MM-DD HH:MM"` or `"HH:MM"`) is <= current local time.
pub fn is_due_now(due_at: &str, now: (i32, u32, u32, u32, u32, u32)) -> bool {
    let trimmed = due_at.trim();
    if trimmed.is_empty() {
        return false;
    }
    let (ny, nm, nd, nh, nmin, _) = now;
    if let Some((date_part, time_part)) = trimmed.split_once(' ') {
        let Some((y, m, d)) = parse_ymd(date_part) else {
            return false;
        };
        let Some((h, min)) = parse_hm(time_part) else {
            return false;
        };
        (ny, nm, nd, nh, nmin) >= (y, m, d, h, min)
    } else if let Some((h, min)) = parse_hm(trimmed) {
        (nh, nmin) >= (h, min)
    } else {
        false
    }
}

/// Returns true when `due_at` is strictly in the future by at most `window_mins` minutes.
pub fn is_within_remind_window(
    due_at: &str,
    now: (i32, u32, u32, u32, u32, u32),
    window_mins: u32,
) -> bool {
    let trimmed = due_at.trim();
    if trimmed.is_empty() || window_mins == 0 {
        return false;
    }
    let (ny, nm, nd, nh, nmin, _) = now;
    let now_total = (nh * 60 + nmin) as i32;
    if let Some((date_part, time_part)) = trimmed.split_once(' ') {
        let Some((y, m, d)) = parse_ymd(date_part) else {
            return false;
        };
        if (y, m, d) != (ny, nm, nd) {
            return false;
        }
        let Some((h, min)) = parse_hm(time_part) else {
            return false;
        };
        let diff = (h * 60 + min) as i32 - now_total;
        diff > 0 && diff <= window_mins as i32
    } else if let Some((h, min)) = parse_hm(trimmed) {
        let diff = (h * 60 + min) as i32 - now_total;
        diff > 0 && diff <= window_mins as i32
    } else {
        false
    }
}

fn parse_ymd(s: &str) -> Option<(i32, u32, u32)> {
    let mut parts = s.trim().split('-');
    let y: i32 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    let d: u32 = parts.next()?.parse().ok()?;
    Some((y, m, d))
}

fn parse_hm(s: &str) -> Option<(u32, u32)> {
    let mut parts = s.trim().split(':');
    let h: u32 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    if h <= 23 && m <= 59 {
        Some((h, m))
    } else {
        None
    }
}

/// Advances a recurring todo's `due_at` to the next day (or next weekday).
pub fn advance_repeat_due(due_at: &str, repeat: TodoRepeat) -> String {
    let (ny, nm, nd, _, _, dow) = local_now_ymd_hm();
    let time_part = due_at
        .split_whitespace()
        .last()
        .filter(|t| parse_hm(t).is_some())
        .unwrap_or("09:00");
    let step_days = match repeat {
        TodoRepeat::Daily => 1,
        TodoRepeat::Weekdays => match dow {
            5 => 3, // Fri -> Mon
            6 => 2, // Sat -> Mon
            _ => 1,
        },
        TodoRepeat::None => 0,
    };
    let (y, m, d) = add_days(ny, nm, nd, step_days);
    format!("{y:04}-{m:02}-{d:02} {time_part}")
}

fn add_days(mut y: i32, mut m: u32, mut d: u32, add: u32) -> (i32, u32, u32) {
    for _ in 0..add {
        d += 1;
        let max_d = days_in_month(y, m);
        if d > max_d {
            d = 1;
            m += 1;
            if m > 12 {
                m = 1;
                y += 1;
            }
        }
    }
    (y, m, d)
}

fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_due_timestamps_correctly() {
        let now = (2026, 12, 30, 17, 30, 3);
        assert!(is_due_now("2026-12-30 17:30", now));
        assert!(is_due_now("2026-12-30 16:00", now));
        assert!(!is_due_now("2026-12-30 18:00", now));
        assert!(is_due_now("17:15", now));
        assert!(!is_due_now("19:00", now));
    }

    #[test]
    fn adds_days_across_year_boundary() {
        assert_eq!(add_days(2026, 12, 31, 1), (2027, 1, 1));
        assert_eq!(add_days(2028, 2, 28, 1), (2028, 2, 29));
    }
}
