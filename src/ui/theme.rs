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

pub fn draw_operations_dock(
    hdc: HDC,
    dpi: u32,
    client_w: i32,
    client_h: i32,
    accent: COLORREF,
    busy: bool,
    state: ProgressVisual,
    anim_tick: u32,
    elapsed_secs: Option<u64>,
    is_pl: bool,
    font_badge: HFONT,
    font_title: HFONT,
) {
    let s = |v: i32| scale_px(dpi, v);
    let pulse = pulse_wave(anim_tick, 24);

    let (sep_color, border_color, border_w, pill_bg, pill_fg, pill_text) = if busy {
        let active_clr = lighten(accent, 20);
        let pill_pulse = lighten(accent, (pulse * 22.0) as u8);
        (
            active_clr,
            lighten(accent, 24),
            2,
            pill_pulse,
            CLR_WHITE,
            if is_pl { "W TOKU" } else { "RUNNING" },
        )
    } else {
        match state {
            ProgressVisual::Cancelled(_) => (
                rgb(100, 116, 139),
                rgb(100, 116, 139),
                1,
                rgb(71, 85, 105),
                rgb(241, 245, 249),
                if is_pl { "■ PRZERWANO" } else { "■ STOPPED" },
            ),
            ProgressVisual::Warning => (
                CLR_WARNING,
                CLR_WARNING,
                1,
                CLR_WARNING,
                CLR_HEADER_BG,
                if is_pl { "⚠ UWAGA" } else { "⚠ WARNING" },
            ),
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

    // State-reactive 3px structural separator bar (+ traveling light pulse while busy)
    let sep_rc = RECT {
        left: 0,
        top: s(524),
        right: client_w,
        bottom: s(527),
    };
    fill_rect_color(hdc, &sep_rc, sep_color);
    if busy && client_w > 0 {
        let beam_w = s(180);
        let travel = (client_w + beam_w).max(1);
        let pos = ((anim_tick as i32 * s(18)) % travel) - beam_w;
        let bl = pos.max(0);
        let br = (pos + beam_w).min(client_w);
        if br > bl {
            fill_rect_color(
                hdc,
                &RECT { left: bl, top: s(524), right: br, bottom: s(527) },
                lighten(accent, 65),
            );
        }
    }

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

    // State pill badge (+ 3 animated GDI activity dots while busy)
    let pill_rc = RECT {
        left: s(26),
        top: s(542),
        right: s(138),
        bottom: s(562),
    };
    draw_rounded_box(hdc, &pill_rc, s(6), pill_bg, pill_bg, 1);
    if busy {
        let active_dot = ((anim_tick / 3) % 3) as usize;
        for di in 0..3usize {
            let dx = 34 + (di as i32) * 7;
            let dot_clr = if di == active_dot {
                CLR_WHITE
            } else {
                lighten(accent, 45)
            };
            fill_rect_color(
                hdc,
                &RECT { left: s(dx), top: s(550), right: s(dx + 4), bottom: s(554) },
                dot_clr,
            );
        }
        draw_text_in(
            hdc,
            &RECT { left: s(56), top: s(542), right: s(134), bottom: s(562) },
            pill_text,
            font_badge,
            pill_fg,
            DT_CENTER,
        );
    } else {
        draw_text_in(hdc, &pill_rc, pill_text, font_badge, pill_fg, DT_CENTER);
    }

    // Section title
    let title_rc = RECT {
        left: s(148),
        top: s(538),
        right: s(320),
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

    // Live elapsed timer pill while busy (proves UI is alive even during external tools)
    if busy {
        if let Some(secs) = elapsed_secs {
            let t_rc = RECT {
                left: s(326),
                top: s(542),
                right: s(404),
                bottom: s(562),
            };
            draw_rounded_box(hdc, &t_rc, s(6), CLR_TERM_BG, CLR_DOCK_BORDER, 1);
            let txt = format!("⏱ {:02}:{:02}", secs / 60, secs % 60);
            draw_text_in(hdc, &t_rc, &txt, font_badge, CLR_DOCK_METRICS, DT_CENTER);
        }
    }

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
    let rad = scale_px(dpi, 6);
    let (bg, brd, fg) = if active {
        (accent, accent, CLR_WHITE)
    } else if pressed {
        (rgb(203, 213, 225), CLR_BORDER, CLR_TEXT)
    } else {
        (CLR_CARD_BG, CLR_BORDER, CLR_TEXT_MUTED)
    };
    draw_rounded_box(hdc, rc, rad, bg, brd, 1);
    draw_text_in(
        hdc,
        rc,
        text,
        if active { font_active } else { font_inactive },
        fg,
        DT_CENTER,
    );
}

pub fn draw_smart_summary_strip(
    hdc: HDC,
    dpi: u32,
    report: Option<&crate::core::smart::DiskSmartReport>,
    is_pl: bool,
    font_badge: HFONT,
    font_title: HFONT,
    font_sub: HFONT,
    font_bold: HFONT,
) {
    use crate::core::smart::{format_decimal_tb, SmartHealth};
    let s = |v: i32| scale_px(dpi, v);

    let (h_bg, h_brd, h_txt, h_val) = match report.map(|r| r.health) {
        Some(SmartHealth::Good(_)) => (rgb(236, 253, 245), CLR_SUCCESS, rgb(6, 95, 70), report.unwrap().health.label(is_pl)),
        Some(SmartHealth::Caution) => (rgb(255, 251, 235), CLR_WARNING, rgb(146, 64, 14), report.unwrap().health.label(is_pl)),
        Some(SmartHealth::Bad) => (rgb(254, 242, 242), CLR_ERROR, rgb(153, 27, 27), report.unwrap().health.label(is_pl)),
        _ => (rgb(241, 245, 249), CLR_BORDER, CLR_TEXT_MUTED, if is_pl { "BRAK SMART".to_string() } else { "NO SMART".to_string() }),
    };

    // Health tile
    let h_rc = RECT { left: s(28), top: s(257), right: s(180), bottom: s(323) };
    draw_rounded_box(hdc, &h_rc, s(6), h_bg, h_brd, 1);
    let hl_rc = RECT { left: s(34), top: s(262), right: s(174), bottom: s(280) };
    draw_text_in(hdc, &hl_rc, if is_pl { "STAN ZDROWIA" } else { "HEALTH STATUS" }, font_badge, h_txt, DT_CENTER);
    let hv_rc = RECT { left: s(32), top: s(280), right: s(176), bottom: s(308) };
    draw_text_in(hdc, &hv_rc, &h_val, font_title, h_txt, DT_CENTER);
    if let Some(r) = report {
        let sub = r.smart_source.as_str();
        let hs_rc = RECT { left: s(32), top: s(304), right: s(176), bottom: s(320) };
        draw_text_in(hdc, &hs_rc, sub, font_sub, h_txt, DT_CENTER);
    }

    // Temperature tile
    let temp = report.and_then(|r| r.temp_c);
    let (t_bg, t_brd, t_txt) = match temp {
        Some(t) if t >= 70 => (rgb(254, 242, 242), CLR_ERROR, rgb(153, 27, 27)),
        Some(t) if t >= 55 => (rgb(255, 251, 235), CLR_WARNING, rgb(146, 64, 14)),
        Some(_) => (rgb(240, 249, 255), rgb(2, 132, 199), rgb(7, 89, 133)),
        None => (rgb(241, 245, 249), CLR_BORDER, CLR_TEXT_MUTED),
    };
    let t_rc = RECT { left: s(188), top: s(257), right: s(310), bottom: s(323) };
    draw_rounded_box(hdc, &t_rc, s(6), t_bg, t_brd, 1);
    let tl_rc = RECT { left: s(192), top: s(262), right: s(306), bottom: s(280) };
    draw_text_in(hdc, &tl_rc, if is_pl { "TEMPERATURA" } else { "TEMPERATURE" }, font_badge, t_txt, DT_CENTER);
    let tv_rc = RECT { left: s(192), top: s(280), right: s(306), bottom: s(308) };
    let t_str = temp.map(|t| format!("{} °C", t)).unwrap_or_else(|| "—".to_string());
    draw_text_in(hdc, &tv_rc, &t_str, font_title, t_txt, DT_CENTER);
    let t_sub = match report.and_then(|r| r.temp_warn_c) {
        Some(w) => format!("{}: {} °C", if is_pl { "Próg" } else { "Warn" }, w),
        None => "—".to_string(),
    };
    let ts_rc = RECT { left: s(192), top: s(304), right: s(306), bottom: s(320) };
    draw_text_in(hdc, &ts_rc, &t_sub, font_sub, t_txt, DT_CENTER);

    // Specs & counters box
    let box_rc = RECT { left: s(318), top: s(257), right: s(992), bottom: s(323) };
    draw_rounded_box(hdc, &box_rc, s(6), CLR_CARD_HDR, CLR_BORDER, 1);

    let (c1, c2, c3, c4, c5, c6) = if let Some(r) = report {
        let fw_std = format!(
            "{}  ·  {}",
            if r.firmware.is_empty() { "—" } else { &r.firmware },
            if r.interface_standard.is_empty() { &r.bus_type } else { &r.interface_standard }
        );
        let feat = if r.features.is_empty() {
            "—".to_string()
        } else {
            r.features
                .iter()
                .map(|f| if f == "NCQ/Queueing" { "NCQ" } else { f.as_str() })
                .take(3)
                .collect::<Vec<_>>()
                .join(", ")
        };
        let sec_feat = format!("{}/{}B · {}", r.logical_sector, r.physical_sector, feat);
        let reads = r.total_read_bytes.map(format_decimal_tb).unwrap_or_else(|| "—".into());
        let writes = r.total_write_bytes.map(format_decimal_tb).unwrap_or_else(|| "—".into());
        let poh = r.power_on_hours.map(|h| format!("{} h", h)).unwrap_or_else(|| "—".into());
        let pc_err = format!(
            "{}  /  {}",
            r.power_cycles.map(|v| v.to_string()).unwrap_or_else(|| "—".into()),
            r.media_errors.map(|v| v.to_string()).unwrap_or_else(|| "—".into())
        );
        (fw_std, sec_feat, reads, poh, pc_err, writes)
    } else {
        ("—".into(), "—".into(), "—".into(), "—".into(), "—".into(), "—".into())
    };

    let cell = |x: i32, y: i32, w: i32, lbl: &str, val: &str| {
        let lr = RECT { left: s(x), top: s(y), right: s(x + w), bottom: s(y + 13) };
        let vr = RECT { left: s(x), top: s(y + 12), right: s(x + w), bottom: s(y + 28) };
        draw_text_in(hdc, &lr, lbl, font_sub, CLR_TEXT_MUTED, DT_LEFT);
        draw_text_in(hdc, &vr, val, font_bold, CLR_TEXT, DT_LEFT | 0x8000 /* DT_END_ELLIPSIS */);
    };

    // Row 1
    cell(330, 261, 192, if is_pl { "Firmware · Standard" } else { "Firmware · Standard" }, &c1);
    cell(530, 261, 276, if is_pl { "Sektory · Funkcje" } else { "Sectors · Features" }, &c2);
    cell(816, 261, 166, if is_pl { "Suma odczytów" } else { "Host Reads" }, &c3);
    // Row 2
    cell(330, 291, 192, if is_pl { "Czas pracy (POH)" } else { "Power-On Hours" }, &c4);
    cell(530, 291, 276, if is_pl { "Włączenia / Błędy nośnika" } else { "Power Cycles / Media Err" }, &c5);
    cell(816, 291, 166, if is_pl { "Suma zapisów (TBW)" } else { "Host Writes (TBW)" }, &c6);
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
        top: s(284),
        right: s(992),
        bottom: s(452),
    };
    let bg_dark = rgb(15, 23, 42); // #0F172A
    let brd_dark = rgb(51, 65, 85); // #334155
    draw_rounded_box(hdc, &panel_rc, s(8), bg_dark, brd_dark, 1);

    let plot_left = 150i32;
    let plot_right = 978i32;
    let plot_w = (plot_right - plot_left) as f64;
    let plot_top = 311i32;
    let plot_bottom = 435i32;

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

    fill_rect_color(hdc, &RECT { left: s(38), top: s(292), right: s(47), bottom: s(301) }, clr_read);
    draw_text_in(hdc, &RECT { left: s(51), top: s(288), right: s(102), bottom: s(306) }, if is_pl { "ODCZYT" } else { "READ" }, font_badge, clr_read_hi, DT_LEFT);
    fill_rect_color(hdc, &RECT { left: s(96), top: s(292), right: s(105), bottom: s(301) }, clr_write);
    draw_text_in(hdc, &RECT { left: s(109), top: s(288), right: s(148), bottom: s(306) }, if is_pl { "ZAPIS" } else { "WRITE" }, font_badge, clr_write_hi, DT_LEFT);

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
        let prc = RECT { left: s(pl), top: s(288), right: s(pr), bottom: s(305) };
        draw_rounded_box(hdc, &prc, s(4), m.pill_bg, m.line_clr, 1);
        draw_text_in(hdc, &prc, m.label, font_badge, m.line_clr, DT_CENTER);

        // Connector from badge down to exact vertical dashed marker line
        let cx = ((pl + pr) / 2).clamp(pl + 4, pr - 4);
        if xs[i] < pl || xs[i] > pr {
            let lx = cx.min(xs[i]);
            let rx = cx.max(xs[i]);
            fill_rect_color(hdc, &RECT { left: s(cx), top: s(305), right: s(cx) + s(1).max(1), bottom: s(308) }, m.line_clr);
            fill_rect_color(hdc, &RECT { left: s(lx), top: s(308), right: s(rx) + s(1).max(1), bottom: s(308) + s(1).max(1) }, m.line_clr);
        } else {
            fill_rect_color(hdc, &RECT { left: s(xs[i]), top: s(305), right: s(xs[i]) + s(1).max(1), bottom: s(310) }, m.line_clr);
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
        let start_y = if count <= 2 { 318i32 } else { 313i32 };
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
            let banner = RECT { left: s(340), top: s(357), right: s(788), bottom: s(389) };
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
            let ry = 313 + (i as i32) * 31;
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
            &RECT { left: s(350), top: s(357), right: s(778), bottom: s(389) },
            s(6),
            rgb(15, 23, 42),
            rgb(51, 65, 85),
            1,
        );
        draw_text_in(
            hdc,
            &RECT { left: s(356), top: s(358), right: s(772), bottom: s(388) },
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
        &RECT { left: s(38), top: s(436), right: s(310), bottom: s(450) },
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
            &RECT { left: s(320), top: s(436), right: s(plot_right), bottom: s(450) },
            &summary,
            font_badge,
            rgb(226, 232, 240),
            DT_RIGHT,
        );
    }
}
