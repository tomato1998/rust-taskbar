use crate::config::{
    AppConfig, LayoutMode, ModuleDisplayMode, ScrollStyle, TransitionStyle,
};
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
    pub last_content_width: f32,
    pub last_viewport_width: f32,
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
pub struct TimedNotification {
    pub event: InterruptEvent,
    pub triggered_seq: u64,
    pub remaining_sec: f64,
    pub marquee_offset_px: f32,
    pub marquee_phase: MarqueePhase,
    pub marquee_pause_sec: f64,
    pub last_content_width: f32,
    pub last_viewport_width: f32,
    pub item_index: usize,
    pub item_elapsed_sec: f64,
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
    #[allow(dead_code)]
    pub active_dot: bool,
    pub click_process: Option<String>,
    pub ticker_loop_width_hint: bool,
}

pub struct DisplayEngine {
    pub snapshots: HashMap<ModuleId, ModuleSnapshot>,
    pub slots: Vec<SlotState>,
    /// Active timed event notifications (WeChat, AI, Stock Alert, Todo Due).
    /// Notifications do NOT compete by priority: the most recently triggered event wins immediately!
    pub notifications: HashMap<ModuleId, TimedNotification>,
    next_notif_seq: u64,
    /// Optional temporary user override (mouse wheel / right-click jump).
    pub manual_override: Option<(ModuleId, f64)>,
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
            notifications: HashMap::new(),
            next_notif_seq: 1,
            manual_override: None,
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
                ordered.get(i).copied().unwrap_or(ModuleId::Lyrics)
            };
            self.slots.push(SlotState::new(m));
        }
    }

    pub fn sync_snapshots(&mut self, snaps: HashMap<ModuleId, ModuleSnapshot>) {
        self.snapshots = snaps;
    }

    pub fn push_interrupt(&mut self, ev: InterruptEvent, cfg: &AppConfig) {
        let pb = cfg.playback(ev.module);
        if !pb.enabled {
            return;
        }
        if !pb.interrupt_on_event && pb.display_mode != ModuleDisplayMode::EventOnly {
            return;
        }
        let dur = if ev.duration_secs > 0 {
            ev.duration_secs
        } else {
            pb.notify_secs
        };
        if dur == 0 {
            return;
        }
        let seq = self.next_notif_seq;
        self.next_notif_seq = self.next_notif_seq.saturating_add(1);
        self.notifications.insert(
            ev.module,
            TimedNotification {
                event: ev,
                triggered_seq: seq,
                remaining_sec: dur as f64,
                marquee_offset_px: 0.0,
                marquee_phase: MarqueePhase::StartPause,
                marquee_pause_sec: 0.0,
                last_content_width: 0.0,
                last_viewport_width: 0.0,
                item_index: 0,
                item_elapsed_sec: 0.0,
            },
        );
    }

    pub fn clear_interrupt(&mut self) {
        if let Some(top_mod) = self.top_notification_module() {
            self.notifications.remove(&top_mod);
        }
    }

    pub fn toggle_manual_pause(&mut self) -> bool {
        self.manual_paused = !self.manual_paused;
        self.manual_paused
    }

    /// Returns the most recently triggered active notification's ModuleId.
    /// Notifications do NOT compete by priority — whichever event triggered latest shows immediately!
    fn top_notification_module(&self) -> Option<ModuleId> {
        self.notifications
            .iter()
            .max_by_key(|(_, n)| n.triggered_seq)
            .map(|(m, _)| *m)
    }

    /// Returns the highest-priority persistent (`AlwaysWhenActive` or `Carousel`) modules
    /// that currently have displayable content.
    pub fn eligible_persistent_modules(&self, cfg: &AppConfig, slot_idx: usize) -> Vec<ModuleId> {
        let pinned = if cfg.bar.layout_mode == LayoutMode::MultiSlot {
            cfg.bar.pinned_slot0
        } else {
            None
        };
        if slot_idx == 0 {
            if let Some(p) = pinned {
                if cfg.playback(p).enabled && self.is_persistent_ready(p, cfg) {
                    return vec![p];
                }
            }
        }

        let mut active: Vec<(ModuleId, u32, u32)> = Vec::new();
        for m in cfg.ordered_modules() {
            if Some(m) == pinned && slot_idx > 0 {
                continue;
            }
            let pb = cfg.playback(m);
            if !pb.enabled {
                continue;
            }
            if !self.is_persistent_ready(m, cfg) {
                continue;
            }
            active.push((m, pb.priority, pb.order));
        }

        if active.is_empty() {
            return Vec::new();
        }

        // Priority arbitration: if any AlwaysWhenActive module has higher priority than others,
        // keep only the top priority tier! Modules with equal priority (or Carousel modules at top tier)
        // rotate among themselves smoothly.
        let max_prio = active.iter().map(|(_, p, _)| *p).max().unwrap_or(0);
        let mut winners: Vec<ModuleId> = active
            .into_iter()
            .filter(|(_, p, _)| *p == max_prio)
            .map(|(m, _, _)| m)
            .collect();

        // Keep configured order for equal-priority tie-breaking
        winners.sort_by_key(|m| cfg.playback(*m).order);
        winners
    }

    fn is_persistent_ready(&self, m: ModuleId, cfg: &AppConfig) -> bool {
        let pb = cfg.playback(m);
        let is_empty = self.snapshots.get(&m).is_none_or(|s| s.is_empty());
        match pb.display_mode {
            ModuleDisplayMode::EventOnly => false,
            ModuleDisplayMode::AlwaysWhenActive => !is_empty,
            ModuleDisplayMode::Carousel => pb.include_in_carousel && (!pb.skip_when_empty || !is_empty),
        }
    }

    /// Returns true if nothing is currently notifying AND no persistent module has content
    /// (and no manual override is active).
    pub fn is_all_idle(&self, cfg: &AppConfig) -> bool {
        if self.manual_override.is_some() {
            return false;
        }
        if !self.notifications.is_empty() {
            return false;
        }
        for i in 0..self.slots.len().max(1) {
            if !self.eligible_persistent_modules(cfg, i).is_empty() {
                return false;
            }
        }
        true
    }

    pub fn step_module(&mut self, cfg: &AppConfig, delta: isize) {
        self.notifications.clear();
        let enabled_all: Vec<ModuleId> = cfg
            .ordered_modules()
            .into_iter()
            .filter(|m| cfg.playback(*m).enabled)
            .collect();
        if enabled_all.is_empty() || self.slots.is_empty() {
            return;
        }
        let slot_idx = if cfg.bar.layout_mode == LayoutMode::MultiSlot && self.slots.len() > 1 {
            1
        } else {
            0
        };
        let cur = self
            .manual_override
            .map(|(m, _)| m)
            .unwrap_or(self.slots[slot_idx].current_module);
        let cur_pos = enabled_all.iter().position(|&m| m == cur).unwrap_or(0) as isize;
        let next_pos = (cur_pos + delta).rem_euclid(enabled_all.len() as isize) as usize;
        let next = enabled_all[next_pos];
        self.slots[slot_idx].switch_to(next);
        self.manual_override = Some((next, 12.0));
    }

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

        // 0. Expire manual override timer
        if let Some((m, rem)) = self.manual_override {
            if !paused {
                let nrem = rem - dt;
                if nrem <= 0.0 {
                    self.manual_override = None;
                    dirty = true;
                } else {
                    self.manual_override = Some((m, nrem));
                }
            }
        }

        // 1. Tick all active timed notifications and prune expired ones
        if !self.notifications.is_empty() {
            let top_mod = self.top_notification_module();
            let mut expired = Vec::new();
            for (&m, n) in self.notifications.iter_mut() {
                if !paused {
                    n.remaining_sec -= dt;
                }
                if n.remaining_sec <= 0.0 {
                    expired.push(m);
                } else if Some(m) == top_mod {
                    dirty = true;
                    if !paused {
                        let pb = cfg.playback(m);
                        let is_continuous = pb.scroll_style == ScrollStyle::ContinuousTicker
                            && !n.event.items.is_empty();
                        if pb.marquee_enabled
                            && pb.scroll_style != ScrollStyle::StaticEllipsis
                            && (is_continuous && n.last_content_width > 20.0 * s
                                || n.last_content_width > n.last_viewport_width + 2.0 * s)
                        {
                            let overflow = if is_continuous {
                                n.last_content_width + 36.0 * s
                            } else {
                                (n.last_content_width - n.last_viewport_width).max(0.0)
                            };
                            advance_marquee(
                                dt,
                                overflow,
                                pb.marquee_speed_px_s * s,
                                pb.marquee_pause_ms as f64 / 1000.0,
                                is_continuous,
                                &mut n.marquee_offset_px,
                                &mut n.marquee_phase,
                                &mut n.marquee_pause_sec,
                            );
                        }
                        if !is_continuous && n.event.items.len() > 1 {
                            n.item_elapsed_sec += dt;
                            if n.item_elapsed_sec >= pb.item_cycle_secs as f64 {
                                n.item_elapsed_sec = 0.0;
                                n.item_index = (n.item_index + 1) % n.event.items.len();
                                n.marquee_offset_px = 0.0;
                                n.marquee_phase = MarqueePhase::StartPause;
                                n.marquee_pause_sec = 0.0;
                            }
                        }
                    }
                }
            }
            for m in expired {
                self.notifications.remove(&m);
                dirty = true;
            }
        }

        // If a timed notification outranks persistent modules, return early after updating it
        if self.winning_notification(cfg).is_some() {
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

        // 3. Advance persistent slots
        for slot_idx in 0..self.slots.len() {
            let candidates = if let Some((ov_m, _)) = self.manual_override {
                if slot_idx == 0 {
                    vec![ov_m]
                } else {
                    self.eligible_persistent_modules(cfg, slot_idx)
                }
            } else {
                self.eligible_persistent_modules(cfg, slot_idx)
            };

            let slot = &mut self.slots[slot_idx];
            if slot.transition_elapsed_sec < trans_sec {
                slot.transition_elapsed_sec += dt;
                dirty = true;
            }

            if candidates.is_empty() {
                continue;
            }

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

            if snap.is_some_and(|s| s.has_active_work || s.unread_count > 0) {
                dirty = true;
            }

            if paused {
                continue;
            }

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

            if !is_continuous && item_count > 1 {
                slot.item_elapsed_sec += dt;
                if slot.item_elapsed_sec >= pb.item_cycle_secs as f64 {
                    slot.item_elapsed_sec = 0.0;
                    slot.item_index = (slot.item_index + 1) % item_count;
                    slot.reset_marquee();
                    dirty = true;
                }
            }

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

    /// Any active notification immediately preempts persistent displays (notifications are
    /// priority-agnostic and ordered purely by latest trigger).
    fn winning_notification(&self, _cfg: &AppConfig) -> Option<&TimedNotification> {
        let top_mod = self.top_notification_module()?;
        self.notifications.get(&top_mod)
    }

    pub fn needs_animation_timer(&self, cfg: &AppConfig) -> bool {
        if self.is_all_idle(cfg) {
            return false;
        }
        if self.winning_notification(cfg).is_some() {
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
                if snap.has_active_work || snap.unread_count > 0 || snap.items.len() > 1 {
                    return true;
                }
            }
        }
        false
    }

    pub fn report_slot_metrics(
        &mut self,
        slot_idx: usize,
        content_width: f32,
        viewport_width: f32,
        text_sig: u64,
        is_interrupt: bool,
    ) {
        if is_interrupt {
            if let Some(top_mod) = self.top_notification_module() {
                if let Some(n) = self.notifications.get_mut(&top_mod) {
                    n.last_content_width = content_width;
                    n.last_viewport_width = viewport_width;
                }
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

        // 1. Highest-priority timed notification wins if priority >= persistent modules
        if let Some(intr) = self.winning_notification(cfg) {
            let pb = cfg.playback(intr.event.module);
            let (spans, scroll_style, ticker_loop, click_proc) = if !intr.event.items.is_empty() {
                if pb.scroll_style == ScrollStyle::ContinuousTicker {
                    let mut merged = Vec::new();
                    for (idx, it) in intr.event.items.iter().enumerate() {
                        if idx > 0 {
                            merged.push(TextSpan::secondary("   ·   "));
                        }
                        merged.extend(it.spans.iter().cloned());
                    }
                    let cp = intr.event.items.first().and_then(|i| i.click_process.clone());
                    (merged, ScrollStyle::ContinuousTicker, true, cp)
                } else {
                    let idx = intr.item_index.min(intr.event.items.len() - 1);
                    let it = &intr.event.items[idx];
                    (
                        it.spans.clone(),
                        pb.scroll_style,
                        false,
                        it.click_process.clone(),
                    )
                }
            } else {
                (
                    intr.event.item.spans.clone(),
                    pb.scroll_style,
                    false,
                    intr.event.item.click_process.clone(),
                )
            };

            return vec![ResolvedSlotFrame {
                module: intr.event.module,
                badge: intr.event.badge.clone(),
                badge_color: intr.event.badge_color,
                spans,
                scroll_style,
                marquee_enabled: pb.marquee_enabled,
                marquee_offset_px: intr.marquee_offset_px,
                transition_progress: 1.0,
                transition_style: TransitionStyle::None,
                is_interrupt: true,
                pulse_phase: pulse,
                active_dot: true,
                click_process: click_proc,
                ticker_loop_width_hint: ticker_loop,
            }];
        }

        // 2. If completely idle and hide_when_idle is true, return empty frames (hides bar cleanly!)
        if self.is_all_idle(cfg) && cfg.bar.hide_when_idle {
            return Vec::new();
        }

        // 3. Persistent / manual override slots
        let trans_sec = (cfg.scroll.transition_ms as f64 / 1000.0).max(0.001);
        let mut out = Vec::with_capacity(self.slots.len());
        for (slot_idx, slot) in self.slots.iter().enumerate() {
            let candidates = if let Some((ov_m, _)) = self.manual_override {
                if slot_idx == 0 {
                    vec![ov_m]
                } else {
                    self.eligible_persistent_modules(cfg, slot_idx)
                }
            } else {
                self.eligible_persistent_modules(cfg, slot_idx)
            };

            if candidates.is_empty() && cfg.bar.hide_when_idle {
                continue;
            }

            let active_mod = if candidates.contains(&slot.current_module) {
                slot.current_module
            } else if let Some(&first) = candidates.first() {
                first
            } else {
                slot.current_module
            };

            let pb = cfg.playback(active_mod);
            let snap = self.snapshots.get(&active_mod);
            let (badge, badge_color, spans, active_dot, click_process, ticker_loop) =
                if let Some(s) = snap {
                    if s.items.is_empty() {
                        (
                            s.badge.clone(),
                            s.badge_color,
                            vec![TextSpan::secondary(idle_placeholder(active_mod))],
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
                        active_mod.badge_label().to_string(),
                        active_mod.default_badge_color(),
                        vec![TextSpan::secondary(idle_placeholder(active_mod))],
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
                module: active_mod,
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
        ModuleId::Stock => "等待行情预警 / 定时播报...",
        ModuleId::AiTasks => "AI 工具空闲",
        ModuleId::WeChat => "暂无微信新消息",
        ModuleId::Todo => "暂无到期提醒",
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
            SpanTone::StockName => 7,
            SpanTone::StockFlat => 8,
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
    fn priority_engine_prefers_ai_over_lyrics_and_wechat_over_all() {
        let cfg = AppConfig::default();
        let mut engine = DisplayEngine::new(&cfg);
        let mut snaps = HashMap::new();
        for m in ModuleId::ALL {
            snaps.insert(m, ModuleSnapshot::empty(m));
        }
        // Persistent tier: Lyrics(90) > Stock(70) > Todo(50)
        snaps.insert(ModuleId::Lyrics, make_snap(ModuleId::Lyrics, "正在播放歌词"));
        snaps.insert(ModuleId::Stock, make_snap(ModuleId::Stock, "上证 3500"));
        snaps.insert(ModuleId::Todo, make_snap(ModuleId::Todo, "写周报"));
        engine.sync_snapshots(snaps.clone());
        engine.tick(0.1, &cfg);
        assert_eq!(engine.resolve_frames(&cfg)[0].module, ModuleId::Lyrics);

        // When music stops, Stock(70) shows automatically
        snaps.insert(ModuleId::Lyrics, ModuleSnapshot::empty(ModuleId::Lyrics));
        engine.sync_snapshots(snaps.clone());
        engine.tick(0.1, &cfg);
        assert_eq!(engine.resolve_frames(&cfg)[0].module, ModuleId::Stock);

        // Resume music -> Lyrics(90) wins again
        snaps.insert(ModuleId::Lyrics, make_snap(ModuleId::Lyrics, "正在播放歌词"));
        engine.sync_snapshots(snaps);
        engine.tick(0.1, &cfg);
        assert_eq!(engine.resolve_frames(&cfg)[0].module, ModuleId::Lyrics);

        // Stock alert triggers -> notification immediately preempts Lyrics even while music plays!
        engine.push_interrupt(
            InterruptEvent {
                module: ModuleId::Stock,
                badge: "异动预警".into(),
                badge_color: 0xFFD9_2D20,
                item: DisplayItem {
                    id: "s1".into(),
                    spans: vec![TextSpan::primary("腾讯 +2.8%")],
                    click_process: None,
                    alert: true,
                },
                items: Vec::new(),
                duration_secs: 4,
                priority_override: 0,
                play_sound: false,
            },
            &cfg,
        );
        assert_eq!(engine.resolve_frames(&cfg)[0].module, ModuleId::Stock);

        // WeChat triggers after Stock -> latest notification takes over immediately (no priority battle)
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
                items: Vec::new(),
                duration_secs: 2,
                priority_override: 0,
                play_sound: false,
            },
            &cfg,
        );
        assert_eq!(engine.resolve_frames(&cfg)[0].module, ModuleId::WeChat);

        // After 2.4s WeChat expires -> falls back to remaining Stock alert, then after 4s back to Lyrics
        for _ in 0..12 {
            engine.tick(0.2, &cfg);
        }
        assert_eq!(engine.resolve_frames(&cfg)[0].module, ModuleId::Stock);
        for _ in 0..12 {
            engine.tick(0.2, &cfg);
        }
        assert_eq!(engine.resolve_frames(&cfg)[0].module, ModuleId::Lyrics);
    }

    #[test]
    fn hides_completely_when_all_modules_are_idle() {
        let cfg = AppConfig::default();
        let engine = DisplayEngine::new(&cfg);
        assert!(engine.is_all_idle(&cfg));
        assert!(engine.resolve_frames(&cfg).is_empty());
    }

    #[test]
    fn equal_priority_carousel_rotates_by_dwell_secs() {
        let mut cfg = AppConfig::default();
        cfg.modules.lyrics.playback.priority = 60;
        cfg.modules.lyrics.playback.display_mode = ModuleDisplayMode::Carousel;
        cfg.modules.lyrics.playback.dwell_secs = 4;
        cfg.modules.stock.playback.priority = 60;
        cfg.modules.stock.playback.display_mode = ModuleDisplayMode::Carousel;
        cfg.modules.stock.playback.dwell_secs = 3;

        let mut engine = DisplayEngine::new(&cfg);
        let mut snaps = HashMap::new();
        for m in ModuleId::ALL {
            snaps.insert(m, ModuleSnapshot::empty(m));
        }
        snaps.insert(ModuleId::Lyrics, make_snap(ModuleId::Lyrics, "歌词1"));
        snaps.insert(ModuleId::Stock, make_snap(ModuleId::Stock, "上证 3380"));
        engine.sync_snapshots(snaps);

        engine.tick(0.1, &cfg);
        assert_eq!(engine.slots[0].current_module, ModuleId::Lyrics);
        for _ in 0..22 {
            engine.tick(0.2, &cfg);
        }
        assert_eq!(engine.slots[0].current_module, ModuleId::Stock);
    }

    #[test]
    fn marquee_scrolls_when_overflowing_and_resets() {
        let mut cfg = AppConfig::default();
        cfg.modules.lyrics.playback.marquee_enabled = true;
        cfg.modules.lyrics.playback.scroll_style = ScrollStyle::MarqueeIfOverflow;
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

        engine.tick(0.25, &cfg);
        engine.tick(0.25, &cfg);
        engine.tick(0.25, &cfg);
        assert!(engine.slots[0].marquee_offset_px > 20.0);
    }
}
