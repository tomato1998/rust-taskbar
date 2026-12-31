//! Native GDI+ vector brand icons & Daozai-inspired animated music spectrum.
//! Zero external image assets or SVG dependencies — scales crisply at any Windows DPI (100%-300%).

use crate::gdiplus::{
    argb, create_rounded_rect_path, with_alpha, GdipCreatePen1, GdipCreateSolidFill,
    GdipDeleteBrush, GdipDeletePath, GdipDeletePen, GdipDrawArc, GdipDrawLine, GdipDrawLines,
    GdipFillEllipse, GdipFillPath, GdipFillPolygon, GdipSetPenEndCap, GdipSetPenLineJoin,
    GdipSetPenStartCap, GpBrush, GpGraphics, GpPen, GpSolidFill, PointF, FILL_MODE_ALTERNATE,
    LINE_CAP_ROUND, LINE_JOIN_ROUND, UNIT_PIXEL,
};
use std::ptr;

unsafe fn create_round_pen(color: u32, width: f32) -> *mut GpPen {
    let mut pen: *mut GpPen = ptr::null_mut();
    GdipCreatePen1(color, width, UNIT_PIXEL, &mut pen);
    if !pen.is_null() {
        GdipSetPenStartCap(pen, LINE_CAP_ROUND);
        GdipSetPenEndCap(pen, LINE_CAP_ROUND);
        GdipSetPenLineJoin(pen, LINE_JOIN_ROUND);
    }
    pen
}

unsafe fn fill_round_rect(g: *mut GpGraphics, x: f32, y: f32, w: f32, h: f32, r: f32, color: u32) {
    let path = create_rounded_rect_path(x, y, w, h, r);
    let mut br: *mut GpSolidFill = ptr::null_mut();
    GdipCreateSolidFill(color, &mut br);
    if !path.is_null() && !br.is_null() {
        GdipFillPath(g, br as *mut GpBrush, path);
    }
    if !br.is_null() {
        GdipDeleteBrush(br as *mut GpBrush);
    }
    if !path.is_null() {
        GdipDeletePath(path);
    }
}

unsafe fn fill_ellipse(g: *mut GpGraphics, x: f32, y: f32, w: f32, h: f32, color: u32) {
    let mut br: *mut GpSolidFill = ptr::null_mut();
    GdipCreateSolidFill(color, &mut br);
    if !br.is_null() {
        GdipFillEllipse(g, br as *mut GpBrush, x, y, w, h);
        GdipDeleteBrush(br as *mut GpBrush);
    }
}

unsafe fn fill_poly(g: *mut GpGraphics, pts: &[PointF], color: u32) {
    if pts.is_empty() {
        return;
    }
    let mut br: *mut GpSolidFill = ptr::null_mut();
    GdipCreateSolidFill(color, &mut br);
    if !br.is_null() {
        GdipFillPolygon(
            g,
            br as *mut GpBrush,
            pts.as_ptr(),
            pts.len() as i32,
            FILL_MODE_ALTERNATE,
        );
        GdipDeleteBrush(br as *mut GpBrush);
    }
}

/// Draws the unmistakable NetEase Cloud Music crimson disc icon with stylized white cloud-note mark.
pub unsafe fn draw_netease_icon(g: *mut GpGraphics, x: f32, y: f32, size: f32, alpha: u8) {
    let red = argb(alpha, 230, 0, 38); // NetEase official crimson #E60026
    fill_ellipse(g, x, y, size, size, red);

    // Subtle soft highlight arc along top-left edge
    let hl_pen = create_round_pen(argb((alpha as f32 * 0.22) as u8, 255, 255, 255), size * 0.055);
    if !hl_pen.is_null() {
        GdipDrawArc(
            g,
            hl_pen,
            x + size * 0.06,
            y + size * 0.06,
            size * 0.88,
            size * 0.88,
            205.0,
            100.0,
        );
        GdipDeletePen(hl_pen);
    }

    let white = argb(alpha, 255, 255, 255);
    let sw = (size * 0.095).max(1.2);
    let pen = create_round_pen(white, sw);
    if !pen.is_null() {
        // Outer iconic open vinyl/clef ring (approx 275 deg sweep)
        let r1 = size * 0.54;
        let ox = x + (size - r1) * 0.5;
        let oy = y + (size - r1) * 0.5 + size * 0.04;
        GdipDrawArc(g, pen, ox, oy, r1, r1, -60.0, 278.0);

        // Inner small curved loop around note center
        let r2 = size * 0.24;
        let ix = x + (size - r2) * 0.5 - size * 0.01;
        let iy = y + (size - r2) * 0.5 + size * 0.04;
        GdipDrawArc(g, pen, ix, iy, r2, r2, 110.0, 235.0);

        // Stem rising up and slightly right to top hook (iconic NetEase cloud-music silhouette)
        let stem_pts = [
            PointF {
                x: x + size * 0.56,
                y: y + size * 0.56,
            },
            PointF {
                x: x + size * 0.45,
                y: y + size * 0.23,
            },
            PointF {
                x: x + size * 0.57,
                y: y + size * 0.17,
            },
            PointF {
                x: x + size * 0.65,
                y: y + size * 0.25,
            },
        ];
        GdipDrawLines(g, pen, stem_pts.as_ptr(), stem_pts.len() as i32);
        GdipDeletePen(pen);
    }
}

/// Draws a generic music note circular icon for non-NetEase players.
pub unsafe fn draw_music_note_icon(g: *mut GpGraphics, x: f32, y: f32, size: f32, alpha: u8) {
    fill_ellipse(g, x, y, size, size, argb(alpha, 236, 72, 153));
    let white = argb(alpha, 255, 255, 255);
    fill_ellipse(
        g,
        x + size * 0.26,
        y + size * 0.56,
        size * 0.22,
        size * 0.18,
        white,
    );
    fill_ellipse(
        g,
        x + size * 0.54,
        y + size * 0.48,
        size * 0.22,
        size * 0.18,
        white,
    );
    let pen = create_round_pen(white, (size * 0.09).max(1.2));
    if !pen.is_null() {
        GdipDrawLine(
            g,
            pen,
            x + size * 0.45,
            y + size * 0.62,
            x + size * 0.45,
            y + size * 0.28,
        );
        GdipDrawLine(
            g,
            pen,
            x + size * 0.73,
            y + size * 0.54,
            x + size * 0.73,
            y + size * 0.22,
        );
        GdipDrawLine(
            g,
            pen,
            x + size * 0.45,
            y + size * 0.28,
            x + size * 0.73,
            y + size * 0.22,
        );
        GdipDeletePen(pen);
    }
}

/// Draws Daozai-style animated 5-bar music equalizer spectrum.
#[allow(clippy::too_many_arguments)]
pub unsafe fn draw_music_spectrum(
    g: *mut GpGraphics,
    x: f32,
    cy: f32,
    width: f32,
    max_h: f32,
    time_sec: f64,
    playing: bool,
    color: u32,
) {
    let count = 5usize;
    let bar_w = (width / 8.5).max(1.5);
    let step = (width - bar_w) / (count - 1) as f32;
    let t = time_sec as f32;
    for i in 0..count {
        let u = i as f32 / (count - 1) as f32;
        let env = 0.62 + 0.38 * (u * std::f32::consts::PI).sin();
        let h = if playing {
            let p1 = t * (4.8 + i as f32 * 0.65) + i as f32 * 1.45;
            let p2 = t * (7.3 - i as f32 * 0.42) + i as f32 * 2.1;
            let amp = (p1.sin() * 0.62 + p2.sin() * 0.38) * 0.5 + 0.5;
            max_h * (0.24 + 0.76 * amp * env)
        } else {
            max_h * (0.24 + 0.12 * env)
        };
        let bx = x + i as f32 * step;
        fill_round_rect(g, bx, cy - h * 0.5, bar_w, h, bar_w * 0.5, color);
    }
}

/// Draws the unmistakable WeChat green rounded icon with dual overlapping white chat bubbles.
pub unsafe fn draw_wechat_icon(
    g: *mut GpGraphics,
    x: f32,
    y: f32,
    size: f32,
    alpha: u8,
    pulse: f32,
    show_unread_dot: bool,
) {
    let green = argb(alpha, 7, 193, 96); // WeChat official #07C160
    let white = argb(alpha, 255, 255, 255);
    fill_round_rect(g, x, y, size, size, size * 0.28, green);

    // Back (larger) bubble — top-left
    let bx = x + size * 0.15;
    let by = y + size * 0.18;
    let bw = size * 0.54;
    let bh = size * 0.44;
    fill_ellipse(g, bx, by, bw, bh, white);
    // Back bubble tail (bottom-left)
    fill_poly(
        g,
        &[
            PointF { x: bx + bw * 0.16, y: by + bh * 0.78 },
            PointF { x: bx + bw * 0.04, y: by + bh * 1.12 },
            PointF { x: bx + bw * 0.42, y: by + bh * 0.92 },
        ],
        white,
    );
    // Eyes on back bubble
    let eye_d = (size * 0.068).max(1.2);
    fill_ellipse(g, bx + bw * 0.28, by + bh * 0.34, eye_d, eye_d, green);
    fill_ellipse(g, bx + bw * 0.60, by + bh * 0.34, eye_d, eye_d, green);

    // Front (smaller) bubble — bottom-right, with green halo cutout for clean layering
    let fx = x + size * 0.38;
    let fy = y + size * 0.41;
    let fw = size * 0.47;
    let fh = size * 0.39;
    let pad = size * 0.045;
    fill_ellipse(g, fx - pad, fy - pad, fw + pad * 2.0, fh + pad * 2.0, green);
    fill_ellipse(g, fx, fy, fw, fh, white);
    // Front bubble tail (bottom-right)
    fill_poly(
        g,
        &[
            PointF { x: fx + fw * 0.58, y: fy + fh * 0.88 },
            PointF { x: fx + fw * 0.95, y: fy + fh * 1.10 },
            PointF { x: fx + fw * 0.84, y: fy + fh * 0.74 },
        ],
        white,
    );
    // Eyes on front bubble
    let eye2 = (size * 0.06).max(1.1);
    fill_ellipse(g, fx + fw * 0.28, fy + fh * 0.36, eye2, eye2, green);
    fill_ellipse(g, fx + fw * 0.60, fy + fh * 0.36, eye2, eye2, green);

    // Subtle red notification dot on top-right corner when interrupting
    if show_unread_dot {
        let dot_a = ((180.0 + 75.0 * pulse) * (alpha as f32 / 255.0)) as u8;
        let ds = (size * 0.27).max(4.5);
        fill_ellipse(
            g,
            x + size - ds * 0.78,
            y - ds * 0.12,
            ds,
            ds,
            argb(dot_a, 239, 68, 68),
        );
    }
}

/// Draws a crisp rounded Stock icon with upward trend polyline & arrowhead.
pub unsafe fn draw_stock_icon(
    g: *mut GpGraphics,
    x: f32,
    y: f32,
    size: f32,
    bg_color: u32,
    alpha: u8,
) {
    fill_round_rect(g, x, y, size, size, size * 0.28, with_alpha(bg_color, alpha));
    let pen = create_round_pen(argb(alpha, 255, 255, 255), (size * 0.095).max(1.3));
    if !pen.is_null() {
        let pts = [
            PointF { x: x + size * 0.20, y: y + size * 0.68 },
            PointF { x: x + size * 0.42, y: y + size * 0.46 },
            PointF { x: x + size * 0.56, y: y + size * 0.58 },
            PointF { x: x + size * 0.80, y: y + size * 0.30 },
        ];
        GdipDrawLines(g, pen, pts.as_ptr(), pts.len() as i32);
        // Arrowhead at top-right
        let head = [
            PointF { x: x + size * 0.63, y: y + size * 0.30 },
            PointF { x: x + size * 0.80, y: y + size * 0.30 },
            PointF { x: x + size * 0.80, y: y + size * 0.47 },
        ];
        GdipDrawLines(g, pen, head.as_ptr(), head.len() as i32);
        GdipDeletePen(pen);
    }
}

/// Draws Daozai-style 4-point AI sparkle star inside a rounded colored icon badge.
pub unsafe fn draw_ai_sparkle_icon(
    g: *mut GpGraphics,
    x: f32,
    y: f32,
    size: f32,
    bg_color: u32,
    alpha: u8,
) {
    fill_round_rect(g, x, y, size, size, size * 0.28, with_alpha(bg_color, alpha));
    let cx = x + size * 0.5;
    let cy = y + size * 0.5;
    let outer = size * 0.33;
    let inner = size * 0.11;
    let star = [
        PointF { x: cx, y: cy - outer },
        PointF { x: cx + inner, y: cy - inner },
        PointF { x: cx + outer, y: cy },
        PointF { x: cx + inner, y: cy + inner },
        PointF { x: cx, y: cy + outer },
        PointF { x: cx - inner, y: cy + inner },
        PointF { x: cx - outer, y: cy },
        PointF { x: cx - inner, y: cy - inner },
    ];
    fill_poly(g, &star, argb(alpha, 255, 255, 255));
}

/// Draws a crisp rounded Todo icon with white vector checkmark.
pub unsafe fn draw_todo_icon(
    g: *mut GpGraphics,
    x: f32,
    y: f32,
    size: f32,
    bg_color: u32,
    alpha: u8,
) {
    fill_round_rect(g, x, y, size, size, size * 0.28, with_alpha(bg_color, alpha));
    let pen = create_round_pen(argb(alpha, 255, 255, 255), (size * 0.105).max(1.4));
    if !pen.is_null() {
        let pts = [
            PointF { x: x + size * 0.25, y: y + size * 0.52 },
            PointF { x: x + size * 0.44, y: y + size * 0.70 },
            PointF { x: x + size * 0.76, y: y + size * 0.33 },
        ];
        GdipDrawLines(g, pen, pts.as_ptr(), pts.len() as i32);
        GdipDeletePen(pen);
    }
}
