use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, RwLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModuleId {
    Lyrics,
    Stock,
    AiTasks,
    WeChat,
    Todo,
}

impl ModuleId {
    pub const ALL: [ModuleId; 5] = [
        ModuleId::Lyrics,
        ModuleId::Stock,
        ModuleId::AiTasks,
        ModuleId::WeChat,
        ModuleId::Todo,
    ];

    pub fn display_name(self) -> &'static str {
        match self {
            ModuleId::Lyrics => "网易云歌词",
            ModuleId::Stock => "股票行情",
            ModuleId::AiTasks => "AI 任务",
            ModuleId::WeChat => "微信通知",
            ModuleId::Todo => "待办提醒",
        }
    }

    pub fn badge_label(self) -> &'static str {
        match self {
            ModuleId::Lyrics => "♪ 歌词",
            ModuleId::Stock => "行情",
            ModuleId::AiTasks => "AI",
            ModuleId::WeChat => "微信",
            ModuleId::Todo => "待办",
        }
    }

    pub fn default_badge_color(self) -> u32 {
        match self {
            ModuleId::Lyrics => 0xFFE6_0026,  // NetEase Red
            ModuleId::Stock => 0xFFD9_7706,   // Amber Gold
            ModuleId::AiTasks => 0xFF02_84C7, // Sky Blue
            ModuleId::WeChat => 0xFF07_C160,  // WeChat Green
            ModuleId::Todo => 0xFF63_66F1,    // Indigo
        }
    }
}

/// Semantic color hint for rich inline text spans.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpanTone {
    Primary,
    Secondary,
    Accent,
    Positive,
    Negative,
    Warning,
    StockName,
    StockFlat,
    Custom(u32),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextSpan {
    pub text: String,
    pub tone: SpanTone,
    pub bold: bool,
}

impl TextSpan {
    pub fn primary(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tone: SpanTone::Primary,
            bold: false,
        }
    }

    pub fn secondary(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tone: SpanTone::Secondary,
            bold: false,
        }
    }

    pub fn bold(text: impl Into<String>, tone: SpanTone) -> Self {
        Self {
            text: text.into(),
            tone,
            bold: true,
        }
    }

    pub fn colored(text: impl Into<String>, tone: SpanTone) -> Self {
        Self {
            text: text.into(),
            tone,
            bold: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplayItem {
    pub id: String,
    pub spans: Vec<TextSpan>,
    /// Optional target process name to focus on click (e.g. "Cursor", "Weixin").
    pub click_process: Option<String>,
    /// Whether this item represents an active alert (e.g. due todo, error, unread, stock spike).
    pub alert: bool,
}

impl DisplayItem {
    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        for s in &self.spans {
            out.push_str(&s.text);
        }
        out
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModuleSnapshot {
    pub module: ModuleId,
    pub badge: String,
    pub badge_color: u32,
    pub items: Vec<DisplayItem>,
    pub has_active_work: bool,
    pub unread_count: u32,
    pub updated_at_ms: u64,
}

impl ModuleSnapshot {
    pub fn empty(module: ModuleId) -> Self {
        Self {
            module,
            badge: module.badge_label().to_string(),
            badge_color: module.default_badge_color(),
            items: Vec::new(),
            has_active_work: false,
            unread_count: 0,
            updated_at_ms: 0,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InterruptEvent {
    pub module: ModuleId,
    pub badge: String,
    pub badge_color: u32,
    pub item: DisplayItem,
    /// Optional multiple items (e.g., periodic stock ticker broadcast across all watchlist stocks).
    #[serde(default)]
    pub items: Vec<DisplayItem>,
    pub duration_secs: u32,
    /// Optional priority override (0 = use module configured priority).
    #[serde(default)]
    pub priority_override: u32,
    pub play_sound: bool,
}

/// Shared cross-thread hub between background collectors, HTTP API, and UI thread.
pub struct StateHub {
    pub snapshots: RwLock<HashMap<ModuleId, ModuleSnapshot>>,
    pub pending_interrupts: RwLock<Vec<InterruptEvent>>,
}

impl StateHub {
    pub fn new() -> Arc<Self> {
        let mut map = HashMap::new();
        for m in ModuleId::ALL {
            map.insert(m, ModuleSnapshot::empty(m));
        }
        Arc::new(Self {
            snapshots: RwLock::new(map),
            pending_interrupts: RwLock::new(Vec::new()),
        })
    }

    pub fn update_snapshot(&self, snap: ModuleSnapshot) {
        if let Ok(mut guard) = self.snapshots.write() {
            guard.insert(snap.module, snap);
        }
    }

    pub fn push_interrupt(&self, ev: InterruptEvent) {
        if let Ok(mut guard) = self.pending_interrupts.write() {
            if guard.len() >= 12 {
                guard.remove(0);
            }
            guard.push(ev);
        }
    }

    pub fn drain_interrupts(&self) -> Vec<InterruptEvent> {
        if let Ok(mut guard) = self.pending_interrupts.write() {
            std::mem::take(&mut *guard)
        } else {
            Vec::new()
        }
    }

    pub fn snapshot_all(&self) -> HashMap<ModuleId, ModuleSnapshot> {
        if let Ok(guard) = self.snapshots.read() {
            guard.clone()
        } else {
            HashMap::new()
        }
    }
}
