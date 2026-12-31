//! Embedded official brand icons (64x64 transparent PNGs decoded natively via GDI+)
//! plus crisp floating WeChat dual-bubble vector icon and Daozai-style animated music spectrum.

use crate::gdiplus::{
    argb, create_rounded_rect_path, load_gp_image_from_bytes, GdipCreatePen1, GdipCreateSolidFill,
    GdipDeleteBrush, GdipDeletePath, GdipDeletePen, GdipDisposeImage, GdipDrawImageRect,
    GdipDrawLine, GdipFillEllipse, GdipFillPath, GdipFillPolygon, GdipSetInterpolationMode,
    GdipSetPenEndCap, GdipSetPenLineJoin, GdipSetPenStartCap, GpBrush, GpGraphics, GpImage, GpPen,
    GpSolidFill, PointF, FILL_MODE_ALTERNATE, INTERPOLATION_MODE_HIGH_QUALITY_BICUBIC,
    LINE_CAP_ROUND, LINE_JOIN_ROUND, UNIT_PIXEL,
};
use std::ptr;

static PNG_NETEASE: &[u8] = include_bytes!("../assets/icons/netease.png");
static PNG_TONGHUASHUN: &[u8] = include_bytes!("../assets/icons/tonghuashun.png");
static PNG_MS_TODO: &[u8] = include_bytes!("../assets/icons/ms_todo.png");
static PNG_AI_ANTIGRAVITY: &[u8] = include_bytes!("../assets/icons/ai_antigravity.png");
static PNG_AI_CURSOR: &[u8] = include_bytes!("../assets/icons/ai_cursor.png");
static PNG_AI_DEEPSEEK: &[u8] = include_bytes!("../assets/icons/ai_deepseek.png");
static PNG_AI_QODER: &[u8] = include_bytes!("../assets/icons/ai_qoder.png");
static PNG_AI_T3CODE: &[u8] = include_bytes!("../assets/icons/ai_t3code.png");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrandIcon {
    NetEase = 0,
    Tonghuashun = 1,
    MsTodo = 2,
    AiAntigravity = 3,
    AiCursor = 4,
    AiDeepSeek = 5,
    AiQoder = 6,
    AiT3Code = 7,
}

const BRAND_ICON_COUNT: usize = 8;

/// Per-renderer cache of decoded GDI+ `GpImage` handles (zero per-frame PNG decoding).
pub struct BrandIconCache {
    images: [*mut GpImage; BRAND_ICON_COUNT],
    loaded: [bool; BRAND_ICON_COUNT],
}

impl BrandIconCache {
    pub fn new() -> Self {
        Self {
            images: [ptr::null_mut(); BRAND_ICON_COUNT],
            loaded: [false; BRAND_ICON_COUNT],
        }
    }

    pub unsafe fn draw(&mut self, g: *mut GpGraphics, icon: BrandIcon, x: f32, y: f32, size: f32) {
        let idx = icon as usize;
        if !self.loaded[idx] {
            self.loaded[idx] = true;
            let bytes = match icon {
                BrandIcon::NetEase => PNG_NETEASE,
                BrandIcon::Tonghuashun => PNG_TONGHUASHUN,
                BrandIcon::MsTodo => PNG_MS_TODO,
                BrandIcon::AiAntigravity => PNG_AI_ANTIGRAVITY,
                BrandIcon::AiCursor => PNG_AI_CURSOR,
                BrandIcon::AiDeepSeek => PNG_AI_DEEPSEEK,
                BrandIcon::AiQoder => PNG_AI_QODER,
                BrandIcon::AiT3Code => PNG_AI_T3CODE,
            };
            self.images[idx] = load_gp_image_from_bytes(bytes);
        }
        let img = self.images[idx];
        if !img.is_null() {
            GdipSetInterpolationMode(g, INTERPOLATION_MODE_HIGH_QUALITY_BICUBIC);
            GdipDrawImageRect(g, img, x, y, size, size);
        }
    }
}

impl Drop for BrandIconCache {
    fn drop(&mut self) {
        unsafe {
            for img in &mut self.images {
                if !img.is_null() {
                    GdipDisposeImage(*img);
                    *img = ptr::null_mut();
                }
            }
        }
    }
}

/// Resolves the matching official Agent brand icon from process name or display label.
pub fn resolve_ai_brand_icon(click_process: Option<&str>, first_span: &str) -> BrandIcon {
    let mut combined = String::new();
    if let Some(p) = click_process {
        combined.push_str(p);
        combined.push(' ');
    }
    combined.push_str(first_span);
    let low = combined.to_ascii_lowercase();

    if low.contains("antigravity") || low.contains("agy") {
        BrandIcon::AiAntigravity
    } else if low.contains("t3") {
        BrandIcon::AiT3Code
    } else if low.contains("cursor") {
        BrandIcon::AiCursor
    } else if low.contains("qoder") {
        BrandIcon::AiQoder
    } else {
        BrandIcon::AiDeepSeek
    }
}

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

/// Draws pure floating WeChat dual-tone green speech bubbles (no box background,
/// matching Daozai / modern tray style: deeper green back bubble + mint-green front bubble
/// + dark eyes + bright red notification dot).
pub unsafe fn draw_wechat_icon(
    g: *mut GpGraphics,
    x: f32,
    y: f32,
    size: f32,
    alpha: u8,
    pulse: f32,
    show_unread_dot: bool,
) {
    let back_green = argb(alpha, 45, 198, 102);  // Rich WeChat green #2DC666
    let front_green = argb(alpha, 140, 232, 164); // Soft mint green #8CE8A4
    let eye_dark = argb(alpha, 22, 34, 26);

    // Back (larger) bubble — top-left
    let bx = x + size * 0.04;
    let by = y + size * 0.14;
    let bw = size * 0.64;
    let bh = size * 0.52;
    fill_ellipse(g, bx, by, bw, bh, back_green);
    // Back bubble tail (bottom-left)
    fill_poly(
        g,
        &[
            PointF { x: bx + bw * 0.16, y: by + bh * 0.76 },
            PointF { x: bx + bw * 0.05, y: by + bh * 1.15 },
            PointF { x: bx + bw * 0.42, y: by + bh * 0.92 },
        ],
        back_green,
    );
    // Dark eyes on back bubble
    let eye_d = (size * 0.095).max(1.5);
    fill_ellipse(g, bx + bw * 0.27, by + bh * 0.34, eye_d, eye_d, eye_dark);
    fill_ellipse(g, bx + bw * 0.59, by + bh * 0.34, eye_d, eye_d, eye_dark);

    // Front (smaller) mint-green bubble — bottom-right
    let fx = x + size * 0.38;
    let fy = y + size * 0.40;
    let fw = size * 0.56;
    let fh = size * 0.46;
    fill_ellipse(g, fx, fy, fw, fh, front_green);
    // Front bubble tail (bottom-right)
    fill_poly(
        g,
        &[
            PointF { x: fx + fw * 0.56, y: fy + fh * 0.86 },
            PointF { x: fx + fw * 0.93, y: fy + fh * 1.14 },
            PointF { x: fx + fw * 0.84, y: fy + fh * 0.72 },
        ],
        front_green,
    );
    // Dark eyes on front bubble
    let eye2 = (size * 0.085).max(1.4);
    fill_ellipse(g, fx + fw * 0.26, fy + fh * 0.36, eye2, eye2, eye_dark);
    fill_ellipse(g, fx + fw * 0.58, fy + fh * 0.36, eye2, eye2, eye_dark);

    // Red unread notification dot floating cleanly at top-right
    if show_unread_dot {
        let dot_a = ((195.0 + 60.0 * pulse) * (alpha as f32 / 255.0)) as u8;
        let ds = (size * 0.30).max(5.0);
        fill_ellipse(
            g,
            x + size - ds * 0.88,
            y + size * 0.02,
            ds,
            ds,
            argb(dot_a, 255, 59, 48),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_per_agent_brand_icons_accurately() {
        assert_eq!(
            resolve_ai_brand_icon(Some("Antigravity"), "Antigravity"),
            BrandIcon::AiAntigravity
        );
        assert_eq!(
            resolve_ai_brand_icon(Some("T3 Code"), "T3 Code"),
            BrandIcon::AiT3Code
        );
        assert_eq!(
            resolve_ai_brand_icon(Some("Cursor"), "Cursor"),
            BrandIcon::AiCursor
        );
        assert_eq!(
            resolve_ai_brand_icon(Some("Qoder CN IDE"), "Qoder"),
            BrandIcon::AiQoder
        );
        assert_eq!(
            resolve_ai_brand_icon(Some("DeepSeek Harness"), "DeepSeek"),
            BrandIcon::AiDeepSeek
        );
        assert_eq!(resolve_ai_brand_icon(None, "CustomAI"), BrandIcon::AiDeepSeek);
    }
}
