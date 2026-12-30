use windows_sys::Win32::Foundation::{COLORREF, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, FillRect, Rectangle, RoundRect,
    SelectObject, SetBkMode, SetTextColor, DT_CENTER, DT_LEFT, DT_RIGHT, DT_SINGLELINE,
    DT_VCENTER, HDC, HFONT, PS_SOLID, TRANSPARENT,
};

use crate::core::disks::to_wide;

pub const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

// Slate + vibrant tool-accent design system
pub const CLR_HEADER_BG: COLORREF = rgb(15, 23, 42);     // #0F172A
pub const CLR_HEADER_MUTED: COLORREF = rgb(148, 163, 184); // #94A3B8
pub const CLR_HWBAR_BG: COLORREF = rgb(248, 250, 252);   // #F8FAFC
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

// Active Operations dark console dock palette
pub const CLR_DOCK_ZONE: COLORREF = rgb(15, 23, 42);     // #0F172A
pub const CLR_DOCK_BG: COLORREF = rgb(24, 33, 52);       // #182134
pub const CLR_DOCK_HDR: COLORREF = rgb(30, 41, 59);      // #1E293B
pub const CLR_DOCK_BORDER: COLORREF = rgb(51, 65, 85);   // #334155
pub const CLR_DOCK_METRICS: COLORREF = rgb(56, 189, 248);// #38BDF8
pub const CLR_TERM_BG: COLORREF = rgb(11, 17, 32);       // #0B1120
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

pub fn draw_rounded_box(
    hdc: HDC,
    rc: &RECT,
    radius: i32,
    fill: COLORREF,
    border: COLORREF,
    border_width: i32,
) {
    unsafe {
        let br = CreateSolidBrush(fill);
        let pen = CreatePen(PS_SOLID, border_width, border);
        let old_br = SelectObject(hdc, br);
        let old_pen = SelectObject(hdc, pen);
        RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, radius, radius);
        SelectObject(hdc, old_br);
        SelectObject(hdc, old_pen);
        DeleteObject(br);
        DeleteObject(pen);
    }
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

    // Subtle header band inside card (inset 1px from border)
    let hdr_h = s(36);
    let hdr_rc = RECT {
        left: card_rc.left + 1,
        top: card_rc.top + 1,
        right: card_rc.right - 1,
        bottom: card_rc.top + hdr_h,
    };
    unsafe {
        let br = CreateSolidBrush(CLR_CARD_HDR);
        let pen = CreatePen(PS_SOLID, 1, CLR_CARD_HDR);
        let old_b = SelectObject(hdc, br);
        let old_p = SelectObject(hdc, pen);
        RoundRect(hdc, hdr_rc.left, hdr_rc.top, hdr_rc.right, hdr_rc.bottom + s(4), s(6), s(6));
        SelectObject(hdc, old_b);
        SelectObject(hdc, old_p);
        DeleteObject(br);
        DeleteObject(pen);
    }
    // Square bottom of header strip + divider line
    let sq_rc = RECT {
        left: hdr_rc.left,
        top: hdr_rc.bottom - s(6),
        right: hdr_rc.right,
        bottom: hdr_rc.bottom,
    };
    fill_rect_color(hdc, &sq_rc, CLR_CARD_HDR);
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

#[derive(Clone, Copy)]
pub enum ProgressVisual {
    Idle,
    Determinate(u32),
    Indeterminate(u32), // animation tick offset 0..100
    Success,
    Error,
}

pub fn draw_progress_bar(
    hdc: HDC,
    dpi: u32,
    rc: &RECT,
    accent: COLORREF,
    state: ProgressVisual,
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
                if frc.right - frc.left > scale_px(dpi, 12) {
                    let hi_rc = RECT {
                        left: frc.left + scale_px(dpi, 3),
                        top: frc.top + 1,
                        right: frc.right - scale_px(dpi, 3),
                        bottom: (frc.top + 1 + hi_h).min(frc.bottom - 1),
                    };
                    fill_rect_color(hdc, &hi_rc, lighten(accent, 32));
                }
            }
            draw_text_in(hdc, rc, &format!("{}%", p), font, CLR_WHITE, DT_CENTER);
        }
        ProgressVisual::Indeterminate(phase) => {
            let seg_w = (inner_w / 4).max(scale_px(dpi, 60));
            let travel = (inner_w + seg_w).max(1);
            let pos = ((phase as i32 * 8) % travel) - seg_w;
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
                if r - l > scale_px(dpi, 12) {
                    let hi_rc = RECT {
                        left: frc.left + scale_px(dpi, 3),
                        top: frc.top + 1,
                        right: frc.right - scale_px(dpi, 3),
                        bottom: (frc.top + 1 + hi_h).min(frc.bottom - 1),
                    };
                    fill_rect_color(hdc, &hi_rc, lighten(accent, 32));
                }
            }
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

pub fn draw_operations_dock(
    hdc: HDC,
    dpi: u32,
    client_w: i32,
    client_h: i32,
    accent: COLORREF,
    busy: bool,
    state: ProgressVisual,
    is_pl: bool,
    font_badge: HFONT,
    font_title: HFONT,
) {
    let s = |v: i32| scale_px(dpi, v);

    let (sep_color, border_color, border_w, pill_bg, pill_fg, pill_text) = if busy {
        let active_clr = lighten(accent, 28);
        (
            active_clr,
            active_clr,
            2,
            accent,
            CLR_WHITE,
            if is_pl { "▶ W TOKU" } else { "▶ RUNNING" },
        )
    } else {
        match state {
            ProgressVisual::Success => (
                CLR_SUCCESS,
                CLR_SUCCESS,
                1,
                CLR_SUCCESS,
                CLR_WHITE,
                if is_pl { "✓ UKOŃCZONO" } else { "✓ COMPLETED" },
            ),
            ProgressVisual::Error => (
                CLR_ERROR,
                CLR_ERROR,
                1,
                CLR_ERROR,
                CLR_WHITE,
                if is_pl { "✗ BŁĄD" } else { "✗ ERROR" },
            ),
            _ => (
                rgb(71, 85, 105),
                CLR_DOCK_BORDER,
                1,
                rgb(51, 65, 85),
                rgb(203, 213, 225),
                if is_pl { "● BEZCZYNNE" } else { "● IDLE" },
            ),
        }
    };

    // Full-width dark lower zone clearly separated from light canvas above
    let zone_rc = RECT {
        left: 0,
        top: s(524),
        right: client_w,
        bottom: client_h,
    };
    fill_rect_color(hdc, &zone_rc, CLR_DOCK_ZONE);

    // State-reactive 3px structural separator bar
    let sep_rc = RECT {
        left: 0,
        top: s(524),
        right: client_w,
        bottom: s(527),
    };
    fill_rect_color(hdc, &sep_rc, sep_color);

    // Operations console card
    let card_rc = RECT {
        left: s(14),
        top: s(534),
        right: s(1006),
        bottom: s(728),
    };
    draw_rounded_box(hdc, &card_rc, s(8), CLR_DOCK_BG, border_color, border_w);

    // Console header strip inset inside card
    let inset = border_w.max(1);
    let hdr_top = card_rc.top + inset;
    let hdr_bottom = s(570);
    let hdr_rc = RECT {
        left: card_rc.left + inset,
        top: hdr_top,
        right: card_rc.right - inset,
        bottom: hdr_bottom,
    };
    unsafe {
        let br = CreateSolidBrush(CLR_DOCK_HDR);
        let pen = CreatePen(PS_SOLID, 1, CLR_DOCK_HDR);
        let ob = SelectObject(hdc, br);
        let op = SelectObject(hdc, pen);
        RoundRect(hdc, hdr_rc.left, hdr_rc.top, hdr_rc.right, hdr_rc.bottom + s(4), s(6), s(6));
        SelectObject(hdc, ob);
        SelectObject(hdc, op);
        DeleteObject(br);
        DeleteObject(pen);
    }
    let sq_rc = RECT {
        left: hdr_rc.left,
        top: hdr_rc.bottom - s(6),
        right: hdr_rc.right,
        bottom: hdr_rc.bottom,
    };
    fill_rect_color(hdc, &sq_rc, CLR_DOCK_HDR);
    let hdr_div = RECT {
        left: hdr_rc.left,
        top: hdr_bottom,
        right: hdr_rc.right,
        bottom: hdr_bottom + 1,
    };
    fill_rect_color(hdc, &hdr_div, CLR_DOCK_BORDER);

    // State pill badge
    let pill_rc = RECT {
        left: s(26),
        top: s(542),
        right: s(138),
        bottom: s(562),
    };
    draw_rounded_box(hdc, &pill_rc, s(6), pill_bg, pill_bg, 1);
    draw_text_in(hdc, &pill_rc, pill_text, font_badge, pill_fg, DT_CENTER);

    // Section title
    let title_rc = RECT {
        left: s(148),
        top: s(538),
        right: s(560),
        bottom: s(566),
    };
    draw_text_in(
        hdc,
        &title_rc,
        if is_pl {
            "AKTYWNE OPERACJE"
        } else {
            "ACTIVE OPERATIONS"
        },
        font_title,
        CLR_WHITE,
        DT_LEFT,
    );

    // Recessed terminal log frame (ID_EDIT_LOG sits cleanly inside without 3D edge)
    let term_rc = RECT {
        left: s(26),
        top: s(628),
        right: s(994),
        bottom: s(718),
    };
    draw_rounded_box(hdc, &term_rc, s(6), CLR_TERM_BG, CLR_DOCK_BORDER, 1);
}

pub fn draw_owner_button(
    hdc: HDC,
    dpi: u32,
    rc: &RECT,
    text: &str,
    font: HFONT,
    bg: COLORREF,
    border: COLORREF,
    fg: COLORREF,
    pressed: bool,
    disabled: bool,
) {
    let fill = if disabled {
        CLR_DISABLED_BG
    } else if pressed {
        darken(bg, 0.86)
    } else {
        bg
    };
    let brd = if disabled { CLR_BORDER } else { border };
    let txt = if disabled { CLR_DISABLED_TXT } else { fg };
    let rad = scale_px(dpi, 6);
    draw_rounded_box(hdc, rc, rad, fill, brd, 1);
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
    let bg = if active {
        CLR_CARD_BG
    } else if pressed {
        rgb(214, 222, 232)
    } else {
        rgb(226, 232, 240)
    };
    let border = if active { CLR_BORDER } else { rgb(203, 213, 225) };
    let rad = scale_px(dpi, 6);
    draw_rounded_box(hdc, rc, rad, bg, border, 1);

    if active {
        // Bottom connector covering border so active tab visually sits above canvas
        let bar_h = scale_px(dpi, 3);
        let top_bar = RECT {
            left: rc.left + scale_px(dpi, 2),
            top: rc.top + 1,
            right: rc.right - scale_px(dpi, 2),
            bottom: rc.top + 1 + bar_h,
        };
        fill_rect_color(hdc, &top_bar, accent);
    } else {
        // Subtle 1px color dot/hint along bottom edge
        unsafe {
            let br = CreateSolidBrush(rgb(203, 213, 225));
            let pen = CreatePen(PS_SOLID, 1, rgb(203, 213, 225));
            let ob = SelectObject(hdc, br);
            let op = SelectObject(hdc, pen);
            Rectangle(hdc, rc.left, rc.bottom - 1, rc.right, rc.bottom);
            SelectObject(hdc, ob);
            SelectObject(hdc, op);
            DeleteObject(br);
            DeleteObject(pen);
        }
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
