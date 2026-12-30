use crate::config::{AppConfig, LayoutMode, ScrollStyle, TransitionStyle};
use crate::model::{DisplayItem, InterruptEvent, ModuleId, ModuleSnapshot, SpanTone, TextSpan};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarqueePhase {
    StartPause,
    Scrolling,
    EndPause,
}

#[derive(Debug, Clone)]
pub struct SlotState {
    pub current_module: ModuleId,
    pub prev_module: Option<ModuleId>,
    pub dwell_elapsed_sec: f64,
    pub item_index: usize,
    pub item_elapsed_sec: f64,
    pub transition_elapsed_sec: f64,
    pub marquee_offset_px: f32,
    pub marquee_phase: MarqueePhase,
    pub marquee_pause_sec: f64,
    /// Last measured full content width (updated by renderer).
    pub last_content_width: f32,
    /// Last viewport width (updated by renderer).
    pub last_viewport_width: f32,
    /// Text signature to reset marquee when item text changes.
    pub last_text_sig: u64,
}

impl SlotState {
    pub fn new(module: ModuleId) -> Self {
        Self {
            current_module: module,
            prev_module: None,
            dwell_elapsed_sec: 0.0,
            item_index: 0,
            item_elapsed_sec: 0.0,
            transition_elapsed_sec: 999.0,
            marquee_offset_px: 0.0,
            marquee_phase: MarqueePhase::StartPause,
            marquee_pause_sec: 0.0,
            last_content_width: 0.0,
            last_viewport_width: 0.0,
            last_text_sig: 0,
        }
    }

    pub fn reset_marquee(&mut self) {
        self.marquee_offset_px = 0.0;
        self.marquee_phase = MarqueePhase::StartPause;
        self.marquee_pause_sec = 0.0;
    }

    pub fn switch_to(&mut self, next: ModuleId) {
        if next != self.current_module {
            self.prev_module = Some(self.current_module);
            self.current_module = next;
            self.transition_elapsed_sec = 0.0;
        }
        self.dwell_elapsed_sec = 0.0;
        self.item_index = 0;
        self.item_elapsed_sec = 0.0;
        self.reset_marquee();
    }
}

#[derive(Debug, Clone)]
pub struct ActiveInterrupt {
    pub event: InterruptEvent,
    pub remaining_sec: f64,
    pub marquee_offset_px: f32,
    pub marquee_phase: MarqueePhase,
    pub marquee_pause_sec: f64,
    pub last_content_width: f32,
    pub last_viewport_width: f32,
}

/// Resolved visual frame for a single display slot.
#[derive(Debug, Clone)]
pub struct ResolvedSlotFrame {
    pub module: ModuleId,
    pub badge: String,
    pub badge_color: u32,
    pub spans: Vec<TextSpan>,
    pub scroll_style: ScrollStyle,
    pub marquee_enabled: bool,
    pub marquee_offset_px: f32,
    pub transition_progress: f32,
    pub transition_style: TransitionStyle,
    pub is_interrupt: bool,
    pub pulse_phase: f32,
    pub active_dot: bool,
    pub click_process: Option<String>,
    pub ticker_loop_width_hint: bool,
}

pub struct DisplayEngine {
    pub snapshots: HashMap<ModuleId, ModuleSnapshot>,
    pub slots: Vec<SlotState>,
    pub active_interrupt: Option<ActiveInterrupt>,
    pub manual_paused: bool,
    pub hovered: bool,
    pub clock_sec: f64,
}

impl DisplayEngine {
    pub fn new(cfg: &AppConfig) -> Self {
        let mut snapshots = HashMap::new();
        for m in ModuleId::ALL {
            snapshots.insert(m, ModuleSnapshot::empty(m));
        }
        let mut engine = Self {
            snapshots,
            slots: Vec::new(),
            active_interrupt: None,
            manual_paused: false,
            hovered: false,
            clock_sec: 0.0,
        };
        engine.rebuild_slots(cfg);
        engine
    }

    pub fn rebuild_slots(&mut self, cfg: &AppConfig) {
        let desired = match cfg.bar.layout_mode {
            LayoutMode::Carousel => 1,
            LayoutMode::MultiSlot => cfg.bar.slot_count.clamp(2, 3),
        };
        let ordered = cfg.ordered_modules();
        let default_first = cfg
            .bar
            .pinned_slot0
            .unwrap_or_else(|| ordered.first().copied().unwrap_or(ModuleId::Lyrics));

        self.slots.clear();
        for i in 0..desired {
            let m = if i == 0 && cfg.bar.layout_mode == LayoutMode::MultiSlot {
                default_first
            } else {
                ordered
                    .get(i)
                    .copied()
                    .unwrap_or(ModuleId::Lyrics)
            };
            self.slots.push(SlotState::new(m));
        }
    }

    pub fn sync_snapshots(&mut self, snaps: HashMap<ModuleId, ModuleSnapshot>) {
        self.snapshots = snaps;
    }

    pub fn push_interrupt(&mut self, ev: InterruptEvent, cfg: &AppConfig) {
        let pb = cfg.playback(ev.module);
        if !pb.enabled || !pb.interrupt_on_event {
            return;
        }
        let dur = if ev.duration_secs > 0 {
            ev.duration_secs
        } else {
            pb.interrupt_secs
        };
        if dur == 0 {
            return;
        }
        self.active_interrupt = Some(ActiveInterrupt {
            event: ev,
            remaining_sec: dur as f64,
            marquee_offset_px: 0.0,
            marquee_phase: MarqueePhase::StartPause,
            marquee_pause_sec: 0.0,
            last_content_width: 0.0,
            last_viewport_width: 0.0,
        });
    }

    pub fn clear_interrupt(&mut self) {
        self.active_interrupt = None;
    }

    pub fn toggle_manual_pause(&mut self) -> bool {
        self.manual_paused = !self.manual_paused;
        self.manual_paused
    }

    /// Returns eligible modules in configured order for carousel slot `slot_idx`.
    pub fn carousel_candidates(&self, cfg: &AppConfig, slot_idx: usize) -> Vec<ModuleId> {
        let pinned = if cfg.bar.layout_mode == LayoutMode::MultiSlot {
            cfg.bar.pinned_slot0
        } else {
            None
        };
        if slot_idx == 0 {
            if let Some(p) = pinned {
                if cfg.playback(p).enabled {
                    return vec![p];
                }
            }
        }

        let mut list = Vec::new();
        for m in cfg.ordered_modules() {
            if Some(m) == pinned && slot_idx > 0 {
                continue;
            }
            let pb = cfg.playback(m);
            if !pb.enabled || !pb.include_in_carousel {
                continue;
            }
            let is_empty = self.snapshots.get(&m).is_none_or(|s| s.is_empty());
            if pb.skip_when_empty && is_empty {
                continue;
            }
            list.push(m);
        }

        // If every enabled module was skipped due to empty, fall back to any enabled module
        // so the bar shows a friendly idle indicator rather than going blank.
        if list.is_empty() {
            for m in cfg.ordered_modules() {
                if cfg.playback(m).enabled {
                    list.push(m);
                }
            }
        }
        list
    }

    pub fn step_module(&mut self, cfg: &AppConfig, delta: isize) {
        self.active_interrupt = None;
        let slot_idx = if cfg.bar.layout_mode == LayoutMode::MultiSlot && self.slots.len() > 1 {
            1
        } else {
            0
        };
        let candidates = self.carousel_candidates(cfg, slot_idx);
        if candidates.is_empty() || self.slots.is_empty() {
            return;
        }
        let slot = &mut self.slots[slot_idx];
        let cur_pos = candidates
            .iter()
            .position(|&m| m == slot.current_module)
            .unwrap_or(0) as isize;
        let len = candidates.len() as isize;
        let next_pos = (cur_pos + delta).rem_euclid(len) as usize;
        slot.switch_to(candidates[next_pos]);
    }

    pub fn jump_to_module(&mut self, module: ModuleId) {
        self.active_interrupt = None;
        if let Some(slot) = self.slots.first_mut() {
            slot.switch_to(module);
        }
    }

    pub fn step_item_in_slot(&mut self, slot_idx: usize) {
        if let Some(slot) = self.slots.get_mut(slot_idx) {
            let count = self
                .snapshots
                .get(&slot.current_module)
                .map_or(0, |s| s.items.len());
            if count > 1 {
                slot.item_index = (slot.item_index + 1) % count;
                slot.item_elapsed_sec = 0.0;
                slot.reset_marquee();
            }
        }
    }

    /// Advances timers, transitions, carousel switching, and marquee offsets by `dt` seconds.
    /// Returns `true` if the UI needs to repaint on this tick.
    #[cfg(test)]
    pub fn tick(&mut self, dt: f64, cfg: &AppConfig) -> bool {
        self.tick_scaled(dt, 1.0, cfg)
    }

    pub fn tick_scaled(&mut self, dt: f64, dpi_scale: f32, cfg: &AppConfig) -> bool {
        let dt = dt.clamp(0.0, 0.25);
        let s = dpi_scale.clamp(0.75, 4.0);
        self.clock_sec += dt;
        let paused = self.manual_paused || (self.hovered && cfg.bar.pause_on_hover);
        let mut dirty = false;

        // 1. Handle active priority interrupt first
        if let Some(ref mut intr) = self.active_interrupt {
            dirty = true; // pulse badge / marquee
            if !paused {
                intr.remaining_sec -= dt;
                let pb = cfg.playback(intr.event.module);
                if pb.marquee_enabled && intr.last_content_width > intr.last_viewport_width + 2.0 * s {
                    advance_marquee(
                        dt,
                        intr.last_content_width - intr.last_viewport_width,
                        pb.marquee_speed_px_s * s,
                        pb.marquee_pause_ms as f64 / 1000.0,
                        false,
                        &mut intr.marquee_offset_px,
                        &mut intr.marquee_phase,
                        &mut intr.marquee_pause_sec,
                    );
                }
            }
            if intr.remaining_sec <= 0.0 {
                self.active_interrupt = None;
            }
            return dirty;
        }

        // 2. Ensure slot count matches layout mode
        let desired_slots = match cfg.bar.layout_mode {
            LayoutMode::Carousel => 1,
            LayoutMode::MultiSlot => cfg.bar.slot_count.clamp(2, 3),
        };
        if self.slots.len() != desired_slots {
            self.rebuild_slots(cfg);
            dirty = true;
        }

        let trans_sec = (cfg.scroll.transition_ms as f64 / 1000.0).max(0.001);

        // 3. Advance each slot independently
        for slot_idx in 0..self.slots.len() {
            let candidates = self.carousel_candidates(cfg, slot_idx);
            let slot = &mut self.slots[slot_idx];

            // Advance transition animation even if hovered
            if slot.transition_elapsed_sec < trans_sec {
                slot.transition_elapsed_sec += dt;
                dirty = true;
            }

            if candidates.is_empty() {
                continue;
            }

            // If current module is no longer eligible (e.g., music stopped & skip_when_empty),
            // switch immediately to first eligible module.
            if !candidates.contains(&slot.current_module) {
                slot.switch_to(candidates[0]);
                dirty = true;
                continue;
            }

            let pb = cfg.playback(slot.current_module);
            let snap = self.snapshots.get(&slot.current_module);
            let item_count = snap.map_or(0, |s| s.items.len());
            if item_count > 0 && slot.item_index >= item_count {
                slot.item_index = 0;
            }

            // Active status dot breathing animation
            if snap.is_some_and(|s| s.has_active_work || s.unread_count > 0) {
                dirty = true;
            }

            if paused {
                continue;
            }

            // Advance per-module marquee scrolling
            let is_continuous = pb.scroll_style == ScrollStyle::ContinuousTicker;
            let should_scroll = pb.marquee_enabled
                && pb.scroll_style != ScrollStyle::StaticEllipsis
                && (is_continuous && slot.last_content_width > 20.0 * s
                    || slot.last_content_width > slot.last_viewport_width + 2.0 * s);
            if should_scroll {
                let overflow = if is_continuous {
                    slot.last_content_width + 36.0 * s
                } else {
                    (slot.last_content_width - slot.last_viewport_width).max(0.0)
                };
                if advance_marquee(
                    dt,
                    overflow,
                    pb.marquee_speed_px_s * s,
                    pb.marquee_pause_ms as f64 / 1000.0,
                    is_continuous,
                    &mut slot.marquee_offset_px,
                    &mut slot.marquee_phase,
                    &mut slot.marquee_pause_sec,
                ) {
                    dirty = true;
                }
            } else if slot.marquee_offset_px != 0.0 {
                slot.reset_marquee();
                dirty = true;
            }

            // Advance sub-item cycle when not in ContinuousTicker mode
            if !is_continuous && item_count > 1 {
                slot.item_elapsed_sec += dt;
                if slot.item_elapsed_sec >= pb.item_cycle_secs as f64 {
                    slot.item_elapsed_sec = 0.0;
                    slot.item_index = (slot.item_index + 1) % item_count;
                    slot.reset_marquee();
                    dirty = true;
                }
            }

            // Advance carousel dwell timer
            let allow_carousel = cfg.scroll.carousel_enabled && candidates.len() > 1;
            if allow_carousel {
                slot.dwell_elapsed_sec += dt;
                if slot.dwell_elapsed_sec >= pb.dwell_secs as f64 {
                    let cur_pos = candidates
                        .iter()
                        .position(|&m| m == slot.current_module)
                        .unwrap_or(0);
                    let next = candidates[(cur_pos + 1) % candidates.len()];
                    slot.switch_to(next);
                    dirty = true;
                }
            }
        }

        dirty
    }

    pub fn needs_animation_timer(&self, cfg: &AppConfig) -> bool {
        if self.active_interrupt.is_some() {
            return true;
        }
        let trans_sec = cfg.scroll.transition_ms as f64 / 1000.0;
        for slot in &self.slots {
            if slot.transition_elapsed_sec < trans_sec {
                return true;
            }
            let pb = cfg.playback(slot.current_module);
            if pb.marquee_enabled
                && pb.scroll_style != ScrollStyle::StaticEllipsis
                && (pb.scroll_style == ScrollStyle::ContinuousTicker
                    || slot.last_content_width > slot.last_viewport_width + 2.0)
            {
                return true;
            }
            if let Some(snap) = self.snapshots.get(&slot.current_module) {
                if snap.has_active_work || snap.unread_count > 0 {
                    return true;
                }
            }
        }
        false
    }

    /// Updates measured pixel widths from renderer and resets marquee if rendered text changed.
    pub fn report_slot_metrics(
        &mut self,
        slot_idx: usize,
        content_width: f32,
        viewport_width: f32,
        text_sig: u64,
        is_interrupt: bool,
    ) {
        if is_interrupt {
            if let Some(ref mut intr) = self.active_interrupt {
                intr.last_content_width = content_width;
                intr.last_viewport_width = viewport_width;
            }
            return;
        }
        if let Some(slot) = self.slots.get_mut(slot_idx) {
            slot.last_content_width = content_width;
            slot.last_viewport_width = viewport_width;
            if slot.last_text_sig != text_sig {
                slot.last_text_sig = text_sig;
                slot.reset_marquee();
            }
        }
    }

    pub fn resolve_frames(&self, cfg: &AppConfig) -> Vec<ResolvedSlotFrame> {
        let pulse = ((self.clock_sec * 3.6).sin() * 0.5 + 0.5) as f32;

        if let Some(ref intr) = self.active_interrupt {
            let pb = cfg.playback(intr.event.module);
            return vec![ResolvedSlotFrame {
                module: intr.event.module,
                badge: intr.event.badge.clone(),
                badge_color: intr.event.badge_color,
                spans: intr.event.item.spans.clone(),
                scroll_style: ScrollStyle::MarqueeIfOverflow,
                marquee_enabled: pb.marquee_enabled,
                marquee_offset_px: intr.marquee_offset_px,
                transition_progress: 1.0,
                transition_style: TransitionStyle::None,
                is_interrupt: true,
                pulse_phase: pulse,
                active_dot: true,
                click_process: intr.event.item.click_process.clone(),
                ticker_loop_width_hint: false,
            }];
        }

        let trans_sec = (cfg.scroll.transition_ms as f64 / 1000.0).max(0.001);
        let mut out = Vec::with_capacity(self.slots.len());
        for slot in &self.slots {
            let pb = cfg.playback(slot.current_module);
            let snap = self.snapshots.get(&slot.current_module);
            let (badge, badge_color, spans, active_dot, click_process, ticker_loop) =
                if let Some(s) = snap {
                    if s.items.is_empty() {
                        (
                            s.badge.clone(),
                            s.badge_color,
                            vec![TextSpan::secondary(idle_placeholder(slot.current_module))],
                            false,
                            None,
                            false,
                        )
                    } else if pb.scroll_style == ScrollStyle::ContinuousTicker {
                        let mut merged = Vec::new();
                        for (idx, it) in s.items.iter().enumerate() {
                            if idx > 0 {
                                merged.push(TextSpan::secondary("   ·   "));
                            }
                            merged.extend(it.spans.iter().cloned());
                        }
                        let proc_name = s.items.first().and_then(|i| i.click_process.clone());
                        (
                            s.badge.clone(),
                            s.badge_color,
                            merged,
                            s.has_active_work || s.unread_count > 0,
                            proc_name,
                            true,
                        )
                    } else {
                        let idx = slot.item_index.min(s.items.len() - 1);
                        let item: &DisplayItem = &s.items[idx];
                        (
                            s.badge.clone(),
                            s.badge_color,
                            item.spans.clone(),
                            s.has_active_work || s.unread_count > 0 || item.alert,
                            item.click_process.clone(),
                            false,
                        )
                    }
                } else {
                    (
                        slot.current_module.badge_label().to_string(),
                        slot.current_module.default_badge_color(),
                        vec![TextSpan::secondary(idle_placeholder(slot.current_module))],
                        false,
                        None,
                        false,
                    )
                };

            let tp = if cfg.scroll.transition == TransitionStyle::None {
                1.0
            } else {
                (slot.transition_elapsed_sec / trans_sec).clamp(0.0, 1.0) as f32
            };

            out.push(ResolvedSlotFrame {
                module: slot.current_module,
                badge,
                badge_color,
                spans,
                scroll_style: pb.scroll_style,
                marquee_enabled: pb.marquee_enabled,
                marquee_offset_px: slot.marquee_offset_px,
                transition_progress: tp,
                transition_style: cfg.scroll.transition,
                is_interrupt: false,
                pulse_phase: pulse,
                active_dot,
                click_process,
                ticker_loop_width_hint: ticker_loop,
            });
        }
        out
    }
}

fn idle_placeholder(module: ModuleId) -> &'static str {
    match module {
        ModuleId::Lyrics => "网易云未在播放",
        ModuleId::Stock => "等待行情刷新...",
        ModuleId::AiTasks => "AI 工具空闲",
        ModuleId::WeChat => "暂无微信新消息",
        ModuleId::Todo => "暂无待办事项 (右键新增)",
    }
}

#[allow(clippy::too_many_arguments)]
fn advance_marquee(
    dt: f64,
    distance: f32,
    speed_px_s: f32,
    pause_sec: f64,
    continuous_loop: bool,
    offset: &mut f32,
    phase: &mut MarqueePhase,
    pause_acc: &mut f64,
) -> bool {
    if distance <= 1.0 || speed_px_s <= 0.1 {
        return false;
    }
    if continuous_loop {
        *offset += speed_px_s * dt as f32;
        if *offset >= distance {
            *offset -= distance;
        }
        return true;
    }
    match *phase {
        MarqueePhase::StartPause => {
            *pause_acc += dt;
            if *pause_acc >= pause_sec {
                *pause_acc = 0.0;
                *phase = MarqueePhase::Scrolling;
            }
            false
        }
        MarqueePhase::Scrolling => {
            *offset += speed_px_s * dt as f32;
            if *offset >= distance {
                *offset = distance;
                *phase = MarqueePhase::EndPause;
                *pause_acc = 0.0;
            }
            true
        }
        MarqueePhase::EndPause => {
            *pause_acc += dt;
            if *pause_acc >= pause_sec {
                *pause_acc = 0.0;
                *offset = 0.0;
                *phase = MarqueePhase::StartPause;
                return true;
            }
            false
        }
    }
}

pub fn hash_spans(spans: &[TextSpan]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for s in spans {
        for b in s.text.as_bytes() {
            h ^= *b as u64;
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        let tone_tag = match s.tone {
            SpanTone::Primary => 1u8,
            SpanTone::Secondary => 2,
            SpanTone::Accent => 3,
            SpanTone::Positive => 4,
            SpanTone::Negative => 5,
            SpanTone::Warning => 6,
            SpanTone::Custom(c) => (c & 0xFF) as u8,
        };
        h ^= tone_tag as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_snap(module: ModuleId, text: &str) -> ModuleSnapshot {
        ModuleSnapshot {
            module,
            badge: module.badge_label().to_string(),
            badge_color: module.default_badge_color(),
            items: vec![DisplayItem {
                id: "1".into(),
                spans: vec![TextSpan::primary(text)],
                click_process: None,
                alert: false,
            }],
            has_active_work: false,
            unread_count: 0,
            updated_at_ms: 1,
        }
    }

    #[test]
    fn carousel_skips_empty_and_respects_per_module_dwell() {
        let mut cfg = AppConfig::default();
        cfg.modules.lyrics.playback.dwell_secs = 5;
        cfg.modules.stock.playback.dwell_secs = 3;
        cfg.modules.todo.playback.skip_when_empty = true;

        let mut engine = DisplayEngine::new(&cfg);
        let mut snaps = HashMap::new();
        for m in ModuleId::ALL {
            snaps.insert(m, ModuleSnapshot::empty(m));
        }
        snaps.insert(ModuleId::Lyrics, make_snap(ModuleId::Lyrics, "歌词行1"));
        snaps.insert(ModuleId::Stock, make_snap(ModuleId::Stock, "上证 3380"));
        engine.sync_snapshots(snaps);

        // First tick stabilizes on Lyrics
        engine.tick(0.1, &cfg);
        assert_eq!(engine.slots[0].current_module, ModuleId::Lyrics);

        // After 5 seconds total dwell, switches to Stock (skipping empty AI/WeChat/Todo)
        for _ in 0..25 {
            engine.tick(0.2, &cfg);
        }
        assert_eq!(engine.slots[0].current_module, ModuleId::Stock);

        // After 3 seconds on Stock, wraps back to Lyrics
        for _ in 0..16 {
            engine.tick(0.2, &cfg);
        }
        assert_eq!(engine.slots[0].current_module, ModuleId::Lyrics);
    }

    #[test]
    fn interrupt_preempts_carousel_and_resumes_after_timeout() {
        let cfg = AppConfig::default();
        let mut engine = DisplayEngine::new(&cfg);
        engine.push_interrupt(
            InterruptEvent {
                module: ModuleId::WeChat,
                badge: "微信".into(),
                badge_color: 0xFF07_C160,
                item: DisplayItem {
                    id: "wx1".into(),
                    spans: vec![TextSpan::primary("张三: 你好")],
                    click_process: Some("Weixin".into()),
                    alert: true,
                },
                duration_secs: 2,
                play_sound: false,
            },
            &cfg,
        );

        let frames = engine.resolve_frames(&cfg);
        assert_eq!(frames.len(), 1);
        assert!(frames[0].is_interrupt);
        assert_eq!(frames[0].module, ModuleId::WeChat);

        for _ in 0..11 {
            engine.tick(0.2, &cfg);
        }
        assert!(engine.active_interrupt.is_none());
    }

    #[test]
    fn marquee_scrolls_when_overflowing_and_resets() {
        let mut cfg = AppConfig::default();
        cfg.modules.lyrics.playback.marquee_pause_ms = 200;
        cfg.modules.lyrics.playback.marquee_speed_px_s = 50.0;
        cfg.scroll.carousel_enabled = false;

        let mut engine = DisplayEngine::new(&cfg);
        let mut snaps = HashMap::new();
        for m in ModuleId::ALL {
            snaps.insert(m, ModuleSnapshot::empty(m));
        }
        snaps.insert(
            ModuleId::Lyrics,
            make_snap(ModuleId::Lyrics, "这是一段非常非常长的测试歌词文本用于验证跑马灯滚动"),
        );
        engine.sync_snapshots(snaps);
        engine.report_slot_metrics(0, 300.0, 200.0, 12345, false);

        // Pass initial pause (0.2s) then scroll 1.0s at 50px/s -> ~50px
        engine.tick(0.25, &cfg);
        engine.tick(0.25, &cfg);
        engine.tick(0.25, &cfg);
        assert!(engine.slots[0].marquee_offset_px > 20.0);
    }
}
