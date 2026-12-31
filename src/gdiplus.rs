use std::ffi::c_void;
use std::ptr;
use windows_sys::Win32::Foundation::{HWND, POINT, SIZE};
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, AC_SRC_ALPHA,
    AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP,
    HDC, HGDIOBJ,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, UpdateLayeredWindow, HICON, ICONINFO, ULW_ALPHA,
};

pub type GpStatus = i32;
pub type GpGraphics = c_void;
pub type GpBrush = c_void;
pub type GpSolidFill = c_void;
pub type GpPen = c_void;
pub type GpPath = c_void;
pub type GpFontFamily = c_void;
pub type GpFont = c_void;
pub type GpStringFormat = c_void;
pub type GpImage = c_void;

pub const SMOOTHING_MODE_HIGH_QUALITY: i32 = 4;
pub const PIXEL_OFFSET_MODE_HIGH_QUALITY: i32 = 2;
pub const INTERPOLATION_MODE_HIGH_QUALITY_BICUBIC: i32 = 7;
pub const TEXT_RENDERING_HINT_ANTI_ALIAS: i32 = 4;
pub const UNIT_PIXEL: i32 = 2;
pub const STRING_ALIGNMENT_NEAR: i32 = 0;
pub const STRING_ALIGNMENT_CENTER: i32 = 1;
pub const STRING_ALIGNMENT_FAR: i32 = 2;
pub const FILL_MODE_ALTERNATE: i32 = 0;
pub const FONT_STYLE_REGULAR: i32 = 0;
pub const FONT_STYLE_BOLD: i32 = 1;
pub const STRING_FORMAT_FLAGS_NO_WRAP: i32 = 0x0000_1000;
pub const STRING_FORMAT_FLAGS_MEASURE_TRAILING_SPACES: i32 = 0x0000_0800;
pub const STRING_TRIMMING_NONE: i32 = 0;
pub const COMBINE_MODE_REPLACE: i32 = 0;
pub const LINE_CAP_ROUND: i32 = 2;
pub const LINE_JOIN_ROUND: i32 = 2;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct PointF {
    pub x: f32,
    pub y: f32,
}

#[repr(C)]
pub struct GdiplusStartupInput {
    pub gdiplus_version: u32,
    pub debug_event_callback: *const c_void,
    pub suppress_background_thread: i32,
    pub suppress_external_codecs: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

extern "system" {
    pub fn GdiplusStartup(
        token: *mut usize,
        input: *const GdiplusStartupInput,
        output: *mut c_void,
    ) -> GpStatus;
    pub fn GdiplusShutdown(token: usize);

    pub fn GdipCreateFromHDC(hdc: HDC, graphics: *mut *mut GpGraphics) -> GpStatus;
    pub fn GdipDeleteGraphics(graphics: *mut GpGraphics) -> GpStatus;
    pub fn GdipSetSmoothingMode(graphics: *mut GpGraphics, mode: i32) -> GpStatus;
    pub fn GdipSetPixelOffsetMode(graphics: *mut GpGraphics, mode: i32) -> GpStatus;
    pub fn GdipSetInterpolationMode(graphics: *mut GpGraphics, mode: i32) -> GpStatus;
    pub fn GdipSetTextRenderingHint(graphics: *mut GpGraphics, mode: i32) -> GpStatus;

    pub fn GdipCreateBitmapFromStream(
        stream: *mut c_void,
        bitmap: *mut *mut GpImage,
    ) -> GpStatus;
    pub fn GdipDisposeImage(image: *mut GpImage) -> GpStatus;
    pub fn GdipDrawImageRect(
        graphics: *mut GpGraphics,
        image: *mut GpImage,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    ) -> GpStatus;

    pub fn GdipSetClipRect(
        graphics: *mut GpGraphics,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        combine_mode: i32,
    ) -> GpStatus;
    pub fn GdipResetClip(graphics: *mut GpGraphics) -> GpStatus;

    pub fn GdipCreatePath(fill_mode: i32, path: *mut *mut GpPath) -> GpStatus;
    pub fn GdipDeletePath(path: *mut GpPath) -> GpStatus;
    pub fn GdipAddPathArc(
        path: *mut GpPath,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        start_angle: f32,
        sweep_angle: f32,
    ) -> GpStatus;
    pub fn GdipClosePathFigure(path: *mut GpPath) -> GpStatus;
    pub fn GdipFillPath(
        graphics: *mut GpGraphics,
        brush: *mut GpBrush,
        path: *mut GpPath,
    ) -> GpStatus;
    pub fn GdipDrawPath(
        graphics: *mut GpGraphics,
        pen: *mut GpPen,
        path: *mut GpPath,
    ) -> GpStatus;

    pub fn GdipCreateSolidFill(color: u32, brush: *mut *mut GpSolidFill) -> GpStatus;
    pub fn GdipDeleteBrush(brush: *mut GpBrush) -> GpStatus;
    pub fn GdipCreatePen1(color: u32, width: f32, unit: i32, pen: *mut *mut GpPen) -> GpStatus;
    pub fn GdipDeletePen(pen: *mut GpPen) -> GpStatus;
    pub fn GdipSetPenStartCap(pen: *mut GpPen, start_cap: i32) -> GpStatus;
    pub fn GdipSetPenEndCap(pen: *mut GpPen, end_cap: i32) -> GpStatus;
    pub fn GdipSetPenLineJoin(pen: *mut GpPen, line_join: i32) -> GpStatus;

    pub fn GdipDrawLine(
        graphics: *mut GpGraphics,
        pen: *mut GpPen,
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
    ) -> GpStatus;
    pub fn GdipFillEllipse(
        graphics: *mut GpGraphics,
        brush: *mut GpBrush,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    ) -> GpStatus;
    pub fn GdipFillPolygon(
        graphics: *mut GpGraphics,
        brush: *mut GpBrush,
        points: *const PointF,
        count: i32,
        fill_mode: i32,
    ) -> GpStatus;

    pub fn GdipCreateFontFamilyFromName(
        name: *const u16,
        font_collection: *mut c_void,
        font_family: *mut *mut GpFontFamily,
    ) -> GpStatus;
    pub fn GdipGetGenericFontFamilySansSerif(native_family: *mut *mut GpFontFamily) -> GpStatus;
    pub fn GdipDeleteFontFamily(font_family: *mut GpFontFamily) -> GpStatus;
    pub fn GdipCreateFont(
        font_family: *mut GpFontFamily,
        em_size: f32,
        style: i32,
        unit: i32,
        font: *mut *mut GpFont,
    ) -> GpStatus;
    pub fn GdipDeleteFont(font: *mut GpFont) -> GpStatus;

    pub fn GdipCreateStringFormat(
        format_attributes: i32,
        language: u16,
        format: *mut *mut GpStringFormat,
    ) -> GpStatus;
    pub fn GdipStringFormatGetGenericTypographic(
        format: *mut *mut GpStringFormat,
    ) -> GpStatus;
    pub fn GdipDeleteStringFormat(format: *mut GpStringFormat) -> GpStatus;
    pub fn GdipSetStringFormatFlags(format: *mut GpStringFormat, flags: i32) -> GpStatus;
    pub fn GdipSetStringFormatAlign(format: *mut GpStringFormat, align: i32) -> GpStatus;
    pub fn GdipSetStringFormatLineAlign(format: *mut GpStringFormat, align: i32) -> GpStatus;
    pub fn GdipSetStringFormatTrimming(format: *mut GpStringFormat, trimming: i32) -> GpStatus;
    pub fn GdipDrawString(
        graphics: *mut GpGraphics,
        string: *const u16,
        length: i32,
        font: *const GpFont,
        layout_rect: *const RectF,
        string_format: *const GpStringFormat,
        brush: *const GpBrush,
    ) -> GpStatus;
    pub fn GdipMeasureString(
        graphics: *mut GpGraphics,
        string: *const u16,
        length: i32,
        font: *const GpFont,
        layout_rect: *const RectF,
        string_format: *const GpStringFormat,
        bounding_box: *mut RectF,
        codepoints_fitted: *mut i32,
        lines_filled: *mut i32,
    ) -> GpStatus;
}

/// Decodes an embedded PNG/ICO byte slice directly into a GDI+ `GpImage` via Windows built-in
/// `shlwapi.dll` (`SHCreateMemStream`) + `gdiplus.dll` (zero external crates or static import libs).
pub unsafe fn load_gp_image_from_bytes(bytes: &[u8]) -> *mut GpImage {
    use crate::win_util::to_wide;
    use std::sync::OnceLock;
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    type ShCreateMemStreamFn = unsafe extern "system" fn(*const u8, u32) -> *mut c_void;
    static SH_CREATE_MEM_STREAM: OnceLock<Option<ShCreateMemStreamFn>> = OnceLock::new();

    if bytes.is_empty() {
        return ptr::null_mut();
    }
    let Some(create_stream) = *SH_CREATE_MEM_STREAM.get_or_init(|| {
        let dll = to_wide("shlwapi.dll");
        let h = LoadLibraryW(dll.as_ptr());
        if h.is_null() {
            return None;
        }
        let p = GetProcAddress(h, c"SHCreateMemStream".as_ptr() as *const u8)?;
        Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, ShCreateMemStreamFn>(p))
    }) else {
        return ptr::null_mut();
    };

    let stream = create_stream(bytes.as_ptr(), bytes.len() as u32);
    if stream.is_null() {
        return ptr::null_mut();
    }
    let mut img: *mut GpImage = ptr::null_mut();
    let status = GdipCreateBitmapFromStream(stream, &mut img);
    // Release IStream COM object (IUnknown::Release is vtable slot 2)
    let vtable = *(stream as *const *const *const c_void);
    let release_fn: unsafe extern "system" fn(*mut c_void) -> u32 =
        std::mem::transmute_copy(&*vtable.add(2));
    release_fn(stream);
    if status == 0 {
        img
    } else {
        ptr::null_mut()
    }
}

#[inline]
pub fn argb(a: u8, r: u8, g: u8, b: u8) -> u32 {
    ((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}

#[inline]
pub fn with_alpha(color: u32, a: u8) -> u32 {
    (color & 0x00FF_FFFF) | ((a as u32) << 24)
}

pub struct GdiPlusGuard {
    token: usize,
}

impl GdiPlusGuard {
    pub fn new() -> Result<Self, String> {
        let input = GdiplusStartupInput {
            gdiplus_version: 1,
            debug_event_callback: ptr::null(),
            suppress_background_thread: 0,
            suppress_external_codecs: 0,
        };
        let mut token = 0usize;
        let status = unsafe { GdiplusStartup(&mut token, &input, ptr::null_mut()) };
        if status != 0 {
            return Err(format!("GdiplusStartup 失败 (status {status})"));
        }
        Ok(Self { token })
    }
}

impl Drop for GdiPlusGuard {
    fn drop(&mut self) {
        if self.token != 0 {
            unsafe { GdiplusShutdown(self.token) };
        }
    }
}

/// Top-down 32-bit premultiplied BGRA DIB surface for `UpdateLayeredWindow`.
pub struct LayeredSurface {
    hdc: HDC,
    bitmap: HBITMAP,
    old_obj: HGDIOBJ,
    bits: *mut u8,
    width: i32,
    height: i32,
}

impl LayeredSurface {
    pub fn new() -> Self {
        Self {
            hdc: ptr::null_mut(),
            bitmap: ptr::null_mut(),
            old_obj: ptr::null_mut(),
            bits: ptr::null_mut(),
            width: 0,
            height: 0,
        }
    }

    pub fn ensure_size(&mut self, width: i32, height: i32) -> bool {
        let w = width.max(1);
        let h = height.max(1);
        if self.width == w && self.height == h && !self.hdc.is_null() && !self.bits.is_null() {
            return true;
        }
        self.destroy();

        unsafe {
            let hdc = CreateCompatibleDC(ptr::null_mut());
            if hdc.is_null() {
                return false;
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    biSizeImage: 0,
                    biXPelsPerMeter: 0,
                    biYPelsPerMeter: 0,
                    biClrUsed: 0,
                    biClrImportant: 0,
                },
                bmiColors: [std::mem::zeroed()],
            };
            let mut bits: *mut c_void = ptr::null_mut();
            let bitmap = CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
            if bitmap.is_null() || bits.is_null() {
                if !bitmap.is_null() {
                    DeleteObject(bitmap);
                }
                DeleteDC(hdc);
                return false;
            }
            let old_obj = SelectObject(hdc, bitmap);
            self.hdc = hdc;
            self.bitmap = bitmap;
            self.old_obj = old_obj;
            self.bits = bits as *mut u8;
            self.width = w;
            self.height = h;
            true
        }
    }

    pub fn clear(&mut self) {
        if !self.bits.is_null() && self.width > 0 && self.height > 0 {
            let byte_len = (self.width as usize) * (self.height as usize) * 4;
            unsafe {
                ptr::write_bytes(self.bits, 0, byte_len);
            }
        }
    }

    pub fn hdc(&self) -> HDC {
        self.hdc
    }

    pub fn width(&self) -> i32 {
        self.width
    }

    pub fn height(&self) -> i32 {
        self.height
    }

    pub fn bits_mut(&mut self) -> *mut u8 {
        self.bits
    }

    /// Commits surface to an `WS_EX_LAYERED` window.
    /// - For `WS_CHILD` windows embedded inside `Shell_TrayWnd`, pass `pos = None` so
    ///   `SetWindowPos` owns the parent-client position cleanly.
    /// - For `WS_POPUP` overlay windows, pass `pos = Some((screen_x, screen_y))`.
    pub fn commit_to_window(&self, hwnd: HWND, pos: Option<(i32, i32)>, master_alpha: u8) {
        if self.hdc.is_null() || self.width <= 0 || self.height <= 0 {
            return;
        }
        let dst = pos.map(|(x, y)| POINT { x, y });
        let dst_ptr = match dst {
            Some(ref p) => p as *const POINT,
            None => ptr::null(),
        };
        let src = POINT { x: 0, y: 0 };
        let size = SIZE {
            cx: self.width,
            cy: self.height,
        };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: master_alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            UpdateLayeredWindow(
                hwnd,
                ptr::null_mut(),
                dst_ptr,
                &size,
                self.hdc,
                &src,
                0,
                &blend,
                ULW_ALPHA,
            );
        }
    }

    fn destroy(&mut self) {
        unsafe {
            if !self.hdc.is_null() {
                if !self.old_obj.is_null() {
                    SelectObject(self.hdc, self.old_obj);
                    self.old_obj = ptr::null_mut();
                }
                if !self.bitmap.is_null() {
                    DeleteObject(self.bitmap);
                    self.bitmap = ptr::null_mut();
                }
                DeleteDC(self.hdc);
                self.hdc = ptr::null_mut();
            }
        }
        self.bits = ptr::null_mut();
        self.width = 0;
        self.height = 0;
    }
}

impl Drop for LayeredSurface {
    fn drop(&mut self) {
        self.destroy();
    }
}

pub unsafe fn create_rounded_rect_path(x: f32, y: f32, w: f32, h: f32, radius: f32) -> *mut GpPath {
    let mut path: *mut GpPath = ptr::null_mut();
    if GdipCreatePath(FILL_MODE_ALTERNATE, &mut path) != 0 || path.is_null() {
        return ptr::null_mut();
    }
    let r = radius.max(0.0).min(w * 0.5).min(h * 0.5);
    let d = r * 2.0;
    if d <= 0.5 {
        GdipAddPathArc(path, x, y, 0.5, 0.5, 180.0, 90.0);
        GdipAddPathArc(path, x + w - 0.5, y, 0.5, 0.5, 270.0, 90.0);
        GdipAddPathArc(path, x + w - 0.5, y + h - 0.5, 0.5, 0.5, 0.0, 90.0);
        GdipAddPathArc(path, x, y + h - 0.5, 0.5, 0.5, 90.0, 90.0);
    } else {
        GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
        GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
        GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
        GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
    }
    GdipClosePathFigure(path);
    path
}

/// Applies a smooth horizontal alpha-fade mask to the left/right edges of a clip viewport
/// directly on the premultiplied BGRA DIB buffer so marquee scrolling fades gracefully.
pub fn apply_horizontal_edge_fade(
    surface: &mut LayeredSurface,
    clip_x: i32,
    clip_w: i32,
    fade_left_px: i32,
    fade_right_px: i32,
) {
    let w = surface.width();
    let h = surface.height();
    let bits = surface.bits_mut();
    if bits.is_null() || w <= 0 || h <= 0 || clip_w <= 0 {
        return;
    }
    let x0 = clip_x.clamp(0, w);
    let x1 = (clip_x + clip_w).clamp(0, w);
    let fl = fade_left_px.max(0).min((x1 - x0) / 3);
    let fr = fade_right_px.max(0).min((x1 - x0) / 3);

    unsafe {
        for y in 0..h {
            let row = bits.add((y as usize) * (w as usize) * 4);
            if fl > 0 {
                for i in 0..fl {
                    let x = x0 + i;
                    let factor = (i as f32 + 0.5) / fl as f32;
                    let p = row.add((x as usize) * 4);
                    *p = ((*p as f32) * factor) as u8;
                    *p.add(1) = ((*p.add(1) as f32) * factor) as u8;
                    *p.add(2) = ((*p.add(2) as f32) * factor) as u8;
                    *p.add(3) = ((*p.add(3) as f32) * factor) as u8;
                }
            }
            if fr > 0 {
                for i in 0..fr {
                    let x = x1 - 1 - i;
                    let factor = (i as f32 + 0.5) / fr as f32;
                    let p = row.add((x as usize) * 4);
                    *p = ((*p as f32) * factor) as u8;
                    *p.add(1) = ((*p.add(1) as f32) * factor) as u8;
                    *p.add(2) = ((*p.add(2) as f32) * factor) as u8;
                    *p.add(3) = ((*p.add(3) as f32) * factor) as u8;
                }
            }
        }
    }
}

/// Generates a crisp programmatic 32x32 taskbar/tray icon (dark rounded pill with cyan/green/amber bars).
pub fn create_programmatic_tray_icon() -> HICON {
    let mut surface = LayeredSurface::new();
    if !surface.ensure_size(32, 32) {
        return ptr::null_mut();
    }
    surface.clear();

    unsafe {
        let mut g: *mut GpGraphics = ptr::null_mut();
        if GdipCreateFromHDC(surface.hdc(), &mut g) == 0 && !g.is_null() {
            GdipSetSmoothingMode(g, SMOOTHING_MODE_HIGH_QUALITY);
            let bg_path = create_rounded_rect_path(2.0, 4.0, 28.0, 24.0, 7.0);
            let mut bg_brush: *mut GpSolidFill = ptr::null_mut();
            GdipCreateSolidFill(argb(245, 24, 31, 46), &mut bg_brush);
            if !bg_path.is_null() && !bg_brush.is_null() {
                GdipFillPath(g, bg_brush as *mut GpBrush, bg_path);
            }
            let mut border_pen: *mut GpPen = ptr::null_mut();
            GdipCreatePen1(argb(220, 76, 194, 255), 1.4, UNIT_PIXEL, &mut border_pen);
            if !bg_path.is_null() && !border_pen.is_null() {
                GdipDrawPath(g, border_pen, bg_path);
            }
            if !bg_brush.is_null() {
                GdipDeleteBrush(bg_brush as *mut GpBrush);
            }
            if !border_pen.is_null() {
                GdipDeletePen(border_pen);
            }
            if !bg_path.is_null() {
                GdipDeletePath(bg_path);
            }

            // Three miniature colorful ticker bars inside the icon
            let bars: [(f32, f32, f32, u32); 3] = [
                (7.0, 10.0, 12.0, argb(255, 76, 194, 255)),
                (7.0, 15.0, 18.0, argb(255, 7, 193, 96)),
                (7.0, 20.0, 14.0, argb(255, 245, 158, 11)),
            ];
            for (x, y, w, col) in bars {
                let p = create_rounded_rect_path(x, y, w, 3.0, 1.5);
                let mut br: *mut GpSolidFill = ptr::null_mut();
                GdipCreateSolidFill(col, &mut br);
                if !p.is_null() && !br.is_null() {
                    GdipFillPath(g, br as *mut GpBrush, p);
                }
                if !br.is_null() {
                    GdipDeleteBrush(br as *mut GpBrush);
                }
                if !p.is_null() {
                    GdipDeletePath(p);
                }
            }
            GdipDeleteGraphics(g);
        }

        let mut mask_surface = LayeredSurface::new();
        mask_surface.ensure_size(32, 32);
        mask_surface.clear();

        let ii = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask_surface.bitmap,
            hbmColor: surface.bitmap,
        };
        CreateIconIndirect(&ii)
    }
}
