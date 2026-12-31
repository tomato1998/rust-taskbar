use crate::config::{
    parse_hex_rgb, AppConfig, ScrollStyle, StockColorScheme, ThemeMode, TransitionStyle,
};
use crate::engine::{hash_spans, DisplayEngine, ResolvedSlotFrame};
use crate::gdiplus::{
    apply_horizontal_edge_fade, argb, create_rounded_rect_path, with_alpha, GdipCreateFont,
    GdipCreateFontFamilyFromName, GdipCreateFromHDC, GdipCreatePen1, GdipCreateSolidFill,
    GdipCreateStringFormat, GdipDeleteBrush, GdipDeleteFont, GdipDeleteFontFamily,
    GdipDeleteGraphics, GdipDeletePath, GdipDeletePen, GdipDeleteStringFormat, GdipDrawLine,
    GdipDrawPath, GdipDrawString, GdipFillPath,
    GdipGetGenericFontFamilySansSerif, GdipMeasureString, GdipResetClip, GdipSetClipRect,
    GdipSetPixelOffsetMode, GdipSetSmoothingMode, GdipSetStringFormatAlign,
    GdipSetStringFormatFlags, GdipSetStringFormatLineAlign, GdipSetStringFormatTrimming,
    GdipSetTextRenderingHint, GdipStringFormatGetGenericTypographic, GpBrush, GpFont, GpFontFamily,
    GpGraphics, GpPen, GpSolidFill, GpStringFormat, LayeredSurface, RectF, COMBINE_MODE_REPLACE,
    FONT_STYLE_BOLD, FONT_STYLE_REGULAR, PIXEL_OFFSET_MODE_HIGH_QUALITY,
    SMOOTHING_MODE_HIGH_QUALITY, STRING_ALIGNMENT_CENTER, STRING_ALIGNMENT_NEAR,
    STRING_FORMAT_FLAGS_MEASURE_TRAILING_SPACES, STRING_FORMAT_FLAGS_NO_WRAP,
    STRING_TRIMMING_NONE, TEXT_RENDERING_HINT_ANTI_ALIAS, UNIT_PIXEL,
};
use crate::icons::{
    draw_music_note_icon, draw_music_spectrum, draw_wechat_icon, resolve_ai_brand_icon, BrandIcon,
    BrandIconCache,
};
use crate::model::{ModuleId, SpanTone, TextSpan};
use crate::win_util::{get_time_sec, is_taskbar_light_theme, to_wide};
use std::ptr;

struct CachedFonts {
    family: String,
    font_px_q: i32,
    badge_px_q: i32,
    fam: *mut GpFontFamily,
    reg: *mut GpFont,
    bold: *mut GpFont,
    badge: *mut GpFont,
}

impl Drop for CachedFonts {
    fn drop(&mut self) {
        unsafe {
            if !self.reg.is_null() {
                GdipDeleteFont(self.reg);
            }
            if !self.bold.is_null() {
                GdipDeleteFont(self.bold);
            }
            if !self.badge.is_null() {
                GdipDeleteFont(self.badge);
            }
            if !self.fam.is_null() {
                GdipDeleteFontFamily(self.fam);
            }
        }
    }
}

pub struct BarRenderer {
    pub surface: LayeredSurface,
    fmt_typo: *mut GpStringFormat,
    fmt_badge: *mut GpStringFormat,
    font_cache: Vec<CachedFonts>,
    icons: BrandIconCache,
}

impl Drop for BarRenderer {
    fn drop(&mut self) {
        self.font_cache.clear();
        unsafe {
            if !self.fmt_typo.is_null() {
                GdipDeleteStringFormat(self.fmt_typo);
            }
            if !self.fmt_badge.is_null() {
                GdipDeleteStringFormat(self.fmt_badge);
            }
        }
    }
}

impl BarRenderer {
    pub fn new() -> Self {
        Self {
            surface: LayeredSurface::new(),
            fmt_typo: ptr::null_mut(),
            fmt_badge: ptr::null_mut(),
            font_cache: Vec::new(),
            icons: BrandIconCache::new(),
        }
    }

    unsafe fn ensure_formats(&mut self) {
        if self.fmt_typo.is_null() {
            GdipStringFormatGetGenericTypographic(&mut self.fmt_typo);
            if !self.fmt_typo.is_null() {
                GdipSetStringFormatFlags(
                    self.fmt_typo,
                    STRING_FORMAT_FLAGS_NO_WRAP | STRING_FORMAT_FLAGS_MEASURE_TRAILING_SPACES,
                );
                GdipSetStringFormatAlign(self.fmt_typo, STRING_ALIGNMENT_NEAR);
                GdipSetStringFormatLineAlign(self.fmt_typo, STRING_ALIGNMENT_CENTER);
                GdipSetStringFormatTrimming(self.fmt_typo, STRING_TRIMMING_NONE);
            }
        }
        if self.fmt_badge.is_null() {
            GdipCreateStringFormat(STRING_FORMAT_FLAGS_NO_WRAP, 0, &mut self.fmt_badge);
            if !self.fmt_badge.is_null() {
                GdipSetStringFormatAlign(self.fmt_badge, STRING_ALIGNMENT_CENTER);
                GdipSetStringFormatLineAlign(self.fmt_badge, STRING_ALIGNMENT_CENTER);
            }
        }
    }

    unsafe fn get_or_create_fonts(
        &mut self,
        family: &str,
        font_px: f32,
        badge_px: f32,
    ) -> (*mut GpFont, *mut GpFont, *mut GpFont) {
        let fq = (font_px * 10.0).round() as i32;
        let bq = (badge_px * 10.0).round() as i32;
        if let Some(entry) = self
            .font_cache
            .iter()
            .find(|e| e.family == family && e.font_px_q == fq && e.badge_px_q == bq)
        {
            return (entry.reg, entry.bold, entry.badge);
        }
        if self.font_cache.len() >= 6 {
            self.font_cache.remove(0);
        }
        let fam = create_font_family(family);
        let mut reg: *mut GpFont = ptr::null_mut();
        let mut bold: *mut GpFont = ptr::null_mut();
        let mut badge: *mut GpFont = ptr::null_mut();
        GdipCreateFont(fam, font_px, FONT_STYLE_REGULAR, UNIT_PIXEL, &mut reg);
        GdipCreateFont(fam, font_px, FONT_STYLE_BOLD, UNIT_PIXEL, &mut bold);
        GdipCreateFont(fam, badge_px, FONT_STYLE_BOLD, UNIT_PIXEL, &mut badge);
        self.font_cache.push(CachedFonts {
            family: family.to_string(),
            font_px_q: fq,
            badge_px_q: bq,
            fam,
            reg,
            bold,
            badge,
        });
        (reg, bold, badge)
    }

    /// Renders active slots onto the layered surface. Returns `true` if any visible frame was drawn
    /// (returns `false` when all modules are idle and `hide_when_idle` is enabled).
    pub fn render(
        &mut self,
        width: i32,
        height: i32,
        dpi_scale: f32,
        cfg: &AppConfig,
        engine: &mut DisplayEngine,
    ) -> bool {
        if !self.surface.ensure_size(width, height) {
            return false;
        }
        self.surface.clear();

        let frames = engine.resolve_frames(cfg);
        if frames.is_empty() {
            return false;
        }

        let s = dpi_scale.clamp(0.75, 4.0);
        let is_dark = match cfg.appearance.theme {
            ThemeMode::Auto => !is_taskbar_light_theme(),
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
        };
        let transparent_bg = cfg.appearance.bg_opacity == 0;

        let (bg_r, bg_g, bg_b) = parse_hex_rgb(
            &cfg.appearance.bg_color,
            if is_dark { (27, 30, 40) } else { (244, 246, 250) },
        );
        let (bd_r, bd_g, bd_b) = parse_hex_rgb(
            &cfg.appearance.border_color,
            if is_dark { (58, 66, 86) } else { (205, 212, 224) },
        );
        let (ac_r, ac_g, ac_b) = parse_hex_rgb(&cfg.appearance.accent_color, (0, 120, 212));

        let mut measured_updates: Vec<(usize, f32, f32, u64, bool)> = Vec::new();
        let mut fade_regions: Vec<(i32, i32, i32, i32)> = Vec::new();

        unsafe {
            let mut g: *mut GpGraphics = ptr::null_mut();
            if GdipCreateFromHDC(self.surface.hdc(), &mut g) != 0 || g.is_null() {
                return false;
            }
            GdipSetSmoothingMode(g, SMOOTHING_MODE_HIGH_QUALITY);
            GdipSetPixelOffsetMode(g, PIXEL_OFFSET_MODE_HIGH_QUALITY);
            GdipSetTextRenderingHint(g, TEXT_RENDERING_HINT_ANTI_ALIAS);

            let wf = width as f32;
            let hf = height as f32;
            let radius = cfg.appearance.corner_radius * s;
            let is_interrupt = frames.first().is_some_and(|f| f.is_interrupt);

            if !transparent_bg {
                let hovered_boost = if engine.hovered { 24u8 } else { 0u8 };
                let actual_alpha = cfg.appearance.bg_opacity.saturating_add(hovered_boost);
                let path = create_rounded_rect_path(0.5, 0.5, wf - 1.0, hf - 1.0, radius);
                let mut fill_br: *mut GpSolidFill = ptr::null_mut();
                GdipCreateSolidFill(argb(actual_alpha, bg_r, bg_g, bg_b), &mut fill_br);
                if !path.is_null() && !fill_br.is_null() {
                    GdipFillPath(g, fill_br as *mut GpBrush, path);
                }
                if !fill_br.is_null() {
                    GdipDeleteBrush(fill_br as *mut GpBrush);
                }

                let border_col = if is_interrupt {
                    let f = &frames[0];
                    with_alpha(f.badge_color, (140.0 + 100.0 * f.pulse_phase) as u8)
                } else if engine.hovered {
                    argb(140, ac_r, ac_g, ac_b)
                } else {
                    argb((actual_alpha / 2).max(36), bd_r, bd_g, bd_b)
                };
                let mut pen: *mut GpPen = ptr::null_mut();
                GdipCreatePen1(
                    border_col,
                    (if is_interrupt { 1.4 } else { 1.0 }) * s,
                    UNIT_PIXEL,
                    &mut pen,
                );
                if !path.is_null() && !pen.is_null() {
                    GdipDrawPath(g, pen, path);
                }
                if !pen.is_null() {
                    GdipDeletePen(pen);
                }
                if !path.is_null() {
                    GdipDeletePath(path);
                }
            } else if engine.hovered {
                let path = create_rounded_rect_path(1.0, 1.0, wf - 2.0, hf - 2.0, 6.0 * s);
                let wash = if is_dark {
                    argb(24, 255, 255, 255)
                } else {
                    argb(18, 0, 0, 0)
                };
                let mut fill_br: *mut GpSolidFill = ptr::null_mut();
                GdipCreateSolidFill(wash, &mut fill_br);
                if !path.is_null() && !fill_br.is_null() {
                    GdipFillPath(g, fill_br as *mut GpBrush, path);
                }
                if !fill_br.is_null() {
                    GdipDeleteBrush(fill_br as *mut GpBrush);
                }
                if !path.is_null() {
                    GdipDeletePath(path);
                }
            }

            // Reuse cached GDI+ string formats & fonts across frames (zero per-frame alloc)
            self.ensure_formats();
            let fmt_typo = self.fmt_typo;
            let fmt_badge = self.fmt_badge;

            let slot_count = frames.len();
            let pad_x = 6.0 * s;
            let inner_w = (wf - pad_x * 2.0).max(20.0 * s);
            let slot_gap = 10.0 * s;
            let slot_w = (inner_w - slot_gap * (slot_count as f32 - 1.0)) / slot_count as f32;

            for (idx, frame) in frames.iter().enumerate() {
                let sx = pad_x + idx as f32 * (slot_w + slot_gap);

                if idx > 0 {
                    let div_x = sx - slot_gap * 0.5;
                    let mut div_pen: *mut GpPen = ptr::null_mut();
                    GdipCreatePen1(
                        if is_dark {
                            argb(80, 255, 255, 255)
                        } else {
                            argb(65, 0, 0, 0)
                        },
                        1.0 * s,
                        UNIT_PIXEL,
                        &mut div_pen,
                    );
                    if !div_pen.is_null() {
                        GdipDrawLine(g, div_pen, div_x, 6.0 * s, div_x, hf - 6.0 * s);
                        GdipDeletePen(div_pen);
                    }
                }

                let (fam_name, base_pt) = if frame.module == ModuleId::Stock {
                    let ff = if cfg.modules.stock.font_family.trim().is_empty() {
                        cfg.appearance.font_family.as_str()
                    } else {
                        cfg.modules.stock.font_family.trim()
                    };
                    let fs = if cfg.modules.stock.font_size > 0.0 {
                        cfg.modules.stock.font_size
                    } else {
                        cfg.appearance.font_size
                    };
                    (ff, fs)
                } else {
                    (cfg.appearance.font_family.as_str(), cfg.appearance.font_size)
                };

                let font_px = base_pt * s;
                let badge_px = (cfg.appearance.font_size - 2.0).max(9.5) * s;
                let (font_reg, font_bold, font_badge) =
                    self.get_or_create_fonts(fam_name, font_px, badge_px);

                let (content_w, viewport_x, viewport_w, scrolled) = draw_slot(
                    g,
                    &mut self.icons,
                    frame,
                    sx,
                    slot_w,
                    hf,
                    s,
                    is_dark,
                    transparent_bg,
                    cfg,
                    engine.manual_paused,
                    font_reg,
                    font_bold,
                    font_badge,
                    fmt_typo,
                    fmt_badge,
                );

                let sig = hash_spans(&frame.spans);
                measured_updates.push((idx, content_w, viewport_w, sig, frame.is_interrupt));

                if scrolled {
                    let fl = if frame.marquee_offset_px > 1.0 {
                        (10.0 * s) as i32
                    } else {
                        0
                    };
                    let fr = (12.0 * s) as i32;
                    fade_regions.push((viewport_x as i32, viewport_w as i32, fl, fr));
                }
            }

            GdipDeleteGraphics(g);
        }

        for (vx, vw, fl, fr) in fade_regions {
            apply_horizontal_edge_fade(&mut self.surface, vx, vw, fl, fr);
        }

        for (idx, cw, vw, sig, is_intr) in measured_updates {
            engine.report_slot_metrics(idx, cw, vw, sig, is_intr);
        }

        true
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_slot(
    g: *mut GpGraphics,
    icons: &mut BrandIconCache,
    frame: &ResolvedSlotFrame,
    slot_x: f32,
    slot_w: f32,
    bar_h: f32,
    s: f32,
    is_dark: bool,
    transparent_bg: bool,
    cfg: &AppConfig,
    manual_paused: bool,
    font_reg: *mut GpFont,
    font_bold: *mut GpFont,
    font_badge: *mut GpFont,
    fmt_typo: *mut GpStringFormat,
    fmt_badge: *mut GpStringFormat,
) -> (f32, f32, f32, bool) {
    let mut cursor_x = slot_x;

    let ease = 1.0 - (1.0 - frame.transition_progress).powi(3);
    let (y_shift, alpha_mul) = match frame.transition_style {
        TransitionStyle::SlideUp => ((1.0 - ease) * 10.0 * s, ease.clamp(0.15, 1.0)),
        TransitionStyle::Fade => (0.0, ease.clamp(0.05, 1.0)),
        TransitionStyle::None => (0.0, 1.0),
    };

    if cfg.appearance.show_module_badge {
        let icon_sz = (bar_h - 10.0 * s).clamp(18.0 * s, 22.0 * s);
        let icon_y = (bar_h - icon_sz) * 0.5 + y_shift * 0.4;
        let icon_a = (250.0 * alpha_mul).clamp(0.0, 255.0) as u8;

        match frame.module {
            ModuleId::Lyrics => {
                // Official NetEase Cloud Music brand icon + Daozai-style animated 5-bar spectrum
                if frame.badge.contains("网易云") {
                    icons.draw(g, BrandIcon::NetEase, cursor_x, icon_y, icon_sz);
                } else {
                    draw_music_note_icon(g, cursor_x, icon_y, icon_sz, icon_a);
                }
                cursor_x += icon_sz + 5.5 * s;

                let spec_w = 18.0 * s;
                let spec_col = if frame.badge.contains("网易云") {
                    if is_dark {
                        argb((235.0 * alpha_mul) as u8, 255, 102, 118)
                    } else {
                        argb((235.0 * alpha_mul) as u8, 220, 38, 60)
                    }
                } else if is_dark {
                    argb((220.0 * alpha_mul) as u8, 244, 247, 255)
                } else {
                    argb((220.0 * alpha_mul) as u8, 51, 65, 85)
                };
                draw_music_spectrum(
                    g,
                    cursor_x,
                    bar_h * 0.5 + y_shift * 0.4,
                    spec_w,
                    icon_sz * 0.62,
                    get_time_sec(),
                    true,
                    spec_col,
                );
                cursor_x += spec_w + 7.0 * s;
            }
            ModuleId::WeChat => {
                // Pure floating dual-tone green WeChat bubbles (no green box background!)
                draw_wechat_icon(
                    g,
                    cursor_x,
                    icon_y,
                    icon_sz + 2.0 * s,
                    icon_a,
                    frame.pulse_phase,
                    frame.is_interrupt,
                );
                cursor_x += icon_sz + 8.0 * s;
            }
            ModuleId::Stock => {
                // Official Tonghuashun (同花顺) icon
                icons.draw(g, BrandIcon::Tonghuashun, cursor_x, icon_y, icon_sz);
                cursor_x += icon_sz + 6.5 * s;
                if frame.is_interrupt {
                    cursor_x += draw_compact_pill(
                        g,
                        cursor_x,
                        bar_h,
                        y_shift,
                        s,
                        alpha_mul,
                        "预警",
                        frame.badge_color,
                        font_badge,
                        fmt_typo,
                        fmt_badge,
                    );
                }
            }
            ModuleId::AiTasks => {
                // Official per-Agent icon (Antigravity / T3 Code / Cursor / Qoder / DeepSeek)
                let first_span = frame.spans.first().map(|sp| sp.text.as_str()).unwrap_or("");
                let ai_icon = resolve_ai_brand_icon(frame.click_process.as_deref(), first_span);
                icons.draw(g, ai_icon, cursor_x, icon_y, icon_sz);
                cursor_x += icon_sz + 6.5 * s;
                if frame.is_interrupt
                    && (frame.badge.contains("待确认")
                        || frame.badge.contains("完成")
                        || frame.badge.contains("失败"))
                {
                    let short_tag = frame.badge.trim_start_matches("AI ").trim();
                    cursor_x += draw_compact_pill(
                        g,
                        cursor_x,
                        bar_h,
                        y_shift,
                        s,
                        alpha_mul,
                        short_tag,
                        frame.badge_color,
                        font_badge,
                        fmt_typo,
                        fmt_badge,
                    );
                }
            }
            ModuleId::Todo => {
                // Official Microsoft To Do blue gradient checkmark icon
                icons.draw(g, BrandIcon::MsTodo, cursor_x, icon_y, icon_sz);
                cursor_x += icon_sz + 6.5 * s;
                if frame.is_interrupt {
                    cursor_x += draw_compact_pill(
                        g,
                        cursor_x,
                        bar_h,
                        y_shift,
                        s,
                        alpha_mul,
                        "提醒",
                        frame.badge_color,
                        font_badge,
                        fmt_typo,
                        fmt_badge,
                    );
                }
            }
        }
    }

    let pause_reserve = if manual_paused && !frame.is_interrupt {
        14.0 * s
    } else {
        0.0
    };

    let viewport_x = cursor_x;
    let viewport_w = (slot_x + slot_w - viewport_x - pause_reserve).max(20.0 * s);

    let mut span_widths = Vec::with_capacity(frame.spans.len());
    let mut total_w = 0.0f32;
    for sp in &frame.spans {
        let fnt = if sp.bold { font_bold } else { font_reg };
        let w = measure_text(g, &sp.text, fnt, fmt_typo);
        span_widths.push(w);
        total_w += w;
    }

    let is_continuous = frame.scroll_style == ScrollStyle::ContinuousTicker
        && frame.marquee_enabled
        && frame.ticker_loop_width_hint;
    let scrolled = frame.marquee_enabled
        && frame.scroll_style != ScrollStyle::StaticEllipsis
        && (is_continuous || total_w > viewport_w + 2.0 * s);

    GdipSetClipRect(g, viewport_x, 0.0, viewport_w, bar_h, COMBINE_MODE_REPLACE);

    let draw_shadow = transparent_bg && is_dark;

    // Always render rich colored spans inside the clipped viewport (preserves stock/AI colors
    // cleanly without flattening when static non-scrolling text overflows).
    let start_x = viewport_x - if scrolled { frame.marquee_offset_px } else { 0.0 };
    draw_span_sequence(
        g,
        &frame.spans,
        &span_widths,
        start_x,
        y_shift,
        bar_h,
        is_dark,
        draw_shadow,
        s,
        cfg,
        alpha_mul,
        font_reg,
        font_bold,
        fmt_typo,
    );

    if is_continuous && total_w > 10.0 * s {
        let loop_x = start_x + total_w + 36.0 * s;
        if loop_x < viewport_x + viewport_w {
            draw_span_sequence(
                g,
                &frame.spans,
                &span_widths,
                loop_x,
                y_shift,
                bar_h,
                is_dark,
                draw_shadow,
                s,
                cfg,
                alpha_mul,
                font_reg,
                font_bold,
                fmt_typo,
            );
        }
    }

    GdipResetClip(g);

    if pause_reserve > 0.0 {
        let px = slot_x + slot_w - 10.0 * s;
        let mut pbr: *mut GpSolidFill = ptr::null_mut();
        GdipCreateSolidFill(
            if is_dark {
                argb(180, 220, 230, 245)
            } else {
                argb(180, 40, 48, 64)
            },
            &mut pbr,
        );
        if !pbr.is_null() {
            let p1 = create_rounded_rect_path(px, bar_h * 0.5 - 5.0 * s, 2.4 * s, 10.0 * s, 1.0 * s);
            let p2 = create_rounded_rect_path(
                px + 4.4 * s,
                bar_h * 0.5 - 5.0 * s,
                2.4 * s,
                10.0 * s,
                1.0 * s,
            );
            if !p1.is_null() {
                GdipFillPath(g, pbr as *mut GpBrush, p1);
                GdipDeletePath(p1);
            }
            if !p2.is_null() {
                GdipFillPath(g, pbr as *mut GpBrush, p2);
                GdipDeletePath(p2);
            }
            GdipDeleteBrush(pbr as *mut GpBrush);
        }
    }

    (total_w, viewport_x, viewport_w, scrolled)
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_compact_pill(
    g: *mut GpGraphics,
    x: f32,
    bar_h: f32,
    y_shift: f32,
    s: f32,
    alpha_mul: f32,
    label: &str,
    bg_color: u32,
    font_badge: *mut GpFont,
    fmt_typo: *mut GpStringFormat,
    fmt_badge: *mut GpStringFormat,
) -> f32 {
    if label.is_empty() {
        return 0.0;
    }
    let tw = measure_text(g, label, font_badge, fmt_typo);
    let pw = (tw + 10.0 * s).clamp(26.0 * s, 64.0 * s);
    let ph = (bar_h - 12.0 * s).clamp(16.0 * s, 21.0 * s);
    let py = (bar_h - ph) * 0.5 + y_shift * 0.4;
    let bpath = create_rounded_rect_path(x, py, pw, ph, ph * 0.45);
    let mut bfill: *mut GpSolidFill = ptr::null_mut();
    GdipCreateSolidFill(with_alpha(bg_color, (230.0 * alpha_mul) as u8), &mut bfill);
    if !bpath.is_null() && !bfill.is_null() {
        GdipFillPath(g, bfill as *mut GpBrush, bpath);
    }
    if !bfill.is_null() {
        GdipDeleteBrush(bfill as *mut GpBrush);
    }
    if !bpath.is_null() {
        GdipDeletePath(bpath);
    }
    let mut bt_br: *mut GpSolidFill = ptr::null_mut();
    GdipCreateSolidFill(argb((252.0 * alpha_mul) as u8, 255, 255, 255), &mut bt_br);
    if !bt_br.is_null() {
        let wtext = to_wide(label);
        let rect = RectF {
            x,
            y: py - 0.5 * s,
            width: pw,
            height: ph + 1.0 * s,
        };
        GdipDrawString(
            g,
            wtext.as_ptr(),
            (wtext.len() - 1) as i32,
            font_badge,
            &rect,
            fmt_badge,
            bt_br as *const GpBrush,
        );
        GdipDeleteBrush(bt_br as *mut GpBrush);
    }
    pw + 6.0 * s
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_span_sequence(
    g: *mut GpGraphics,
    spans: &[TextSpan],
    widths: &[f32],
    start_x: f32,
    y_shift: f32,
    bar_h: f32,
    is_dark: bool,
    draw_shadow: bool,
    s: f32,
    cfg: &AppConfig,
    alpha_mul: f32,
    font_reg: *mut GpFont,
    font_bold: *mut GpFont,
    fmt: *mut GpStringFormat,
) {
    let mut x = start_x;
    for (sp, &w) in spans.iter().zip(widths.iter()) {
        let fnt = if sp.bold { font_bold } else { font_reg };
        let col = resolve_span_color(sp.tone, is_dark, cfg, alpha_mul);
        draw_text_run(
            g,
            &sp.text,
            x,
            y_shift,
            w + 8.0 * s,
            bar_h,
            fnt,
            fmt,
            col,
            draw_shadow,
            s,
        );
        x += w;
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_text_run(
    g: *mut GpGraphics,
    text: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    font: *mut GpFont,
    fmt: *mut GpStringFormat,
    color: u32,
    draw_shadow: bool,
    s: f32,
) {
    if text.is_empty() || font.is_null() || fmt.is_null() {
        return;
    }
    let wide = to_wide(text);

    if draw_shadow {
        let a = ((color >> 24) as f32 * 0.45) as u8;
        let mut sbr: *mut GpSolidFill = ptr::null_mut();
        GdipCreateSolidFill(argb(a, 0, 0, 0), &mut sbr);
        if !sbr.is_null() {
            let srect = RectF {
                x: x + 0.8 * s,
                y: y + 0.8 * s,
                width: w.max(1.0),
                height: h,
            };
            GdipDrawString(
                g,
                wide.as_ptr(),
                (wide.len() - 1) as i32,
                font,
                &srect,
                fmt,
                sbr as *const GpBrush,
            );
            GdipDeleteBrush(sbr as *mut GpBrush);
        }
    }

    let mut br: *mut GpSolidFill = ptr::null_mut();
    GdipCreateSolidFill(color, &mut br);
    if br.is_null() {
        return;
    }
    let rect = RectF {
        x,
        y,
        width: w.max(1.0),
        height: h,
    };
    GdipDrawString(
        g,
        wide.as_ptr(),
        (wide.len() - 1) as i32,
        font,
        &rect,
        fmt,
        br as *const GpBrush,
    );
    GdipDeleteBrush(br as *mut GpBrush);
}

unsafe fn measure_text(
    g: *mut GpGraphics,
    text: &str,
    font: *mut GpFont,
    fmt: *mut GpStringFormat,
) -> f32 {
    if text.is_empty() || font.is_null() || fmt.is_null() {
        return 0.0;
    }
    let wide = to_wide(text);
    let layout = RectF {
        x: 0.0,
        y: 0.0,
        width: 12000.0,
        height: 120.0,
    };
    let mut bbox = RectF::default();
    let mut fitted = 0i32;
    let mut lines = 0i32;
    if GdipMeasureString(
        g,
        wide.as_ptr(),
        (wide.len() - 1) as i32,
        font,
        &layout,
        fmt,
        &mut bbox,
        &mut fitted,
        &mut lines,
    ) == 0
    {
        bbox.width
    } else {
        (text.chars().count() as f32) * 10.0
    }
}

unsafe fn create_font_family(name: &str) -> *mut GpFontFamily {
    let mut fam: *mut GpFontFamily = ptr::null_mut();
    let wide = to_wide(name);
    if GdipCreateFontFamilyFromName(wide.as_ptr(), ptr::null_mut(), &mut fam) == 0 && !fam.is_null()
    {
        return fam;
    }
    GdipGetGenericFontFamilySansSerif(&mut fam);
    fam
}

fn resolve_span_color(tone: SpanTone, is_dark: bool, cfg: &AppConfig, alpha_mul: f32) -> u32 {
    let stk = &cfg.modules.stock;
    let up_rgb = parse_hex_rgb(
        &stk.up_color,
        if is_dark { (255, 96, 102) } else { (217, 45, 32) },
    );
    let down_rgb = parse_hex_rgb(
        &stk.down_color,
        if is_dark { (52, 211, 153) } else { (4, 120, 87) },
    );

    let (r, g, b) = match tone {
        SpanTone::Primary => {
            if is_dark {
                (244, 247, 255)
            } else {
                (17, 24, 39)
            }
        }
        SpanTone::Secondary => {
            if is_dark {
                (176, 186, 206)
            } else {
                (71, 85, 105)
            }
        }
        SpanTone::Accent => {
            if is_dark {
                parse_hex_rgb(&cfg.appearance.accent_color, (76, 194, 255))
            } else {
                (0, 95, 184)
            }
        }
        SpanTone::Positive => match stk.color_scheme {
            StockColorScheme::Cn => up_rgb,
            StockColorScheme::Us => down_rgb,
        },
        SpanTone::Negative => match stk.color_scheme {
            StockColorScheme::Cn => down_rgb,
            StockColorScheme::Us => up_rgb,
        },
        SpanTone::StockName => {
            if !stk.name_color.trim().is_empty() {
                parse_hex_rgb(&stk.name_color, (17, 24, 39))
            } else if is_dark {
                (244, 247, 255)
            } else {
                (17, 24, 39)
            }
        }
        SpanTone::StockFlat => parse_hex_rgb(
            &stk.flat_color,
            if is_dark { (160, 174, 192) } else { (71, 85, 105) },
        ),
        SpanTone::Warning => {
            if is_dark {
                (251, 191, 36)
            } else {
                (180, 83, 9)
            }
        }
        SpanTone::Custom(c) => {
            let a = (((c >> 24) as f32) * alpha_mul).clamp(0.0, 255.0) as u8;
            if !is_dark {
                let cr = (((c >> 16) & 0xFF) as f32 * 0.72) as u8;
                let cg = (((c >> 8) & 0xFF) as f32 * 0.72) as u8;
                let cb = ((c & 0xFF) as f32 * 0.72) as u8;
                return argb(a, cr, cg, cb);
            }
            return with_alpha(c, a);
        }
    };
    argb((255.0 * alpha_mul).clamp(0.0, 255.0) as u8, r, g, b)
}
