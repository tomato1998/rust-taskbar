use crate::model::ModuleId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DockMode {
    #[default]
    Embedded,
    Overlay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BarAnchor {
    #[default]
    LeftAuto,
    RightBeforeTray,
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutMode {
    #[default]
    Carousel,
    MultiSlot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransitionStyle {
    #[default]
    SlideUp,
    Fade,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScrollStyle {
    /// Scroll horizontally only when rendered text is wider than the viewport.
    MarqueeIfOverflow,
    /// Concatenate all module items into a continuous horizontal ticker tape.
    ContinuousTicker,
    /// Never scroll horizontally; show directly and clip cleanly if overflowing.
    #[default]
    StaticEllipsis,
}

/// Controls when a module is eligible to occupy the taskbar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModuleDisplayMode {
    /// Stay visible whenever active content exists (e.g. Lyrics while music plays, AI while running);
    /// hide automatically when idle/empty.
    #[default]
    AlwaysWhenActive,
    /// Never show while idle; ONLY show for `notify_secs` seconds when an event/alert fires
    /// (ideal for WeChat, Todo due reminders, Stock alerts/periodic ticks, or Lyrics as song-change event).
    EventOnly,
    /// Always participate in regular carousel rotation when enabled and non-empty.
    Carousel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StockColorScheme {
    /// Red up, Green down (China A-share convention)
    #[default]
    Cn,
    /// Green up, Red down (US/Global convention)
    Us,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrivacyMode {
    #[default]
    Full,
    SenderOnly,
    CountOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    #[default]
    Auto,
    Dark,
    Light,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct BarConfig {
    pub dock_mode: DockMode,
    pub anchor: BarAnchor,
    pub offset_x: i32,
    pub width: i32,
    pub height: i32,
    pub layout_mode: LayoutMode,
    pub slot_count: usize,
    pub pinned_slot0: Option<ModuleId>,
    pub pause_on_hover: bool,
    pub hide_in_fullscreen: bool,
    /// Automatically hide the bar surface when no module has active content or notifications.
    pub hide_when_idle: bool,
    pub allow_drag: bool,
    pub fps: u32,
}

impl Default for BarConfig {
    fn default() -> Self {
        Self {
            dock_mode: DockMode::Embedded,
            anchor: BarAnchor::LeftAuto,
            offset_x: 10,
            width: 380,
            height: 36,
            layout_mode: LayoutMode::Carousel,
            slot_count: 2,
            pinned_slot0: Some(ModuleId::Lyrics),
            pause_on_hover: true,
            hide_in_fullscreen: true,
            hide_when_idle: true,
            allow_drag: true,
            fps: 60,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppearanceConfig {
    pub theme: ThemeMode,
    pub font_family: String,
    pub font_size: f32,
    pub bg_opacity: u8,
    pub corner_radius: f32,
    pub show_module_badge: bool,
    pub bg_color: String,
    pub border_color: String,
    pub accent_color: String,
}

impl Default for AppearanceConfig {
    fn default() -> Self {
        Self {
            theme: ThemeMode::Auto,
            font_family: "Microsoft YaHei UI".to_string(),
            font_size: 13.0,
            bg_opacity: 0,
            corner_radius: 8.0,
            show_module_badge: true,
            bg_color: "#1B1E28".to_string(),
            border_color: "#3A4256".to_string(),
            accent_color: "#0078D4".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ScrollConfig {
    pub carousel_enabled: bool,
    pub transition: TransitionStyle,
    pub transition_ms: u32,
}

impl Default for ScrollConfig {
    fn default() -> Self {
        Self {
            carousel_enabled: true,
            transition: TransitionStyle::SlideUp,
            transition_ms: 240,
        }
    }
}

/// Shared per-module priority, display policy, notification duration & marquee scrolling settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ModulePlaybackConfig {
    pub enabled: bool,
    pub order: u32,
    /// Display priority (1..=100, higher wins when multiple modules are active simultaneously).
    pub priority: u32,
    /// Controls whether this module stays persistent while active, only pops up on events, or rotates.
    pub display_mode: ModuleDisplayMode,
    /// How long (in seconds) an event notification from this module stays on screen.
    pub notify_secs: u32,
    pub include_in_carousel: bool,
    pub dwell_secs: u32,
    pub scroll_style: ScrollStyle,
    pub marquee_enabled: bool,
    pub marquee_speed_px_s: f32,
    pub marquee_pause_ms: u32,
    pub item_cycle_secs: u32,
    pub skip_when_empty: bool,
    pub interrupt_on_event: bool,
    /// Legacy alias kept for backwards-compatible TOML files; mirrored with `notify_secs`.
    pub interrupt_secs: u32,
}

impl Default for ModulePlaybackConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            order: 1,
            priority: 50,
            display_mode: ModuleDisplayMode::AlwaysWhenActive,
            notify_secs: 10,
            include_in_carousel: true,
            dwell_secs: 10,
            scroll_style: ScrollStyle::StaticEllipsis,
            marquee_enabled: false,
            marquee_speed_px_s: 38.0,
            marquee_pause_ms: 1000,
            item_cycle_secs: 5,
            skip_when_empty: true,
            interrupt_on_event: true,
            interrupt_secs: 10,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LyricsModuleConfig {
    #[serde(flatten)]
    pub playback: ModulePlaybackConfig,
    pub show_translation: bool,
    pub lyric_offset_ms: i64,
    pub prefer_netease_only: bool,
}

impl Default for LyricsModuleConfig {
    fn default() -> Self {
        Self {
            playback: ModulePlaybackConfig {
                order: 1,
                priority: 90,
                display_mode: ModuleDisplayMode::AlwaysWhenActive,
                notify_secs: 10,
                dwell_secs: 15,
                marquee_speed_px_s: 36.0,
                marquee_pause_ms: 1200,
                skip_when_empty: true,
                interrupt_on_event: true,
                interrupt_secs: 10,
                ..Default::default()
            },
            show_translation: true,
            lyric_offset_ms: 0,
            prefer_netease_only: false,
        }
    }
}

/// Per-stock monitoring & volatility alert rule.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StockWatchItem {
    pub symbol: String,
    pub alias: String,
    pub enabled: bool,
    pub alert_enabled: bool,
    /// Sliding time window in seconds (e.g. 60s or 180s) for intra-window volatility alerts.
    pub alert_window_secs: u32,
    /// Trigger alert when price % swings >= this value inside `alert_window_secs` (0 = disabled).
    pub alert_delta_pct: f64,
    /// Trigger alert when daily |change_pct| >= this value (0 = disabled).
    pub alert_abs_pct: f64,
    /// Trigger alert when price >= this value (0 = disabled).
    pub alert_price_high: f64,
    /// Trigger alert when price <= this value (0 = disabled).
    pub alert_price_low: f64,
}

impl Default for StockWatchItem {
    fn default() -> Self {
        Self {
            symbol: String::new(),
            alias: String::new(),
            enabled: true,
            alert_enabled: true,
            alert_window_secs: 120,
            alert_delta_pct: 0.6,
            alert_abs_pct: 2.5,
            alert_price_high: 0.0,
            alert_price_low: 0.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct StockModuleConfig {
    #[serde(flatten)]
    pub playback: ModulePlaybackConfig,
    /// Per-stock monitoring rules (symbol, alias, sliding-window volatility & price alerts).
    pub watch_list: Vec<StockWatchItem>,
    /// Legacy symbol list kept synced for backwards compatibility.
    pub symbols: Vec<String>,
    /// Legacy alias map kept synced for backwards compatibility.
    pub aliases: BTreeMap<String, String>,
    pub color_scheme: StockColorScheme,
    pub refresh_secs: u32,
    /// Maximum number of stocks shown side-by-side per static batch before swapping to the next batch.
    pub display_batch_size: usize,
    /// Hide stocks whose market (A-share / HK / US) is currently closed during persistent taskbar display.
    pub hide_when_market_closed: bool,
    /// Optional periodic broadcast interval (0 = disabled; persistent display shows open markets when no music plays).
    pub periodic_interval_secs: u32,
    /// Fallback daily abs% threshold for legacy configs.
    pub alert_abs_pct: f64,
    /// Fallback short-term delta% threshold for legacy configs.
    pub alert_delta_pct: f64,
    /// Legacy watched alert symbols list.
    pub alert_symbols: Vec<String>,
    /// Independent font family for stock ticker (empty = inherit global font).
    pub font_family: String,
    /// Independent font size in DIP for stock ticker (0 = inherit global font size).
    pub font_size: f32,
    /// Custom hex color for rising quotes (e.g. "#D92D20" vivid crimson).
    pub up_color: String,
    /// Custom hex color for falling quotes (e.g. "#047857" vivid emerald).
    pub down_color: String,
    /// Custom hex color for flat quotes.
    pub flat_color: String,
    /// Custom hex color for stock symbol/name (empty = follow taskbar theme).
    pub name_color: String,
}

impl Default for StockModuleConfig {
    fn default() -> Self {
        let watch_list = vec![
            StockWatchItem {
                symbol: "sh000001".to_string(),
                alias: "上证".to_string(),
                alert_window_secs: 180,
                alert_delta_pct: 0.5,
                alert_abs_pct: 1.5,
                ..Default::default()
            },
            StockWatchItem {
                symbol: "sz399001".to_string(),
                alias: "深证".to_string(),
                alert_window_secs: 180,
                alert_delta_pct: 0.6,
                alert_abs_pct: 2.0,
                ..Default::default()
            },
            StockWatchItem {
                symbol: "hk00700".to_string(),
                alias: "腾讯".to_string(),
                alert_window_secs: 120,
                alert_delta_pct: 0.8,
                alert_abs_pct: 2.5,
                ..Default::default()
            },
            StockWatchItem {
                symbol: "usNVDA".to_string(),
                alias: "英伟达".to_string(),
                alert_window_secs: 120,
                alert_delta_pct: 1.0,
                alert_abs_pct: 3.0,
                ..Default::default()
            },
        ];
        let mut aliases = BTreeMap::new();
        for w in &watch_list {
            if !w.alias.is_empty() {
                aliases.insert(w.symbol.clone(), w.alias.clone());
            }
        }
        let symbols: Vec<String> = watch_list.iter().map(|w| w.symbol.clone()).collect();
        Self {
            playback: ModulePlaybackConfig {
                order: 2,
                priority: 70,
                display_mode: ModuleDisplayMode::AlwaysWhenActive,
                notify_secs: 15,
                dwell_secs: 12,
                scroll_style: ScrollStyle::StaticEllipsis,
                marquee_enabled: false,
                marquee_speed_px_s: 44.0,
                marquee_pause_ms: 600,
                item_cycle_secs: 5,
                skip_when_empty: true,
                interrupt_on_event: true,
                interrupt_secs: 15,
                ..Default::default()
            },
            watch_list,
            symbols,
            aliases,
            color_scheme: StockColorScheme::Cn,
            refresh_secs: 10,
            display_batch_size: 2,
            hide_when_market_closed: true,
            periodic_interval_secs: 0,
            alert_abs_pct: 2.0,
            alert_delta_pct: 0.5,
            alert_symbols: Vec::new(),
            font_family: String::new(),
            font_size: 0.0,
            up_color: "#D92D20".to_string(),
            down_color: "#047857".to_string(),
            flat_color: "#475569".to_string(),
            name_color: String::new(),
        }
    }
}

impl StockModuleConfig {
    /// Ensures `watch_list` is populated from legacy `symbols`/`aliases` when needed and keeps them synced.
    pub fn sync_watch_list(&mut self) {
        if self.watch_list.is_empty() && !self.symbols.is_empty() {
            for sym in &self.symbols {
                let s = sym.trim();
                if s.is_empty() {
                    continue;
                }
                let watch_alert = self.alert_symbols.is_empty()
                    || self
                        .alert_symbols
                        .iter()
                        .any(|a| a.trim().eq_ignore_ascii_case(s));
                self.watch_list.push(StockWatchItem {
                    symbol: s.to_string(),
                    alias: self.aliases.get(s).cloned().unwrap_or_default(),
                    enabled: true,
                    alert_enabled: watch_alert,
                    alert_window_secs: 120,
                    alert_delta_pct: self.alert_delta_pct.max(0.0),
                    alert_abs_pct: self.alert_abs_pct.max(0.0),
                    alert_price_high: 0.0,
                    alert_price_low: 0.0,
                });
            }
        }
        self.watch_list.retain(|w| !w.symbol.trim().is_empty());
        for w in &mut self.watch_list {
            w.symbol = w.symbol.trim().to_string();
            w.alias = w.alias.trim().to_string();
            w.alert_window_secs = w.alert_window_secs.clamp(10, 3600);
            w.alert_delta_pct = w.alert_delta_pct.clamp(0.0, 30.0);
            w.alert_abs_pct = w.alert_abs_pct.clamp(0.0, 50.0);
            w.alert_price_high = w.alert_price_high.max(0.0);
            w.alert_price_low = w.alert_price_low.max(0.0);
        }
        self.symbols = self
            .watch_list
            .iter()
            .filter(|w| w.enabled)
            .map(|w| w.symbol.clone())
            .collect();
        self.aliases.clear();
        for w in &self.watch_list {
            if !w.alias.is_empty() {
                self.aliases.insert(w.symbol.clone(), w.alias.clone());
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AiTasksModuleConfig {
    #[serde(flatten)]
    pub playback: ModulePlaybackConfig,
    pub watch_antigravity: bool,
    pub watch_cursor: bool,
    pub watch_qoder: bool,
    pub watch_deepseek_harness: bool,
    pub watch_t3code: bool,
    pub show_idle_tools: bool,
    pub show_thinking: bool,
    pub show_quota: bool,
    pub active_window_secs: u64,
}

impl Default for AiTasksModuleConfig {
    fn default() -> Self {
        Self {
            playback: ModulePlaybackConfig {
                order: 3,
                priority: 80,
                display_mode: ModuleDisplayMode::EventOnly,
                notify_secs: 15,
                dwell_secs: 12,
                marquee_speed_px_s: 38.0,
                item_cycle_secs: 5,
                skip_when_empty: true,
                interrupt_on_event: true,
                interrupt_secs: 15,
                ..Default::default()
            },
            watch_antigravity: true,
            watch_cursor: true,
            watch_qoder: true,
            watch_deepseek_harness: true,
            watch_t3code: true,
            show_idle_tools: false,
            show_thinking: false,
            show_quota: false,
            active_window_secs: 15,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WeChatModuleConfig {
    #[serde(flatten)]
    pub playback: ModulePlaybackConfig,
    pub privacy_mode: PrivacyMode,
    pub max_preview_chars: usize,
    pub auto_expire_mins: u32,
}

impl Default for WeChatModuleConfig {
    fn default() -> Self {
        Self {
            playback: ModulePlaybackConfig {
                order: 4,
                priority: 95,
                display_mode: ModuleDisplayMode::EventOnly,
                notify_secs: 10,
                dwell_secs: 8,
                marquee_speed_px_s: 40.0,
                skip_when_empty: true,
                interrupt_on_event: true,
                interrupt_secs: 10,
                ..Default::default()
            },
            privacy_mode: PrivacyMode::Full,
            max_preview_chars: 36,
            auto_expire_mins: 30,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TodoModuleConfig {
    #[serde(flatten)]
    pub playback: ModulePlaybackConfig,
    pub play_sound_on_due: bool,
    pub show_completed: bool,
    /// Start reminding N minutes before due_at (0 = only at exact due time).
    pub remind_before_mins: u32,
}

impl Default for TodoModuleConfig {
    fn default() -> Self {
        Self {
            playback: ModulePlaybackConfig {
                order: 5,
                priority: 50,
                display_mode: ModuleDisplayMode::AlwaysWhenActive,
                notify_secs: 20,
                dwell_secs: 8,
                marquee_speed_px_s: 36.0,
                item_cycle_secs: 5,
                skip_when_empty: true,
                interrupt_on_event: true,
                interrupt_secs: 20,
                ..Default::default()
            },
            play_sound_on_due: true,
            show_completed: false,
            remind_before_mins: 5,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ModulesConfig {
    pub lyrics: LyricsModuleConfig,
    pub stock: StockModuleConfig,
    pub ai_tasks: AiTasksModuleConfig,
    pub wechat: WeChatModuleConfig,
    pub todo: TodoModuleConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalApiConfig {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    pub auth_token: String,
}

impl Default for LocalApiConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            host: "127.0.0.1".to_string(),
            port: 17329,
            auth_token: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// Schema version: 0/1 = legacy v0.1, 2 = v0.2 priority/event-driven defaults.
    pub config_version: u32,
    pub bar: BarConfig,
    pub appearance: AppearanceConfig,
    pub scroll: ScrollConfig,
    pub modules: ModulesConfig,
    pub local_api: LocalApiConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            config_version: 5,
            bar: BarConfig::default(),
            appearance: AppearanceConfig::default(),
            scroll: ScrollConfig::default(),
            modules: ModulesConfig::default(),
            local_api: LocalApiConfig::default(),
        }
    }
}

impl AppConfig {
    pub fn playback(&self, module: ModuleId) -> &ModulePlaybackConfig {
        match module {
            ModuleId::Lyrics => &self.modules.lyrics.playback,
            ModuleId::Stock => &self.modules.stock.playback,
            ModuleId::AiTasks => &self.modules.ai_tasks.playback,
            ModuleId::WeChat => &self.modules.wechat.playback,
            ModuleId::Todo => &self.modules.todo.playback,
        }
    }

    pub fn playback_mut(&mut self, module: ModuleId) -> &mut ModulePlaybackConfig {
        match module {
            ModuleId::Lyrics => &mut self.modules.lyrics.playback,
            ModuleId::Stock => &mut self.modules.stock.playback,
            ModuleId::AiTasks => &mut self.modules.ai_tasks.playback,
            ModuleId::WeChat => &mut self.modules.wechat.playback,
            ModuleId::Todo => &mut self.modules.todo.playback,
        }
    }

    pub fn ordered_modules(&self) -> Vec<ModuleId> {
        let mut list = ModuleId::ALL.to_vec();
        list.sort_by_key(|m| self.playback(*m).order);
        list
    }

    pub fn sanitize(&mut self) {
        self.bar.width = self.bar.width.clamp(160, 1200);
        self.bar.height = self.bar.height.clamp(22, 48);
        self.bar.slot_count = self.bar.slot_count.clamp(1, 3);
        self.bar.fps = if self.bar.fps >= 45 { 60 } else { 30 };
        self.appearance.font_size = self.appearance.font_size.clamp(10.0, 22.0);
        self.appearance.corner_radius = self.appearance.corner_radius.clamp(0.0, 20.0);
        self.scroll.transition_ms = self.scroll.transition_ms.clamp(0, 800);
        self.modules.stock.refresh_secs = self.modules.stock.refresh_secs.clamp(3, 300);
        self.modules.stock.display_batch_size = self.modules.stock.display_batch_size.clamp(1, 6);
        self.modules.stock.sync_watch_list();
        self.modules.stock.periodic_interval_secs =
            self.modules.stock.periodic_interval_secs.min(86400);
        self.modules.stock.alert_abs_pct = self.modules.stock.alert_abs_pct.clamp(0.0, 50.0);
        self.modules.stock.alert_delta_pct = self.modules.stock.alert_delta_pct.clamp(0.0, 30.0);
        if self.modules.stock.font_size > 0.0 {
            self.modules.stock.font_size = self.modules.stock.font_size.clamp(10.0, 22.0);
        }
        self.modules.wechat.max_preview_chars = self.modules.wechat.max_preview_chars.clamp(8, 120);
        self.modules.todo.remind_before_mins = self.modules.todo.remind_before_mins.min(180);
        for m in ModuleId::ALL {
            let p = self.playback_mut(m);
            p.priority = p.priority.clamp(1, 100);
            p.notify_secs = p.notify_secs.clamp(2, 300);
            p.interrupt_secs = p.notify_secs;
            p.dwell_secs = p.dwell_secs.clamp(2, 300);
            p.marquee_speed_px_s = p.marquee_speed_px_s.clamp(10.0, 160.0);
            p.marquee_pause_ms = p.marquee_pause_ms.clamp(0, 5000);
            p.item_cycle_secs = p.item_cycle_secs.clamp(2, 120);
        }
    }

    pub fn load_or_create(path: &Path) -> Self {
        if let Ok(content) = fs::read_to_string(path) {
            if let Ok(mut cfg) = toml::from_str::<AppConfig>(&content) {
                let mut migrated = false;
                if !content.contains("config_version") || cfg.config_version < 2 {
                    cfg.bar.hide_when_idle = true;
                    cfg.modules.wechat.playback.display_mode = ModuleDisplayMode::EventOnly;
                    cfg.modules.wechat.playback.priority = 95;
                    cfg.modules.wechat.playback.notify_secs = 10;
                    cfg.modules.todo.playback.display_mode = ModuleDisplayMode::EventOnly;
                    cfg.modules.todo.playback.priority = 90;
                    cfg.modules.todo.playback.notify_secs = 20;
                    cfg.modules.ai_tasks.playback.display_mode = ModuleDisplayMode::AlwaysWhenActive;
                    cfg.modules.ai_tasks.playback.priority = 80;
                    cfg.modules.stock.playback.display_mode = ModuleDisplayMode::EventOnly;
                    cfg.modules.stock.playback.priority = 70;
                    cfg.modules.stock.playback.notify_secs = 15;
                    cfg.modules.lyrics.playback.display_mode = ModuleDisplayMode::AlwaysWhenActive;
                    cfg.modules.lyrics.playback.priority = 50;
                    migrated = true;
                }
                if cfg.config_version < 3 {
                    cfg.bar.fps = 60;
                    if cfg.modules.ai_tasks.active_window_secs >= 60 {
                        cfg.modules.ai_tasks.active_window_secs = 15;
                    }
                    migrated = true;
                }
                if cfg.config_version < 4 {
                    for m in ModuleId::ALL {
                        let p = cfg.playback_mut(m);
                        p.marquee_enabled = false;
                        p.scroll_style = ScrollStyle::StaticEllipsis;
                    }
                    cfg.modules.stock.display_batch_size = 2;
                    cfg.modules.ai_tasks.show_thinking = false;
                    cfg.modules.ai_tasks.show_quota = false;
                    migrated = true;
                }
                if cfg.config_version < 5 {
                    // Two-tier model: Persistent (Lyrics 90 > Stock 70 > Todo 50) vs Notifications (WeChat, AI, Stock Alerts, Todo Due)
                    cfg.modules.lyrics.playback.display_mode = ModuleDisplayMode::AlwaysWhenActive;
                    cfg.modules.lyrics.playback.priority = 90;
                    cfg.modules.stock.playback.display_mode = ModuleDisplayMode::AlwaysWhenActive;
                    cfg.modules.stock.playback.priority = 70;
                    cfg.modules.stock.hide_when_market_closed = true;
                    cfg.modules.stock.periodic_interval_secs = 0;
                    cfg.modules.todo.playback.display_mode = ModuleDisplayMode::AlwaysWhenActive;
                    cfg.modules.todo.playback.priority = 50;
                    cfg.modules.ai_tasks.playback.display_mode = ModuleDisplayMode::EventOnly;
                    cfg.modules.wechat.playback.display_mode = ModuleDisplayMode::EventOnly;
                    cfg.config_version = 5;
                    migrated = true;
                }
                cfg.sanitize();
                if migrated {
                    let _ = cfg.save_to_path(path);
                }
                return cfg;
            }
        }
        let mut cfg = AppConfig::default();
        cfg.sanitize();
        let _ = cfg.save_to_path(path);
        cfg
    }

    pub fn save_to_path(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("创建配置目录失败: {e}"))?;
        }
        let text = toml::to_string_pretty(self).map_err(|e| format!("序列化配置失败: {e}"))?;
        fs::write(path, text).map_err(|e| format!("保存配置失败: {e}"))
    }

    pub fn export_to_path(&self, path: &Path) -> Result<(), String> {
        self.save_to_path(path)
    }

    pub fn import_from_path(path: &Path) -> Result<Self, String> {
        let content = fs::read_to_string(path).map_err(|e| format!("读取配置失败: {e}"))?;
        let mut cfg: AppConfig =
            toml::from_str(&content).map_err(|e| format!("解析 TOML 失败: {e}"))?;
        cfg.sanitize();
        Ok(cfg)
    }
}

pub fn resolve_data_dir(custom_config: Option<&Path>) -> PathBuf {
    if let Some(cfg_path) = custom_config {
        if let Some(parent) = cfg_path.parent() {
            if !parent.as_os_str().is_empty() {
                return parent.to_path_buf();
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            if dir.join("config.toml").exists() {
                return dir.to_path_buf();
            }
        }
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        return PathBuf::from(appdata).join("rust-taskbar");
    }
    PathBuf::from(".")
}

pub fn resolve_config_path(custom_config: Option<&Path>) -> PathBuf {
    if let Some(p) = custom_config {
        return p.to_path_buf();
    }
    resolve_data_dir(None).join("config.toml")
}

pub fn parse_hex_rgb(s: &str, fallback: (u8, u8, u8)) -> (u8, u8, u8) {
    let hex = s.trim().trim_start_matches('#');
    if hex.len() != 6 {
        return fallback;
    }
    let r = u8::from_str_radix(&hex[0..2], 16);
    let g = u8::from_str_radix(&hex[2..4], 16);
    let b = u8::from_str_radix(&hex[4..6], 16);
    match (r, g, b) {
        (Ok(r), Ok(g), Ok(b)) => (r, g, b),
        _ => fallback,
    }
}

pub fn format_hex_rgb(r: u8, g: u8, b: u8) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrip_preserves_per_module_priority_and_stock_colors() {
        let mut cfg = AppConfig::default();
        cfg.modules.wechat.playback.priority = 98;
        cfg.modules.wechat.playback.display_mode = ModuleDisplayMode::EventOnly;
        cfg.modules.wechat.playback.notify_secs = 14;
        cfg.modules.stock.periodic_interval_secs = 240;
        cfg.modules.stock.up_color = "#E11D48".to_string();
        cfg.modules.stock.font_family = "Consolas".to_string();

        let serialized = toml::to_string_pretty(&cfg).expect("serialize");
        let parsed: AppConfig = toml::from_str(&serialized).expect("deserialize");
        assert_eq!(parsed.modules.wechat.playback.priority, 98);
        assert_eq!(
            parsed.modules.wechat.playback.display_mode,
            ModuleDisplayMode::EventOnly
        );
        assert_eq!(parsed.modules.wechat.playback.notify_secs, 14);
        assert_eq!(parsed.modules.stock.periodic_interval_secs, 240);
        assert_eq!(parsed.modules.stock.up_color, "#E11D48");
        assert_eq!(parsed.modules.stock.font_family, "Consolas");
    }

    #[test]
    fn sanitize_clamps_extreme_values() {
        let mut cfg = AppConfig::default();
        cfg.bar.width = 50;
        cfg.bar.slot_count = 99;
        cfg.modules.lyrics.playback.priority = 999;
        cfg.modules.lyrics.playback.marquee_speed_px_s = 999.0;
        cfg.sanitize();
        assert_eq!(cfg.bar.width, 160);
        assert_eq!(cfg.bar.slot_count, 3);
        assert_eq!(cfg.modules.lyrics.playback.priority, 100);
        assert_eq!(cfg.modules.lyrics.playback.marquee_speed_px_s, 160.0);
    }
}
