use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::OnceLock;

use windows_sys::Win32::Foundation::{COLORREF, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    CreateSolidBrush, DeleteObject, DrawTextW, FillRect, SelectObject, SetBkMode, SetTextColor,
    DT_CENTER, DT_LEFT, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, HDC, HFONT, TRANSPARENT,
};

use crate::core::disks::to_wide;

// Minimal zero-dependency GDI+ Flat API bindings for crisp anti-aliased rendering
#[repr(C)]
struct GdiplusStartupInput {
    gdiplus_version: u32,
    debug_event_callback: usize,
    suppress_background_thread: i32,
    suppress_external_codecs: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct GpPointF {
    x: f32,
    y: f32,
}

#[link(name = "gdiplus")]
extern "system" {
    fn GdiplusStartup(
        token: *mut usize,
        input: *const GdiplusStartupInput,
        output: *mut c_void,
    ) -> i32;
    fn GdipCreateFromHDC(hdc: HDC, graphics: *mut *mut c_void) -> i32;
    fn GdipDeleteGraphics(graphics: *mut c_void) -> i32;
    fn GdipSetSmoothingMode(graphics: *mut c_void, mode: i32) -> i32;
    fn GdipSetPixelOffsetMode(graphics: *mut c_void, mode: i32) -> i32;
    fn GdipCreatePath(fill_mode: i32, path: *mut *mut c_void) -> i32;
    fn GdipDeletePath(path: *mut c_void) -> i32;
    fn GdipAddPathArc(
        path: *mut c_void,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        start_angle: f32,
        sweep_angle: f32,
    ) -> i32;
    fn GdipAddPathLine(path: *mut c_void, x1: f32, y1: f32, x2: f32, y2: f32) -> i32;
    fn GdipClosePathFigure(path: *mut c_void) -> i32;
    fn GdipCreateSolidFill(color: u32, brush: *mut *mut c_void) -> i32;
    fn GdipDeleteBrush(brush: *mut c_void) -> i32;
    fn GdipFillPath(graphics: *mut c_void, brush: *mut c_void, path: *mut c_void) -> i32;
    fn GdipCreatePen1(color: u32, width: f32, unit: i32, pen: *mut *mut c_void) -> i32;
    fn GdipDeletePen(pen: *mut c_void) -> i32;
    fn GdipDrawPath(graphics: *mut c_void, pen: *mut c_void, path: *mut c_void) -> i32;
    fn GdipFillEllipse(
        graphics: *mut c_void,
        brush: *mut c_void,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    ) -> i32;
    fn GdipFillPolygon(
        graphics: *mut c_void,
        brush: *mut c_void,
        points: *const GpPointF,
        count: i32,
        fill_mode: i32,
    ) -> i32;
}

const SMOOTHING_MODE_ANTI_ALIAS: i32 = 4;
const PIXEL_OFFSET_MODE_HALF: i32 = 4;
const UNIT_PIXEL: i32 = 2;

fn ensure_gdiplus() {
    static GDIPLUS_TOKEN: OnceLock<usize> = OnceLock::new();
    GDIPLUS_TOKEN.get_or_init(|| unsafe {
        let mut token = 0usize;
        let input = GdiplusStartupInput {
            gdiplus_version: 1,
            debug_event_callback: 0,
            suppress_background_thread: 0,
            suppress_external_codecs: 0,
        };
        let _ = GdiplusStartup(&mut token, &input, null_mut());
        token
    });
}

pub const fn colorref_to_argb(c: COLORREF, alpha: u8) -> u32 {
    let r = c & 0xFF;
    let g = (c >> 8) & 0xFF;
    let b = (c >> 16) & 0xFF;
    ((alpha as u32) << 24) | (r << 16) | (g << 8) | b
}

pub const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

// Unified slate + vibrant tool-accent design system
pub const CLR_HEADER_BG: COLORREF = rgb(11, 17, 32);     // #0B1120
pub const CLR_HEADER_MUTED: COLORREF = rgb(148, 163, 184); // #94A3B8
pub const CLR_HWBAR_BG: COLORREF = rgb(255, 255, 255);   // #FFFFFF
pub const CLR_CANVAS: COLORREF = rgb(238, 242, 246);     // #EEF2F6
pub const CLR_CARD_BG: COLORREF = rgb(255, 255, 255);    // #FFFFFF
pub const CLR_CARD_HDR: COLORREF = rgb(248, 250, 252);   // #F8FAFC
pub const CLR_BORDER: COLORREF = rgb(203, 213, 225);     // #CBD5E1
pub const CLR_DIVIDER: COLORREF = rgb(226, 232, 240);    // #E2E8F0
pub const CLR_TEXT: COLORREF = rgb(15, 23, 42);          // #0F172A
pub const CLR_TEXT_MUTED: COLORREF = rgb(71, 85, 105);   // #475569
pub const CLR_WHITE: COLORREF = rgb(255, 255, 255);
pub const CLR_TRACK: COLORREF = rgb(226, 232, 240);      // #E2E8F0
pub const CLR_SUCCESS: COLORREF = rgb(16, 185, 129);     // #10B981
pub const CLR_WARNING: COLORREF = rgb(245, 158, 11);     // #F59E0B
pub const CLR_ERROR: COLORREF = rgb(239, 68, 68);        // #EF4444
pub const CLR_DISABLED_BG: COLORREF = rgb(226, 232, 240);
pub const CLR_DISABLED_TXT: COLORREF = rgb(148, 163, 184);
pub const CLR_BADGE_USB: COLORREF = rgb(30, 41, 59);     // #1E293B

// Active Operations dark console dock palette (matches header #0B1120)
pub const CLR_DOCK_ZONE: COLORREF = rgb(11, 17, 32);     // #0B1120
pub const CLR_DOCK_BG: COLORREF = rgb(19, 28, 46);       // #131C2E
pub const CLR_DOCK_HDR: COLORREF = rgb(26, 37, 58);      // #1A253A
pub const CLR_DOCK_BORDER: COLORREF = rgb(44, 58, 82);   // #2C3A52
pub const CLR_DOCK_METRICS: COLORREF = rgb(56, 189, 248);// #38BDF8
pub const CLR_TERM_BG: COLORREF = rgb(9, 14, 26);        // #090E1A
pub const CLR_TERM_TEXT: COLORREF = rgb(203, 213, 225);  // #CBD5E1

// Per-tab accent palette
pub const TAB_ACCENTS: [COLORREF; 6] = [
    rgb(2, 132, 199),   // 0: Etcher   (Cyan-600)
    rgb(5, 150, 105),   // 1: Ventoy   (Emerald-600)
    rgb(217, 119, 6),   // 2: Rufus    (Amber-600)
    rgb(79, 70, 229),   // 3: Win11    (Indigo-600)
    rgb(124, 58, 237),  // 4: Download (Violet-600)
    rgb(13, 148, 136),  // 5: Tools    (Teal-600)
];

pub fn darken(c: COLORREF, factor: f32) -> COLORREF {
    let r = (((c & 0xFF) as f32) * factor).clamp(0.0, 255.0) as u8;
    let g = ((((c >> 8) & 0xFF) as f32) * factor).clamp(0.0, 255.0) as u8;
    let b = ((((c >> 16) & 0xFF) as f32) * factor).clamp(0.0, 255.0) as u8;
    rgb(r, g, b)
}

pub fn lighten(c: COLORREF, amount: u8) -> COLORREF {
    let r = (c & 0xFF).saturating_add(amount as u32).min(255) as u8;
    let g = ((c >> 8) & 0xFF).saturating_add(amount as u32).min(255) as u8;
    let b = ((c >> 16) & 0xFF).saturating_add(amount as u32).min(255) as u8;
    rgb(r, g, b)
}

fn pulse_wave(tick: u32, period: u32) -> f32 {
    let p = period.max(2);
    let m = tick % p;
    let half = p / 2;
    if m < half {
        m as f32 / half.max(1) as f32
    } else {
        (p - m) as f32 / (p - half).max(1) as f32
    }
}

pub fn scale_px(dpi: u32, px: i32) -> i32 {
    (px * dpi as i32) / 96
}

pub fn fill_rect_color(hdc: HDC, rc: &RECT, color: COLORREF) {
    unsafe {
        let br = CreateSolidBrush(color);
        FillRect(hdc, rc, br);
        DeleteObject(br);
    }
}

fn build_round_rect_path(path: *mut c_void, x: f32, y: f32, w: f32, h: f32, r: f32) {
    let d = (r * 2.0).min(w).min(h).max(0.0);
    unsafe {
        if d <= 0.5 {
            GdipAddPathLine(path, x, y, x + w, y);
            GdipAddPathLine(path, x + w, y, x + w, y + h);
            GdipAddPathLine(path, x + w, y + h, x, y + h);
            GdipClosePathFigure(path);
            return;
        }
        GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
        GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
        GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
        GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
        GdipClosePathFigure(path);
    }
}

fn build_top_round_rect_path(path: *mut c_void, x: f32, y: f32, w: f32, h: f32, r: f32) {
    let d = (r * 2.0).min(w).min(h * 2.0).max(0.0);
    unsafe {
        if d <= 0.5 {
            GdipAddPathLine(path, x, y, x + w, y);
            GdipAddPathLine(path, x + w, y, x + w, y + h);
            GdipAddPathLine(path, x + w, y + h, x, y + h);
            GdipClosePathFigure(path);
            return;
        }
        GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
        GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
        GdipAddPathLine(path, x + w, y + h, x, y + h);
        GdipClosePathFigure(path);
    }
}

pub fn draw_aa_rounded_box(
    hdc: HDC,
    rc: &RECT,
    radius: f32,
    fill_argb: u32,
    border_argb: u32,
    border_width: f32,
) {
    ensure_gdiplus();
    let w = (rc.right - rc.left) as f32;
    let h = (rc.bottom - rc.top) as f32;
    if w <= 1.0 || h <= 1.0 {
        return;
    }
    let inset = if border_width > 0.0 && (border_argb >> 24) > 0 {
        border_width * 0.5
    } else {
        0.0
    };
    let x = rc.left as f32 + inset;
    let y = rc.top as f32 + inset;
    let rw = (w - inset * 2.0).max(1.0);
    let rh = (h - inset * 2.0).max(1.0);
    let rr = (radius - inset).max(0.0);

    unsafe {
        let mut g: *mut c_void = null_mut();
        if GdipCreateFromHDC(hdc, &mut g) != 0 || g.is_null() {
            return;
        }
        GdipSetSmoothingMode(g, SMOOTHING_MODE_ANTI_ALIAS);
        GdipSetPixelOffsetMode(g, PIXEL_OFFSET_MODE_HALF);

        let mut path: *mut c_void = null_mut();
        if GdipCreatePath(0, &mut path) == 0 && !path.is_null() {
            build_round_rect_path(path, x, y, rw, rh, rr);
            if (fill_argb >> 24) > 0 {
                let mut br: *mut c_void = null_mut();
                if GdipCreateSolidFill(fill_argb, &mut br) == 0 && !br.is_null() {
                    GdipFillPath(g, br, path);
                    GdipDeleteBrush(br);
                }
            }
            if border_width > 0.0 && (border_argb >> 24) > 0 {
                let mut pen: *mut c_void = null_mut();
                if GdipCreatePen1(border_argb, border_width, UNIT_PIXEL, &mut pen) == 0 && !pen.is_null() {
                    GdipDrawPath(g, pen, path);
                    GdipDeletePen(pen);
                }
            }
            GdipDeletePath(path);
        }
        GdipDeleteGraphics(g);
    }
}

pub fn draw_aa_top_rounded_fill(hdc: HDC, rc: &RECT, radius: f32, fill_argb: u32) {
    ensure_gdiplus();
    let w = (rc.right - rc.left) as f32;
    let h = (rc.bottom - rc.top) as f32;
    if w <= 1.0 || h <= 1.0 {
        return;
    }
    unsafe {
        let mut g: *mut c_void = null_mut();
        if GdipCreateFromHDC(hdc, &mut g) != 0 || g.is_null() {
            return;
        }
        GdipSetSmoothingMode(g, SMOOTHING_MODE_ANTI_ALIAS);
        GdipSetPixelOffsetMode(g, PIXEL_OFFSET_MODE_HALF);
        let mut path: *mut c_void = null_mut();
        if GdipCreatePath(0, &mut path) == 0 && !path.is_null() {
            build_top_round_rect_path(path, rc.left as f32, rc.top as f32, w, h, radius);
            let mut br: *mut c_void = null_mut();
            if GdipCreateSolidFill(fill_argb, &mut br) == 0 && !br.is_null() {
                GdipFillPath(g, br, path);
                GdipDeleteBrush(br);
            }
            GdipDeletePath(path);
        }
        GdipDeleteGraphics(g);
    }
}

pub fn draw_aa_circle(hdc: HDC, cx: f32, cy: f32, radius: f32, fill_argb: u32) {
    ensure_gdiplus();
    unsafe {
        let mut g: *mut c_void = null_mut();
        if GdipCreateFromHDC(hdc, &mut g) != 0 || g.is_null() {
            return;
        }
        GdipSetSmoothingMode(g, SMOOTHING_MODE_ANTI_ALIAS);
        GdipSetPixelOffsetMode(g, PIXEL_OFFSET_MODE_HALF);
        let mut br: *mut c_void = null_mut();
        if GdipCreateSolidFill(fill_argb, &mut br) == 0 && !br.is_null() {
            GdipFillEllipse(g, br, cx - radius, cy - radius, radius * 2.0, radius * 2.0);
            GdipDeleteBrush(br);
        }
        GdipDeleteGraphics(g);
    }
}

pub fn draw_brand_logo(hdc: HDC, dpi: u32, x: i32, y: i32, size: i32, accent: COLORREF) {
    ensure_gdiplus();
    let s = |v: i32| scale_px(dpi, v) as f32;
    let fx = s(x);
    let fy = s(y);
    let fs = s(size);
    let rc = RECT {
        left: fx as i32,
        top: fy as i32,
        right: (fx + fs) as i32,
        bottom: (fy + fs) as i32,
    };
    draw_aa_rounded_box(
        hdc,
        &rc,
        fs * 0.24,
        colorref_to_argb(accent, 255),
        colorref_to_argb(lighten(accent, 45), 140),
        1.0,
    );
    // Crisp white lightning bolt glyph representing fast USB flashing
    let px = |nx: f32| fx + nx * fs;
    let py = |ny: f32| fy + ny * fs;
    let pts = [
        GpPointF { x: px(0.57), y: py(0.16) },
        GpPointF { x: px(0.28), y: py(0.55) },
        GpPointF { x: px(0.49), y: py(0.55) },
        GpPointF { x: px(0.43), y: py(0.84) },
        GpPointF { x: px(0.73), y: py(0.44) },
        GpPointF { x: px(0.52), y: py(0.44) },
    ];
    unsafe {
        let mut g: *mut c_void = null_mut();
        if GdipCreateFromHDC(hdc, &mut g) != 0 || g.is_null() {
            return;
        }
        GdipSetSmoothingMode(g, SMOOTHING_MODE_ANTI_ALIAS);
        GdipSetPixelOffsetMode(g, PIXEL_OFFSET_MODE_HALF);
        let mut br: *mut c_void = null_mut();
        if GdipCreateSolidFill(0xFFFF_FFFF, &mut br) == 0 && !br.is_null() {
            GdipFillPolygon(g, br, pts.as_ptr(), pts.len() as i32, 0);
            GdipDeleteBrush(br);
        }
        GdipDeleteGraphics(g);
    }
    let _ = null::<c_void>();
}

pub fn draw_rounded_box(
    hdc: HDC,
    rc: &RECT,
    radius: i32,
    fill: COLORREF,
    border: COLORREF,
    border_width: i32,
) {
    draw_aa_rounded_box(
        hdc,
        rc,
        radius as f32,
        colorref_to_argb(fill, 255),
        colorref_to_argb(border, 255),
        border_width.max(0) as f32,
    );
}

const DT_NOPREFIX: u32 = 0x0000_0800;

pub fn draw_text_in(
    hdc: HDC,
    rc: &RECT,
    text: &str,
    font: HFONT,
    color: COLORREF,
    flags: u32,
) {
    unsafe {
        let old_f = SelectObject(hdc, font);
        SetBkMode(hdc, TRANSPARENT as i32);
        SetTextColor(hdc, color);
        let mut r = *rc;
        let w = to_wide(text);
        DrawTextW(hdc, w.as_ptr(), -1, &mut r, flags | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX);
        SelectObject(hdc, old_f);
    }
}

pub fn draw_step_card(
    hdc: HDC,
    dpi: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    badge: &str,
    badge_color: COLORREF,
    title: &str,
    subtitle: &str,
    font_badge: HFONT,
    font_title: HFONT,
    font_sub: HFONT,
) {
    let s = |v: i32| scale_px(dpi, v);
    let card_rc = RECT {
        left: s(x),
        top: s(y),
        right: s(x + w),
        bottom: s(y + h),
    };
    let rad = s(8);
    draw_rounded_box(hdc, &card_rc, rad, CLR_CARD_BG, CLR_BORDER, 1);

    // Subtle header band inside card (inset 1px from border, smooth anti-aliased top corners)
    let hdr_h = s(36);
    let hdr_rc = RECT {
        left: card_rc.left + 1,
        top: card_rc.top + 1,
        right: card_rc.right - 1,
        bottom: card_rc.top + hdr_h,
    };
    draw_aa_top_rounded_fill(hdc, &hdr_rc, (rad - 1).max(2) as f32, colorref_to_argb(CLR_CARD_HDR, 255));
    let div_rc = RECT {
        left: card_rc.left + 1,
        top: hdr_rc.bottom,
        right: card_rc.right - 1,
        bottom: hdr_rc.bottom + 1,
    };
    fill_rect_color(hdc, &div_rc, CLR_DIVIDER);

    // Colored step pill badge
    let badge_w = s(64);
    let badge_rc = RECT {
        left: card_rc.left + s(12),
        top: card_rc.top + s(8),
        right: card_rc.left + s(12) + badge_w,
        bottom: card_rc.top + s(28),
    };
    draw_rounded_box(hdc, &badge_rc, s(6), badge_color, badge_color, 1);
    draw_text_in(hdc, &badge_rc, badge, font_badge, CLR_WHITE, DT_CENTER);

    // Step title
    let title_rc = RECT {
        left: badge_rc.right + s(10),
        top: card_rc.top + s(4),
        right: card_rc.right - s(14),
        bottom: card_rc.top + s(32),
    };
    draw_text_in(hdc, &title_rc, title, font_title, CLR_TEXT, DT_LEFT);

    // Optional concise right-aligned 1-line instruction (only if room permits)
    if !subtitle.is_empty() && w >= 520 {
        let sub_rc = RECT {
            left: card_rc.left + s(310),
            top: card_rc.top + s(4),
            right: card_rc.right - s(14),
            bottom: card_rc.top + s(32),
        };
        draw_text_in(hdc, &sub_rc, subtitle, font_sub, CLR_TEXT_MUTED, DT_RIGHT);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ProgressVisual {
    Idle,
    Determinate(u32),
    Indeterminate(u32), // animation tick offset 0..100
    Cancelled(u32),     // stopped by user intent (calm slate, never red error)
    Warning,            // partial issue / mismatch / external limit (amber)
    Success,
    Error,
}

pub fn draw_progress_bar(
    hdc: HDC,
    dpi: u32,
    rc: &RECT,
    accent: COLORREF,
    state: ProgressVisual,
    busy: bool,
    anim_tick: u32,
    font: HFONT,
) {
    let rad = scale_px(dpi, 8);
    draw_rounded_box(hdc, rc, rad, CLR_TERM_BG, CLR_DOCK_BORDER, 1);
    let inner_w = (rc.right - rc.left - 2).max(1);
    let hi_h = scale_px(dpi, 2).max(1);

    match state {
        ProgressVisual::Idle => {}
        ProgressVisual::Determinate(pct) => {
            let p = pct.min(100);
            if p > 0 {
                let fill_w = ((inner_w as u64 * p as u64) / 100) as i32;
                let frc = RECT {
                    left: rc.left + 1,
                    top: rc.top + 1,
                    right: (rc.left + 1 + fill_w).min(rc.right - 1),
                    bottom: rc.bottom - 1,
                };
                draw_rounded_box(hdc, &frc, rad, accent, accent, 1);
                // Moving shimmer sheen inside filled bar while busy so user sees live activity
                if busy && fill_w > scale_px(dpi, 16) {
                    let seg_w = (fill_w / 3).clamp(scale_px(dpi, 32), scale_px(dpi, 150));
                    let travel = (fill_w + seg_w).max(1);
                    let pos = ((anim_tick as i32 * scale_px(dpi, 9)) % travel) - seg_w;
                    let sl = (frc.left + 2 + pos).max(frc.left + 2);
                    let sr = (frc.left + 2 + pos + seg_w).min(frc.right - 2);
                    if sr > sl {
                        let sheen1 = RECT {
                            left: sl,
                            top: frc.top + 1,
                            right: sr,
                            bottom: frc.bottom - 1,
                        };
                        fill_rect_color(hdc, &sheen1, lighten(accent, 22));
                        let core_pad = (sr - sl) / 4;
                        if sr - sl > core_pad * 2 + 4 {
                            let sheen2 = RECT {
                                left: sl + core_pad,
                                top: frc.top + 1,
                                right: sr - core_pad,
                                bottom: frc.bottom - 1,
                            };
                            fill_rect_color(hdc, &sheen2, lighten(accent, 46));
                        }
                    }
                }
                if frc.right - frc.left > scale_px(dpi, 12) {
                    let hi_rc = RECT {
                        left: frc.left + scale_px(dpi, 3),
                        top: frc.top + 1,
                        right: frc.right - scale_px(dpi, 3),
                        bottom: (frc.top + 1 + hi_h).min(frc.bottom - 1),
                    };
                    fill_rect_color(hdc, &hi_rc, lighten(accent, 34));
                }
            }
            // Subtle traveling pulse on the dark track at 0..3% so even the very start feels alive
            if busy && p <= 3 {
                let seg_w = scale_px(dpi, 110).min(inner_w / 3).max(scale_px(dpi, 40));
                let travel = (inner_w + seg_w).max(1);
                let pos = ((anim_tick as i32 * scale_px(dpi, 11)) % travel) - seg_w;
                let l = (rc.left + 1 + pos).max(rc.left + 1);
                let r = (rc.left + 1 + pos + seg_w).min(rc.right - 1);
                if r > l {
                    draw_rounded_box(
                        hdc,
                        &RECT { left: l, top: rc.top + 1, right: r, bottom: rc.bottom - 1 },
                        rad,
                        darken(accent, 0.55),
                        darken(accent, 0.65),
                        1,
                    );
                }
            }
            draw_text_in(hdc, rc, &format!("{}%", p), font, CLR_WHITE, DT_CENTER);
        }
        ProgressVisual::Indeterminate(phase) => {
            let seg_w = (inner_w / 4).max(scale_px(dpi, 68));
            let travel = (inner_w + seg_w).max(1);
            let pos = ((phase as i32 * scale_px(dpi, 11)) % travel) - seg_w;
            let l = (rc.left + 1 + pos).max(rc.left + 1);
            let r = (rc.left + 1 + pos + seg_w).min(rc.right - 1);
            if r > l {
                let frc = RECT {
                    left: l,
                    top: rc.top + 1,
                    right: r,
                    bottom: rc.bottom - 1,
                };
                draw_rounded_box(hdc, &frc, rad, accent, accent, 1);
                let core_pad = (r - l) / 4;
                if r - l > core_pad * 2 + 6 {
                    fill_rect_color(
                        hdc,
                        &RECT { left: l + core_pad, top: rc.top + 2, right: r - core_pad, bottom: rc.bottom - 2 },
                        lighten(accent, 38),
                    );
                }
                if r - l > scale_px(dpi, 12) {
                    let hi_rc = RECT {
                        left: frc.left + scale_px(dpi, 3),
                        top: frc.top + 1,
                        right: frc.right - scale_px(dpi, 3),
                        bottom: (frc.top + 1 + hi_h).min(frc.bottom - 1),
                    };
                    fill_rect_color(hdc, &hi_rc, lighten(accent, 42));
                }
            }
        }
        ProgressVisual::Cancelled(pct) => {
            let p = pct.min(100);
            if p > 0 {
                let fill_w = ((inner_w as u64 * p as u64) / 100) as i32;
                let frc = RECT {
                    left: rc.left + 1,
                    top: rc.top + 1,
                    right: (rc.left + 1 + fill_w).min(rc.right - 1),
                    bottom: rc.bottom - 1,
                };
                draw_rounded_box(hdc, &frc, rad, rgb(71, 85, 105), rgb(100, 116, 139), 1);
                draw_text_in(hdc, rc, &format!("{}% · ■", p), font, rgb(226, 232, 240), DT_CENTER);
            } else {
                draw_text_in(hdc, rc, "■", font, rgb(203, 213, 225), DT_CENTER);
            }
        }
        ProgressVisual::Warning => {
            let frc = RECT {
                left: rc.left + 1,
                top: rc.top + 1,
                right: rc.right - 1,
                bottom: rc.bottom - 1,
            };
            draw_rounded_box(hdc, &frc, rad, CLR_WARNING, CLR_WARNING, 1);
            draw_text_in(hdc, rc, "!", font, CLR_HEADER_BG, DT_CENTER);
        }
        ProgressVisual::Success => {
            let frc = RECT {
                left: rc.left + 1,
                top: rc.top + 1,
                right: rc.right - 1,
                bottom: rc.bottom - 1,
            };
            draw_rounded_box(hdc, &frc, rad, CLR_SUCCESS, CLR_SUCCESS, 1);
            draw_text_in(hdc, rc, "100%", font, CLR_WHITE, DT_CENTER);
        }
        ProgressVisual::Error => {
            let frc = RECT {
                left: rc.left + 1,
                top: rc.top + 1,
                right: rc.right - 1,
                bottom: rc.bottom - 1,
            };
            draw_rounded_box(hdc, &frc, rad, CLR_ERROR, CLR_ERROR, 1);
            draw_text_in(hdc, rc, "!", font, CLR_WHITE, DT_CENTER);
        }
    }
}

pub fn draw_app_header(
    hdc: HDC,
    dpi: u32,
    client_w: i32,
    accent: COLORREF,
    version: &str,
    is_pl: bool,
    font_header: HFONT,
    font_badge: HFONT,
    font_sub: HFONT,
) {
    let s = |v: i32| scale_px(dpi, v);
    // Unified dark header bar (#0B1120) matching bottom dock
    fill_rect_color(hdc, &RECT { left: 0, top: 0, right: client_w, bottom: s(54) }, CLR_HEADER_BG);
    // Crisp 2px top accent line reflecting active tool color
    fill_rect_color(hdc, &RECT { left: 0, top: 0, right: client_w, bottom: s(2).max(2) }, accent);
    // Clean bottom hairline
    fill_rect_color(hdc, &RECT { left: 0, top: s(53), right: client_w, bottom: s(54) }, rgb(30, 41, 59));

    // Anti-aliased geometric brand logo mark
    draw_brand_logo(hdc, dpi, 16, 12, 30, accent);

    // Title + sleek version pill
    draw_text_in(
        hdc,
        &RECT { left: s(56), top: s(7), right: s(190), bottom: s(31) },
        "OmniFlash",
        font_header,
        CLR_WHITE,
        DT_LEFT,
    );
    let ver_rc = RECT { left: s(160), top: s(11), right: s(212), bottom: s(27) };
    draw_aa_rounded_box(
        hdc,
        &ver_rc,
        s(8) as f32,
        colorref_to_argb(CLR_DOCK_HDR, 255),
        colorref_to_argb(CLR_DOCK_BORDER, 255),
        1.0,
    );
    draw_text_in(hdc, &ver_rc, &format!("v{}", version), font_badge, CLR_DOCK_METRICS, DT_CENTER);

    // Concise subtitle
    draw_text_in(
        hdc,
        &RECT { left: s(56), top: s(30), right: s(680), bottom: s(48) },
        if is_pl {
            "Obrazy USB  ·  Multi-Boot Ventoy  ·  Instalatory OS  ·  Diagnostyka"
        } else {
            "USB Imaging  ·  Ventoy Multi-Boot  ·  OS Installers  ·  Diagnostics"
        },
        font_sub,
        CLR_HEADER_MUTED,
        DT_LEFT,
    );
}

pub fn draw_header_pill_button(
    hdc: HDC,
    dpi: u32,
    rc: &RECT,
    text: &str,
    font: HFONT,
    parent_bg: COLORREF,
    fill_clr: COLORREF,
    border_clr: COLORREF,
    fg_clr: COLORREF,
    dot_clr: Option<COLORREF>,
    pressed: bool,
) {
    // Paint parent surface behind rc so anti-aliased corners are 100% seamless (zero white dots!)
    fill_rect_color(hdc, rc, parent_bg);
    let fill = if pressed { darken(fill_clr, 0.80) } else { fill_clr };
    let rad = scale_px(dpi, 7) as f32;
    draw_aa_rounded_box(
        hdc,
        rc,
        rad,
        colorref_to_argb(fill, 255),
        colorref_to_argb(border_clr, 255),
        1.0,
    );
    if let Some(dc) = dot_clr {
        let dot_r = (scale_px(dpi, 3) as f32).max(2.5);
        let cx = rc.left as f32 + scale_px(dpi, 14) as f32;
        let cy = ((rc.top + rc.bottom) as f32) * 0.5;
        draw_aa_circle(hdc, cx, cy, dot_r, colorref_to_argb(dc, 255));
        let txt_rc = RECT {
            left: rc.left + scale_px(dpi, 22),
            top: rc.top,
            right: rc.right - scale_px(dpi, 8),
            bottom: rc.bottom,
        };
        draw_text_in(hdc, &txt_rc, text, font, fg_clr, DT_CENTER);
    } else {
        draw_text_in(hdc, rc, text, font, fg_clr, DT_CENTER);
    }
}

pub fn draw_operations_dock(
    hdc: HDC,
    dpi: u32,
    client_w: i32,
    client_h: i32,
    accent: COLORREF,
    busy: bool,
    state: ProgressVisual,
    status_text: &str,
    metrics_text: &str,
    anim_tick: u32,
    elapsed_secs: Option<u64>,
    is_pl: bool,
    font_badge: HFONT,
    font_title: HFONT,
    font_bold: HFONT,
    font_mono: HFONT,
) {
    let s = |v: i32| scale_px(dpi, v);
    let pulse = pulse_wave(anim_tick, 24);

    let (sep_color, border_color, border_w, pill_bg, pill_brd, pill_fg, dot_clr, status_clr, pill_text) = if busy {
        let active_clr = lighten(accent, 18);
        let pill_fill = darken(accent, 0.35 + pulse * 0.08);
        (
            active_clr,
            lighten(accent, 22),
            1.5f32,
            pill_fill,
            lighten(accent, 35),
            CLR_WHITE,
            lighten(accent, 55),
            CLR_WHITE,
            if is_pl { "W TOKU" } else { "RUNNING" },
        )
    } else {
        match state {
            ProgressVisual::Cancelled(_) => (
                rgb(100, 116, 139),
                rgb(71, 85, 105),
                1.0,
                rgb(30, 41, 59),
                rgb(100, 116, 139),
                rgb(226, 232, 240),
                rgb(148, 163, 184),
                rgb(203, 213, 225),
                if is_pl { "PRZERWANO" } else { "STOPPED" },
            ),
            ProgressVisual::Warning => (
                CLR_WARNING,
                rgb(146, 98, 22),
                1.0,
                rgb(54, 34, 14),
                CLR_WARNING,
                rgb(252, 211, 77),
                CLR_WARNING,
                rgb(252, 211, 77),
                if is_pl { "UWAGA" } else { "WARNING" },
            ),
            ProgressVisual::Success => (
                CLR_SUCCESS,
                rgb(22, 112, 82),
                1.0,
                rgb(13, 47, 42),
                CLR_SUCCESS,
                rgb(110, 231, 183),
                rgb(52, 211, 153),
                rgb(52, 211, 153),
                if is_pl { "UKOŃCZONO" } else { "COMPLETED" },
            ),
            ProgressVisual::Error => (
                CLR_ERROR,
                rgb(153, 42, 42),
                1.0,
                rgb(58, 20, 24),
                CLR_ERROR,
                rgb(252, 165, 165),
                CLR_ERROR,
                rgb(252, 165, 165),
                if is_pl { "BŁĄD" } else { "ERROR" },
            ),
            _ => (
                rgb(44, 58, 82),
                CLR_DOCK_BORDER,
                1.0,
                rgb(20, 30, 48),
                rgb(56, 72, 99),
                rgb(203, 213, 225),
                rgb(100, 116, 139),
                rgb(241, 245, 249),
                if is_pl { "BEZCZYNNE" } else { "IDLE" },
            ),
        }
    };

    // Full-width dark lower dock zone (#0B1120 — matches header!)
    let zone_rc = RECT {
        left: 0,
        top: s(544),
        right: client_w,
        bottom: client_h,
    };
    fill_rect_color(hdc, &zone_rc, CLR_DOCK_ZONE);

    // Sleek 2px state-reactive top separator beam (+ traveling pulse while busy)
    let sep_h = s(2).max(2);
    fill_rect_color(hdc, &RECT { left: 0, top: s(544), right: client_w, bottom: s(544) + sep_h }, sep_color);
    if busy && client_w > 0 {
        let beam_w = s(180);
        let travel = (client_w + beam_w).max(1);
        let pos = ((anim_tick as i32 * s(18)) % travel) - beam_w;
        let bl = pos.max(0);
        let br = (pos + beam_w).min(client_w);
        if br > bl {
            fill_rect_color(
                hdc,
                &RECT { left: bl, top: s(544), right: br, bottom: s(544) + sep_h },
                lighten(accent, 65),
            );
        }
    }

    // Main dark console card
    let card_rc = RECT {
        left: s(14),
        top: s(554),
        right: s(1006),
        bottom: s(748),
    };
    let card_rad = s(8) as f32;
    draw_aa_rounded_box(
        hdc,
        &card_rc,
        card_rad,
        colorref_to_argb(CLR_DOCK_BG, 255),
        colorref_to_argb(border_color, 255),
        border_w,
    );

    // Smooth anti-aliased top header strip inside card
    let inset = border_w.ceil() as i32;
    let hdr_rc = RECT {
        left: card_rc.left + inset,
        top: card_rc.top + inset,
        right: card_rc.right - inset,
        bottom: s(590),
    };
    draw_aa_top_rounded_fill(hdc, &hdr_rc, (card_rad - 1.0).max(2.0), colorref_to_argb(CLR_DOCK_HDR, 255));
    fill_rect_color(
        hdc,
        &RECT { left: hdr_rc.left, top: hdr_rc.bottom, right: hdr_rc.right, bottom: hdr_rc.bottom + 1 },
        CLR_DOCK_BORDER,
    );

    // Sleek dark state pill with anti-aliased dot (or animated 3-dot wave while busy)
    let pill_rc = RECT {
        left: s(26),
        top: s(562),
        right: s(140),
        bottom: s(582),
    };
    draw_aa_rounded_box(
        hdc,
        &pill_rc,
        s(10) as f32,
        colorref_to_argb(pill_bg, 255),
        colorref_to_argb(pill_brd, 255),
        1.0,
    );
    if busy {
        let active_dot = ((anim_tick / 3) % 3) as usize;
        for di in 0..3usize {
            let cx = s(37 + (di as i32) * 8) as f32;
            let cy = s(572) as f32;
            let dc = if di == active_dot { CLR_WHITE } else { dot_clr };
            draw_aa_circle(hdc, cx, cy, (s(2) as f32).max(2.0), colorref_to_argb(dc, 255));
        }
        draw_text_in(
            hdc,
            &RECT { left: s(60), top: s(562), right: s(134), bottom: s(582) },
            pill_text,
            font_badge,
            pill_fg,
            DT_CENTER,
        );
    } else {
        let dot_r = (s(3) as f32).max(2.5);
        draw_aa_circle(hdc, s(38) as f32, s(572) as f32, dot_r, colorref_to_argb(dot_clr, 255));
        draw_text_in(
            hdc,
            &RECT { left: s(48), top: s(562), right: s(134), bottom: s(582) },
            pill_text,
            font_badge,
            pill_fg,
            DT_CENTER,
        );
    }

    // Section title
    draw_text_in(
        hdc,
        &RECT { left: s(152), top: s(558), right: s(340), bottom: s(586) },
        if is_pl { "AKTYWNE OPERACJE" } else { "ACTIVE OPERATIONS" },
        font_title,
        CLR_WHITE,
        DT_LEFT,
    );

    // Live elapsed timer pill while busy
    if busy {
        if let Some(secs) = elapsed_secs {
            let t_rc = RECT {
                left: s(336),
                top: s(562),
                right: s(412),
                bottom: s(582),
            };
            draw_aa_rounded_box(
                hdc,
                &t_rc,
                s(10) as f32,
                colorref_to_argb(CLR_TERM_BG, 255),
                colorref_to_argb(CLR_DOCK_BORDER, 255),
                1.0,
            );
            let txt = format!("⏱ {:02}:{:02}", secs / 60, secs % 60);
            draw_text_in(hdc, &t_rc, &txt, font_badge, CLR_DOCK_METRICS, DT_CENTER);
        }
    }

    // Status & live metrics painted directly on offscreen buffer (ZERO white child-window boxes!)
    draw_text_in(
        hdc,
        &RECT { left: s(28), top: s(595), right: s(700), bottom: s(617) },
        status_text,
        font_bold,
        status_clr,
        DT_LEFT | 0x8000,
    );
    if !metrics_text.is_empty() {
        draw_text_in(
            hdc,
            &RECT { left: s(708), top: s(595), right: s(992), bottom: s(617) },
            metrics_text,
            font_mono,
            CLR_DOCK_METRICS,
            DT_RIGHT,
        );
    }

    // Deep recessed terminal well around ID_EDIT_LOG
    let term_rc = RECT {
        left: s(26),
        top: s(646),
        right: s(994),
        bottom: s(738),
    };
    draw_aa_rounded_box(
        hdc,
        &term_rc,
        s(6) as f32,
        colorref_to_argb(CLR_TERM_BG, 255),
        colorref_to_argb(rgb(36, 49, 71), 255),
        1.0,
    );
}

pub fn draw_owner_button(
    hdc: HDC,
    dpi: u32,
    rc: &RECT,
    text: &str,
    font: HFONT,
    parent_bg: COLORREF,
    bg: COLORREF,
    border: COLORREF,
    fg: COLORREF,
    pressed: bool,
    disabled: bool,
) {
    // Always paint exact parent surface behind rc before AA rounded rect (zero white corners!)
    fill_rect_color(hdc, rc, parent_bg);
    let fill = if disabled {
        CLR_DISABLED_BG
    } else if pressed {
        darken(bg, 0.86)
    } else {
        bg
    };
    let brd = if disabled { CLR_BORDER } else { border };
    let txt = if disabled { CLR_DISABLED_TXT } else { fg };
    let rad = scale_px(dpi, 6) as f32;
    draw_aa_rounded_box(
        hdc,
        rc,
        rad,
        colorref_to_argb(fill, 255),
        colorref_to_argb(brd, 255),
        1.0,
    );
    draw_text_in(hdc, rc, text, font, txt, DT_CENTER);
}

pub fn draw_nav_tab(
    hdc: HDC,
    dpi: u32,
    rc: &RECT,
    text: &str,
    font_active: HFONT,
    font_inactive: HFONT,
    accent: COLORREF,
    active: bool,
    pressed: bool,
) {
    // Paint canvas behind rounded corners so no white dots bleed out
    fill_rect_color(hdc, rc, CLR_CANVAS);
    let bg = if active {
        CLR_CARD_BG
    } else if pressed {
        rgb(214, 222, 232)
    } else {
        rgb(226, 232, 240)
    };
    let border = if active { CLR_BORDER } else { rgb(203, 213, 225) };
    let rad = scale_px(dpi, 6) as f32;
    draw_aa_rounded_box(
        hdc,
        rc,
        rad,
        colorref_to_argb(bg, 255),
        colorref_to_argb(border, 255),
        1.0,
    );

    if active {
        let bar_h = scale_px(dpi, 3).max(2);
        let top_bar = RECT {
            left: rc.left + scale_px(dpi, 4),
            top: rc.top + 1,
            right: rc.right - scale_px(dpi, 4),
            bottom: rc.top + 1 + bar_h,
        };
        draw_aa_rounded_box(
            hdc,
            &top_bar,
            (bar_h as f32) * 0.5,
            colorref_to_argb(accent, 255),
            0,
            0.0,
        );
    }

    draw_text_in(
        hdc,
        rc,
        text,
        if active { font_active } else { font_inactive },
        if active { CLR_TEXT } else { CLR_TEXT_MUTED },
        DT_CENTER,
    );
}

pub fn draw_diag_subtab(
    hdc: HDC,
    dpi: u32,
    rc: &RECT,
    text: &str,
    font_active: HFONT,
    font_inactive: HFONT,
    accent: COLORREF,
    active: bool,
    pressed: bool,
) {
    fill_rect_color(hdc, rc, CLR_CANVAS);
    let rad = scale_px(dpi, 6) as f32;
    let (bg, brd, fg) = if active {
        (accent, accent, CLR_WHITE)
    } else if pressed {
        (rgb(203, 213, 225), CLR_BORDER, CLR_TEXT)
    } else {
        (CLR_CARD_BG, CLR_BORDER, CLR_TEXT_MUTED)
    };
    draw_aa_rounded_box(
        hdc,
        rc,
        rad,
        colorref_to_argb(bg, 255),
        colorref_to_argb(brd, 255),
        1.0,
    );
    draw_text_in(
        hdc,
        rc,
        text,
        if active { font_active } else { font_inactive },
        fg,
        DT_CENTER,
    );
}

pub fn draw_target_drive_frame(
    hdc: HDC,
    dpi: u32,
    accent: COLORREF,
    has_disk: bool,
    is_pl: bool,
    font_badge: HFONT,
    font_bold: HFONT,
    font_sub: HFONT,
) {
    let s = |v: i32| scale_px(dpi, v);
    let frame_border = if has_disk { accent } else { rgb(148, 163, 184) };
    let badge_bg = if has_disk { accent } else { rgb(100, 116, 139) };

    // Soft subtle drop shadow under the Target Drive card
    let shadow_rc = RECT {
        left: s(14),
        top: s(64),
        right: s(1006),
        bottom: s(121),
    };
    draw_aa_rounded_box(hdc, &shadow_rc, s(8) as f32, colorref_to_argb(rgb(15, 23, 42), 16), 0, 0.0);

    // Clean white card with refined 1.5px accent border (no baby-blue tint, no jagged sliver!)
    let box_rc = RECT {
        left: s(14),
        top: s(62),
        right: s(1006),
        bottom: s(118),
    };
    let rad = s(8) as f32;
    draw_aa_rounded_box(
        hdc,
        &box_rc,
        rad,
        colorref_to_argb(CLR_CARD_BG, 255),
        colorref_to_argb(frame_border, 255),
        1.5,
    );

    // Integrated top header strip matching step cards (#F8FAFC + 1px divider)
    let hdr_rc = RECT {
        left: box_rc.left + s(2),
        top: box_rc.top + s(2),
        right: box_rc.right - s(2),
        bottom: s(82),
    };
    draw_aa_top_rounded_fill(hdc, &hdr_rc, (rad - 1.5).max(2.0), colorref_to_argb(CLR_CARD_HDR, 255));
    fill_rect_color(
        hdc,
        &RECT { left: hdr_rc.left, top: hdr_rc.bottom, right: hdr_rc.right, bottom: hdr_rc.bottom + 1 },
        CLR_DIVIDER,
    );

    // Compact crisp badge
    let badge_w = if is_pl { 44 } else { 58 };
    let badge_rc = RECT {
        left: s(24),
        top: s(65),
        right: s(24 + badge_w),
        bottom: s(80),
    };
    draw_aa_rounded_box(hdc, &badge_rc, s(4) as f32, colorref_to_argb(badge_bg, 255), 0, 0.0);
    draw_text_in(
        hdc,
        &badge_rc,
        if is_pl { "CEL" } else { "TARGET" },
        font_badge,
        CLR_WHITE,
        DT_CENTER,
    );

    // Concise bold title + subtle muted clarification
    let title_x = 24 + badge_w + 8;
    draw_text_in(
        hdc,
        &RECT { left: s(title_x), top: s(63), right: s(title_x + 110), bottom: s(82) },
        if is_pl { "Dysk docelowy" } else { "Target drive" },
        font_bold,
        CLR_TEXT,
        DT_LEFT,
    );
    let sub_x = title_x + if is_pl { 104 } else { 86 };
    draw_text_in(
        hdc,
        &RECT { left: s(sub_x), top: s(63), right: s(780), bottom: s(82) },
        if is_pl {
            "·  Wszystkie operacje zapisu trafią na wybrany nośnik"
        } else {
            "·  All write operations target this selected device"
        },
        font_sub,
        CLR_TEXT_MUTED,
        DT_LEFT,
    );

    draw_text_in(
        hdc,
        &RECT { left: s(790), top: s(63), right: s(992), bottom: s(82) },
        if is_pl { "Sprawdź przed zapisem" } else { "Verify before writing" },
        font_sub,
        CLR_TEXT_MUTED,
        DT_RIGHT,
    );
}

pub fn draw_smart_dashboard(
    hdc: HDC,
    dpi: u32,
    report: Option<&crate::core::smart::DiskSmartReport>,
    is_pl: bool,
    font_badge: HFONT,
    font_title: HFONT,
    font_sub: HFONT,
    font_bold: HFONT,
    font_mono: HFONT,
) {
    use crate::core::disks::format_bytes;
    use crate::core::smart::SmartHealth;
    let s = |v: i32| scale_px(dpi, v);

    let Some(r) = report else {
        let empty_rc = RECT { left: s(28), top: s(278), right: s(992), bottom: s(518) };
        draw_rounded_box(hdc, &empty_rc, s(8), CLR_CARD_HDR, CLR_BORDER, 1);
        draw_text_in(
            hdc,
            &empty_rc,
            if is_pl { "Wybierz dysk powyżej, aby wczytać parametry." } else { "Select a drive above to load diagnostics." },
            font_bold,
            CLR_TEXT_MUTED,
            DT_CENTER,
        );
        return;
    };

    // ── Top Row: 3 clean visual cards (y = 276..366) ──
    let top_y = 276;
    let top_b = 366;

    // 1. Health card (x = 28..234)
    let (h_bg, h_brd, h_txt, h_bar, h_pill) = match r.health {
        SmartHealth::Good(_) => (rgb(236, 253, 245), rgb(16, 185, 129), rgb(6, 95, 70), CLR_SUCCESS, if is_pl { "DOBRY" } else { "GOOD" }),
        SmartHealth::Caution => (rgb(255, 251, 235), rgb(245, 158, 11), rgb(146, 64, 14), CLR_WARNING, if is_pl { "UWAGA" } else { "CAUTION" }),
        SmartHealth::Bad => (rgb(254, 242, 242), rgb(239, 68, 68), rgb(153, 27, 27), CLR_ERROR, if is_pl { "ZŁY" } else { "BAD" }),
        SmartHealth::Unknown => (rgb(248, 250, 252), CLR_BORDER, CLR_TEXT_MUTED, rgb(148, 163, 184), if is_pl { "BRAK" } else { "N/A" }),
    };
    draw_rounded_box(hdc, &RECT { left: s(28), top: s(top_y), right: s(234), bottom: s(top_b) }, s(8), h_bg, h_brd, 1);
    draw_text_in(hdc, &RECT { left: s(40), top: s(top_y + 7), right: s(156), bottom: s(top_y + 24) }, if is_pl { "ZDROWIE" } else { "HEALTH" }, font_badge, h_txt, DT_LEFT);
    let hp_rc = RECT { left: s(160), top: s(top_y + 7), right: s(222), bottom: s(top_y + 24) };
    draw_rounded_box(hdc, &hp_rc, s(4), h_bar, h_bar, 1);
    draw_text_in(hdc, &hp_rc, h_pill, font_badge, if matches!(r.health, SmartHealth::Caution) { CLR_HEADER_BG } else { CLR_WHITE }, DT_CENTER);

    let h_big = r.health_pct.map(|p| format!("{}%", p)).unwrap_or_else(|| if matches!(r.health, SmartHealth::Unknown) { "—".into() } else { h_pill.into() });
    draw_text_in(hdc, &RECT { left: s(40), top: s(top_y + 26), right: s(222), bottom: s(top_y + 52) }, &h_big, font_title, h_txt, DT_LEFT);

    // Health bar track
    let hb_trk = RECT { left: s(40), top: s(top_y + 56), right: s(222), bottom: s(top_y + 65) };
    draw_rounded_box(hdc, &hb_trk, s(4), rgb(226, 232, 240), rgb(203, 213, 225), 1);
    if let Some(pct) = r.health_pct {
        let fw = (((hb_trk.right - hb_trk.left - 2) as u64 * pct.min(100) as u64) / 100) as i32;
        if fw > 2 {
            draw_rounded_box(hdc, &RECT { left: hb_trk.left + 1, top: hb_trk.top + 1, right: hb_trk.left + 1 + fw, bottom: hb_trk.bottom - 1 }, s(3), h_bar, h_bar, 1);
        }
    }
    let spare_line = match (r.available_spare_pct, r.available_spare_thresh_pct) {
        (Some(sp), Some(thr)) => if is_pl { format!("Rezerwa: {}%  ·  Próg: {}%", sp, thr) } else { format!("Spare: {}%  ·  Thresh: {}%", sp, thr) },
        (Some(sp), None) => if is_pl { format!("Rezerwa: {}%", sp) } else { format!("Spare: {}%", sp) },
        _ => if is_pl { "Brak danych rezerwy".into() } else { "No spare telemetry".into() },
    };
    draw_text_in(hdc, &RECT { left: s(40), top: s(top_y + 69), right: s(224), bottom: s(top_y + 85) }, &spare_line, font_sub, h_txt, DT_LEFT);

    // 2. Temperature card (x = 244..440)
    let temp = r.temp_c;
    let (t_bg, t_brd, t_txt, t_bar) = match temp {
        Some(t) if t >= 70 => (rgb(254, 242, 242), rgb(239, 68, 68), rgb(153, 27, 27), CLR_ERROR),
        Some(t) if t >= 55 => (rgb(255, 251, 235), rgb(245, 158, 11), rgb(146, 64, 14), CLR_WARNING),
        Some(_) => (rgb(240, 249, 255), rgb(2, 132, 199), rgb(7, 89, 133), rgb(2, 132, 199)),
        None => (rgb(248, 250, 252), CLR_BORDER, CLR_TEXT_MUTED, rgb(148, 163, 184)),
    };
    draw_rounded_box(hdc, &RECT { left: s(244), top: s(top_y), right: s(440), bottom: s(top_b) }, s(8), t_bg, t_brd, 1);
    draw_text_in(hdc, &RECT { left: s(256), top: s(top_y + 7), right: s(428), bottom: s(top_y + 24) }, if is_pl { "TEMPERATURA" } else { "TEMPERATURE" }, font_badge, t_txt, DT_LEFT);
    let t_big = temp.map(|t| format!("{} °C", t)).unwrap_or_else(|| "—".into());
    draw_text_in(hdc, &RECT { left: s(256), top: s(top_y + 26), right: s(344), bottom: s(top_y + 52) }, &t_big, font_title, t_txt, DT_LEFT);
    if let Some(w) = r.temp_warn_c {
        draw_text_in(
            hdc,
            &RECT { left: s(340), top: s(top_y + 30), right: s(428), bottom: s(top_y + 49) },
            &format!("{}: {}°", if is_pl { "Próg" } else { "Warn" }, w),
            font_sub,
            t_txt,
            DT_RIGHT,
        );
    }
    let tb_trk = RECT { left: s(256), top: s(top_y + 56), right: s(428), bottom: s(top_y + 65) };
    draw_rounded_box(hdc, &tb_trk, s(4), rgb(226, 232, 240), rgb(203, 213, 225), 1);
    if let Some(t) = temp {
        let ratio = ((t.clamp(0, 95)) as f32 / 95.0).clamp(0.03, 1.0);
        let fw = ((tb_trk.right - tb_trk.left - 2) as f32 * ratio) as i32;
        draw_rounded_box(hdc, &RECT { left: tb_trk.left + 1, top: tb_trk.top + 1, right: tb_trk.left + 1 + fw, bottom: tb_trk.bottom - 1 }, s(3), t_bar, t_bar, 1);
    }
    if let Some(w) = r.temp_warn_c {
        let ratio = ((w.clamp(0, 95)) as f32 / 95.0).clamp(0.0, 1.0);
        let tx = tb_trk.left + 1 + ((tb_trk.right - tb_trk.left - 2) as f32 * ratio) as i32;
        fill_rect_color(hdc, &RECT { left: tx, top: tb_trk.top - s(2), right: tx + s(2).max(2), bottom: tb_trk.bottom + s(2) }, CLR_ERROR);
    }
    let sens_txt = if !r.temp_sensors_c.is_empty() {
        r.temp_sensors_c
            .iter()
            .take(3)
            .enumerate()
            .map(|(i, t)| format!("S{}: {}°C", i + 1, t))
            .collect::<Vec<_>>()
            .join("  ·  ")
    } else if temp.is_some() {
        if is_pl { "Czujnik kontrolera".into() } else { "Controller sensor".into() }
    } else {
        if is_pl { "Brak czujnika".into() } else { "No sensor".into() }
    };
    draw_text_in(hdc, &RECT { left: s(256), top: s(top_y + 69), right: s(430), bottom: s(top_y + 85) }, &sens_txt, font_sub, t_txt, DT_LEFT);

    // 3. Hardware Identity, Volume Bar & Feature Pills (x = 450..992)
    draw_rounded_box(hdc, &RECT { left: s(450), top: s(top_y), right: s(992), bottom: s(top_b) }, s(8), CLR_CARD_HDR, CLR_BORDER, 1);
    let draw_kv_mini = |x: i32, y: i32, w: i32, lbl: &str, val: &str| {
        draw_text_in(hdc, &RECT { left: s(x), top: s(y), right: s(x + w), bottom: s(y + 13) }, lbl, font_sub, CLR_TEXT_MUTED, DT_LEFT);
        draw_text_in(hdc, &RECT { left: s(x), top: s(y + 12), right: s(x + w), bottom: s(y + 28) }, val, font_bold, CLR_TEXT, DT_LEFT | 0x8000);
    };

    let fw_val = if r.firmware.is_empty() { "—" } else { &r.firmware };
    let sn_val = if r.serial.is_empty() { "—" } else { &r.serial };
    let bus_sec = format!("{} · {} / {} B", r.bus_type, r.logical_sector, r.physical_sector);
    let vol_lbl = if r.drive_letters.is_empty() {
        r.partition_style.clone()
    } else {
        match (r.free_bytes, r.total_volume_bytes) {
            (Some(free), Some(tot)) if tot > 0 => format!("{}  ({} {})", r.drive_letters.join(", "), format_bytes(free), if is_pl { "wolne" } else { "free" }),
            _ => r.drive_letters.join(", "),
        }
    };

    draw_kv_mini(464, top_y + 6, 130, "Firmware", fw_val);
    draw_kv_mini(602, top_y + 6, 200, if is_pl { "Numer seryjny" } else { "Serial number" }, sn_val);
    draw_kv_mini(810, top_y + 6, 170, if is_pl { "Magistrala · Sektory" } else { "Bus · Sectors" }, &bus_sec);

    // Volume usage bar (if mounted)
    let vol_lbl_title = if is_pl { "Woluminy · Miejsce" } else { "Volumes · Free space" };
    draw_text_in(hdc, &RECT { left: s(464), top: s(top_y + 38), right: s(640), bottom: s(top_y + 52) }, vol_lbl_title, font_sub, CLR_TEXT_MUTED, DT_LEFT);
    draw_text_in(hdc, &RECT { left: s(464), top: s(top_y + 50), right: s(740), bottom: s(top_y + 65) }, &vol_lbl, font_bold, CLR_TEXT, DT_LEFT | 0x8000);
    if let (Some(free), Some(tot)) = (r.free_bytes, r.total_volume_bytes) {
        if tot > 0 {
            let used = tot.saturating_sub(free);
            let used_pct = ((used as f64 / tot as f64) * 100.0).clamp(0.0, 100.0);
            let vb = RECT { left: s(750), top: s(top_y + 52), right: s(978), bottom: s(top_y + 61) };
            draw_rounded_box(hdc, &vb, s(4), rgb(226, 232, 240), rgb(203, 213, 225), 1);
            let fw = ((vb.right - vb.left - 2) as f64 * used_pct / 100.0) as i32;
            let bar_c = if used_pct >= 90.0 { CLR_ERROR } else if used_pct >= 75.0 { CLR_WARNING } else { TAB_ACCENTS[5] };
            if fw > 2 {
                draw_rounded_box(hdc, &RECT { left: vb.left + 1, top: vb.top + 1, right: vb.left + 1 + fw, bottom: vb.bottom - 1 }, s(3), bar_c, bar_c, 1);
            }
            draw_text_in(
                hdc,
                &RECT { left: s(750), top: s(top_y + 38), right: s(978), bottom: s(top_y + 51) },
                &format!("{:.0}% {}", used_pct, if is_pl { "zajęte" } else { "used" }),
                font_sub,
                CLR_TEXT_MUTED,
                DT_RIGHT,
            );
        }
    }

    // Neat feature pills strip (bottom of identity card)
    let mut px = 464i32;
    let mut tags: Vec<String> = Vec::new();
    if !r.interface_standard.is_empty() && r.interface_standard != r.bus_type {
        tags.push(r.interface_standard.clone());
    }
    if !r.media_type.is_empty() {
        tags.push(r.media_type.clone());
    }
    for f in &r.features {
        let short = match f.as_str() {
            "NCQ/Queueing" => "NCQ",
            "TRIM/DSM" => "TRIM",
            "WriteZeroes" => "WrZero",
            other => other,
        };
        if !tags.iter().any(|t| t == short) {
            tags.push(short.to_string());
        }
    }
    for tag in tags.iter().take(7) {
        let tw = (tag.chars().count() as i32 * 6 + 14).clamp(40, 96);
        if px + tw > 982 {
            break;
        }
        let trc = RECT { left: s(px), top: s(top_y + 68), right: s(px + tw), bottom: s(top_y + 84) };
        draw_rounded_box(hdc, &trc, s(4), rgb(226, 232, 240), rgb(203, 213, 225), 1);
        draw_text_in(hdc, &trc, tag, font_badge, rgb(30, 41, 59), DT_CENTER);
        px += tw + 5;
    }

    // ── Bottom Area: Structured, zero-duplication telemetry grid (y = 374..522) ──
    let bot_y = 374;
    let bot_b = 522;

    let status_clr = |st: &str| -> (COLORREF, COLORREF, &'static str) {
        match st {
            "OK" => (rgb(16, 185, 129), rgb(6, 95, 70), "OK"),
            "WARN" => (rgb(245, 158, 11), rgb(146, 64, 14), if is_pl { "UWAGA" } else { "WARN" }),
            "BAD" => (rgb(239, 68, 68), rgb(153, 27, 27), if is_pl { "BŁĄD" } else { "BAD" }),
            _ => (rgb(148, 163, 184), CLR_TEXT_MUTED, "INFO"),
        }
    };

    if r.attributes.is_empty() {
        let er = RECT { left: s(28), top: s(bot_y), right: s(992), bottom: s(bot_b) };
        draw_rounded_box(hdc, &er, s(8), CLR_CARD_HDR, CLR_BORDER, 1);
        let msg = if is_pl {
            "Kontroler / czytnik nie udostępnia tabeli atrybutów S.M.A.R.T."
        } else {
            "This controller / bridge does not expose a S.M.A.R.T. attribute table."
        };
        draw_text_in(hdc, &RECT { left: s(48), top: s(bot_y + 42), right: s(972), bottom: s(bot_y + 68) }, msg, font_title, CLR_TEXT, DT_CENTER);
        let detail = r.notes.first().cloned().unwrap_or_else(|| {
            if is_pl {
                format!("Wykryty nośnik: {}  ·  {}  ·  {}", r.model, r.bus_type, format_bytes(r.size_bytes))
            } else {
                format!("Detected device: {}  ·  {}  ·  {}", r.model, r.bus_type, format_bytes(r.size_bytes))
            }
        });
        draw_text_in(hdc, &RECT { left: s(48), top: s(bot_y + 72), right: s(972), bottom: s(bot_y + 96) }, &detail, font_sub, CLR_TEXT_MUTED, DT_CENTER);
        return;
    }

    let is_nvme = r.smart_source.contains("NVMe");
    if is_nvme {
        // Two balanced panels with ZERO empty "— — —" columns and ZERO duplication of top cards
        let find_attr = |id: &str| r.attributes.iter().find(|a| a.id == id);
        let left_ids: &[&str] = &["06", "07", "08", "09", "0C", "0A", "0B"];
        let right_ids: &[&str] = &["01", "0E", "0F", "0D", "05", "10", "11"];

        let draw_panel = |x1: i32, x2: i32, title: &str, ids: &[&str]| {
            draw_rounded_box(hdc, &RECT { left: s(x1), top: s(bot_y), right: s(x2), bottom: s(bot_b) }, s(8), CLR_CARD_BG, CLR_BORDER, 1);
            // Smooth anti-aliased top header strip
            draw_aa_top_rounded_fill(
                hdc,
                &RECT { left: s(x1) + 1, top: s(bot_y) + 1, right: s(x2) - 1, bottom: s(bot_y + 22) },
                s(7) as f32,
                colorref_to_argb(CLR_CARD_HDR, 255),
            );
            fill_rect_color(hdc, &RECT { left: s(x1) + 1, top: s(bot_y + 22), right: s(x2) - 1, bottom: s(bot_y + 23) }, CLR_DIVIDER);
            draw_text_in(hdc, &RECT { left: s(x1 + 12), top: s(bot_y + 2), right: s(x2 - 12), bottom: s(bot_y + 21) }, title, font_badge, CLR_TEXT_MUTED, DT_LEFT);

            let mut ry = bot_y + 24;
            let row_h = 17;
            for (idx, id) in ids.iter().enumerate() {
                if let Some(a) = find_attr(id) {
                    if idx % 2 == 1 {
                        fill_rect_color(hdc, &RECT { left: s(x1) + 1, top: s(ry), right: s(x2) - 1, bottom: s(ry + row_h) }, rgb(248, 250, 252));
                    }
                    let (dot_c, txt_c, st_lbl) = status_clr(a.status);
                    // Smooth anti-aliased status dot
                    draw_aa_circle(hdc, s(x1 + 15) as f32, s(ry + 9) as f32, (s(3) as f32).max(2.5), colorref_to_argb(dot_c, 255));
                    draw_text_in(hdc, &RECT { left: s(x1 + 24), top: s(ry), right: s(x2 - 196), bottom: s(ry + row_h) }, &a.name, font_sub, CLR_TEXT, DT_LEFT | 0x8000);
                    draw_text_in(hdc, &RECT { left: s(x2 - 194), top: s(ry), right: s(x2 - 60), bottom: s(ry + row_h) }, &a.raw_value, font_mono, CLR_TEXT, DT_RIGHT);
                    draw_text_in(hdc, &RECT { left: s(x2 - 54), top: s(ry), right: s(x2 - 10), bottom: s(ry + row_h) }, st_lbl, font_badge, txt_c, DT_RIGHT);
                    ry += row_h;
                }
            }
        };

        draw_panel(
            28,
            504,
            if is_pl { "AKTYWNOŚĆ I ŻYWOTNOŚĆ" } else { "ACTIVITY & ENDURANCE" },
            left_ids,
        );
        draw_panel(
            516,
            992,
            if is_pl { "NIEZAWODNOŚĆ I TEMPERATURA" } else { "RELIABILITY & THERMAL" },
            right_ids,
        );
    } else {
        // ATA / SATA compact GDI table with real Cur / Worst / Thresh columns
        draw_rounded_box(hdc, &RECT { left: s(28), top: s(bot_y), right: s(992), bottom: s(bot_b) }, s(8), CLR_CARD_BG, CLR_BORDER, 1);
        fill_rect_color(hdc, &RECT { left: s(29), top: s(bot_y + 1), right: s(991), bottom: s(bot_y + 22) }, CLR_CARD_HDR);
        fill_rect_color(hdc, &RECT { left: s(29), top: s(bot_y + 22), right: s(991), bottom: s(bot_y + 23) }, CLR_DIVIDER);
        draw_text_in(hdc, &RECT { left: s(40), top: s(bot_y + 2), right: s(82), bottom: s(bot_y + 21) }, "ID", font_badge, CLR_TEXT_MUTED, DT_LEFT);
        draw_text_in(hdc, &RECT { left: s(86), top: s(bot_y + 2), right: s(480), bottom: s(bot_y + 21) }, if is_pl { "PARAMETR" } else { "ATTRIBUTE" }, font_badge, CLR_TEXT_MUTED, DT_LEFT);
        draw_text_in(hdc, &RECT { left: s(490), top: s(bot_y + 2), right: s(670), bottom: s(bot_y + 21) }, if is_pl { "BIEŻ. / NAJG. / PRÓG" } else { "CUR / WORST / THRESH" }, font_badge, CLR_TEXT_MUTED, DT_CENTER);
        draw_text_in(hdc, &RECT { left: s(680), top: s(bot_y + 2), right: s(880), bottom: s(bot_y + 21) }, if is_pl { "WARTOŚĆ" } else { "RAW VALUE" }, font_badge, CLR_TEXT_MUTED, DT_RIGHT);
        draw_text_in(hdc, &RECT { left: s(890), top: s(bot_y + 2), right: s(980), bottom: s(bot_y + 21) }, if is_pl { "STAN" } else { "STATE" }, font_badge, CLR_TEXT_MUTED, DT_RIGHT);

        let mut ry = bot_y + 24;
        let row_h = 17;
        for (idx, a) in r.attributes.iter().take(7).enumerate() {
            if idx % 2 == 1 {
                fill_rect_color(hdc, &RECT { left: s(29), top: s(ry), right: s(991), bottom: s(ry + row_h) }, rgb(248, 250, 252));
            }
            let (dot_c, txt_c, st_lbl) = status_clr(a.status);
            draw_text_in(hdc, &RECT { left: s(40), top: s(ry), right: s(82), bottom: s(ry + row_h) }, &a.id, font_mono, CLR_TEXT_MUTED, DT_LEFT);
            draw_text_in(hdc, &RECT { left: s(86), top: s(ry), right: s(480), bottom: s(ry + row_h) }, &a.name, font_sub, CLR_TEXT, DT_LEFT | 0x8000);
            draw_text_in(hdc, &RECT { left: s(490), top: s(ry), right: s(670), bottom: s(ry + row_h) }, &format!("{} / {} / {}", a.current, a.worst, a.threshold), font_mono, CLR_TEXT_MUTED, DT_CENTER);
            draw_text_in(hdc, &RECT { left: s(680), top: s(ry), right: s(880), bottom: s(ry + row_h) }, &a.raw_value, font_mono, CLR_TEXT, DT_RIGHT);
            fill_rect_color(hdc, &RECT { left: s(900), top: s(ry + 6), right: s(906), bottom: s(ry + 12) }, dot_c);
            draw_text_in(hdc, &RECT { left: s(910), top: s(ry), right: s(980), bottom: s(ry + row_h) }, st_lbl, font_badge, txt_c, DT_RIGHT);
            ry += row_h;
        }
    }
}

pub fn draw_diskmark_bars(
    hdc: HDC,
    dpi: u32,
    report: Option<&crate::core::diskmark::DiskMarkReport>,
    busy: bool,
    anim_tick: u32,
    is_pl: bool,
    font_badge: HFONT,
    font_sub: HFONT,
    font_bold: HFONT,
) {
    let s = |v: i32| scale_px(dpi, v);
    let panel_rc = RECT {
        left: s(28),
        top: s(304),
        right: s(992),
        bottom: s(472),
    };
    let bg_dark = rgb(15, 23, 42); // #0F172A
    let brd_dark = rgb(51, 65, 85); // #334155
    draw_rounded_box(hdc, &panel_rc, s(8), bg_dark, brd_dark, 1);

    let plot_left = 150i32;
    let plot_right = 978i32;
    let plot_w = (plot_right - plot_left) as f64;
    let plot_top = 331i32;
    let plot_bottom = 455i32;

    // Determine peak measured throughput & axis maximum (auto-expand for PCIe Gen5)
    let mut peak_mb = 0.0f64;
    let mut any_max = 0.0f64;
    if let Some(rep) = report {
        for r in &rep.rows {
            let rv = r.read.map(|x| x.mb_s).unwrap_or(0.0);
            let wv = r.write.map(|x| x.mb_s).unwrap_or(0.0);
            if r.label.starts_with("SEQ") {
                peak_mb = peak_mb.max(rv).max(wv);
            }
            any_max = any_max.max(rv).max(wv);
        }
    }
    let gen5 = any_max > 7600.0;
    let axis_max = if gen5 { 15000.0f64 } else { 8000.0f64 };
    let map_x = |mb_s: f64| -> i32 {
        let norm = (mb_s / axis_max).clamp(0.0, 1.0);
        plot_left + (norm.powf(0.45) * plot_w).round() as i32
    };

    // Speed reference markers (max throughput of HDD, SATA SSD, NVMe PCIe 3.0, NVMe PCIe 4.0/5.0)
    struct RefMarker<'a> {
        mb_s: f64,
        label: &'a str,
        line_clr: COLORREF,
        pill_bg: COLORREF,
        pill_w: i32,
    }
    let markers: [RefMarker<'_>; 4] = if gen5 {
        [
            RefMarker { mb_s: 200.0, label: "HDD 200 MB/s", line_clr: rgb(251, 146, 60), pill_bg: rgb(43, 27, 23), pill_w: 96 },
            RefMarker { mb_s: 560.0, label: "SSD 560 MB/s", line_clr: rgb(56, 189, 248), pill_bg: rgb(17, 36, 58), pill_w: 96 },
            RefMarker { mb_s: 3500.0, label: "NVMe 3.0 · 3500", line_clr: rgb(167, 139, 250), pill_bg: rgb(31, 25, 58), pill_w: 114 },
            RefMarker { mb_s: 14500.0, label: "NVMe 5.0 · 14500", line_clr: rgb(52, 211, 153), pill_bg: rgb(16, 43, 38), pill_w: 118 },
        ]
    } else {
        [
            RefMarker { mb_s: 200.0, label: "HDD 200 MB/s", line_clr: rgb(251, 146, 60), pill_bg: rgb(43, 27, 23), pill_w: 96 },
            RefMarker { mb_s: 560.0, label: "SSD 560 MB/s", line_clr: rgb(56, 189, 248), pill_bg: rgb(17, 36, 58), pill_w: 96 },
            RefMarker { mb_s: 3500.0, label: "NVMe 3.0 · 3500", line_clr: rgb(167, 139, 250), pill_bg: rgb(31, 25, 58), pill_w: 114 },
            RefMarker { mb_s: 7400.0, label: "NVMe 4.0 · 7400", line_clr: rgb(52, 211, 153), pill_bg: rgb(16, 43, 38), pill_w: 114 },
        ]
    };
    let xs: [i32; 4] = [
        map_x(markers[0].mb_s),
        map_x(markers[1].mb_s),
        map_x(markers[2].mb_s),
        map_x(markers[3].mb_s),
    ];

    // Subtle stepped background speed zones
    fill_rect_color(hdc, &RECT { left: s(plot_left), top: s(plot_top), right: s(xs[0]), bottom: s(plot_bottom) }, rgb(18, 27, 46));
    fill_rect_color(hdc, &RECT { left: s(xs[0]), top: s(plot_top), right: s(xs[1]), bottom: s(plot_bottom) }, rgb(21, 31, 53));
    fill_rect_color(hdc, &RECT { left: s(xs[1]), top: s(plot_top), right: s(xs[2]), bottom: s(plot_bottom) }, rgb(24, 35, 60));
    fill_rect_color(hdc, &RECT { left: s(xs[2]), top: s(plot_top), right: s(plot_right), bottom: s(plot_bottom) }, rgb(27, 40, 67));

    // Left-edge 0 MB/s axis rule & bottom baseline
    let axis_clr = rgb(71, 85, 105);
    fill_rect_color(hdc, &RECT { left: s(plot_left), top: s(plot_top), right: s(plot_left) + s(1).max(1), bottom: s(plot_bottom) }, axis_clr);
    fill_rect_color(hdc, &RECT { left: s(plot_left), top: s(plot_bottom), right: s(plot_right), bottom: s(plot_bottom) + s(1).max(1) }, axis_clr);

    // Legend (top-left)
    let clr_read = rgb(6, 182, 212);
    let clr_read_hi = rgb(103, 232, 249);
    let clr_read_txt = rgb(165, 243, 252);
    let clr_write = rgb(245, 158, 11);
    let clr_write_hi = rgb(252, 211, 77);
    let clr_write_txt = rgb(253, 230, 138);

    fill_rect_color(hdc, &RECT { left: s(38), top: s(312), right: s(47), bottom: s(321) }, clr_read);
    draw_text_in(hdc, &RECT { left: s(51), top: s(308), right: s(102), bottom: s(326) }, if is_pl { "ODCZYT" } else { "READ" }, font_badge, clr_read_hi, DT_LEFT);
    fill_rect_color(hdc, &RECT { left: s(96), top: s(312), right: s(105), bottom: s(321) }, clr_write);
    draw_text_in(hdc, &RECT { left: s(109), top: s(308), right: s(148), bottom: s(326) }, if is_pl { "ZAPIS" } else { "WRITE" }, font_badge, clr_write_hi, DT_LEFT);

    // Helper for crisp HiDPI dashed vertical lines (avoids Win32 1px-only PS_DASH limitation)
    let draw_dashed_vline = |x_log: i32, y_start: i32, y_end: i32, clr: COLORREF| {
        let px_x = s(x_log);
        let px_w = s(1).max(1);
        let dash_h = s(4).max(2);
        let step = s(7).max(4);
        let mut py = s(y_start);
        let py_end = s(y_end);
        while py < py_end {
            let bot = (py + dash_h).min(py_end);
            fill_rect_color(hdc, &RECT { left: px_x, top: py, right: px_x + px_w, bottom: bot }, clr);
            py += step;
        }
    };

    // Compute non-overlapping top badge rectangles with guaranteed >=8px gap
    let mut pills: [(i32, i32); 4] = [(0, 0); 4];
    for i in 0..4 {
        let w = markers[i].pill_w;
        let ideal_l = if i == 0 {
            xs[0] - w + 20 // nudge HDD slightly left so SSD stays nicely centered
        } else if i == 3 {
            (xs[3] - w / 2).min(986 - w)
        } else {
            xs[i] - w / 2
        };
        let min_l = if i == 0 { 152 } else { pills[i - 1].1 + 10 };
        let l = ideal_l.max(min_l).min(986 - w);
        pills[i] = (l, l + w);
    }

    // Draw background reference lines first (bars will layer clearly with lines visible on top after)
    for i in 0..4 {
        let (pl, pr) = pills[i];
        let m = &markers[i];
        let prc = RECT { left: s(pl), top: s(308), right: s(pr), bottom: s(325) };
        draw_rounded_box(hdc, &prc, s(4), m.pill_bg, m.line_clr, 1);
        draw_text_in(hdc, &prc, m.label, font_badge, m.line_clr, DT_CENTER);

        // Connector from badge down to exact vertical dashed marker line
        let cx = ((pl + pr) / 2).clamp(pl + 4, pr - 4);
        if xs[i] < pl || xs[i] > pr {
            let lx = cx.min(xs[i]);
            let rx = cx.max(xs[i]);
            fill_rect_color(hdc, &RECT { left: s(cx), top: s(325), right: s(cx) + s(1).max(1), bottom: s(328) }, m.line_clr);
            fill_rect_color(hdc, &RECT { left: s(lx), top: s(328), right: s(rx) + s(1).max(1), bottom: s(328) + s(1).max(1) }, m.line_clr);
        } else {
            fill_rect_color(hdc, &RECT { left: s(xs[i]), top: s(325), right: s(xs[i]) + s(1).max(1), bottom: s(330) }, m.line_clr);
        }
        draw_dashed_vline(xs[i], plot_top, plot_bottom, darken(m.line_clr, 0.58));
    }

    // Draw test rows & paired READ / WRITE bars
    let format_val = |m: crate::core::diskmark::IoMetric| -> String {
        if m.iops >= 10_000.0 {
            format!("{:.1} MB/s ({:.0}k IOPS)", m.mb_s, m.iops / 1000.0)
        } else {
            format!("{:.1} MB/s ({:.0} IOPS)", m.mb_s, m.iops)
        }
    };

    let draw_single_bar = |y: i32, h: i32, metric: Option<crate::core::diskmark::IoMetric>, live_mb: Option<f64>, clr: COLORREF, hi: COLORREF, txt_out_clr: COLORREF, txt_in_clr: COLORREF| {
        if let Some(mb_val) = live_mb.or_else(|| metric.map(|m| m.mb_s)) {
            let is_live = live_mb.is_some();
            let bar_r = map_x(mb_val).max(plot_left + 4);
            let brc = RECT {
                left: s(plot_left) + s(1).max(1),
                top: s(y),
                right: s(bar_r).min(s(plot_right)),
                bottom: s(y + h),
            };
            draw_rounded_box(hdc, &brc, s(3), clr, clr, 1);
            if is_live && brc.right - brc.left > s(12) {
                let bw = brc.right - brc.left;
                let sw = (bw / 3).clamp(s(20), s(90));
                let pos = ((anim_tick as i32 * s(8)) % (bw + sw).max(1)) - sw;
                let sl = (brc.left + pos).max(brc.left + 1);
                let sr = (brc.left + pos + sw).min(brc.right - 1);
                if sr > sl {
                    fill_rect_color(
                        hdc,
                        &RECT { left: sl, top: brc.top + 1, right: sr, bottom: brc.bottom - 1 },
                        hi,
                    );
                }
            }
            if brc.right - brc.left > s(8) {
                fill_rect_color(
                    hdc,
                    &RECT { left: brc.left + s(2), top: brc.top + 1, right: brc.right - s(2), bottom: (brc.top + 1 + s(2).max(1)).min(brc.bottom - 1) },
                    hi,
                );
            }
            let lbl = if is_live {
                format!("{:.1} MB/s…", mb_val)
            } else {
                format_val(metric.unwrap())
            };
            if bar_r < plot_right - 150 {
                draw_text_in(
                    hdc,
                    &RECT { left: brc.right + s(6), top: s(y - 1), right: s(plot_right) - s(2), bottom: s(y + h + 1) },
                    &lbl,
                    font_badge,
                    txt_out_clr,
                    DT_LEFT | 0x8000,
                );
            } else {
                draw_text_in(
                    hdc,
                    &RECT { left: s(plot_left + 6), top: s(y - 1), right: brc.right - s(6), bottom: s(y + h + 1) },
                    &lbl,
                    font_badge,
                    txt_in_clr,
                    DT_RIGHT,
                );
            }
        }
    };

    if let Some(rep) = report {
        let count = rep.rows.len().clamp(1, 4);
        let (row_step, bar_h, gap) = if count <= 2 { (58i32, 21i32, 3i32) } else { (31i32, 13i32, 2i32) };
        let start_y = if count <= 2 { 338i32 } else { 333i32 };
        let any_data = rep.rows.iter().any(|r| r.read.is_some() || r.write.is_some()) || rep.active_step.is_some();

        for (i, row) in rep.rows.iter().take(4).enumerate() {
            let ry = start_y + (i as i32) * row_step;
            let row_center_h = bar_h * 2 + gap;
            let active_for_row = if busy {
                rep.active_step.filter(|&(ri, _, _)| ri == i)
            } else {
                None
            };
            if active_for_row.is_some() {
                fill_rect_color(
                    hdc,
                    &RECT { left: s(32), top: s(ry - 1), right: s(plot_right), bottom: s(ry + row_center_h + 1) },
                    rgb(24, 38, 66),
                );
            }
            // Subtle row divider
            if i > 0 {
                fill_rect_color(
                    hdc,
                    &RECT { left: s(38), top: s(ry - 2), right: s(plot_right), bottom: s(ry - 2) + 1 },
                    rgb(30, 41, 59),
                );
            }
            let (lbl_txt, lbl_clr) = if let Some((_, is_wr, _)) = active_for_row {
                let prefix = if (anim_tick / 5) % 2 == 0 { "▶ " } else { "  " };
                (format!("{}{}", prefix, row.label), if is_wr { clr_write_hi } else { clr_read_hi })
            } else {
                (row.label.clone(), rgb(226, 232, 240))
            };
            draw_text_in(
                hdc,
                &RECT { left: s(36), top: s(ry), right: s(144), bottom: s(ry + row_center_h) },
                &lbl_txt,
                font_bold,
                lbl_clr,
                DT_LEFT | 0x8000,
            );
            let live_r = active_for_row.and_then(|(_, is_wr, mb)| if !is_wr { Some(mb) } else { None });
            let live_w = active_for_row.and_then(|(_, is_wr, mb)| if is_wr { Some(mb) } else { None });
            draw_single_bar(ry, bar_h, row.read, live_r, clr_read, clr_read_hi, clr_read_txt, CLR_WHITE);
            draw_single_bar(ry + bar_h + gap, bar_h, row.write, live_w, clr_write, clr_write_hi, clr_write_txt, rgb(15, 23, 42));
        }

        // Overlay faint dashed reference ticks across the bars so exact HDD/SSD/NVMe thresholds stay visible
        for i in 0..4 {
            draw_dashed_vline(xs[i], plot_top, plot_bottom, markers[i].line_clr);
        }

        if busy && !any_data {
            let banner = RECT { left: s(340), top: s(377), right: s(788), bottom: s(409) };
            draw_rounded_box(hdc, &banner, s(6), rgb(15, 23, 42), clr_read, 1);
            let sw = s(90);
            let bw = banner.right - banner.left - 4;
            let pos = ((anim_tick as i32 * s(9)) % (bw + sw).max(1)) - sw;
            let l = (banner.left + 2 + pos).max(banner.left + 2);
            let r = (banner.left + 2 + pos + sw).min(banner.right - 2);
            if r > l {
                fill_rect_color(hdc, &RECT { left: l, top: banner.bottom - s(4), right: r, bottom: banner.bottom - 2 }, clr_read_hi);
            }
            draw_text_in(
                hdc,
                &banner,
                if is_pl {
                    "Przygotowywanie pliku testowego Direct I/O…"
                } else {
                    "Preparing Direct I/O test file…"
                },
                font_sub,
                clr_read_txt,
                DT_CENTER,
            );
        }
    } else {
        // Empty state still displays full labeled tracks & HDD/SSD/NVMe reference grid
        let defaults = ["SEQ1M Q8T1", "SEQ1M Q1T1", "RND4K Q32T16", "RND4K Q1T1"];
        for (i, name) in defaults.iter().enumerate() {
            let ry = 333 + (i as i32) * 31;
            if i > 0 {
                fill_rect_color(
                    hdc,
                    &RECT { left: s(38), top: s(ry - 2), right: s(plot_right), bottom: s(ry - 2) + 1 },
                    rgb(30, 41, 59),
                );
            }
            draw_text_in(
                hdc,
                &RECT { left: s(38), top: s(ry), right: s(144), bottom: s(ry + 28) },
                name,
                font_bold,
                rgb(100, 116, 139),
                DT_LEFT,
            );
        }
        draw_rounded_box(
            hdc,
            &RECT { left: s(350), top: s(377), right: s(778), bottom: s(409) },
            s(6),
            rgb(15, 23, 42),
            rgb(51, 65, 85),
            1,
        );
        draw_text_in(
            hdc,
            &RECT { left: s(356), top: s(378), right: s(772), bottom: s(408) },
            if is_pl {
                "Uruchom „▶ Start Benchmark”, aby porównać dysk z progami HDD / SSD / NVMe"
            } else {
                "Run '▶ Start Benchmark' to compare against HDD / SSD / NVMe ceilings"
            },
            font_sub,
            rgb(203, 213, 225),
            DT_CENTER,
        );
    }

    // Footer bar: scale info left + disk tier classification right
    draw_text_in(
        hdc,
        &RECT { left: s(38), top: s(456), right: s(310), bottom: s(470) },
        if is_pl {
            "0 MB/s  ·  Skala nieliniowa (x^0.45)"
        } else {
            "0 MB/s  ·  Non-linear scale (x^0.45)"
        },
        font_sub,
        rgb(148, 163, 184),
        DT_LEFT,
    );
    if peak_mb > 0.1 {
        let tier = if peak_mb < 240.0 {
            "HDD / USB"
        } else if peak_mb < 700.0 {
            "SATA SSD"
        } else if peak_mb < 2200.0 {
            "USB 3.2 / NVMe"
        } else if peak_mb < 4000.0 {
            "NVMe PCIe 3.0"
        } else if peak_mb < 7800.0 {
            "NVMe PCIe 4.0"
        } else {
            "NVMe PCIe 5.0"
        };
        let x_hdd = peak_mb / 200.0;
        let x_ssd = peak_mb / 560.0;
        let summary = if is_pl {
            format!(
                "Szczyt SEQ: {:.1} MB/s  ·  {:.1}× HDD  ·  {:.1}× SATA SSD  ·  Klasa: {}",
                peak_mb, x_hdd, x_ssd, tier
            )
        } else {
            format!(
                "Peak SEQ: {:.1} MB/s  ·  {:.1}× HDD  ·  {:.1}× SATA SSD  ·  Tier: {}",
                peak_mb, x_hdd, x_ssd, tier
            )
        };
        draw_text_in(
            hdc,
            &RECT { left: s(320), top: s(456), right: s(plot_right), bottom: s(470) },
            &summary,
            font_badge,
            rgb(226, 232, 240),
            DT_RIGHT,
        );
    }
}
