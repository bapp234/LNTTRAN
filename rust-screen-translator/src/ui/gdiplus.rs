#![allow(non_snake_case, dead_code)]

use std::ffi::c_void;
use windows::Win32::Foundation::{HWND, POINT, SIZE};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS,
    HBITMAP, HDC,
};
use windows::Win32::UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA};

#[repr(C)]
struct GdiplusStartupInput {
    gdiplus_version: u32,
    debug_event_callback: *const c_void,
    suppress_background_thread: i32,
    suppress_external_codecs: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[link(name = "gdiplus")]
extern "system" {
    fn GdiplusStartup(token: *mut usize, input: *const GdiplusStartupInput, output: *mut c_void) -> i32;
    fn GdiplusShutdown(token: usize);

    fn GdipCreateFromHDC(hdc: *mut c_void, graphics: *mut *mut c_void) -> i32;
    fn GdipDeleteGraphics(graphics: *mut c_void) -> i32;
    fn GdipGraphicsClear(graphics: *mut c_void, color: u32) -> i32;
    fn GdipSetSmoothingMode(graphics: *mut c_void, mode: i32) -> i32;
    fn GdipSetTextRenderingHint(graphics: *mut c_void, hint: i32) -> i32;

    fn GdipCreateSolidFill(color: u32, brush: *mut *mut c_void) -> i32;
    fn GdipDeleteBrush(brush: *mut c_void) -> i32;

    fn GdipCreatePen1(color: u32, width: f32, unit: i32, pen: *mut *mut c_void) -> i32;
    fn GdipSetPenLineJoin(pen: *mut c_void, line_join: i32) -> i32;
    fn GdipSetPenDashStyle(pen: *mut c_void, dash_style: i32) -> i32;
    fn GdipDeletePen(pen: *mut c_void) -> i32;

    fn GdipCreatePath(fill_mode: i32, path: *mut *mut c_void) -> i32;
    fn GdipDeletePath(path: *mut c_void) -> i32;
    fn GdipAddPathArc(path: *mut c_void, x: f32, y: f32, w: f32, h: f32, start: f32, sweep: f32) -> i32;
    fn GdipClosePathFigure(path: *mut c_void) -> i32;
    fn GdipAddPathString(
        path: *mut c_void,
        string: *const u16,
        length: i32,
        family: *const c_void,
        style: i32,
        em_size: f32,
        layout_rect: *const RectF,
        format: *const c_void,
    ) -> i32;

    fn GdipFillPath(graphics: *mut c_void, brush: *const c_void, path: *const c_void) -> i32;
    fn GdipDrawPath(graphics: *mut c_void, pen: *const c_void, path: *const c_void) -> i32;
    fn GdipFillEllipse(graphics: *mut c_void, brush: *const c_void, x: f32, y: f32, w: f32, h: f32) -> i32;

    fn GdipCreateFontFamilyFromName(name: *const u16, collection: *const c_void, family: *mut *mut c_void) -> i32;
    fn GdipDeleteFontFamily(family: *mut c_void) -> i32;

    fn GdipCreateStringFormat(flags: i32, language: u16, format: *mut *mut c_void) -> i32;
    fn GdipSetStringFormatAlign(format: *mut c_void, align: i32) -> i32;
    fn GdipSetStringFormatLineAlign(format: *mut c_void, align: i32) -> i32;
    fn GdipDeleteStringFormat(format: *mut c_void) -> i32;
}

pub struct GdiplusGuard {
    token: usize,
}

impl GdiplusGuard {
    pub fn start() -> Self {
        let mut token = 0usize;
        let input = GdiplusStartupInput {
            gdiplus_version: 1,
            debug_event_callback: std::ptr::null(),
            suppress_background_thread: 0,
            suppress_external_codecs: 0,
        };
        unsafe {
            let _ = GdiplusStartup(&mut token, &input, std::ptr::null_mut());
        }
        Self { token }
    }
}

impl Drop for GdiplusGuard {
    fn drop(&mut self) {
        if self.token != 0 {
            unsafe { GdiplusShutdown(self.token) };
        }
    }
}

pub fn argb(a: u8, r: u8, g: u8, b: u8) -> u32 {
    ((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}

pub fn argb_from_rgb(a: u8, rgb: u32) -> u32 {
    ((a as u32) << 24) | (rgb & 0x00FFFFFF)
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub struct LayeredCanvas {
    pub width: i32,
    pub height: i32,
    mem_dc: HDC,
    hbm: HBITMAP,
    old_obj: windows::Win32::Graphics::Gdi::HGDIOBJ,
    graphics: *mut c_void,
}

impl LayeredCanvas {
    pub fn new(width: i32, height: i32) -> Option<Self> {
        let w = width.max(2);
        let h = height.max(2);
        unsafe {
            let screen_dc = GetDC(None);
            let mem_dc = CreateCompatibleDC(screen_dc);
            let _ = ReleaseDC(None, screen_dc);
            if mem_dc.is_invalid() {
                return None;
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            let hbm = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
            let old_obj = SelectObject(mem_dc, hbm);

            let mut graphics: *mut c_void = std::ptr::null_mut();
            if GdipCreateFromHDC(mem_dc.0, &mut graphics) != 0 || graphics.is_null() {
                let _ = SelectObject(mem_dc, old_obj);
                let _ = DeleteObject(hbm);
                let _ = DeleteDC(mem_dc);
                return None;
            }

            // SmoothingModeAntiAlias = 4, TextRenderingHintAntiAliasGridFit = 3
            GdipSetSmoothingMode(graphics, 4);
            GdipSetTextRenderingHint(graphics, 3);
            GdipGraphicsClear(graphics, 0x00000000);

            Some(Self {
                width: w,
                height: h,
                mem_dc,
                hbm,
                old_obj,
                graphics,
            })
        }
    }

    fn build_rounded_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> *mut c_void {
        unsafe {
            let mut path: *mut c_void = std::ptr::null_mut();
            GdipCreatePath(0, &mut path);
            let rad = r.min(w * 0.5).min(h * 0.5).max(0.5);
            let d = rad * 2.0;
            GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
            GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
            GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
            GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
            GdipClosePathFigure(path);
            path
        }
    }

    pub fn fill_rounded_rect(&self, x: f32, y: f32, w: f32, h: f32, r: f32, color: u32) {
        if w <= 1.0 || h <= 1.0 || (color >> 24) == 0 {
            return;
        }
        unsafe {
            let path = Self::build_rounded_path(x, y, w, h, r);
            let mut brush: *mut c_void = std::ptr::null_mut();
            if GdipCreateSolidFill(color, &mut brush) == 0 && !brush.is_null() {
                GdipFillPath(self.graphics, brush, path);
                GdipDeleteBrush(brush);
            }
            GdipDeletePath(path);
        }
    }

    pub fn draw_rounded_rect(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        color: u32,
        stroke_w: f32,
        dashed: bool,
    ) {
        if w <= 1.0 || h <= 1.0 || (color >> 24) == 0 {
            return;
        }
        unsafe {
            let path = Self::build_rounded_path(x, y, w, h, r);
            let mut pen: *mut c_void = std::ptr::null_mut();
            if GdipCreatePen1(color, stroke_w, 2, &mut pen) == 0 && !pen.is_null() {
                if dashed {
                    GdipSetPenDashStyle(pen, 1); // DashStyleDash
                }
                GdipSetPenLineJoin(pen, 2); // LineJoinRound
                GdipDrawPath(self.graphics, pen, path);
                GdipDeletePen(pen);
            }
            GdipDeletePath(path);
        }
    }

    pub fn fill_circle(&self, cx: f32, cy: f32, radius: f32, color: u32) {
        unsafe {
            let mut brush: *mut c_void = std::ptr::null_mut();
            if GdipCreateSolidFill(color, &mut brush) == 0 && !brush.is_null() {
                GdipFillEllipse(self.graphics, brush, cx - radius, cy - radius, radius * 2.0, radius * 2.0);
                GdipDeleteBrush(brush);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_outlined_text(
        &self,
        text: &str,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        font_size: f32,
        bold: bool,
        fill_color: u32,
        outline_color: u32,
        outline_width: f32,
        center_h: bool,
        center_v: bool,
    ) {
        if text.is_empty() || w <= 2.0 || h <= 2.0 {
            return;
        }
        unsafe {
            let fam_name = to_wide("Segoe UI");
            let mut family: *mut c_void = std::ptr::null_mut();
            if GdipCreateFontFamilyFromName(fam_name.as_ptr(), std::ptr::null(), &mut family) != 0 || family.is_null() {
                return;
            }
            let mut format: *mut c_void = std::ptr::null_mut();
            GdipCreateStringFormat(0, 0, &mut format);
            if !format.is_null() {
                GdipSetStringFormatAlign(format, if center_h { 1 } else { 0 });
                GdipSetStringFormatLineAlign(format, if center_v { 1 } else { 0 });
            }

            let mut path: *mut c_void = std::ptr::null_mut();
            GdipCreatePath(0, &mut path);
            let wide: Vec<u16> = text.encode_utf16().collect();
            let rect = RectF { x, y, width: w, height: h };
            let style = if bold { 1 } else { 0 };
            GdipAddPathString(
                path,
                wide.as_ptr(),
                wide.len() as i32,
                family,
                style,
                font_size,
                &rect,
                format,
            );

            if outline_width > 0.2 && (outline_color >> 24) > 0 {
                let mut pen: *mut c_void = std::ptr::null_mut();
                if GdipCreatePen1(outline_color, outline_width, 2, &mut pen) == 0 && !pen.is_null() {
                    GdipSetPenLineJoin(pen, 2); // LineJoinRound
                    GdipDrawPath(self.graphics, pen, path);
                    GdipDeletePen(pen);
                }
            }

            let mut brush: *mut c_void = std::ptr::null_mut();
            if GdipCreateSolidFill(fill_color, &mut brush) == 0 && !brush.is_null() {
                GdipFillPath(self.graphics, brush, path);
                GdipDeleteBrush(brush);
            }

            GdipDeletePath(path);
            if !format.is_null() {
                GdipDeleteStringFormat(format);
            }
            GdipDeleteFontFamily(family);
        }
    }

    pub fn commit(&self, hwnd: HWND, win_x: i32, win_y: i32) {
        unsafe {
            let screen_dc = GetDC(None);
            let pt_dst = POINT { x: win_x, y: win_y };
            let pt_src = POINT { x: 0, y: 0 };
            let sz = SIZE {
                cx: self.width,
                cy: self.height,
            };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = UpdateLayeredWindow(
                hwnd,
                screen_dc,
                Some(&pt_dst),
                Some(&sz),
                self.mem_dc,
                Some(&pt_src),
                windows::Win32::Foundation::COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            let _ = ReleaseDC(None, screen_dc);
        }
    }
}

impl Drop for LayeredCanvas {
    fn drop(&mut self) {
        unsafe {
            if !self.graphics.is_null() {
                GdipDeleteGraphics(self.graphics);
            }
            let _ = SelectObject(self.mem_dc, self.old_obj);
            let _ = DeleteObject(self.hbm);
            let _ = DeleteDC(self.mem_dc);
        }
    }
}
