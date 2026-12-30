use crate::config::{parse_hex_rgb, AppConfig, ScrollStyle, StockColorScheme, ThemeMode, TransitionStyle};
use crate::engine::{hash_spans, DisplayEngine, ResolvedSlotFrame};
use crate::gdiplus::{
    apply_horizontal_edge_fade, argb, create_rounded_rect_path, with_alpha, GdipCreateFont,
    GdipCreateFontFamilyFromName, GdipCreateFromHDC, GdipCreatePen1, GdipCreateSolidFill,
    GdipCreateStringFormat, GdipDeleteBrush, GdipDeleteFont, GdipDeleteFontFamily,
    GdipDeleteGraphics, GdipDeletePath,
    GdipDeletePen, GdipDeleteStringFormat, GdipDrawLine, GdipDrawPath, GdipDrawString,
    GdipFillEllipse, GdipFillPath, GdipGetGenericFontFamilySansSerif, GdipMeasureString,
    GdipResetClip, GdipSetClipRect, GdipSetPixelOffsetMode, GdipSetSmoothingMode,
    GdipSetStringFormatAlign, GdipSetStringFormatFlags, GdipSetStringFormatLineAlign,
    GdipSetStringFormatTrimming, GdipSetTextRenderingHint, GdipStringFormatGetGenericTypographic,
    GpBrush, GpFont, GpFontFamily, GpGraphics, GpPen, GpSolidFill, GpStringFormat, LayeredSurface,
    RectF, COMBINE_MODE_REPLACE, FONT_STYLE_BOLD, FONT_STYLE_REGULAR, PIXEL_OFFSET_MODE_HIGH_QUALITY,
    SMOOTHING_MODE_HIGH_QUALITY, STRING_ALIGNMENT_CENTER, STRING_ALIGNMENT_NEAR,
    STRING_FORMAT_FLAGS_MEASURE_TRAILING_SPACES, STRING_FORMAT_FLAGS_NO_WRAP,
    STRING_TRIMMING_ELLIPSIS_CHARACTER, STRING_TRIMMING_NONE,
    TEXT_RENDERING_HINT_ANTI_ALIAS_GRID_FIT, UNIT_PIXEL,
};
use crate::model::{SpanTone, TextSpan};
use crate::win_util::to_wide;
use std::ptr;

pub struct BarRenderer {
    pub surface: LayeredSurface,
}

impl BarRenderer {
    pub fn new() -> Self {
        Self {
            surface: LayeredSurface::new(),
        }
    }

    pub fn render(&mut self, width: i32, height: i32, cfg: &AppConfig, engine: &mut DisplayEngine) {
        if !self.surface.ensure_size(width, height) {
            return;
        }
        self.surface.clear();

        let frames = engine.resolve_frames(cfg);
        if frames.is_empty() {
            return;
        }

        let is_dark = cfg.appearance.theme == ThemeMode::Dark;
        let (bg_r, bg_g, bg_b) = parse_hex_rgb(
            &cfg.appearance.bg_color,
            if is_dark { (27, 30, 40) } else { (244, 246, 250) },
        );
        let (bd_r, bd_g, bd_b) = parse_hex_rgb(
            &cfg.appearance.border_color,
            if is_dark { (58, 66, 86) } else { (205, 212, 224) },
        );
        let (ac_r, ac_g, ac_b) = parse_hex_rgb(&cfg.appearance.accent_color, (76, 194, 255));

        let mut measured_updates: Vec<(usize, f32, f32, u64, bool)> = Vec::new();
        let mut fade_regions: Vec<(i32, i32, i32, i32)> = Vec::new();

        unsafe {
            let mut g: *mut GpGraphics = ptr::null_mut();
            if GdipCreateFromHDC(self.surface.hdc(), &mut g) != 0 || g.is_null() {
                return;
            }
            GdipSetSmoothingMode(g, SMOOTHING_MODE_HIGH_QUALITY);
            GdipSetPixelOffsetMode(g, PIXEL_OFFSET_MODE_HIGH_QUALITY);
            GdipSetTextRenderingHint(g, TEXT_RENDERING_HINT_ANTI_ALIAS_GRID_FIT);

            let wf = width as f32;
            let hf = height as f32;

            // 1. Background pill
            let hovered_boost = if engine.hovered { 28u8 } else { 0u8 };
            let bg_alpha = cfg.appearance.bg_opacity.saturating_add(hovered_boost);
            let is_interrupt = frames.first().is_some_and(|f| f.is_interrupt);
            if bg_alpha > 0 || is_interrupt {
                let path = create_rounded_rect_path(
                    0.5,
                    0.5,
                    wf - 1.0,
                    hf - 1.0,
                    cfg.appearance.corner_radius,
                );
                let actual_alpha = if is_interrupt {
                    bg_alpha.max(210)
                } else {
                    bg_alpha
                };
                let mut fill_br: *mut GpSolidFill = ptr::null_mut();
                GdipCreateSolidFill(argb(actual_alpha, bg_r, bg_g, bg_b), &mut fill_br);
                if !path.is_null() && !fill_br.is_null() {
                    GdipFillPath(g, fill_br as *mut GpBrush, path);
                }
                if !fill_br.is_null() {
                    GdipDeleteBrush(fill_br as *mut GpBrush);
                }

                // Subtle border (or pulsing highlight border on interrupt)
                let border_col = if is_interrupt {
                    let f = &frames[0];
                    let a = (140.0 + 100.0 * f.pulse_phase) as u8;
                    with_alpha(f.badge_color, a)
                } else if engine.hovered {
                    argb(140, ac_r, ac_g, ac_b)
                } else {
                    argb((actual_alpha / 2).max(40), bd_r, bd_g, bd_b)
                };
                let mut pen: *mut GpPen = ptr::null_mut();
                GdipCreatePen1(
                    border_col,
                    if is_interrupt { 1.4 } else { 1.0 },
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
            }

            // 2. Prepare GDI+ fonts & string formats
            let font_fam = create_font_family(&cfg.appearance.font_family);
            let mut font_reg: *mut GpFont = ptr::null_mut();
            let mut font_bold: *mut GpFont = ptr::null_mut();
            let mut font_badge: *mut GpFont = ptr::null_mut();
            GdipCreateFont(
                font_fam,
                cfg.appearance.font_size,
                FONT_STYLE_REGULAR,
                UNIT_PIXEL,
                &mut font_reg,
            );
            GdipCreateFont(
                font_fam,
                cfg.appearance.font_size,
                FONT_STYLE_BOLD,
                UNIT_PIXEL,
                &mut font_bold,
            );
            GdipCreateFont(
                font_fam,
                (cfg.appearance.font_size - 2.0).max(9.5),
                FONT_STYLE_BOLD,
                UNIT_PIXEL,
                &mut font_badge,
            );

            let mut fmt_typo: *mut GpStringFormat = ptr::null_mut();
            GdipStringFormatGetGenericTypographic(&mut fmt_typo);
            if !fmt_typo.is_null() {
                GdipSetStringFormatFlags(
                    fmt_typo,
                    STRING_FORMAT_FLAGS_NO_WRAP | STRING_FORMAT_FLAGS_MEASURE_TRAILING_SPACES,
                );
                GdipSetStringFormatAlign(fmt_typo, STRING_ALIGNMENT_NEAR);
                GdipSetStringFormatLineAlign(fmt_typo, STRING_ALIGNMENT_CENTER);
                GdipSetStringFormatTrimming(fmt_typo, STRING_TRIMMING_NONE);
            }

            let mut fmt_ellipsis: *mut GpStringFormat = ptr::null_mut();
            GdipStringFormatGetGenericTypographic(&mut fmt_ellipsis);
            if !fmt_ellipsis.is_null() {
                GdipSetStringFormatFlags(fmt_ellipsis, STRING_FORMAT_FLAGS_NO_WRAP);
                GdipSetStringFormatAlign(fmt_ellipsis, STRING_ALIGNMENT_NEAR);
                GdipSetStringFormatLineAlign(fmt_ellipsis, STRING_ALIGNMENT_CENTER);
                GdipSetStringFormatTrimming(fmt_ellipsis, STRING_TRIMMING_ELLIPSIS_CHARACTER);
            }

            let mut fmt_badge: *mut GpStringFormat = ptr::null_mut();
            GdipCreateStringFormat(STRING_FORMAT_FLAGS_NO_WRAP, 0, &mut fmt_badge);
            if !fmt_badge.is_null() {
                GdipSetStringFormatAlign(fmt_badge, STRING_ALIGNMENT_CENTER);
                GdipSetStringFormatLineAlign(fmt_badge, STRING_ALIGNMENT_CENTER);
            }

            // 3. Render each slot
            let slot_count = frames.len();
            let pad_x = 8.0f32;
            let inner_w = (wf - pad_x * 2.0).max(20.0);
            let slot_gap = 10.0f32;
            let slot_w = (inner_w - slot_gap * (slot_count as f32 - 1.0)) / slot_count as f32;

            for (idx, frame) in frames.iter().enumerate() {
                let sx = pad_x + idx as f32 * (slot_w + slot_gap);

                // Divider between multi-slot items
                if idx > 0 {
                    let div_x = sx - slot_gap * 0.5;
                    let mut div_pen: *mut GpPen = ptr::null_mut();
                    GdipCreatePen1(
                        if is_dark {
                            argb(85, 255, 255, 255)
                        } else {
                            argb(75, 0, 0, 0)
                        },
                        1.0,
                        UNIT_PIXEL,
                        &mut div_pen,
                    );
                    if !div_pen.is_null() {
                        GdipDrawLine(g, div_pen, div_x, 6.0, div_x, hf - 6.0);
                        GdipDeletePen(div_pen);
                    }
                }

                let (content_w, viewport_x, viewport_w, scrolled) = draw_slot(
                    g,
                    frame,
                    sx,
                    slot_w,
                    hf,
                    cfg,
                    engine.manual_paused,
                    font_reg,
                    font_bold,
                    font_badge,
                    fmt_typo,
                    fmt_ellipsis,
                    fmt_badge,
                );

                let sig = hash_spans(&frame.spans);
                measured_updates.push((idx, content_w, viewport_w, sig, frame.is_interrupt));

                if scrolled {
                    let fl = if frame.marquee_offset_px > 1.0 { 10 } else { 0 };
                    let fr = 12;
                    fade_regions.push((viewport_x as i32, viewport_w as i32, fl, fr));
                }
            }

            // Cleanup GDI+ handles
            if !fmt_typo.is_null() {
                GdipDeleteStringFormat(fmt_typo);
            }
            if !fmt_ellipsis.is_null() {
                GdipDeleteStringFormat(fmt_ellipsis);
            }
            if !fmt_badge.is_null() {
                GdipDeleteStringFormat(fmt_badge);
            }
            if !font_reg.is_null() {
                GdipDeleteFont(font_reg);
            }
            if !font_bold.is_null() {
                GdipDeleteFont(font_bold);
            }
            if !font_badge.is_null() {
                GdipDeleteFont(font_badge);
            }
            if !font_fam.is_null() {
                GdipDeleteFontFamily(font_fam);
            }
            GdipDeleteGraphics(g);
        }

        // 4. Soft edge alpha fade on scrolled viewports
        for (vx, vw, fl, fr) in fade_regions {
            apply_horizontal_edge_fade(&mut self.surface, vx, vw, fl, fr);
        }

        // 5. Feed exact measured widths back into DisplayEngine
        for (idx, cw, vw, sig, is_intr) in measured_updates {
            engine.report_slot_metrics(idx, cw, vw, sig, is_intr);
        }
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_slot(
    g: *mut GpGraphics,
    frame: &ResolvedSlotFrame,
    slot_x: f32,
    slot_w: f32,
    bar_h: f32,
    cfg: &AppConfig,
    manual_paused: bool,
    font_reg: *mut GpFont,
    font_bold: *mut GpFont,
    font_badge: *mut GpFont,
    fmt_typo: *mut GpStringFormat,
    fmt_ellipsis: *mut GpStringFormat,
    fmt_badge: *mut GpStringFormat,
) -> (f32, f32, f32, bool) {
    let mut cursor_x = slot_x;

    // Transition animation offset & alpha
    let ease = 1.0 - (1.0 - frame.transition_progress).powi(3);
    let (y_shift, alpha_mul) = match frame.transition_style {
        TransitionStyle::SlideUp => ((1.0 - ease) * 10.0, ease.clamp(0.15, 1.0)),
        TransitionStyle::Fade => (0.0, ease.clamp(0.05, 1.0)),
        TransitionStyle::None => (0.0, 1.0),
    };

    // Optional module badge pill
    if cfg.appearance.show_module_badge {
        let badge_w_text = measure_text(g, &frame.badge, font_badge, fmt_typo);
        let dot_extra = if frame.active_dot { 9.0 } else { 0.0 };
        let badge_w = (badge_w_text + 12.0 + dot_extra).clamp(32.0, 96.0);
        let badge_h = (bar_h - 10.0).clamp(16.0, 22.0);
        let badge_y = (bar_h - badge_h) * 0.5 + y_shift * 0.4;

        let bpath = create_rounded_rect_path(cursor_x, badge_y, badge_w, badge_h, badge_h * 0.45);
        let badge_bg_a = if frame.is_interrupt {
            (210.0 * alpha_mul) as u8
        } else {
            (180.0 * alpha_mul) as u8
        };
        let mut bfill: *mut GpSolidFill = ptr::null_mut();
        GdipCreateSolidFill(with_alpha(frame.badge_color, badge_bg_a), &mut bfill);
        if !bpath.is_null() && !bfill.is_null() {
            GdipFillPath(g, bfill as *mut GpBrush, bpath);
        }
        if !bfill.is_null() {
            GdipDeleteBrush(bfill as *mut GpBrush);
        }
        if !bpath.is_null() {
            GdipDeletePath(bpath);
        }

        let mut text_x = cursor_x;
        let mut text_w = badge_w;
        if frame.active_dot {
            let dot_a = ((150.0 + 105.0 * frame.pulse_phase) * alpha_mul) as u8;
            let mut dot_br: *mut GpSolidFill = ptr::null_mut();
            GdipCreateSolidFill(argb(dot_a, 255, 255, 255), &mut dot_br);
            if !dot_br.is_null() {
                let ds = 5.0;
                GdipFillEllipse(
                    g,
                    dot_br as *mut GpBrush,
                    cursor_x + 6.0,
                    badge_y + (badge_h - ds) * 0.5,
                    ds,
                    ds,
                );
                GdipDeleteBrush(dot_br as *mut GpBrush);
            }
            text_x += 7.0;
            text_w -= 7.0;
        }

        let mut bt_br: *mut GpSolidFill = ptr::null_mut();
        GdipCreateSolidFill(argb((250.0 * alpha_mul) as u8, 255, 255, 255), &mut bt_br);
        if !bt_br.is_null() {
            let wtext = to_wide(&frame.badge);
            let rect = RectF {
                x: text_x,
                y: badge_y - 0.5,
                width: text_w,
                height: badge_h + 1.0,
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

        cursor_x += badge_w + 7.0;
    }

    // Optional tiny pause indicator when user manually pinned the slot
    let pause_reserve = if manual_paused && !frame.is_interrupt {
        14.0
    } else {
        0.0
    };

    let viewport_x = cursor_x;
    let viewport_w = (slot_x + slot_w - viewport_x - pause_reserve).max(20.0);

    // Measure total span width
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
        && (is_continuous || total_w > viewport_w + 2.0);

    // Clip to text viewport
    GdipSetClipRect(g, viewport_x, 0.0, viewport_w, bar_h, COMBINE_MODE_REPLACE);

    if !scrolled && frame.scroll_style == ScrollStyle::StaticEllipsis && total_w > viewport_w {
        // Draw concatenated plain text with clean ellipsis truncation
        let mut combined = String::new();
        for sp in &frame.spans {
            combined.push_str(&sp.text);
        }
        let col = resolve_span_color(
            frame.spans.first().map_or(SpanTone::Primary, |s| s.tone),
            cfg,
            alpha_mul,
        );
        draw_text_run(
            g,
            &combined,
            viewport_x,
            y_shift,
            viewport_w,
            bar_h,
            font_reg,
            fmt_ellipsis,
            col,
        );
    } else {
        let start_x = viewport_x - if scrolled { frame.marquee_offset_px } else { 0.0 };
        draw_span_sequence(
            g,
            &frame.spans,
            &span_widths,
            start_x,
            y_shift,
            bar_h,
            cfg,
            alpha_mul,
            font_reg,
            font_bold,
            fmt_typo,
        );

        // Seamless wrap-around copy for continuous ticker mode
        if is_continuous && total_w > 10.0 {
            let loop_x = start_x + total_w + 36.0;
            if loop_x < viewport_x + viewport_w {
                draw_span_sequence(
                    g,
                    &frame.spans,
                    &span_widths,
                    loop_x,
                    y_shift,
                    bar_h,
                    cfg,
                    alpha_mul,
                    font_reg,
                    font_bold,
                    fmt_typo,
                );
            }
        }
    }

    GdipResetClip(g);

    // Tiny "‖" icon on the right when manually paused
    if pause_reserve > 0.0 {
        let px = slot_x + slot_w - 10.0;
        let mut pbr: *mut GpSolidFill = ptr::null_mut();
        GdipCreateSolidFill(
            if cfg.appearance.theme == ThemeMode::Dark {
                argb(170, 220, 230, 245)
            } else {
                argb(170, 40, 48, 64)
            },
            &mut pbr,
        );
        if !pbr.is_null() {
            let p1 = create_rounded_rect_path(px, bar_h * 0.5 - 5.0, 2.5, 10.0, 1.0);
            let p2 = create_rounded_rect_path(px + 4.5, bar_h * 0.5 - 5.0, 2.5, 10.0, 1.0);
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
unsafe fn draw_span_sequence(
    g: *mut GpGraphics,
    spans: &[TextSpan],
    widths: &[f32],
    start_x: f32,
    y_shift: f32,
    bar_h: f32,
    cfg: &AppConfig,
    alpha_mul: f32,
    font_reg: *mut GpFont,
    font_bold: *mut GpFont,
    fmt: *mut GpStringFormat,
) {
    let mut x = start_x;
    for (sp, &w) in spans.iter().zip(widths.iter()) {
        let fnt = if sp.bold { font_bold } else { font_reg };
        let col = resolve_span_color(sp.tone, cfg, alpha_mul);
        draw_text_run(g, &sp.text, x, y_shift, w + 8.0, bar_h, fnt, fmt, col);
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
) {
    if text.is_empty() || font.is_null() || fmt.is_null() {
        return;
    }
    let mut br: *mut GpSolidFill = ptr::null_mut();
    GdipCreateSolidFill(color, &mut br);
    if br.is_null() {
        return;
    }
    let wide = to_wide(text);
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
        width: 10000.0,
        height: 60.0,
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
        (text.chars().count() as f32) * 8.0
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

fn resolve_span_color(tone: SpanTone, cfg: &AppConfig, alpha_mul: f32) -> u32 {
    let is_dark = cfg.appearance.theme == ThemeMode::Dark;
    let (r, g, b) = match tone {
        SpanTone::Primary => {
            if is_dark {
                (244, 247, 255)
            } else {
                (24, 28, 38)
            }
        }
        SpanTone::Secondary => {
            if is_dark {
                (170, 180, 200)
            } else {
                (92, 102, 120)
            }
        }
        SpanTone::Accent => parse_hex_rgb(&cfg.appearance.accent_color, (76, 194, 255)),
        SpanTone::Positive => match cfg.modules.stock.color_scheme {
            StockColorScheme::Cn => (255, 96, 102), // Red up
            StockColorScheme::Us => (52, 211, 153), // Green up
        },
        SpanTone::Negative => match cfg.modules.stock.color_scheme {
            StockColorScheme::Cn => (52, 211, 153), // Green down
            StockColorScheme::Us => (255, 96, 102), // Red down
        },
        SpanTone::Warning => (251, 191, 36),
        SpanTone::Custom(c) => {
            let a = (((c >> 24) as f32) * alpha_mul).clamp(0.0, 255.0) as u8;
            return with_alpha(c, a);
        }
    };
    argb((255.0 * alpha_mul).clamp(0.0, 255.0) as u8, r, g, b)
}
