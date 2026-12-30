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
    #[default]
    MarqueeIfOverflow,
    /// Concatenate all module items into a continuous horizontal ticker tape.
    ContinuousTicker,
    /// Never scroll horizontally; truncate with ellipsis.
    StaticEllipsis,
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
    pub allow_drag: bool,
    pub fps: u32,
}

impl Default for BarConfig {
    fn default() -> Self {
        Self {
            dock_mode: DockMode::Embedded,
            anchor: BarAnchor::LeftAuto,
            offset_x: 10,
            width: 360,
            height: 36,
            layout_mode: LayoutMode::Carousel,
            slot_count: 2,
            pinned_slot0: Some(ModuleId::Lyrics),
            pause_on_hover: true,
            hide_in_fullscreen: true,
            allow_drag: true,
            fps: 30,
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

/// Shared per-module playback & marquee scrolling settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ModulePlaybackConfig {
    pub enabled: bool,
    pub order: u32,
    pub include_in_carousel: bool,
    pub dwell_secs: u32,
    pub scroll_style: ScrollStyle,
    pub marquee_enabled: bool,
    pub marquee_speed_px_s: f32,
    pub marquee_pause_ms: u32,
    pub item_cycle_secs: u32,
    pub skip_when_empty: bool,
    pub interrupt_on_event: bool,
    pub interrupt_secs: u32,
}

impl Default for ModulePlaybackConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            order: 1,
            include_in_carousel: true,
            dwell_secs: 10,
            scroll_style: ScrollStyle::MarqueeIfOverflow,
            marquee_enabled: true,
            marquee_speed_px_s: 38.0,
            marquee_pause_ms: 1000,
            item_cycle_secs: 5,
            skip_when_empty: true,
            interrupt_on_event: false,
            interrupt_secs: 8,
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
                dwell_secs: 15,
                marquee_speed_px_s: 36.0,
                marquee_pause_ms: 1200,
                skip_when_empty: true,
                interrupt_on_event: false,
                interrupt_secs: 0,
                ..Default::default()
            },
            show_translation: true,
            lyric_offset_ms: 0,
            prefer_netease_only: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct StockModuleConfig {
    #[serde(flatten)]
    pub playback: ModulePlaybackConfig,
    pub symbols: Vec<String>,
    pub aliases: BTreeMap<String, String>,
    pub color_scheme: StockColorScheme,
    pub refresh_secs: u32,
}

impl Default for StockModuleConfig {
    fn default() -> Self {
        let mut aliases = BTreeMap::new();
        aliases.insert("sh000001".to_string(), "上证".to_string());
        aliases.insert("sz399001".to_string(), "深证".to_string());
        aliases.insert("hk00700".to_string(), "腾讯".to_string());
        aliases.insert("usNVDA".to_string(), "英伟达".to_string());
        Self {
            playback: ModulePlaybackConfig {
                order: 2,
                dwell_secs: 12,
                scroll_style: ScrollStyle::ContinuousTicker,
                marquee_speed_px_s: 44.0,
                marquee_pause_ms: 600,
                item_cycle_secs: 4,
                skip_when_empty: true,
                ..Default::default()
            },
            symbols: vec![
                "sh000001".to_string(),
                "sz399001".to_string(),
                "hk00700".to_string(),
                "usNVDA".to_string(),
            ],
            aliases,
            color_scheme: StockColorScheme::Cn,
            refresh_secs: 5,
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
    pub show_idle_tools: bool,
    pub active_window_secs: u64,
}

impl Default for AiTasksModuleConfig {
    fn default() -> Self {
        Self {
            playback: ModulePlaybackConfig {
                order: 3,
                dwell_secs: 12,
                marquee_speed_px_s: 38.0,
                item_cycle_secs: 5,
                skip_when_empty: true,
                interrupt_on_event: true,
                interrupt_secs: 8,
                ..Default::default()
            },
            watch_antigravity: true,
            watch_cursor: true,
            watch_qoder: true,
            watch_deepseek_harness: true,
            show_idle_tools: false,
            active_window_secs: 90,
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
}

impl Default for TodoModuleConfig {
    fn default() -> Self {
        Self {
            playback: ModulePlaybackConfig {
                order: 5,
                dwell_secs: 8,
                marquee_speed_px_s: 36.0,
                item_cycle_secs: 5,
                skip_when_empty: false,
                interrupt_on_event: true,
                interrupt_secs: 15,
                ..Default::default()
            },
            play_sound_on_due: true,
            show_completed: false,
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

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub bar: BarConfig,
    pub appearance: AppearanceConfig,
    pub scroll: ScrollConfig,
    pub modules: ModulesConfig,
    pub local_api: LocalApiConfig,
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
        self.modules.stock.refresh_secs = self.modules.stock.refresh_secs.clamp(2, 300);
        self.modules.wechat.max_preview_chars = self.modules.wechat.max_preview_chars.clamp(8, 120);
        for m in ModuleId::ALL {
            let p = self.playback_mut(m);
            p.dwell_secs = p.dwell_secs.clamp(2, 300);
            p.marquee_speed_px_s = p.marquee_speed_px_s.clamp(10.0, 160.0);
            p.marquee_pause_ms = p.marquee_pause_ms.clamp(0, 5000);
            p.item_cycle_secs = p.item_cycle_secs.clamp(2, 120);
            p.interrupt_secs = p.interrupt_secs.clamp(0, 120);
        }
    }

    pub fn load_or_create(path: &Path) -> Self {
        if let Ok(content) = fs::read_to_string(path) {
            if let Ok(mut cfg) = toml::from_str::<AppConfig>(&content) {
                cfg.sanitize();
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
    // Portable mode: config.toml next to exe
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrip_preserves_per_module_scroll_settings() {
        let mut cfg = AppConfig::default();
        cfg.modules.stock.playback.dwell_secs = 22;
        cfg.modules.stock.playback.scroll_style = ScrollStyle::ContinuousTicker;
        cfg.modules.stock.playback.marquee_speed_px_s = 55.0;
        cfg.modules.lyrics.playback.marquee_enabled = false;
        cfg.bar.layout_mode = LayoutMode::MultiSlot;

        let serialized = toml::to_string_pretty(&cfg).expect("serialize");
        let parsed: AppConfig = toml::from_str(&serialized).expect("deserialize");
        assert_eq!(parsed.modules.stock.playback.dwell_secs, 22);
        assert_eq!(
            parsed.modules.stock.playback.scroll_style,
            ScrollStyle::ContinuousTicker
        );
        assert!(!parsed.modules.lyrics.playback.marquee_enabled);
        assert_eq!(parsed.bar.layout_mode, LayoutMode::MultiSlot);
    }

    #[test]
    fn sanitize_clamps_extreme_values() {
        let mut cfg = AppConfig::default();
        cfg.bar.width = 50;
        cfg.bar.slot_count = 99;
        cfg.modules.lyrics.playback.marquee_speed_px_s = 999.0;
        cfg.sanitize();
        assert_eq!(cfg.bar.width, 160);
        assert_eq!(cfg.bar.slot_count, 3);
        assert_eq!(cfg.modules.lyrics.playback.marquee_speed_px_s, 160.0);
    }
}
