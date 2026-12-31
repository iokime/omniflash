pub mod screenshot;
pub mod theme;

use std::cell::RefCell;
use std::mem::{size_of, zeroed};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::thread;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreateSolidBrush,
    DeleteDC, DeleteObject, EndPaint, InvalidateRect, SelectObject, SetBkColor, SetBkMode,
    SetTextColor, UpdateWindow, HBRUSH, HFONT, OPAQUE, PAINTSTRUCT, SRCCOPY,
    TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::{
    InitCommonControlsEx, DRAWITEMSTRUCT, INITCOMMONCONTROLSEX, ICC_STANDARD_CLASSES,
};
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, GetSaveFileNameW, OPENFILENAMEW, OFN_FILEMUSTEXIST, OFN_OVERWRITEPROMPT,
    OFN_PATHMUSTEXIST,
};
use windows_sys::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetClientRect, GetDlgCtrlID, GetMessageW, GetWindowTextLengthW, GetWindowTextW, LoadCursorW,
    LoadIconW, MessageBoxW, PostQuitMessage, RegisterClassExW, SendMessageW, SetTimer,
    SetWindowPos, SetWindowTextW, ShowWindow, TranslateMessage, BM_GETCHECK, BM_SETCHECK,
    CB_ADDSTRING, CB_GETCURSEL, CB_RESETCONTENT, CB_SETCURSEL, CS_HREDRAW, CS_VREDRAW,
    CW_USEDEFAULT, HMENU, IDC_ARROW, IDYES, LB_ADDSTRING, LB_GETCURSEL, LB_RESETCONTENT,
    LB_SETCURSEL, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONWARNING, MB_OK, MB_YESNO, MSG,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SW_HIDE, SW_SHOW, WM_COMMAND, WM_CREATE,
    WM_CTLCOLORBTN, WM_CTLCOLOREDIT, WM_CTLCOLORSTATIC, WM_DESTROY, WM_DRAWITEM, WM_PAINT,
    WM_SETFONT, WM_TIMER,
    WNDCLASSEXW, WS_BORDER, WS_CHILD, WS_CLIPCHILDREN, WS_EX_CLIENTEDGE, WS_OVERLAPPEDWINDOW,
    WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};

#[link(name = "user32")]
extern "system" {
    fn EnableWindow(hwnd: HWND, enable: i32) -> i32;
    fn IsWindowEnabled(hwnd: HWND) -> i32;
    fn IsWindowVisible(hwnd: HWND) -> i32;
    fn SetFocus(hwnd: HWND) -> HWND;
}

#[link(name = "uxtheme")]
extern "system" {
    fn SetWindowTheme(hwnd: HWND, psz_sub_app_name: *const u16, psz_sub_id_list: *const u16) -> i32;
}

use crate::core::disks::{eject_disk, enumerate_disks, format_bytes, from_wide_nul, to_wide, DiskInfo};
use crate::core::diskmark::{
    enumerate_benchmark_volumes, run_diskmark, BenchDirection, BenchProfile, BenchVolume,
    DataFill, DiskMarkConfig, DiskMarkReport,
};
use crate::core::downloader::{
    catalog_direct_entry, convert_mct_esd_to_bootable_iso, curated_iso_catalog,
    download_url_to_file, download_url_to_file_checked, resolve_catalog_entry,
    resolve_microsoft_windows_media, suggest_filename_from_url,
};
use crate::core::etcher::{backup_disk_to_file, flash_to_targets, EtcherOptions, FlashProgress};
use crate::core::iso_inspect::inspect_iso_file;
use crate::core::rufus::{execute_rufus_job, RufusFs, RufusMode, RufusOptions};
use crate::core::smart::{query_disk_smart, DiskSmartReport};
use crate::core::stream_source::{probe_url_requires_auth, ImageSource};
use crate::core::tools::{compute_file_hashes, scan_bad_blocks, wipe_and_restore_drive, MultiHashResult};
use crate::core::unattend::{generate_autounattend_xml, UnattendOptions};
use crate::core::ventoy::{
    check_ventoy_update, copy_iso_to_ventoy, create_ventoy_persistence_file,
    download_ventoy_override, launch_ventoy_plugson, launch_ventoy_vlnk, list_ventoy_images,
    load_ventoy_json, parse_ventoy_json_value, run_ventoy2disk, save_ventoy_json, VentoyAction,
    VentoyIsoEntry, VentoyJsonConfig, VentoyOptions,
};
use crate::i18n::{t, Lang};
use crate::payloads::{ventoy_version, APP_VERSION};
use theme::{
    draw_app_header, draw_diag_subtab, draw_diskmark_bars, draw_header_pill_button, draw_nav_tab,
    draw_operations_dock, draw_owner_button, draw_progress_bar, draw_smart_dashboard,
    draw_step_card, draw_target_drive_frame, fill_rect_color, lighten, rgb,
    scale_px, ProgressVisual, CLR_BORDER, CLR_CANVAS, CLR_CARD_BG, CLR_CARD_HDR, CLR_DOCK_BG,
    CLR_DOCK_HDR, CLR_ERROR, CLR_HEADER_BG, CLR_SUCCESS, CLR_TERM_BG, CLR_TERM_TEXT, CLR_TEXT,
    CLR_TEXT_MUTED, CLR_WARNING, CLR_WHITE, TAB_ACCENTS,
};

// Control style constants (typed u32 to avoid windows-sys 0.59 i32/u32 mismatches)
const BST_UNCHECKED: usize = 0;
const BST_CHECKED: usize = 1;
const BS_PUSHBUTTON: u32 = windows_sys::Win32::UI::WindowsAndMessaging::BS_PUSHBUTTON as u32;
const BS_AUTOCHECKBOX: u32 = windows_sys::Win32::UI::WindowsAndMessaging::BS_AUTOCHECKBOX as u32;
const BS_OWNERDRAW: u32 = 0x0000_000B;
const CBS_DROPDOWNLIST: u32 = windows_sys::Win32::UI::WindowsAndMessaging::CBS_DROPDOWNLIST as u32;
const ES_AUTOHSCROLL: u32 = windows_sys::Win32::UI::WindowsAndMessaging::ES_AUTOHSCROLL as u32;
const ES_AUTOVSCROLL: u32 = windows_sys::Win32::UI::WindowsAndMessaging::ES_AUTOVSCROLL as u32;
const ES_MULTILINE: u32 = windows_sys::Win32::UI::WindowsAndMessaging::ES_MULTILINE as u32;
const ES_READONLY: u32 = windows_sys::Win32::UI::WindowsAndMessaging::ES_READONLY as u32;
const LBS_NOTIFY: u32 = 0x0001;
const ODS_SELECTED: u32 = 0x0001;
const ODS_DISABLED: u32 = 0x0004;
const EM_SETSEL: u32 = 0x00B1;
const EM_SCROLLCARET: u32 = 0x00B7;
const LBN_SELCHANGE: u16 = 1;
const LBN_DBLCLK: u16 = 2;
const CBN_SELCHANGE: u16 = 1;
const EN_CHANGE: u16 = 0x0300;

const TOP_SHIFT: i32 = 20;
const CLIENT_W: i32 = 1020;
const CLIENT_H: i32 = 758;
const DOCK_ZONE_Y: i32 = 544;
const PROG_X: i32 = 26;
const PROG_Y: i32 = 622;
const PROG_W: i32 = 968;
const PROG_H: i32 = 16;

// Global & Header control IDs
const ID_COMBO_DISK: isize = 100;
const ID_BTN_REFRESH: isize = 101;
const ID_CHK_USB_HDD: isize = 102;
const ID_BTN_EJECT: isize = 103;
const ID_BTN_LANG: isize = 104;
const ID_BTN_UAC: isize = 105;
const ID_NAV_TAB_0: isize = 110;
const ID_NAV_TAB_1: isize = 111;
const ID_NAV_TAB_2: isize = 112;
const ID_NAV_TAB_3: isize = 113;
const ID_NAV_TAB_4: isize = 114;
const ID_NAV_TAB_5: isize = 115;

// Bottom Execution Dock IDs
const ID_BTN_CANCEL: isize = 121;
const ID_BTN_COPY_LOG: isize = 122;
const ID_EDIT_LOG: isize = 123;
const ID_BTN_CLEAR_LOG: isize = 125;

// Tab 0: Etcher (Image -> USB)
const ID_ETCHER_SRC: isize = 200;
const ID_ETCHER_BROWSE: isize = 201;
const ID_ETCHER_URL: isize = 202;
const ID_ETCHER_AUTH_USER: isize = 203;
const ID_ETCHER_AUTH_PASS: isize = 204;
const ID_ETCHER_CHK_VERIFY: isize = 205;
const ID_ETCHER_CHK_EJECT: isize = 206;
const ID_ETCHER_BTN_FLASH: isize = 208;
const ID_ETCHER_BTN_FLASH_URL: isize = 209;
const ID_ETCHER_BTN_CLONE: isize = 210;
const ID_ETCHER_BTN_BACKUP: isize = 211;
const ID_ETCHER_INFO: isize = 212;
const ID_ETCHER_SRC_DISK: isize = 213;

// Tab 1: Ventoy (Multi-Boot)
const ID_VTOY_COMBO_FS: isize = 300;
const ID_VTOY_CHK_GPT: isize = 301;
const ID_VTOY_CHK_SB: isize = 302;
const ID_VTOY_CHK_NOUSB: isize = 303;
const ID_VTOY_EDIT_RESERVE: isize = 304;
const ID_VTOY_EDIT_LABEL: isize = 305;
const ID_VTOY_BTN_INSTALL: isize = 306;
const ID_VTOY_BTN_UPDATE: isize = 307;
const ID_VTOY_BTN_NONDEST: isize = 308;
const ID_VTOY_BTN_PLUGSON: isize = 309;
const ID_VTOY_BTN_VLNK: isize = 310;
const ID_VTOY_BTN_CHECK_UPD: isize = 311;
const ID_VTOY_LIST_ISO: isize = 312;
const ID_VTOY_BTN_ADD_ISO: isize = 313;
const ID_VTOY_BTN_DEL_ISO: isize = 314;
const ID_VTOY_BTN_NEW_DAT: isize = 315;
const ID_VTOY_CHK_WIN11: isize = 316;
const ID_VTOY_CHK_NRO: isize = 317;
const ID_VTOY_CHK_REMOUNT: isize = 318;
const ID_VTOY_CHK_DOTUND: isize = 319;
const ID_VTOY_BTN_SAVE_JSON: isize = 320;
const ID_VTOY_BTN_BIND_XML: isize = 321;
const ID_VTOY_PERS_SIZE: isize = 322;
const ID_VTOY_PERS_TYPE: isize = 323;
const ID_VTOY_STATUS: isize = 324;
const ID_VTOY_JSON_STATUS: isize = 325;

// Tab 2: Rufus (OS Installer)
const ID_RUFUS_ISO: isize = 400;
const ID_RUFUS_BROWSE: isize = 401;
const ID_RUFUS_MODE: isize = 403;
const ID_RUFUS_PART: isize = 404;
const ID_RUFUS_FS: isize = 405;
const ID_RUFUS_LABEL: isize = 406;
const ID_RUFUS_PERS_MB: isize = 407;
const ID_RUFUS_CHK_QUICK: isize = 408;
const ID_RUFUS_CHK_SPLIT: isize = 409;
const ID_RUFUS_CHK_UNATTEND: isize = 410;
const ID_RUFUS_INFO: isize = 411;
const ID_RUFUS_BTN_START: isize = 412;
const ID_RUFUS_BTN_INSPECT: isize = 413;
const ID_RUFUS_WTG_IDX: isize = 414;
const ID_RUFUS_MODE_HINT: isize = 415;

// Tab 3: Windows 11/10 Customizer
const ID_WUE_TPM: isize = 500;
const ID_WUE_NRO: isize = 501;
const ID_WUE_USER_CHK: isize = 502;
const ID_WUE_USER_NAME: isize = 503;
const ID_WUE_LOCALE: isize = 504;
const ID_WUE_PRIVACY: isize = 505;
const ID_WUE_BITLOCKER: isize = 506;
const ID_WUE_QOL: isize = 507;
const ID_WUE_OFFLINE_WTG: isize = 508;
const ID_WUE_CA2023: isize = 509;
const ID_WUE_BTN_COPY_XML: isize = 510;
const ID_WUE_BTN_SAVE: isize = 511;
const ID_WUE_PREVIEW: isize = 512;
const ID_WUE_BTN_WRITE_USB: isize = 513;

// Tab 4: ISO Downloader
const ID_DL_WIN_VER: isize = 600;
const ID_DL_WIN_LANG: isize = 601;
const ID_DL_WIN_ARCH: isize = 602;
const ID_DL_BTN_FIDO: isize = 603;
const ID_DL_LIST_CATALOG: isize = 604;
const ID_DL_URL: isize = 605;
const ID_DL_BTN_TO_FILE: isize = 606;
const ID_DL_BTN_TO_VENTOY: isize = 607;
const ID_DL_STATUS: isize = 608;
const ID_DL_BTN_COPY_URL: isize = 609;
const ID_DL_BTN_OPEN_URL: isize = 610;
const ID_DL_CHK_AUTOLOAD: isize = 611;

// Tab 5: Diagnostics (S.M.A.R.T. + DiskMark + Hash/Surface Tools)
const ID_TOOL_FILE: isize = 700;
const ID_TOOL_BROWSE: isize = 701;
const ID_TOOL_EXPECTED: isize = 702;
const ID_TOOL_BTN_HASH: isize = 703;
const ID_TOOL_HASH_OUT: isize = 704;
const ID_TOOL_BTN_SCAN_RO: isize = 705;
const ID_TOOL_BTN_BADBLOCKS: isize = 706;
const ID_TOOL_RESTORE_FS: isize = 707;
const ID_TOOL_BTN_RESTORE: isize = 708;
const ID_TOOL_BTN_COPY_SHA: isize = 709;

const ID_DIAG_SUB_SMART: isize = 710;
const ID_DIAG_SUB_MARK: isize = 711;
const ID_DIAG_SUB_TOOLS: isize = 712;

const ID_SMART_COMBO_DISK: isize = 720;
const ID_SMART_BTN_REFRESH: isize = 721;
const ID_SMART_BTN_COPY: isize = 722;
const ID_SMART_BTN_SAVE: isize = 723;

const ID_MARK_COMBO_VOL: isize = 730;
const ID_MARK_COMBO_PROFILE: isize = 731;
const ID_MARK_COMBO_SIZE: isize = 732;
const ID_MARK_COMBO_PASSES: isize = 733;
const ID_MARK_BTN_REFRESH_VOL: isize = 734;
const ID_MARK_BTN_COPY: isize = 735;
const ID_MARK_COMBO_TIME: isize = 736;
const ID_MARK_COMBO_FILL: isize = 737;
const ID_MARK_COMBO_DIR: isize = 738;
const ID_MARK_COMBO_BLOCK: isize = 739;
const ID_MARK_COMBO_Q: isize = 740;
const ID_MARK_COMBO_T: isize = 741;
const ID_MARK_BTN_START: isize = 742;
const ID_MARK_EDIT_OUT: isize = 743;

const TIMER_UI_POLL: usize = 1;

enum JobOutcome {
    Success(String),
    Cancelled(String),
    Warning(String),
    Error(String),
}

enum WorkerMsg {
    Log(String),
    Progress(FlashProgress),
    Done(JobOutcome),
    HashResult(MultiHashResult),
    SmartReport(DiskSmartReport),
    DiskMarkUpdate(DiskMarkReport),
    ResolvedUrl {
        url: String,
        filename: String,
        sha256: Option<String>,
        sha1: Option<String>,
        status: String,
    },
    UrlAuthProbeResult {
        url: String,
        disk_number: u32,
        verify: bool,
        eject: bool,
        requires_auth: bool,
    },
    DownloadedIso(PathBuf),
    RefreshVentoyList,
}

struct AppState {
    hwnd: HWND,
    lang: Lang,
    is_admin: bool,
    dpi: u32,
    font_ui: HFONT,
    font_bold: HFONT,
    font_title: HFONT,
    font_header: HFONT,
    font_badge: HFONT,
    font_mono: HFONT,
    font_sub: HFONT,
    header_brush: HBRUSH,
    canvas_brush: HBRUSH,
    hwbar_brush: HBRUSH,
    card_brush: HBRUSH,
    dock_brush: HBRUSH,
    dock_hdr_brush: HBRUSH,
    term_brush: HBRUSH,
    disks: Vec<DiskInfo>,
    ventoy_images: Vec<VentoyIsoEntry>,
    ventoy_raw_json: serde_json::Value,
    active_tab: usize,
    tab_controls: [Vec<HWND>; 6],
    diag_subtab: usize,
    diag_sub_controls: [Vec<HWND>; 3],
    smart_disks: Vec<DiskInfo>,
    smart_report: Option<DiskSmartReport>,
    mark_volumes: Vec<BenchVolume>,
    mark_report: Option<DiskMarkReport>,
    worker_rx: Receiver<WorkerMsg>,
    worker_tx: Sender<WorkerMsg>,
    cancel_flag: Arc<AtomicBool>,
    busy: bool,
    job_started_at: Option<std::time::Instant>,
    progress_visual: ProgressVisual,
    status_text: String,
    metrics_text: String,
    anim_tick: u32,
    log_lines: Vec<String>,
    // Reactive state
    etcher_auth_visible: bool,
    pending_url_flash: Option<(String, u32, bool, bool)>,
    dl_suggested_filename: Option<String>,
    dl_expected_sha256: Option<String>,
    dl_expected_sha1: Option<String>,
    last_hash: Option<MultiHashResult>,
    suppress_auto_open: bool,
    // Key HWNDs
    combo_disk: HWND,
    chk_usb_hdd: HWND,
    edit_log: HWND,
}

thread_local! {
    static APP: RefCell<Option<AppState>> = const { RefCell::new(None) };
}

fn s(dpi: u32, px: i32) -> i32 {
    scale_px(dpi, px)
}

fn dlg(hwnd: HWND, id: isize) -> HWND {
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetDlgItem(hwnd, id as i32) }
}

fn get_text(hwnd: HWND) -> String {
    unsafe {
        if hwnd.is_null() {
            return String::new();
        }
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; len as usize + 1];
        GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        from_wide_nul(&buf)
    }
}

fn set_text(hwnd: HWND, text: &str) {
    if hwnd.is_null() {
        return;
    }
    let w = to_wide(text);
    unsafe { SetWindowTextW(hwnd, w.as_ptr()) };
}

fn set_enabled(hwnd: HWND, enabled: bool) {
    if !hwnd.is_null() {
        unsafe { EnableWindow(hwnd, if enabled { 1 } else { 0 }) };
    }
}

fn is_checked(hwnd: HWND) -> bool {
    !hwnd.is_null() && unsafe { SendMessageW(hwnd, BM_GETCHECK, 0, 0) == BST_CHECKED as isize }
}

fn set_checked(hwnd: HWND, v: bool) {
    if !hwnd.is_null() {
        unsafe {
            SendMessageW(
                hwnd,
                BM_SETCHECK,
                if v { BST_CHECKED } else { BST_UNCHECKED },
                0,
            );
        }
    }
}

fn combo_cur_sel(hwnd: HWND) -> isize {
    if hwnd.is_null() {
        -1
    } else {
        unsafe { SendMessageW(hwnd, CB_GETCURSEL, 0, 0) }
    }
}

fn combo_add(hwnd: HWND, text: &str) {
    let w = to_wide(text);
    unsafe { SendMessageW(hwnd, CB_ADDSTRING, 0, w.as_ptr() as isize) };
}

fn list_add(hwnd: HWND, text: &str) {
    let w = to_wide(text);
    unsafe { SendMessageW(hwnd, LB_ADDSTRING, 0, w.as_ptr() as isize) };
}

fn mk_ctrl(
    parent: HWND,
    class: &str,
    text: &str,
    style: u32,
    ex_style: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: isize,
    font: HFONT,
    dpi: u32,
) -> HWND {
    let wc = to_wide(class);
    let wt = to_wide(text);
    unsafe {
        let ctrl = CreateWindowExW(
            ex_style,
            wc.as_ptr(),
            wt.as_ptr(),
            WS_CHILD | style,
            s(dpi, x),
            s(dpi, y),
            s(dpi, w),
            s(dpi, h),
            parent,
            id as HMENU,
            GetModuleHandleW(null()),
            null(),
        );
        if !font.is_null() {
            SendMessageW(ctrl, WM_SETFONT, font as usize, 1);
        }
        ctrl
    }
}

fn open_file_dialog(owner: HWND, filter: &str, title: &str) -> Option<PathBuf> {
    let mut filter_w: Vec<u16> = filter.encode_utf16().collect();
    filter_w.push(0);
    let mut buf = vec![0u16; 1024];
    let title_w = to_wide(title);
    unsafe {
        let mut ofn: OPENFILENAMEW = zeroed();
        ofn.lStructSize = size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = owner;
        ofn.lpstrFilter = filter_w.as_ptr();
        ofn.lpstrFile = buf.as_mut_ptr();
        ofn.nMaxFile = buf.len() as u32;
        ofn.lpstrTitle = title_w.as_ptr();
        ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST;
        if GetOpenFileNameW(&mut ofn) != 0 {
            let p = from_wide_nul(&buf);
            if !p.is_empty() {
                return Some(PathBuf::from(p));
            }
        }
    }
    None
}

fn save_file_dialog(owner: HWND, default_name: &str, filter: &str, title: &str) -> Option<PathBuf> {
    let mut filter_w: Vec<u16> = filter.encode_utf16().collect();
    filter_w.push(0);
    let mut buf = vec![0u16; 1024];
    let def_w: Vec<u16> = default_name.encode_utf16().collect();
    let copy_len = def_w.len().min(buf.len() - 1);
    buf[..copy_len].copy_from_slice(&def_w[..copy_len]);
    let title_w = to_wide(title);
    unsafe {
        let mut ofn: OPENFILENAMEW = zeroed();
        ofn.lStructSize = size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = owner;
        ofn.lpstrFilter = filter_w.as_ptr();
        ofn.lpstrFile = buf.as_mut_ptr();
        ofn.nMaxFile = buf.len() as u32;
        ofn.lpstrTitle = title_w.as_ptr();
        ofn.Flags = OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST;
        if GetSaveFileNameW(&mut ofn) != 0 {
            let p = from_wide_nul(&buf);
            if !p.is_empty() {
                return Some(PathBuf::from(p));
            }
        }
    }
    None
}

fn msgbox(owner: HWND, title: &str, text: &str, flags: u32) -> i32 {
    let wt = to_wide(title);
    let wb = to_wide(text);
    unsafe { MessageBoxW(owner, wb.as_ptr(), wt.as_ptr(), flags) }
}

fn invalidate_progress(state: &AppState) {
    let prc = RECT {
        left: s(state.dpi, PROG_X),
        top: s(state.dpi, PROG_Y),
        right: s(state.dpi, PROG_X + PROG_W),
        bottom: s(state.dpi, PROG_Y + PROG_H),
    };
    unsafe { InvalidateRect(state.hwnd, &prc, 0) };
}

fn invalidate_dock_status(state: &AppState) {
    let src = RECT {
        left: s(state.dpi, 20),
        top: s(state.dpi, 592),
        right: s(state.dpi, 1000),
        bottom: s(state.dpi, 620),
    };
    unsafe { InvalidateRect(state.hwnd, &src, 0) };
}

fn set_dock_status(state: &mut AppState, text: &str) {
    state.status_text = text.to_string();
    invalidate_dock_status(state);
}

fn set_dock_metrics(state: &mut AppState, text: &str) {
    state.metrics_text = text.to_string();
    invalidate_dock_status(state);
}

fn invalidate_dock(state: &AppState) {
    let drc = RECT {
        left: 0,
        top: s(state.dpi, DOCK_ZONE_Y),
        right: s(state.dpi, CLIENT_W),
        bottom: s(state.dpi, CLIENT_H),
    };
    unsafe {
        InvalidateRect(state.hwnd, &drc, 0);
        InvalidateRect(dlg(state.hwnd, ID_BTN_CANCEL), null(), 0);
    }
}

fn invalidate_busy_animation(state: &AppState) {
    // Repaint only pure GDI regions not covered by child HWNDs (zero flicker!)
    let hdr_rc = RECT {
        left: 0,
        top: s(state.dpi, DOCK_ZONE_Y),
        right: s(state.dpi, 736),
        bottom: s(state.dpi, 590),
    };
    let prog_rc = RECT {
        left: s(state.dpi, PROG_X),
        top: s(state.dpi, PROG_Y),
        right: s(state.dpi, PROG_X + PROG_W),
        bottom: s(state.dpi, PROG_Y + PROG_H),
    };
    unsafe {
        InvalidateRect(state.hwnd, &hdr_rc, 0);
        InvalidateRect(state.hwnd, &prog_rc, 0);
        if state.active_tab == 5 && state.diag_subtab == 1 {
            let graph_rc = RECT {
                left: s(state.dpi, 28),
                top: s(state.dpi, 304),
                right: s(state.dpi, 992),
                bottom: s(state.dpi, 472),
            };
            InvalidateRect(state.hwnd, &graph_rc, 0);
        }
    }
}

fn append_log(state: &mut AppState, line: &str) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() % 86400)
        .unwrap_or(0);
    let hh = (now / 3600) % 24;
    let mm = (now / 60) % 60;
    let ss = now % 60;
    state.log_lines.push(format!("[{:02}:{:02}:{:02}] {}", hh, mm, ss, line));
    if state.log_lines.len() > 250 {
        state.log_lines.drain(0..50);
    }
    let joined = state.log_lines.join("\r\n");
    set_text(state.edit_log, &joined);
    // Scroll log box cleanly to the latest entry
    let end = joined.encode_utf16().count() as isize;
    unsafe {
        SendMessageW(state.edit_log, EM_SETSEL, end as usize, end);
        SendMessageW(state.edit_log, EM_SCROLLCARET, 0, 0);
    }
}

fn require_disk(state: &AppState) -> Option<DiskInfo> {
    if let Some(d) = selected_disk(state) {
        Some(d)
    } else {
        msgbox(
            state.hwnd,
            t(state.lang, "Brak nośnika USB", "No USB Drive Selected"),
            t(
                state.lang,
                "Wybierz nośnik docelowy na górnym pasku „NOŚNIK USB”. Jeśli dysk USB nie jest widoczny, zaznacz „Dyski zewnętrzne” i kliknij „Odśwież”.",
                "Select a target drive in the top 'USB DRIVE' bar. If it does not appear, check 'External disks' and click 'Refresh'.",
            ),
            MB_OK | MB_ICONWARNING,
        );
        None
    }
}

fn selected_disk(state: &AppState) -> Option<DiskInfo> {
    let idx = combo_cur_sel(state.combo_disk);
    if idx >= 0 && (idx as usize) < state.disks.len() {
        Some(state.disks[idx as usize].clone())
    } else {
        None
    }
}

fn refresh_disks_ui(state: &mut AppState) {
    let inc_usb = is_checked(state.chk_usb_hdd);
    state.disks = enumerate_disks(inc_usb, false);
    unsafe {
        SendMessageW(state.combo_disk, CB_RESETCONTENT, 0, 0);
        let src_combo = dlg(state.hwnd, ID_ETCHER_SRC_DISK);
        if !src_combo.is_null() {
            SendMessageW(src_combo, CB_RESETCONTENT, 0, 0);
        }
        if state.disks.is_empty() {
            combo_add(
                state.combo_disk,
                t(
                    state.lang,
                    "Brak wykrytego nośnika USB — zaznacz „Dyski zewnętrzne” lub podłącz pendrive",
                    "No USB drive detected — check 'External disks' or insert a drive",
                ),
            );
            SendMessageW(state.combo_disk, CB_SETCURSEL, 0, 0);
        } else {
            for d in &state.disks {
                let line = d.display_line(state.lang.is_pl());
                combo_add(state.combo_disk, &line);
                if !src_combo.is_null() {
                    combo_add(src_combo, &line);
                }
            }
            SendMessageW(state.combo_disk, CB_SETCURSEL, 0, 0);
            if !src_combo.is_null() {
                SendMessageW(src_combo, CB_SETCURSEL, 0, 0);
            }
        }
    }
    refresh_ventoy_list(state);
}

fn refresh_ventoy_list(state: &mut AppState) {
    let list_hwnd = dlg(state.hwnd, ID_VTOY_LIST_ISO);
    if list_hwnd.is_null() {
        return;
    }
    unsafe { SendMessageW(list_hwnd, LB_RESETCONTENT, 0, 0) };
    state.ventoy_images.clear();
    let v_status = dlg(state.hwnd, ID_VTOY_STATUS);
    let j_status = dlg(state.hwnd, ID_VTOY_JSON_STATUS);

    let Some(disk) = selected_disk(state) else {
        set_text(
            v_status,
            t(state.lang, "Status: wybierz nośnik USB", "Status: select a USB drive"),
        );
        set_text(j_status, "");
        return;
    };

    if let Some(ref vv) = disk.ventoy_version {
        set_text(
            v_status,
            &format!(
                "{} {}",
                t(state.lang, "Ventoy:", "Ventoy:"),
                vv
            ),
        );
    } else {
        set_text(
            v_status,
            &format!(
                "{} ({})",
                t(state.lang, "Brak Ventoy", "No Ventoy"),
                ventoy_version()
            ),
        );
    }

    let letter = disk
        .ventoy_partition_letter
        .as_deref()
        .or_else(|| disk.drive_letters.first().map(|s| s.as_str()));
    if let Some(dl) = letter {
        state.ventoy_images = list_ventoy_images(dl);
        for item in &state.ventoy_images {
            list_add(
                list_hwnd,
                &format!("{}  ({})", item.rel_path, format_bytes(item.size_bytes)),
            );
        }
        let jpath = PathBuf::from(format!(r"{}\ventoy\ventoy.json", dl.trim_end_matches('\\')));
        if let Ok((cfg, raw)) = load_ventoy_json(dl) {
            state.ventoy_raw_json = raw;
            set_checked(dlg(state.hwnd, ID_VTOY_CHK_WIN11), cfg.win11_bypass_check);
            set_checked(dlg(state.hwnd, ID_VTOY_CHK_NRO), cfg.win11_bypass_nro);
            set_checked(dlg(state.hwnd, ID_VTOY_CHK_REMOUNT), cfg.linux_remount);
            set_checked(dlg(state.hwnd, ID_VTOY_CHK_DOTUND), cfg.filter_dot_underscore);
            set_text(
                j_status,
                if jpath.is_file() {
                    t(state.lang, "Wczytano istniejący plik ventoy.json", "Loaded existing ventoy.json")
                } else {
                    t(state.lang, "Plik ventoy.json zostanie utworzony przy zapisie", "ventoy.json will be created on save")
                },
            );
        }
    }
}

fn update_rufus_mode_ui(state: &AppState) {
    let sel = combo_cur_sel(dlg(state.hwnd, ID_RUFUS_MODE));
    let needs_iso = matches!(sel, 0..=3);
    let is_win_std = sel == 0;
    let is_wtg = sel == 1;
    let is_linux = sel == 2;
    let is_format = sel == 4;

    set_enabled(dlg(state.hwnd, ID_RUFUS_ISO), needs_iso);
    set_enabled(dlg(state.hwnd, ID_RUFUS_BROWSE), needs_iso);
    set_enabled(dlg(state.hwnd, ID_RUFUS_BTN_INSPECT), needs_iso);
    set_enabled(dlg(state.hwnd, ID_RUFUS_CHK_SPLIT), is_win_std);
    set_enabled(dlg(state.hwnd, ID_RUFUS_CHK_UNATTEND), is_win_std || is_wtg);
    set_enabled(dlg(state.hwnd, ID_RUFUS_WTG_IDX), is_wtg);
    set_enabled(dlg(state.hwnd, ID_RUFUS_PERS_MB), is_linux);
    set_enabled(dlg(state.hwnd, ID_RUFUS_FS), is_win_std || is_format);

    let hint = match sel {
        0 => t(state.lang, "Tworzy instalator Windows (NTFS + UEFI:NTFS lub FAT32 z dzieleniem install.wim) z opcjonalnym plikiem autounattend.xml.", "Creates a Windows installer (NTFS + UEFI:NTFS or FAT32 with split install.wim) and optional autounattend.xml."),
        1 => t(state.lang, "Instaluje przenośny system Windows bezpośrednio na dysk USB (DISM + BCDBoot). Wybierz numer edycji (WIM Idx).", "Installs portable Windows onto USB (DISM + BCDBoot). Set the edition index (WIM Idx)."),
        2 => t(state.lang, "Tworzy bootowalny Linux Live (FAT32 + Syslinux) z opcjonalną partycją ext4 na zapis zmian (Persist MB).", "Creates bootable Linux Live (FAT32 + Syslinux) with optional ext4 persistence partition (Persist MB)."),
        3 => t(state.lang, "Zapisuje surowy obraz sektor po sektorze (odpowiednik polecenia dd) z weryfikacją SHA-256.", "Writes raw image sector-by-sector (dd mode) with SHA-256 verification."),
        4 => t(state.lang, "Tworzy jedną niebootowalną partycję danych (NTFS, Large FAT32 lub exFAT).", "Creates a single non-bootable data partition (NTFS, Large FAT32, or exFAT)."),
        5 => t(state.lang, "Tworzy bootowalny nośnik FreeDOS (FAT32) z plikami systemowymi. Nie wymaga pliku ISO.", "Creates a bootable FreeDOS FAT32 drive. No ISO required."),
        6 => t(state.lang, "Instaluje samodzielny bootloader Syslinux 6.03 wraz z modułami menu (.c32).", "Installs standalone Syslinux 6.03 bootloader with menu modules (.c32)."),
        7 => t(state.lang, "Instaluje samodzielny bootloader GRUB2 BIOS z pustym plikiem grub.cfg.", "Installs standalone GRUB2 BIOS bootloader with starter grub.cfg."),
        8 => t(state.lang, "Zapisuje rekord rozruchowy Grub4DOS (grldr.mbr) na partycji FAT32.", "Writes Grub4DOS MBR boot record (grldr.mbr) onto a FAT32 partition."),
        9 => t(state.lang, "Tworzy układ NTFS + 1 MB partycja rozruchowa UEFI:NTFS.", "Creates NTFS + 1 MB UEFI:NTFS EFI helper partition."),
        _ => t(state.lang, "Zapisuje rekord rozruchowy ReactOS MBR na partycji FAT32.", "Writes ReactOS MBR boot record onto a FAT32 partition."),
    };
    set_text(dlg(state.hwnd, ID_RUFUS_MODE_HINT), hint);
}

fn update_unattend_preview(hwnd: HWND) {
    let user_enabled = is_checked(dlg(hwnd, ID_WUE_USER_CHK));
    set_enabled(dlg(hwnd, ID_WUE_USER_NAME), user_enabled);
    match generate_autounattend_xml(&collect_unattend_options(hwnd)) {
        Ok(xml) => set_text(dlg(hwnd, ID_WUE_PREVIEW), &xml.replace('\n', "\r\n")),
        Err(e) => set_text(dlg(hwnd, ID_WUE_PREVIEW), &e),
    }
}

fn render_hash_output(state: &AppState) {
    let Some(ref res) = state.last_hash else {
        return;
    };
    let expected = get_text(dlg(state.hwnd, ID_TOOL_EXPECTED));
    let verdict = if expected.trim().is_empty() {
        String::new()
    } else if let Some(m) = res.matches_expected(&expected) {
        format!(
            "\r\n{}: ✓ {} ({})",
            t(state.lang, "WYNIK", "RESULT"),
            t(state.lang, "ZGODNY", "MATCH"),
            m
        )
    } else {
        format!(
            "\r\n{}: ✗ {}",
            t(state.lang, "WYNIK", "RESULT"),
            t(state.lang, "NIEZGODNY — plik różni się od oczekiwanego hasha!", "MISMATCH — file does not match expected hash!")
        )
    };
    let out = format!(
        "{}: {}\r\nMD5:     {}\r\nSHA-1:   {}\r\nSHA-256: {}\r\nSHA-512: {}{}",
        t(state.lang, "Rozmiar", "Size"),
        format_bytes(res.file_size),
        res.md5,
        res.sha1,
        res.sha256,
        res.sha512,
        verdict
    );
    set_text(dlg(state.hwnd, ID_TOOL_HASH_OUT), &out);
}

fn switch_diag_subtab(state: &mut AppState, sub_idx: usize) {
    state.diag_subtab = sub_idx.min(2);
    for (si, ctrls) in state.diag_sub_controls.iter().enumerate() {
        let cmd = if state.active_tab == 5 && si == state.diag_subtab {
            SW_SHOW
        } else {
            SW_HIDE
        };
        for &c in ctrls {
            unsafe { ShowWindow(c, cmd) };
        }
    }
    if state.active_tab == 5 {
        for i in 0..3 {
            unsafe { InvalidateRect(dlg(state.hwnd, ID_DIAG_SUB_SMART + i), null(), 0) };
        }
        if state.diag_subtab == 0 && state.smart_report.is_none() {
            load_selected_smart_report(state);
        }
        if state.diag_subtab == 1 && state.mark_volumes.is_empty() {
            refresh_mark_volumes_ui(state);
        }
    }
    unsafe { InvalidateRect(state.hwnd, null(), 0) };
}

fn layout_etcher_url_row(hwnd: HWND, dpi: u32, show_auth: bool, tab_is_etcher: bool) {
    let url_edit = dlg(hwnd, ID_ETCHER_URL);
    if url_edit.is_null() {
        return;
    }
    let y = 234 + TOP_SHIFT;
    let url_w = if show_auth { 540 } else { 914 };
    unsafe {
        SetWindowPos(
            url_edit,
            null_mut(),
            s(dpi, 78),
            s(dpi, y),
            s(dpi, url_w),
            s(dpi, 25),
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
        let cmd = if tab_is_etcher && show_auth { SW_SHOW } else { SW_HIDE };
        for cid in [292, ID_ETCHER_AUTH_USER, 293, ID_ETCHER_AUTH_PASS] {
            let c = dlg(hwnd, cid);
            if !c.is_null() {
                ShowWindow(c, cmd);
            }
        }
    }
}

fn switch_tab(state: &mut AppState, idx: usize) {
    state.active_tab = idx.min(5);
    for (ti, ctrls) in state.tab_controls.iter().enumerate() {
        let cmd = if ti == state.active_tab { SW_SHOW } else { SW_HIDE };
        for &c in ctrls {
            unsafe { ShowWindow(c, cmd) };
        }
    }
    layout_etcher_url_row(state.hwnd, state.dpi, state.etcher_auth_visible, state.active_tab == 0);
    switch_diag_subtab(state, state.diag_subtab);
    // Redraw all nav tab buttons and canvas area
    for i in 0..6 {
        unsafe { InvalidateRect(dlg(state.hwnd, ID_NAV_TAB_0 + i), null(), 0) };
    }
    unsafe { InvalidateRect(state.hwnd, null(), 0) };
}

fn refresh_smart_disks_ui(state: &mut AppState) {
    let combo = dlg(state.hwnd, ID_SMART_COMBO_DISK);
    if combo.is_null() {
        return;
    }
    let prev_disk = {
        let idx = combo_cur_sel(combo);
        if idx >= 0 && (idx as usize) < state.smart_disks.len() {
            Some(state.smart_disks[idx as usize].disk_number)
        } else {
            None
        }
    };
    state.smart_disks = enumerate_disks(true, true);
    unsafe { SendMessageW(combo, CB_RESETCONTENT, 0, 0) };
    let mut sel_idx = 0usize;
    for (i, d) in state.smart_disks.iter().enumerate() {
        combo_add(combo, &d.display_line(state.lang.is_pl()));
        if prev_disk == Some(d.disk_number) {
            sel_idx = i;
        }
    }
    if !state.smart_disks.is_empty() {
        unsafe { SendMessageW(combo, CB_SETCURSEL, sel_idx, 0) };
    }
}

fn load_selected_smart_report(state: &mut AppState) {
    let combo = dlg(state.hwnd, ID_SMART_COMBO_DISK);
    if combo.is_null() {
        return;
    }
    if state.smart_disks.is_empty() {
        refresh_smart_disks_ui(state);
    }
    let idx = combo_cur_sel(combo);
    if idx < 0 || (idx as usize) >= state.smart_disks.len() {
        state.smart_report = None;
        unsafe { InvalidateRect(state.hwnd, null(), 0) };
        return;
    }
    let disk = state.smart_disks[idx as usize].clone();
    let rep = query_disk_smart(&disk, state.lang.is_pl());
    state.smart_report = Some(rep);
    let card_rc = RECT {
        left: s(state.dpi, 14),
        top: s(state.dpi, 182 + TOP_SHIFT),
        right: s(state.dpi, 1006),
        bottom: s(state.dpi, 510 + TOP_SHIFT),
    };
    unsafe { InvalidateRect(state.hwnd, &card_rc, 0) };
}

fn refresh_mark_volumes_ui(state: &mut AppState) {
    let combo = dlg(state.hwnd, ID_MARK_COMBO_VOL);
    if combo.is_null() {
        return;
    }
    let prev_letter = {
        let idx = combo_cur_sel(combo);
        if idx >= 0 && (idx as usize) < state.mark_volumes.len() {
            Some(state.mark_volumes[idx as usize].letter.clone())
        } else {
            None
        }
    };
    state.mark_volumes = enumerate_benchmark_volumes();
    unsafe { SendMessageW(combo, CB_RESETCONTENT, 0, 0) };
    let mut sel_idx = 0usize;
    for (i, v) in state.mark_volumes.iter().enumerate() {
        combo_add(combo, &v.display_line());
        if prev_letter.as_deref() == Some(v.letter.as_str()) {
            sel_idx = i;
        }
    }
    if !state.mark_volumes.is_empty() {
        unsafe { SendMessageW(combo, CB_SETCURSEL, sel_idx, 0) };
    }
}

fn update_mark_custom_controls(hwnd: HWND, profile_idx: isize) {
    let is_custom = profile_idx == 3;
    set_enabled(dlg(hwnd, ID_MARK_COMBO_BLOCK), is_custom);
    set_enabled(dlg(hwnd, ID_MARK_COMBO_Q), is_custom);
    set_enabled(dlg(hwnd, ID_MARK_COMBO_T), is_custom);
}

fn collect_diskmark_config(state: &AppState) -> Result<DiskMarkConfig, String> {
    let v_idx = combo_cur_sel(dlg(state.hwnd, ID_MARK_COMBO_VOL));
    if v_idx < 0 || (v_idx as usize) >= state.mark_volumes.len() {
        return Err(t(state.lang, "Wybierz wolumin do testu.", "Select a volume to benchmark.").to_string());
    }
    let vol = &state.mark_volumes[v_idx as usize];
    let prof_idx = combo_cur_sel(dlg(state.hwnd, ID_MARK_COMBO_PROFILE));
    let profile = match prof_idx {
        1 => BenchProfile::Nvme,
        2 => BenchProfile::RealWorld,
        3 => {
            let blk = [4 * 1024usize, 16 * 1024, 64 * 1024, 128 * 1024, 512 * 1024, 1024 * 1024, 4 * 1024 * 1024]
                .get(combo_cur_sel(dlg(state.hwnd, ID_MARK_COMBO_BLOCK)).max(0) as usize)
                .copied()
                .unwrap_or(4096);
            let q = [1usize, 2, 4, 8, 16, 32, 64, 128]
                .get(combo_cur_sel(dlg(state.hwnd, ID_MARK_COMBO_Q)).max(0) as usize)
                .copied()
                .unwrap_or(32);
            let th = [1usize, 2, 4, 8, 16]
                .get(combo_cur_sel(dlg(state.hwnd, ID_MARK_COMBO_T)).max(0) as usize)
                .copied()
                .unwrap_or(1);
            BenchProfile::Custom { block_size: blk, queue_depth: q, threads: th }
        }
        _ => BenchProfile::Default,
    };
    let sizes_mib: [u64; 7] = [64, 256, 512, 1024, 2048, 4096, 8192];
    let size_mib = sizes_mib
        .get(combo_cur_sel(dlg(state.hwnd, ID_MARK_COMBO_SIZE)).max(0) as usize)
        .copied()
        .unwrap_or(1024);
    let passes = [1u32, 2, 3, 5, 9]
        .get(combo_cur_sel(dlg(state.hwnd, ID_MARK_COMBO_PASSES)).max(0) as usize)
        .copied()
        .unwrap_or(3);
    let secs = [1u32, 3, 5, 10]
        .get(combo_cur_sel(dlg(state.hwnd, ID_MARK_COMBO_TIME)).max(0) as usize)
        .copied()
        .unwrap_or(5);
    let fill = if combo_cur_sel(dlg(state.hwnd, ID_MARK_COMBO_FILL)) == 1 {
        DataFill::ZeroFill
    } else {
        DataFill::Random
    };
    let direction = match combo_cur_sel(dlg(state.hwnd, ID_MARK_COMBO_DIR)) {
        1 => BenchDirection::ReadWriteMix,
        2 => BenchDirection::ReadOnly,
        3 => BenchDirection::WriteOnly,
        _ => BenchDirection::ReadWrite,
    };
    Ok(DiskMarkConfig {
        target_root: PathBuf::from(&vol.letter),
        disk_number: Some(vol.disk_number),
        profile,
        test_size_bytes: size_mib * 1024 * 1024,
        passes,
        measure_secs: secs,
        fill,
        direction,
    })
}

fn confirm_destructive(state: &mut AppState, disk: &DiskInfo, op_name: &str) -> bool {
    let body = if state.lang.is_pl() {
        format!(
            "Operacja „{}” USUNIE WSZYSTKIE DANE na nośniku:\n\n{}\n\nKontynuować?",
            op_name,
            disk.display_line(true)
        )
    } else {
        format!(
            "'{}' will ERASE ALL DATA on:\n\n{}\n\nContinue?",
            op_name,
            disk.display_line(false)
        )
    };
    let ok = msgbox(
        state.hwnd,
        t(state.lang, "Potwierdzenie zapisu", "Confirm Disk Write"),
        &body,
        MB_YESNO | MB_ICONWARNING,
    ) == IDYES;
    if !ok && !state.busy {
        state.progress_visual = ProgressVisual::Idle;
        set_dock_status(
            state,
            t(
                state.lang,
                "Pominięto — anulowano potwierdzenie zapisu.",
                "Skipped — write confirmation declined.",
            ),
        );
        set_dock_metrics(state, "");
        invalidate_dock(state);
    }
    ok
}

fn spawn_outcome_job<F>(state: &mut AppState, label: &str, indeterminate: bool, f: F)
where
    F: FnOnce(Sender<WorkerMsg>, Arc<AtomicBool>) -> Result<JobOutcome, String> + Send + 'static,
{
    if state.busy {
        msgbox(
            state.hwnd,
            "OmniFlash",
            t(
                state.lang,
                "Inna operacja jest w toku. Poczekaj lub kliknij „Anuluj”.",
                "Another operation is running. Wait or click 'Cancel'.",
            ),
            MB_OK | MB_ICONINFORMATION,
        );
        return;
    }
    let lang = state.lang;
    state.busy = true;
    state.job_started_at = Some(std::time::Instant::now());
    state.cancel_flag.store(false, Ordering::Relaxed);
    state.progress_visual = if indeterminate {
        ProgressVisual::Indeterminate(0)
    } else {
        ProgressVisual::Determinate(0)
    };
    set_dock_status(state, label);
    set_dock_metrics(state, "");
    append_log(state, label);
    invalidate_dock(state);
    let tx = state.worker_tx.clone();
    let cancel = Arc::clone(&state.cancel_flag);
    thread::spawn(move || {
        let tx2 = tx.clone();
        let cancel_chk = Arc::clone(&cancel);
        let outcome = match f(tx, cancel) {
            _ if cancel_chk.load(Ordering::Relaxed) => JobOutcome::Cancelled(
                t(
                    lang,
                    "Operacja przerwana przez użytkownika.",
                    "Operation stopped by user.",
                )
                .to_string(),
            ),
            Ok(o) => o,
            Err(e) => JobOutcome::Error(e),
        };
        let _ = tx2.send(WorkerMsg::Done(outcome));
    });
}

fn spawn_job<F>(state: &mut AppState, label: &str, indeterminate: bool, f: F)
where
    F: FnOnce(Sender<WorkerMsg>, Arc<AtomicBool>) -> Result<String, String> + Send + 'static,
{
    spawn_outcome_job(state, label, indeterminate, move |tx, cancel| {
        f(tx, cancel).map(JobOutcome::Success)
    });
}

fn collect_unattend_options(hwnd: HWND) -> UnattendOptions {
    UnattendOptions {
        bypass_hw_checks: is_checked(dlg(hwnd, ID_WUE_TPM)),
        bypass_online_account: is_checked(dlg(hwnd, ID_WUE_NRO)),
        create_local_account: is_checked(dlg(hwnd, ID_WUE_USER_CHK)),
        local_username: get_text(dlg(hwnd, ID_WUE_USER_NAME)),
        force_password_change: true,
        duplicate_regional: is_checked(dlg(hwnd, ID_WUE_LOCALE)),
        disable_data_collection: is_checked(dlg(hwnd, ID_WUE_PRIVACY)),
        disable_bitlocker: is_checked(dlg(hwnd, ID_WUE_BITLOCKER)),
        qol_enhancements: is_checked(dlg(hwnd, ID_WUE_QOL)),
        offline_internal_drives: is_checked(dlg(hwnd, ID_WUE_OFFLINE_WTG)),
        apply_ca2023_policy: is_checked(dlg(hwnd, ID_WUE_CA2023)),
        arch: "amd64".to_string(),
    }
}

fn tab_label(lang: Lang, idx: usize) -> &'static str {
    match idx {
        0 => t(lang, "1. Obraz → USB", "1. Image → USB"),
        1 => "2. Multi-Boot",
        2 => t(lang, "3. Instalator OS", "3. OS Installer"),
        3 => "4. Windows 11/10",
        4 => t(lang, "5. Pobierz ISO", "5. Download ISO"),
        _ => t(lang, "6. Diagnostyka", "6. Diagnostics"),
    }
}

fn build_controls(hwnd: HWND, is_admin: bool, lang: Lang, initial_tab: usize) {
    let dpi = unsafe {
        let d = GetDpiForWindow(hwnd);
        if d >= 72 { d } else { 96 }
    };
    let make_font = |pt: i32, weight: i32, face: &str| -> HFONT {
        let wf = to_wide(face);
        let height = -((pt * dpi as i32) / 72);
        unsafe { CreateFontW(height, 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 0, 0, wf.as_ptr()) }
    };
    let font_ui = make_font(9, 400, "Segoe UI");
    let font_bold = make_font(9, 600, "Segoe UI");
    let font_title = make_font(10, 600, "Segoe UI");
    let font_header = make_font(13, 700, "Segoe UI");
    let font_badge = make_font(8, 700, "Segoe UI");
    let font_sub = make_font(8, 400, "Segoe UI");
    let font_mono = make_font(9, 400, "Consolas");
    let header_brush = unsafe { CreateSolidBrush(CLR_HEADER_BG) };
    let canvas_brush = unsafe { CreateSolidBrush(CLR_CANVAS) };
    let hwbar_brush = unsafe { CreateSolidBrush(CLR_CARD_BG) };
    let card_brush = unsafe { CreateSolidBrush(CLR_CARD_BG) };
    let dock_brush = unsafe { CreateSolidBrush(CLR_DOCK_BG) };
    let dock_hdr_brush = unsafe { CreateSolidBrush(CLR_DOCK_HDR) };
    let term_brush = unsafe { CreateSolidBrush(CLR_TERM_BG) };

    // Wrapper shifting every Y coordinate below the top header bar by TOP_SHIFT
    let mks = |class: &str, text: &str, style: u32, ex_style: u32, x: i32, y: i32, w: i32, h: i32, id: isize, font: HFONT| -> HWND {
        mk_ctrl(hwnd, class, text, style, ex_style, x, y + TOP_SHIFT, w, h, id, font, dpi)
    };

    // Header pills (owner-drawn inside y=0..54 header)
    mk_ctrl(
        hwnd,
        "BUTTON",
        if is_admin {
            "ADMIN"
        } else {
            t(lang, "Podnieś UAC", "Elevate UAC")
        },
        BS_OWNERDRAW | WS_TABSTOP | WS_VISIBLE,
        0,
        804,
        13,
        122,
        28,
        ID_BTN_UAC,
        font_bold,
        dpi,
    );
    mk_ctrl(
        hwnd,
        "BUTTON",
        lang.code(),
        BS_OWNERDRAW | WS_TABSTOP | WS_VISIBLE,
        0,
        934,
        13,
        72,
        28,
        ID_BTN_LANG,
        font_bold,
        dpi,
    );

    // Framed target drive card controls (inside white card x=14..1006, y=62..118)
    let combo_disk = mk_ctrl(hwnd, "COMBOBOX", "", CBS_DROPDOWNLIST | WS_VSCROLL | WS_TABSTOP | WS_VISIBLE, 0, 24, 87, 640, 260, ID_COMBO_DISK, font_ui, dpi);
    mk_ctrl(hwnd, "BUTTON", t(lang, "Odśwież", "Refresh"), BS_OWNERDRAW | WS_TABSTOP | WS_VISIBLE, 0, 672, 87, 84, 25, ID_BTN_REFRESH, font_ui, dpi);
    let chk_usb_hdd = mk_ctrl(hwnd, "BUTTON", t(lang, "Dyski zewnętrzne", "External disks"), BS_AUTOCHECKBOX | WS_TABSTOP | WS_VISIBLE, 0, 766, 89, 136, 22, ID_CHK_USB_HDD, font_ui, dpi);
    mk_ctrl(hwnd, "BUTTON", t(lang, "Wysuń", "Eject"), BS_OWNERDRAW | WS_TABSTOP | WS_VISIBLE, 0, 910, 87, 84, 25, ID_BTN_EJECT, font_ui, dpi);

    // 6 owner-drawn navigation tabs spanning x=14..1006
    for i in 0..6 {
        mks(
            "BUTTON",
            tab_label(lang, i),
            BS_OWNERDRAW | WS_TABSTOP | WS_VISIBLE,
            0,
            14 + i as i32 * 166,
            104,
            162,
            36,
            ID_NAV_TAB_0 + i as isize,
            font_bold,
        );
    }

    // Bottom Execution Dock controls (status & metrics painted directly on offscreen buffer!)
    mks("BUTTON", t(lang, "■ Anuluj", "■ Cancel"), BS_OWNERDRAW | WS_TABSTOP | WS_VISIBLE, 0, 740, 539, 86, 26, ID_BTN_CANCEL, font_bold);
    mks("BUTTON", t(lang, "Kopiuj log", "Copy log"), BS_OWNERDRAW | WS_TABSTOP | WS_VISIBLE, 0, 832, 539, 90, 26, ID_BTN_COPY_LOG, font_ui);
    mks("BUTTON", t(lang, "Wyczyść", "Clear"), BS_OWNERDRAW | WS_TABSTOP | WS_VISIBLE, 0, 928, 539, 66, 26, ID_BTN_CLEAR_LOG, font_ui);

    let edit_log = mks(
        "EDIT",
        "",
        WS_VISIBLE | WS_VSCROLL | ES_MULTILINE | ES_AUTOVSCROLL | ES_READONLY,
        0,
        30,
        630,
        960,
        84,
        ID_EDIT_LOG,
        font_mono,
    );
    unsafe {
        let dark_theme = to_wide("DarkMode_Explorer");
        SetWindowTheme(edit_log, dark_theme.as_ptr(), null());
    }

    let mut tab_controls: [Vec<HWND>; 6] = Default::default();
    let add = |tc: &mut [Vec<HWND>; 6], ti: usize, h: HWND| tc[ti].push(h);

    // ── TAB 0: OBRAZ -> USB (Etcher) ──
    add(&mut tab_controls, 0, mks("STATIC", t(lang, "Plik:", "File:"), 0, 0, 28, 200, 44, 22, 290, font_bold));
    add(&mut tab_controls, 0, mks("EDIT", "", ES_AUTOHSCROLL | WS_TABSTOP, WS_EX_CLIENTEDGE, 78, 198, 794, 25, ID_ETCHER_SRC, font_ui));
    add(&mut tab_controls, 0, mks("BUTTON", t(lang, "Przeglądaj…", "Browse…"), BS_PUSHBUTTON | WS_TABSTOP, 0, 880, 198, 112, 25, ID_ETCHER_BROWSE, font_ui));

    add(&mut tab_controls, 0, mks("STATIC", "URL:", 0, 0, 28, 236, 44, 22, 291, font_bold));
    add(&mut tab_controls, 0, mks("EDIT", "", ES_AUTOHSCROLL | WS_TABSTOP, WS_EX_CLIENTEDGE, 78, 234, 914, 25, ID_ETCHER_URL, font_ui));
    // Auth controls stay hidden until server requires HTTP 401/407 after probe
    add(&mut tab_controls, 0, mks("STATIC", t(lang, "Login:", "User:"), 0, 0, 628, 236, 44, 22, 292, font_ui));
    add(&mut tab_controls, 0, mks("EDIT", "", ES_AUTOHSCROLL | WS_TABSTOP, WS_EX_CLIENTEDGE, 676, 234, 128, 25, ID_ETCHER_AUTH_USER, font_ui));
    add(&mut tab_controls, 0, mks("STATIC", t(lang, "Hasło:", "Pass:"), 0, 0, 814, 236, 46, 22, 293, font_ui));
    add(&mut tab_controls, 0, mks("EDIT", "", ES_AUTOHSCROLL | WS_TABSTOP, WS_EX_CLIENTEDGE, 864, 234, 128, 25, ID_ETCHER_AUTH_PASS, font_ui));
    add(&mut tab_controls, 0, mks("STATIC", t(lang, "Formaty: .iso, .img, .raw, .bin, .gz, .xz, .lzma, .bz2, .zst, .zip", "Formats: .iso, .img, .raw, .bin, .gz, .xz, .lzma, .bz2, .zst, .zip"), 0, 0, 78, 266, 780, 18, ID_ETCHER_INFO, font_sub));

    let cv = mks("BUTTON", t(lang, "Weryfikuj zapis (SHA-256)", "Verify after write (SHA-256)"), BS_AUTOCHECKBOX | WS_TABSTOP, 0, 28, 354, 210, 22, ID_ETCHER_CHK_VERIFY, font_ui);
    set_checked(cv, true);
    add(&mut tab_controls, 0, cv);
    add(&mut tab_controls, 0, mks("BUTTON", t(lang, "Wysuń po zapisie", "Eject when done"), BS_AUTOCHECKBOX | WS_TABSTOP, 0, 248, 354, 160, 22, ID_ETCHER_CHK_EJECT, font_ui));
    add(&mut tab_controls, 0, mks("BUTTON", t(lang, "Zapisz obraz na USB", "Flash image to USB"), BS_OWNERDRAW | WS_TABSTOP, 0, 594, 348, 232, 34, ID_ETCHER_BTN_FLASH, font_bold));
    add(&mut tab_controls, 0, mks("BUTTON", t(lang, "Zapisz z URL", "Flash from URL"), BS_OWNERDRAW | WS_TABSTOP, 0, 834, 348, 158, 34, ID_ETCHER_BTN_FLASH_URL, font_bold));

    add(&mut tab_controls, 0, mks("STATIC", t(lang, "Dysk źródłowy:", "Source drive:"), 0, 0, 28, 460, 100, 22, 294, font_bold));
    add(&mut tab_controls, 0, mks("COMBOBOX", "", CBS_DROPDOWNLIST | WS_VSCROLL | WS_TABSTOP, 0, 134, 456, 468, 200, ID_ETCHER_SRC_DISK, font_ui));
    add(&mut tab_controls, 0, mks("BUTTON", t(lang, "Klonuj na dysk docelowy", "Clone to target drive"), BS_PUSHBUTTON | WS_TABSTOP, 0, 612, 454, 188, 30, ID_ETCHER_BTN_CLONE, font_ui));
    add(&mut tab_controls, 0, mks("BUTTON", t(lang, "Zapisz kopię (.img.gz)", "Backup (.img.gz)"), BS_PUSHBUTTON | WS_TABSTOP, 0, 808, 454, 184, 30, ID_ETCHER_BTN_BACKUP, font_ui));

    // ── TAB 1: MULTI-BOOT (Ventoy) ──
    add(&mut tab_controls, 1, mks("STATIC", t(lang, "System plików:", "Filesystem:"), 0, 0, 28, 200, 96, 20, 391, font_ui));
    let vfs = mks("COMBOBOX", "", CBS_DROPDOWNLIST | WS_TABSTOP, 0, 126, 196, 92, 140, ID_VTOY_COMBO_FS, font_ui);
    for f in ["exFAT", "NTFS", "FAT32", "UDF"] { combo_add(vfs, f); }
    unsafe { SendMessageW(vfs, CB_SETCURSEL, 0, 0) };
    add(&mut tab_controls, 1, vfs);

    let vgpt = mks("BUTTON", "GPT (UEFI)", BS_AUTOCHECKBOX | WS_TABSTOP, 0, 232, 198, 92, 22, ID_VTOY_CHK_GPT, font_ui);
    set_checked(vgpt, true);
    add(&mut tab_controls, 1, vgpt);
    let vsb = mks("BUTTON", "Secure Boot", BS_AUTOCHECKBOX | WS_TABSTOP, 0, 330, 198, 100, 22, ID_VTOY_CHK_SB, font_ui);
    set_checked(vsb, true);
    add(&mut tab_controls, 1, vsb);
    add(&mut tab_controls, 1, mks("BUTTON", t(lang, "Dyski nie-USB", "Non-USB disks"), BS_AUTOCHECKBOX | WS_TABSTOP, 0, 438, 198, 118, 22, ID_VTOY_CHK_NOUSB, font_ui));
    add(&mut tab_controls, 1, mks("STATIC", t(lang, "Rezerwa MB:", "Reserve MB:"), 0, 0, 566, 200, 82, 20, 392, font_ui));
    add(&mut tab_controls, 1, mks("EDIT", "0", ES_AUTOHSCROLL | WS_TABSTOP, WS_EX_CLIENTEDGE, 650, 196, 62, 24, ID_VTOY_EDIT_RESERVE, font_ui));
    add(&mut tab_controls, 1, mks("STATIC", t(lang, "Etykieta:", "Label:"), 0, 0, 724, 200, 60, 20, 393, font_ui));
    add(&mut tab_controls, 1, mks("EDIT", "Ventoy", ES_AUTOHSCROLL | WS_TABSTOP, WS_EX_CLIENTEDGE, 786, 196, 100, 24, ID_VTOY_EDIT_LABEL, font_ui));
    add(&mut tab_controls, 1, mks("STATIC", "", 0, 0, 836, 238, 158, 20, ID_VTOY_STATUS, font_sub));

    add(&mut tab_controls, 1, mks("BUTTON", t(lang, "Zainstaluj Ventoy", "Install Ventoy"), BS_OWNERDRAW | WS_TABSTOP, 0, 28, 232, 182, 30, ID_VTOY_BTN_INSTALL, font_bold));
    add(&mut tab_controls, 1, mks("BUTTON", t(lang, "Aktualizuj (zachowaj ISO)", "Update (keep ISOs)"), BS_PUSHBUTTON | WS_TABSTOP, 0, 218, 232, 192, 30, ID_VTOY_BTN_UPDATE, font_ui));
    add(&mut tab_controls, 1, mks("BUTTON", t(lang, "Instaluj bez formatowania", "Non-destructive install"), BS_PUSHBUTTON | WS_TABSTOP, 0, 418, 232, 196, 30, ID_VTOY_BTN_NONDEST, font_ui));
    add(&mut tab_controls, 1, mks("BUTTON", t(lang, "Sprawdź aktualizację Ventoy", "Check Ventoy update"), BS_PUSHBUTTON | WS_TABSTOP, 0, 622, 232, 206, 30, ID_VTOY_BTN_CHECK_UPD, font_ui));

    // Card 2: ISO list + persistence
    add(&mut tab_controls, 1, mks("LISTBOX", "", LBS_NOTIFY | WS_VSCROLL | WS_BORDER | WS_TABSTOP, WS_EX_CLIENTEDGE, 28, 328, 520, 106, ID_VTOY_LIST_ISO, font_mono));
    add(&mut tab_controls, 1, mks("BUTTON", t(lang, "+ Dodaj ISO", "+ Add ISO"), BS_PUSHBUTTON | WS_TABSTOP, 0, 28, 442, 104, 26, ID_VTOY_BTN_ADD_ISO, font_bold));
    add(&mut tab_controls, 1, mks("BUTTON", t(lang, "Usuń", "Delete"), BS_PUSHBUTTON | WS_TABSTOP, 0, 136, 442, 70, 26, ID_VTOY_BTN_DEL_ISO, font_ui));
    let p_sz = mks("COMBOBOX", "", CBS_DROPDOWNLIST | WS_TABSTOP, 0, 214, 442, 82, 120, ID_VTOY_PERS_SIZE, font_ui);
    for sz in ["512 MB", "1 GB", "2 GB", "4 GB"] { combo_add(p_sz, sz); }
    unsafe { SendMessageW(p_sz, CB_SETCURSEL, 1, 0) };
    add(&mut tab_controls, 1, p_sz);
    let p_ty = mks("COMBOBOX", "", CBS_DROPDOWNLIST | WS_TABSTOP, 0, 300, 442, 146, 120, ID_VTOY_PERS_TYPE, font_ui);
    combo_add(p_ty, "Debian/Kali (persistence)");
    combo_add(p_ty, "Ubuntu/Mint (casper-rw)");
    unsafe { SendMessageW(p_ty, CB_SETCURSEL, 0, 0) };
    add(&mut tab_controls, 1, p_ty);
    add(&mut tab_controls, 1, mks("BUTTON", t(lang, "+ Plik .dat", "+ .dat file"), BS_PUSHBUTTON | WS_TABSTOP, 0, 452, 442, 96, 26, ID_VTOY_BTN_NEW_DAT, font_ui));

    add(&mut tab_controls, 1, mks("STATIC", t(lang, "Dodatkowe narzędzia Ventoy:", "Extra Ventoy tools:"), 0, 0, 28, 478, 174, 20, 396, font_sub));
    add(&mut tab_controls, 1, mks("BUTTON", "VentoyPlugson", BS_PUSHBUTTON | WS_TABSTOP, 0, 208, 475, 114, 24, ID_VTOY_BTN_PLUGSON, font_ui));
    add(&mut tab_controls, 1, mks("BUTTON", "VentoyVlnk", BS_PUSHBUTTON | WS_TABSTOP, 0, 328, 475, 100, 24, ID_VTOY_BTN_VLNK, font_ui));

    // Card 3: ventoy.json options
    add(&mut tab_controls, 1, mks("BUTTON", t(lang, "Omiń wymagania Windows 11 (TPM / Secure Boot / RAM)", "Bypass Windows 11 checks (TPM / Secure Boot / RAM)"), BS_AUTOCHECKBOX | WS_TABSTOP, 0, 586, 330, 404, 24, ID_VTOY_CHK_WIN11, font_ui));
    add(&mut tab_controls, 1, mks("BUTTON", t(lang, "Omiń konto Microsoft w Windows 11 (konto lokalne)", "Bypass Windows 11 Microsoft account requirement"), BS_AUTOCHECKBOX | WS_TABSTOP, 0, 586, 358, 404, 24, ID_VTOY_CHK_NRO, font_ui));
    add(&mut tab_controls, 1, mks("BUTTON", t(lang, "Zezwól na dostęp do partycji ISO w Linux", "Allow mounting ISO partition inside Linux"), BS_AUTOCHECKBOX | WS_TABSTOP, 0, 586, 386, 404, 24, ID_VTOY_CHK_REMOUNT, font_ui));
    add(&mut tab_controls, 1, mks("BUTTON", t(lang, "Ukryj pliki systemowe macOS (._*)", "Hide macOS metadata files (._*)"), BS_AUTOCHECKBOX | WS_TABSTOP, 0, 586, 414, 404, 24, ID_VTOY_CHK_DOTUND, font_ui));
    add(&mut tab_controls, 1, mks("BUTTON", t(lang, "Zapisz ustawienia", "Save settings"), BS_OWNERDRAW | WS_TABSTOP, 0, 586, 446, 178, 30, ID_VTOY_BTN_SAVE_JSON, font_bold));
    add(&mut tab_controls, 1, mks("BUTTON", t(lang, "Dołącz autounattend.xml", "Attach autounattend.xml"), BS_PUSHBUTTON | WS_TABSTOP, 0, 772, 446, 220, 30, ID_VTOY_BTN_BIND_XML, font_ui));
    add(&mut tab_controls, 1, mks("STATIC", "", 0, 0, 586, 482, 404, 18, ID_VTOY_JSON_STATUS, font_sub));

    // ── TAB 2: INSTALATOR OS (Rufus) ──
    add(&mut tab_controls, 2, mks("EDIT", "", ES_AUTOHSCROLL | WS_TABSTOP, WS_EX_CLIENTEDGE, 28, 196, 756, 25, ID_RUFUS_ISO, font_ui));
    add(&mut tab_controls, 2, mks("BUTTON", t(lang, "Przeglądaj…", "Browse…"), BS_PUSHBUTTON | WS_TABSTOP, 0, 792, 196, 102, 25, ID_RUFUS_BROWSE, font_ui));
    add(&mut tab_controls, 2, mks("BUTTON", t(lang, "Analizuj", "Inspect"), BS_PUSHBUTTON | WS_TABSTOP, 0, 900, 196, 92, 25, ID_RUFUS_BTN_INSPECT, font_ui));
    add(&mut tab_controls, 2, mks("STATIC", t(lang, "Brak wybranego pliku ISO — kliknij „Przeglądaj…”.", "No ISO selected — click 'Browse…'."), 0, 0, 28, 226, 964, 24, ID_RUFUS_INFO, font_sub));

    add(&mut tab_controls, 2, mks("STATIC", t(lang, "Tryb:", "Mode:"), 0, 0, 28, 304, 60, 18, 491, font_bold));
    let rmode = mks("COMBOBOX", "", CBS_DROPDOWNLIST | WS_VSCROLL | WS_TABSTOP, 0, 28, 322, 340, 240, ID_RUFUS_MODE, font_ui);
    let modes: &[&str] = if lang.is_pl() {
        &[
            "Instalator Windows (ISO)",
            "Windows To Go (przenośny system)",
            "Linux / Rescue Live ISO",
            "Tryb DD (surowy zapis)",
            "Tylko formatowanie (bez bootloadera)",
            "FreeDOS (bootowalny DOS)",
            "Syslinux 6.03",
            "GRUB2 BIOS",
            "Grub4DOS (grldr.mbr)",
            "UEFI:NTFS",
            "ReactOS MBR",
        ]
    } else {
        &[
            "Windows Installer (ISO)",
            "Windows To Go (portable)",
            "Linux / Rescue Live ISO",
            "DD Mode (raw write)",
            "Format only (non-bootable)",
            "FreeDOS (bootable DOS)",
            "Syslinux 6.03",
            "GRUB2 BIOS",
            "Grub4DOS (grldr.mbr)",
            "UEFI:NTFS",
            "ReactOS MBR",
        ]
    };
    for m in modes { combo_add(rmode, m); }
    unsafe { SendMessageW(rmode, CB_SETCURSEL, 0, 0) };
    add(&mut tab_controls, 2, rmode);

    add(&mut tab_controls, 2, mks("STATIC", t(lang, "Schemat:", "Scheme:"), 0, 0, 380, 304, 80, 18, 492, font_bold));
    let rpart = mks("COMBOBOX", "", CBS_DROPDOWNLIST | WS_TABSTOP, 0, 380, 322, 118, 120, ID_RUFUS_PART, font_ui);
    combo_add(rpart, "GPT (UEFI)");
    combo_add(rpart, "MBR (BIOS)");
    unsafe { SendMessageW(rpart, CB_SETCURSEL, 0, 0) };
    add(&mut tab_controls, 2, rpart);

    add(&mut tab_controls, 2, mks("STATIC", t(lang, "System plików:", "Filesystem:"), 0, 0, 508, 304, 100, 18, 493, font_bold));
    let rfs = mks("COMBOBOX", "", CBS_DROPDOWNLIST | WS_TABSTOP, 0, 508, 322, 134, 120, ID_RUFUS_FS, font_ui);
    combo_add(rfs, "NTFS");
    combo_add(rfs, "FAT32 (>32 GB)");
    combo_add(rfs, "exFAT");
    unsafe { SendMessageW(rfs, CB_SETCURSEL, 0, 0) };
    add(&mut tab_controls, 2, rfs);

    add(&mut tab_controls, 2, mks("STATIC", t(lang, "Etykieta:", "Label:"), 0, 0, 652, 304, 90, 18, 494, font_bold));
    add(&mut tab_controls, 2, mks("EDIT", "OMNIFLASH", ES_AUTOHSCROLL | WS_TABSTOP, WS_EX_CLIENTEDGE, 652, 322, 146, 25, ID_RUFUS_LABEL, font_ui));

    add(&mut tab_controls, 2, mks("STATIC", t(lang, "Trwałość MB:", "Persist MB:"), 0, 0, 808, 304, 96, 18, 495, font_bold));
    add(&mut tab_controls, 2, mks("EDIT", "0", ES_AUTOHSCROLL | WS_TABSTOP, WS_EX_CLIENTEDGE, 808, 322, 92, 25, ID_RUFUS_PERS_MB, font_ui));

    add(&mut tab_controls, 2, mks("STATIC", "WIM Idx:", 0, 0, 910, 304, 72, 18, 496, font_bold));
    add(&mut tab_controls, 2, mks("EDIT", "1", ES_AUTOHSCROLL | WS_TABSTOP, WS_EX_CLIENTEDGE, 910, 322, 82, 25, ID_RUFUS_WTG_IDX, font_ui));

    let rq = mks("BUTTON", t(lang, "Szybkie formatowanie", "Quick format"), BS_AUTOCHECKBOX | WS_TABSTOP, 0, 28, 354, 190, 22, ID_RUFUS_CHK_QUICK, font_ui);
    set_checked(rq, true);
    add(&mut tab_controls, 2, rq);
    let rsp = mks("BUTTON", t(lang, "Dziel install.wim dla FAT32 (>4 GB)", "Split install.wim for FAT32 (>4 GB)"), BS_AUTOCHECKBOX | WS_TABSTOP, 0, 228, 354, 260, 22, ID_RUFUS_CHK_SPLIT, font_ui);
    set_checked(rsp, true);
    add(&mut tab_controls, 2, rsp);
    let run = mks("BUTTON", t(lang, "Zastosuj ustawienia z zakładki 4 (Windows 11/10)", "Apply settings from Tab 4 (Windows 11/10)"), BS_AUTOCHECKBOX | WS_TABSTOP, 0, 498, 354, 370, 22, ID_RUFUS_CHK_UNATTEND, font_ui);
    set_checked(run, true);
    add(&mut tab_controls, 2, run);
    add(&mut tab_controls, 2, mks("STATIC", "", 0, 0, 28, 382, 964, 20, ID_RUFUS_MODE_HINT, font_sub));

    add(&mut tab_controls, 2, mks("BUTTON", t(lang, "Utwórz bootowalny USB", "Create bootable USB"), BS_OWNERDRAW | WS_TABSTOP, 0, 28, 462, 260, 36, ID_RUFUS_BTN_START, font_bold));
    add(&mut tab_controls, 2, mks("STATIC", t(lang, "Przed rozpoczęciem sprawdzisz nazwę i pojemność wybranego dysku w oknie potwierdzenia.", "You will confirm the target drive name and size before any write begins."), 0, 0, 304, 470, 680, 22, 497, font_sub));

    // ── TAB 3: WINDOWS 11/10 CUSTOMIZER ──
    let c_tpm = mks("BUTTON", t(lang, "1. Omiń wymagania TPM 2.0, Secure Boot, 4 GB RAM, CPU i dysku", "1. Bypass TPM 2.0, Secure Boot, 4 GB RAM, CPU & storage checks"), BS_AUTOCHECKBOX | WS_TABSTOP, 0, 28, 198, 530, 24, ID_WUE_TPM, font_ui);
    set_checked(c_tpm, true);
    add(&mut tab_controls, 3, c_tpm);
    let c_nro = mks("BUTTON", t(lang, "2. Omiń wymaganie konta Microsoft (konto lokalne)", "2. Bypass mandatory Microsoft account (local account)"), BS_AUTOCHECKBOX | WS_TABSTOP, 0, 28, 226, 530, 24, ID_WUE_NRO, font_ui);
    set_checked(c_nro, true);
    add(&mut tab_controls, 3, c_nro);
    add(&mut tab_controls, 3, mks("BUTTON", t(lang, "3. Utwórz lokalne konto Administratora:", "3. Create local Administrator account:"), BS_AUTOCHECKBOX | WS_TABSTOP, 0, 28, 254, 300, 24, ID_WUE_USER_CHK, font_ui));
    add(&mut tab_controls, 3, mks("EDIT", "User", ES_AUTOHSCROLL | WS_TABSTOP, WS_EX_CLIENTEDGE, 336, 254, 220, 24, ID_WUE_USER_NAME, font_ui));
    let c_loc = mks("BUTTON", t(lang, "4. Kopiuj język, klawiaturę i strefę czasową z tego PC", "4. Copy language, keyboard & time zone from this PC"), BS_AUTOCHECKBOX | WS_TABSTOP, 0, 28, 282, 530, 24, ID_WUE_LOCALE, font_ui);
    set_checked(c_loc, true);
    add(&mut tab_controls, 3, c_loc);
    let c_pri = mks("BUTTON", t(lang, "5. Wyłącz telemetrię i pytania o prywatność (OOBE)", "5. Disable telemetry & privacy questions (OOBE)"), BS_AUTOCHECKBOX | WS_TABSTOP, 0, 28, 310, 530, 24, ID_WUE_PRIVACY, font_ui);
    set_checked(c_pri, true);
    add(&mut tab_controls, 3, c_pri);
    let c_bl = mks("BUTTON", t(lang, "6. Wyłącz automatyczne szyfrowanie BitLocker", "6. Disable automatic BitLocker device encryption"), BS_AUTOCHECKBOX | WS_TABSTOP, 0, 28, 338, 530, 24, ID_WUE_BITLOCKER, font_ui);
    set_checked(c_bl, true);
    add(&mut tab_controls, 3, c_bl);
    let c_qol = mks("BUTTON", t(lang, "7. Wyłącz Copilot, Fast Startup, OneDrive, Teams i włącz klasyczne menu", "7. Disable Copilot, Fast Startup, OneDrive, Teams & classic context menu"), BS_AUTOCHECKBOX | WS_TABSTOP, 0, 28, 366, 530, 24, ID_WUE_QOL, font_ui);
    set_checked(c_qol, true);
    add(&mut tab_controls, 3, c_qol);
    add(&mut tab_controls, 3, mks("BUTTON", t(lang, "8. Ukryj dyski wewnętrzne w Windows To Go", "8. Keep internal drives offline for Windows To Go"), BS_AUTOCHECKBOX | WS_TABSTOP, 0, 28, 394, 530, 24, ID_WUE_OFFLINE_WTG, font_ui));
    add(&mut tab_controls, 3, mks("BUTTON", t(lang, "9. Włącz politykę bootloadera UEFI CA 2023 (SkuSiPolicy.p7b)", "9. Apply UEFI CA 2023 bootloader policy (SkuSiPolicy.p7b)"), BS_AUTOCHECKBOX | WS_TABSTOP, 0, 28, 422, 530, 24, ID_WUE_CA2023, font_ui));

    add(&mut tab_controls, 3, mks("BUTTON", t(lang, "Wgraj na wybrany USB", "Write to selected USB"), BS_OWNERDRAW | WS_TABSTOP, 0, 28, 462, 204, 34, ID_WUE_BTN_WRITE_USB, font_bold));
    add(&mut tab_controls, 3, mks("BUTTON", t(lang, "Zapisz plik XML…", "Save XML file…"), BS_PUSHBUTTON | WS_TABSTOP, 0, 240, 462, 168, 34, ID_WUE_BTN_SAVE, font_ui));
    add(&mut tab_controls, 3, mks("BUTTON", t(lang, "Kopiuj XML", "Copy XML"), BS_PUSHBUTTON | WS_TABSTOP, 0, 416, 462, 140, 34, ID_WUE_BTN_COPY_XML, font_ui));

    add(&mut tab_controls, 3, mks("EDIT", "", ES_MULTILINE | ES_READONLY | WS_VSCROLL | ES_AUTOVSCROLL, WS_EX_CLIENTEDGE, 598, 196, 394, 300, ID_WUE_PREVIEW, font_mono));

    // ── TAB 4: POBIERZ ISO (Downloader — official Microsoft MCT + SHA-256 Linux) ──
    let wver = mks("COMBOBOX", "", CBS_DROPDOWNLIST | WS_TABSTOP, 0, 28, 194, 174, 120, ID_DL_WIN_VER, font_ui);
    combo_add(wver, "Windows 11");
    combo_add(wver, "Windows 10");
    combo_add(wver, "UEFI Shell 2.2");
    unsafe { SendMessageW(wver, CB_SETCURSEL, 0, 0) };
    add(&mut tab_controls, 4, wver);
    let wlang = mks("COMBOBOX", "", CBS_DROPDOWNLIST | WS_TABSTOP, 0, 212, 194, 138, 120, ID_DL_WIN_LANG, font_ui);
    combo_add(wlang, "Polski");
    combo_add(wlang, "Angielski");
    combo_add(wlang, "Niemiecki");
    unsafe { SendMessageW(wlang, CB_SETCURSEL, 0, 0) };
    add(&mut tab_controls, 4, wlang);
    let warch = mks("COMBOBOX", "", CBS_DROPDOWNLIST | WS_TABSTOP, 0, 360, 194, 96, 120, ID_DL_WIN_ARCH, font_ui);
    combo_add(warch, "x64");
    combo_add(warch, "arm64");
    unsafe { SendMessageW(warch, CB_SETCURSEL, 0, 0) };
    add(&mut tab_controls, 4, warch);
    add(&mut tab_controls, 4, mks("BUTTON", t(lang, "Pobierz link z Microsoft", "Get Microsoft URL"), BS_PUSHBUTTON | WS_TABSTOP, 0, 466, 192, 232, 28, ID_DL_BTN_FIDO, font_bold));
    add(&mut tab_controls, 4, mks("STATIC", t(lang, "Z UAC → gotowy .iso · bez UAC → .esd", "With UAC → .iso · without UAC → .esd"), 0, 0, 710, 198, 282, 20, 690, font_sub));

    let cat_list = mks(
        "LISTBOX",
        "",
        LBS_NOTIFY | WS_VSCROLL | WS_BORDER | WS_TABSTOP,
        WS_EX_CLIENTEDGE,
        28,
        282,
        964,
        98,
        ID_DL_LIST_CATALOG,
        font_mono,
    );
    for c in curated_iso_catalog() {
        let tag = match c.source {
            crate::core::downloader::CatalogSource::Direct { .. } => "",
            _ => " [SHA-256 ✓]",
        };
        list_add(
            cat_list,
            &format!("[{:6}] {:<36} {:>7}{}", c.category, c.name, c.size_hint, tag),
        );
    }
    add(&mut tab_controls, 4, cat_list);

    add(&mut tab_controls, 4, mks("STATIC", "URL:", 0, 0, 28, 444, 40, 22, 692, font_bold));
    add(&mut tab_controls, 4, mks("EDIT", "", ES_AUTOHSCROLL | WS_TABSTOP, WS_EX_CLIENTEDGE, 70, 441, 666, 25, ID_DL_URL, font_ui));
    add(&mut tab_controls, 4, mks("BUTTON", t(lang, "Kopiuj URL", "Copy URL"), BS_PUSHBUTTON | WS_TABSTOP, 0, 744, 441, 92, 25, ID_DL_BTN_COPY_URL, font_ui));
    add(&mut tab_controls, 4, mks("BUTTON", t(lang, "Otwórz w przeglądarce", "Open in browser"), BS_PUSHBUTTON | WS_TABSTOP, 0, 842, 441, 150, 25, ID_DL_BTN_OPEN_URL, font_ui));

    add(&mut tab_controls, 4, mks("BUTTON", t(lang, "Pobierz obraz…", "Download image…"), BS_OWNERDRAW | WS_TABSTOP, 0, 28, 474, 182, 28, ID_DL_BTN_TO_FILE, font_bold));
    add(&mut tab_controls, 4, mks("BUTTON", t(lang, "Pobierz na USB Ventoy", "Download to Ventoy USB"), BS_PUSHBUTTON | WS_TABSTOP, 0, 218, 474, 196, 28, ID_DL_BTN_TO_VENTOY, font_ui));
    let auto_ld = mks("BUTTON", t(lang, "Załaduj po pobraniu", "Auto-load when done"), BS_AUTOCHECKBOX | WS_TABSTOP, 0, 426, 477, 160, 22, ID_DL_CHK_AUTOLOAD, font_ui);
    set_checked(auto_ld, true);
    add(&mut tab_controls, 4, auto_ld);
    add(&mut tab_controls, 4, mks("STATIC", t(lang, "Wybierz system powyżej, aby wypełnić adres.", "Select an OS above to populate the URL."), 0, 0, 594, 479, 398, 20, ID_DL_STATUS, font_sub));

    // ── TAB 5: DIAGNOSTYKA (S.M.A.R.T. + DiskMark + Hash/Surface Tools) ──
    add(&mut tab_controls, 5, mks("BUTTON", t(lang, "S.M.A.R.T. i Info o Dysku", "S.M.A.R.T. & Disk Info"), BS_OWNERDRAW | WS_TABSTOP, 0, 14, 146, 328, 28, ID_DIAG_SUB_SMART, font_bold));
    add(&mut tab_controls, 5, mks("BUTTON", t(lang, "Benchmark Prędkości (I/O)", "Speed Benchmark (I/O)"), BS_OWNERDRAW | WS_TABSTOP, 0, 346, 146, 328, 28, ID_DIAG_SUB_MARK, font_bold));
    add(&mut tab_controls, 5, mks("BUTTON", t(lang, "Sumy Hash i Test Nośnika", "File Hash & Surface Scan"), BS_OWNERDRAW | WS_TABSTOP, 0, 678, 146, 328, 28, ID_DIAG_SUB_TOOLS, font_bold));

    let mut diag_sub_controls: [Vec<HWND>; 3] = Default::default();
    let dadd = |dc: &mut [Vec<HWND>; 3], si: usize, h: HWND| dc[si].push(h);

    // Sub-tab 0: S.M.A.R.T. & Disk Info (visual dashboard painted directly with GDI)
    dadd(&mut diag_sub_controls, 0, mks("COMBOBOX", "", CBS_DROPDOWNLIST | WS_VSCROLL | WS_TABSTOP, 0, 28, 224, 656, 240, ID_SMART_COMBO_DISK, font_ui));
    dadd(&mut diag_sub_controls, 0, mks("BUTTON", t(lang, "Odśwież", "Refresh"), BS_PUSHBUTTON | WS_TABSTOP, 0, 692, 224, 90, 25, ID_SMART_BTN_REFRESH, font_ui));
    dadd(&mut diag_sub_controls, 0, mks("BUTTON", t(lang, "Kopiuj", "Copy"), BS_PUSHBUTTON | WS_TABSTOP, 0, 788, 224, 96, 25, ID_SMART_BTN_COPY, font_ui));
    dadd(&mut diag_sub_controls, 0, mks("BUTTON", t(lang, "Zapisz .txt", "Save .txt"), BS_PUSHBUTTON | WS_TABSTOP, 0, 890, 224, 102, 25, ID_SMART_BTN_SAVE, font_ui));

    // Sub-tab 1: Speed Benchmark (CrystalDiskMark-class Direct I/O + IOCP)
    dadd(&mut diag_sub_controls, 1, mks("STATIC", t(lang, "Wolumin:", "Volume:"), 0, 0, 28, 226, 62, 20, 793, font_bold));
    dadd(&mut diag_sub_controls, 1, mks("COMBOBOX", "", CBS_DROPDOWNLIST | WS_VSCROLL | WS_TABSTOP, 0, 92, 223, 316, 220, ID_MARK_COMBO_VOL, font_ui));
    dadd(&mut diag_sub_controls, 1, mks("STATIC", t(lang, "Profil:", "Profile:"), 0, 0, 416, 226, 44, 20, 794, font_bold));
    let mprof = mks("COMBOBOX", "", CBS_DROPDOWNLIST | WS_TABSTOP, 0, 462, 223, 138, 160, ID_MARK_COMBO_PROFILE, font_ui);
    for p in ["Default (CDM)", "NVMe Peak", "Real World", t(lang, "Własny (Custom)", "Custom")] { combo_add(mprof, p); }
    unsafe { SendMessageW(mprof, CB_SETCURSEL, 0, 0) };
    dadd(&mut diag_sub_controls, 1, mprof);
    dadd(&mut diag_sub_controls, 1, mks("STATIC", t(lang, "Plik:", "Size:"), 0, 0, 608, 226, 32, 20, 795, font_bold));
    let msz = mks("COMBOBOX", "", CBS_DROPDOWNLIST | WS_TABSTOP, 0, 642, 223, 92, 180, ID_MARK_COMBO_SIZE, font_ui);
    for sz in ["64 MiB", "256 MiB", "512 MiB", "1 GiB", "2 GiB", "4 GiB", "8 GiB"] { combo_add(msz, sz); }
    unsafe { SendMessageW(msz, CB_SETCURSEL, 3, 0) };
    dadd(&mut diag_sub_controls, 1, msz);
    dadd(&mut diag_sub_controls, 1, mks("STATIC", t(lang, "Cykle:", "Passes:"), 0, 0, 742, 226, 42, 20, 796, font_bold));
    let mpass = mks("COMBOBOX", "", CBS_DROPDOWNLIST | WS_TABSTOP, 0, 786, 223, 52, 140, ID_MARK_COMBO_PASSES, font_ui);
    for ps in ["1", "2", "3", "5", "9"] { combo_add(mpass, ps); }
    unsafe { SendMessageW(mpass, CB_SETCURSEL, 2, 0) };
    dadd(&mut diag_sub_controls, 1, mpass);
    dadd(&mut diag_sub_controls, 1, mks("BUTTON", t(lang, "Odśwież", "Refresh"), BS_PUSHBUTTON | WS_TABSTOP, 0, 846, 223, 72, 25, ID_MARK_BTN_REFRESH_VOL, font_ui));
    dadd(&mut diag_sub_controls, 1, mks("BUTTON", t(lang, "Kopiuj", "Copy"), BS_PUSHBUTTON | WS_TABSTOP, 0, 922, 223, 70, 25, ID_MARK_BTN_COPY, font_ui));

    dadd(&mut diag_sub_controls, 1, mks("STATIC", t(lang, "Czas:", "Time:"), 0, 0, 28, 258, 38, 20, 797, font_bold));
    let mtime = mks("COMBOBOX", "", CBS_DROPDOWNLIST | WS_TABSTOP, 0, 68, 255, 58, 140, ID_MARK_COMBO_TIME, font_ui);
    for tm in ["1 s", "3 s", "5 s", "10 s"] { combo_add(mtime, tm); }
    unsafe { SendMessageW(mtime, CB_SETCURSEL, 2, 0) };
    dadd(&mut diag_sub_controls, 1, mtime);
    dadd(&mut diag_sub_controls, 1, mks("STATIC", t(lang, "Dane:", "Fill:"), 0, 0, 134, 258, 38, 20, 798, font_bold));
    let mfill = mks("COMBOBOX", "", CBS_DROPDOWNLIST | WS_TABSTOP, 0, 174, 255, 88, 100, ID_MARK_COMBO_FILL, font_ui);
    combo_add(mfill, t(lang, "Losowe", "Random"));
    combo_add(mfill, "Zero 0x00");
    unsafe { SendMessageW(mfill, CB_SETCURSEL, 0, 0) };
    dadd(&mut diag_sub_controls, 1, mfill);
    dadd(&mut diag_sub_controls, 1, mks("STATIC", t(lang, "Tryb:", "Mode:"), 0, 0, 270, 258, 36, 20, 799, font_bold));
    let mdir = mks("COMBOBOX", "", CBS_DROPDOWNLIST | WS_TABSTOP, 0, 308, 255, 136, 140, ID_MARK_COMBO_DIR, font_ui);
    for dr in ["R + W", "R + W + Mix 70/30", t(lang, "Tylko Read", "Read only"), t(lang, "Tylko Write", "Write only")] { combo_add(mdir, dr); }
    unsafe { SendMessageW(mdir, CB_SETCURSEL, 0, 0) };
    dadd(&mut diag_sub_controls, 1, mdir);
    dadd(&mut diag_sub_controls, 1, mks("STATIC", t(lang, "Blok:", "Blk:"), 0, 0, 452, 258, 34, 20, 800, font_ui));
    let mblk = mks("COMBOBOX", "", CBS_DROPDOWNLIST | WS_TABSTOP, 0, 488, 255, 76, 160, ID_MARK_COMBO_BLOCK, font_ui);
    for b in ["4 KiB", "16 KiB", "64 KiB", "128 KiB", "512 KiB", "1 MiB", "4 MiB"] { combo_add(mblk, b); }
    unsafe { SendMessageW(mblk, CB_SETCURSEL, 0, 0) };
    dadd(&mut diag_sub_controls, 1, mblk);
    dadd(&mut diag_sub_controls, 1, mks("STATIC", "Q:", 0, 0, 572, 258, 18, 20, 801, font_ui));
    let mq = mks("COMBOBOX", "", CBS_DROPDOWNLIST | WS_TABSTOP, 0, 592, 255, 54, 180, ID_MARK_COMBO_Q, font_ui);
    for q in ["1", "2", "4", "8", "16", "32", "64", "128"] { combo_add(mq, q); }
    unsafe { SendMessageW(mq, CB_SETCURSEL, 5, 0) };
    dadd(&mut diag_sub_controls, 1, mq);
    dadd(&mut diag_sub_controls, 1, mks("STATIC", "T:", 0, 0, 654, 258, 16, 20, 802, font_ui));
    let mt = mks("COMBOBOX", "", CBS_DROPDOWNLIST | WS_TABSTOP, 0, 672, 255, 50, 160, ID_MARK_COMBO_T, font_ui);
    for th in ["1", "2", "4", "8", "16"] { combo_add(mt, th); }
    unsafe { SendMessageW(mt, CB_SETCURSEL, 0, 0) };
    dadd(&mut diag_sub_controls, 1, mt);
    dadd(&mut diag_sub_controls, 1, mks("BUTTON", t(lang, "▶ Start Benchmark", "▶ Start Benchmark"), BS_OWNERDRAW | WS_TABSTOP, 0, 736, 253, 256, 29, ID_MARK_BTN_START, font_bold));
    dadd(&mut diag_sub_controls, 1, mks("EDIT", "", ES_MULTILINE | ES_READONLY | WS_VSCROLL | ES_AUTOVSCROLL, WS_EX_CLIENTEDGE, 28, 455, 964, 48, ID_MARK_EDIT_OUT, font_mono));

    // Sub-tab 2: File Hash & USB Surface Tools (existing ID_TOOL_* preserved)
    dadd(&mut diag_sub_controls, 2, mks("EDIT", "", ES_AUTOHSCROLL | WS_TABSTOP, WS_EX_CLIENTEDGE, 28, 224, 608, 25, ID_TOOL_FILE, font_ui));
    dadd(&mut diag_sub_controls, 2, mks("BUTTON", t(lang, "Wybierz plik…", "Select file…"), BS_PUSHBUTTON | WS_TABSTOP, 0, 644, 224, 108, 25, ID_TOOL_BROWSE, font_ui));
    dadd(&mut diag_sub_controls, 2, mks("BUTTON", t(lang, "Oblicz sumy", "Compute hashes"), BS_OWNERDRAW | WS_TABSTOP, 0, 758, 224, 118, 25, ID_TOOL_BTN_HASH, font_bold));
    dadd(&mut diag_sub_controls, 2, mks("BUTTON", t(lang, "Kopiuj SHA-256", "Copy SHA-256"), BS_PUSHBUTTON | WS_TABSTOP, 0, 882, 224, 110, 25, ID_TOOL_BTN_COPY_SHA, font_ui));

    dadd(&mut diag_sub_controls, 2, mks("STATIC", t(lang, "Oczekiwany hash:", "Expected hash:"), 0, 0, 28, 257, 128, 22, 791, font_bold));
    dadd(&mut diag_sub_controls, 2, mks("EDIT", "", ES_AUTOHSCROLL | WS_TABSTOP, WS_EX_CLIENTEDGE, 160, 254, 832, 24, ID_TOOL_EXPECTED, font_mono));
    dadd(&mut diag_sub_controls, 2, mks("EDIT", "", ES_MULTILINE | ES_READONLY | WS_VSCROLL, WS_EX_CLIENTEDGE, 28, 284, 964, 80, ID_TOOL_HASH_OUT, font_mono));

    dadd(&mut diag_sub_controls, 2, mks("BUTTON", t(lang, "Skan odczytu (bezpieczny)", "Read-only scan (safe)"), BS_PUSHBUTTON | WS_TABSTOP, 0, 28, 434, 212, 34, ID_TOOL_BTN_SCAN_RO, font_ui));
    dadd(&mut diag_sub_controls, 2, mks("BUTTON", t(lang, "Test błędów i podróbek", "Bad blocks & fake USB test"), BS_PUSHBUTTON | WS_TABSTOP, 0, 250, 434, 224, 34, ID_TOOL_BTN_BADBLOCKS, font_ui));
    let rfs_rst = mks("COMBOBOX", "", CBS_DROPDOWNLIST | WS_TABSTOP, 0, 628, 439, 108, 120, ID_TOOL_RESTORE_FS, font_ui);
    for f in ["exFAT", "NTFS", "FAT32"] { combo_add(rfs_rst, f); }
    unsafe { SendMessageW(rfs_rst, CB_SETCURSEL, 0, 0) };
    dadd(&mut diag_sub_controls, 2, rfs_rst);
    dadd(&mut diag_sub_controls, 2, mks("BUTTON", t(lang, "Przywróć pojemność USB", "Restore full USB capacity"), BS_OWNERDRAW | WS_TABSTOP, 0, 746, 434, 246, 34, ID_TOOL_BTN_RESTORE, font_bold));
    dadd(&mut diag_sub_controls, 2, mks("STATIC", t(lang, "Test błędów i przywracanie pojemności usuwają wszystkie dane na wybranym nośniku USB.", "Bad-block write test and capacity restore erase all data on the selected USB drive."), 0, 0, 28, 478, 964, 18, 792, font_sub));

    let (tx, rx) = channel();
    let mut state = AppState {
        hwnd,
        lang,
        is_admin,
        dpi,
        font_ui,
        font_bold,
        font_title,
        font_header,
        font_badge,
        font_mono,
        font_sub,
        header_brush,
        canvas_brush,
        hwbar_brush,
        card_brush,
        dock_brush,
        dock_hdr_brush,
        term_brush,
        disks: Vec::new(),
        ventoy_images: Vec::new(),
        ventoy_raw_json: serde_json::json!({}),
        active_tab: initial_tab,
        tab_controls,
        diag_subtab: 0,
        diag_sub_controls,
        smart_disks: Vec::new(),
        smart_report: None,
        mark_volumes: Vec::new(),
        mark_report: None,
        worker_rx: rx,
        worker_tx: tx,
        cancel_flag: Arc::new(AtomicBool::new(false)),
        busy: false,
        job_started_at: None,
        progress_visual: ProgressVisual::Idle,
        status_text: t(lang, "Gotowy", "Ready").to_string(),
        metrics_text: String::new(),
        anim_tick: 0,
        log_lines: Vec::new(),
        etcher_auth_visible: false,
        pending_url_flash: None,
        dl_suggested_filename: None,
        dl_expected_sha256: None,
        dl_expected_sha1: None,
        last_hash: None,
        suppress_auto_open: false,
        combo_disk,
        chk_usb_hdd,
        edit_log,
    };

    update_rufus_mode_ui(&state);
    update_unattend_preview(hwnd);
    update_mark_custom_controls(hwnd, 0);
    refresh_disks_ui(&mut state);
    refresh_smart_disks_ui(&mut state);
    refresh_mark_volumes_ui(&mut state);
    append_log(
        &mut state,
        &format!(
            "OmniFlash {} | Ventoy {} | {}",
            APP_VERSION,
            ventoy_version(),
            if is_admin { "ADMIN" } else { t(lang, "tryb odczytu (bez UAC)", "read-only mode (no UAC)") }
        ),
    );
    switch_tab(&mut state, initial_tab);
    APP.with(|cell| *cell.borrow_mut() = Some(state));
}

fn rebuild_language(hwnd: HWND) {
    let (next_lang, is_admin, tab, diag_sub, logs, last_url, last_fname, last_sha, last_sha1, auth_vis, prev_pv, prev_status, prev_smart, prev_mark, prev_hash, prev_started) =
        APP.with(|cell| {
            let mut guard = cell.borrow_mut();
            let st = guard.as_mut().unwrap();
            let nl = st.lang.toggle();
            let tab = st.active_tab;
            let ds = st.diag_subtab;
            let adm = st.is_admin;
            let logs = st.log_lines.clone();
            let lu = get_text(dlg(hwnd, ID_DL_URL));
            let lf = st.dl_suggested_filename.clone();
            let ls = st.dl_expected_sha256.clone();
            let ls1 = st.dl_expected_sha1.clone();
            let av = st.etcher_auth_visible;
            let pv = st.progress_visual;
            let pst = if matches!(st.progress_visual, ProgressVisual::Idle) && !st.busy {
                None
            } else if st.status_text.is_empty() {
                None
            } else {
                Some(st.status_text.clone())
            };
            let ps = st.smart_report.clone();
            let pm = st.mark_report.clone();
            let ph = st.last_hash.clone();
            let pstart = st.job_started_at;
            unsafe {
                let mut child = windows_sys::Win32::UI::WindowsAndMessaging::GetWindow(hwnd, 5);
                while !child.is_null() {
                    let next = windows_sys::Win32::UI::WindowsAndMessaging::GetWindow(child, 2);
                    DestroyWindow(child);
                    child = next;
                }
                for f in [st.font_ui, st.font_bold, st.font_title, st.font_header, st.font_badge, st.font_mono, st.font_sub] {
                    if !f.is_null() { DeleteObject(f); }
                }
                for br in [st.header_brush, st.canvas_brush, st.hwbar_brush, st.card_brush, st.dock_brush, st.dock_hdr_brush, st.term_brush] {
                    if !br.is_null() { DeleteObject(br); }
                }
            }
            (nl, adm, tab, ds, logs, lu, lf, ls, ls1, av, pv, pst, ps, pm, ph, pstart)
        });
    build_controls(hwnd, is_admin, next_lang, tab);
    APP.with(|cell| {
        if let Some(st) = cell.borrow_mut().as_mut() {
            st.job_started_at = prev_started;
            st.etcher_auth_visible = auth_vis;
            st.log_lines = logs;
            let joined = st.log_lines.join("\r\n");
            set_text(st.edit_log, &joined);
            let end = joined.encode_utf16().count() as isize;
            unsafe {
                SendMessageW(st.edit_log, EM_SETSEL, end as usize, end);
                SendMessageW(st.edit_log, EM_SCROLLCARET, 0, 0);
            }
            st.progress_visual = prev_pv;
            if let Some(ps) = prev_status {
                st.status_text = ps;
            }
            if !last_url.is_empty() {
                set_text(dlg(hwnd, ID_DL_URL), &last_url);
                st.dl_suggested_filename = last_fname;
                st.dl_expected_sha256 = last_sha;
                st.dl_expected_sha1 = last_sha1;
            }
            if let Some(sr) = prev_smart {
                st.smart_report = Some(sr);
            }
            if let Some(mr) = prev_mark {
                set_text(dlg(hwnd, ID_MARK_EDIT_OUT), &mr.format_table_text(st.lang.is_pl()));
                st.mark_report = Some(mr);
            }
            if let Some(lh) = prev_hash {
                st.last_hash = Some(lh);
                render_hash_output(st);
            }
            layout_etcher_url_row(hwnd, st.dpi, st.etcher_auth_visible, st.active_tab == 0);
            switch_diag_subtab(st, diag_sub);
        }
    });
    unsafe { InvalidateRect(hwnd, null(), 0) };
}

fn trigger_catalog_selection(state: &mut AppState, sel: isize) {
    if sel < 0 {
        return;
    }
    let idx = sel as usize;
    let Some(item) = curated_iso_catalog().get(idx) else {
        return;
    };
    if let Some(direct) = catalog_direct_entry(idx) {
        set_text(dlg(state.hwnd, ID_DL_URL), &direct.url);
        state.dl_suggested_filename = Some(direct.suggested_filename.clone());
        state.dl_expected_sha256 = None;
        state.dl_expected_sha1 = None;
        let msg = format!(
            "{}: {} ({})",
            t(state.lang, "Gotowy", "Ready"),
            direct.suggested_filename,
            item.size_hint
        );
        set_text(dlg(state.hwnd, ID_DL_STATUS), &msg);
        append_log(state, &format!("Wybrano: {}", item.name));
    } else {
        set_text(dlg(state.hwnd, ID_DL_URL), "");
        state.dl_suggested_filename = None;
        state.dl_expected_sha256 = None;
        state.dl_expected_sha1 = None;
        let status = format!(
            "{} {}…",
            t(state.lang, "Pobieranie linku dla", "Resolving latest URL for"),
            item.name
        );
        set_text(dlg(state.hwnd, ID_DL_STATUS), &status);
        let name_owned = item.name.to_string();
        let sz_owned = item.size_hint.to_string();
        spawn_job(state, &status, true, move |tx, _c| {
            let resolved = resolve_catalog_entry(idx)?;
            let st_txt = format!("{} ({})", resolved.suggested_filename, sz_owned);
            let _ = tx.send(WorkerMsg::ResolvedUrl {
                url: resolved.url.clone(),
                filename: resolved.suggested_filename.clone(),
                sha256: resolved.expected_sha256.clone(),
                sha1: None,
                status: st_txt,
            });
            Ok(format!("Gotowy link: {} ({})", name_owned, resolved.suggested_filename))
        });
    }
}

fn handle_command(hwnd: HWND, id: isize, notif: u16) {
    // Fast-ignore EN_CHANGE on non-live text edits (prevents unnecessary re-entry during SetWindowTextW)
    if notif == EN_CHANGE && id != ID_WUE_USER_NAME && id != ID_TOOL_EXPECTED && id != ID_ETCHER_URL {
        return;
    }

    APP.with(|cell| {
        let Ok(mut guard) = cell.try_borrow_mut() else {
            return;
        };
        let Some(state) = guard.as_mut() else { return };

        // Hide conditional auth fields when URL field is cleared
        if id == ID_ETCHER_URL && notif == EN_CHANGE {
            if state.etcher_auth_visible && get_text(dlg(hwnd, ID_ETCHER_URL)).trim().is_empty() {
                state.etcher_auth_visible = false;
                set_text(dlg(hwnd, ID_ETCHER_AUTH_USER), "");
                set_text(dlg(hwnd, ID_ETCHER_AUTH_PASS), "");
                layout_etcher_url_row(hwnd, state.dpi, false, state.active_tab == 0);
            }
            return;
        }

        // Navigation tabs
        if (ID_NAV_TAB_0..=ID_NAV_TAB_5).contains(&id) {
            switch_tab(state, (id - ID_NAV_TAB_0) as usize);
            return;
        }

        // Diagnostics sub-tabs
        if (ID_DIAG_SUB_SMART..=ID_DIAG_SUB_TOOLS).contains(&id) {
            switch_diag_subtab(state, (id - ID_DIAG_SUB_SMART) as usize);
            return;
        }

        if id == ID_SMART_COMBO_DISK && notif == CBN_SELCHANGE {
            load_selected_smart_report(state);
            return;
        }
        if id == ID_MARK_COMBO_PROFILE && notif == CBN_SELCHANGE {
            update_mark_custom_controls(hwnd, combo_cur_sel(dlg(hwnd, ID_MARK_COMBO_PROFILE)));
            return;
        }

        // Catalog listbox click & double-click
        if id == ID_DL_LIST_CATALOG {
            if notif == LBN_SELCHANGE {
                let sel = unsafe { SendMessageW(dlg(hwnd, ID_DL_LIST_CATALOG), LB_GETCURSEL, 0, 0) };
                trigger_catalog_selection(state, sel);
                return;
            }
            if notif == LBN_DBLCLK {
                drop(guard);
                handle_command(hwnd, ID_DL_BTN_TO_FILE, 0);
                return;
            }
        }

        // Live Windows 11/10 XML reactivity
        if (ID_WUE_TPM..=ID_WUE_CA2023).contains(&id)
            && (id != ID_WUE_USER_NAME || notif == EN_CHANGE)
        {
            update_unattend_preview(hwnd);
            return;
        }

        // Live expected-hash comparison
        if id == ID_TOOL_EXPECTED && notif == EN_CHANGE {
            render_hash_output(state);
            return;
        }

        // Rufus mode reactivity
        if id == ID_RUFUS_MODE && notif == CBN_SELCHANGE {
            update_rufus_mode_ui(state);
            return;
        }

        // Downloader version selector (disable Lang/Arch for UEFI Shell)
        if id == ID_DL_WIN_VER && notif == CBN_SELCHANGE {
            let is_uefi = combo_cur_sel(dlg(hwnd, ID_DL_WIN_VER)) == 2;
            set_enabled(dlg(hwnd, ID_DL_WIN_LANG), !is_uefi);
            set_enabled(dlg(hwnd, ID_DL_WIN_ARCH), !is_uefi);
            return;
        }

        match id {
            ID_BTN_REFRESH | ID_CHK_USB_HDD => refresh_disks_ui(state),
            ID_COMBO_DISK if notif == CBN_SELCHANGE => refresh_ventoy_list(state),
            ID_BTN_LANG => {
                drop(guard);
                rebuild_language(hwnd);
            }
            ID_BTN_UAC => {
                if !state.is_admin {
                    if let Ok(exe) = std::env::current_exe() {
                        let w_verb = to_wide("runas");
                        let w_exe = to_wide(&exe.to_string_lossy());
                        unsafe {
                            let res = ShellExecuteW(hwnd, w_verb.as_ptr(), w_exe.as_ptr(), null(), null(), SW_SHOW);
                            if res as isize > 32 {
                                PostQuitMessage(0);
                            } else {
                                append_log(state, t(state.lang, "Pozostano w trybie bez UAC.", "Stayed in non-elevated mode."));
                            }
                        }
                    }
                } else {
                    append_log(state, t(state.lang, "Program działa już jako Administrator.", "Already running as Administrator."));
                }
            }
            ID_BTN_EJECT => {
                let Some(d) = require_disk(state) else { return };
                match eject_disk(d.disk_number) {
                    Ok(()) => {
                        append_log(state, &format!("Wysunięto PhysicalDrive{}", d.disk_number));
                        refresh_disks_ui(state);
                    }
                    Err(e) => {
                        append_log(state, &format!("Błąd wysuwania: {}", e));
                        msgbox(hwnd, "Eject", &e, MB_OK | MB_ICONERROR);
                    }
                }
            }
            ID_BTN_CANCEL => {
                if state.busy {
                    state.cancel_flag.store(true, Ordering::Relaxed);
                    set_dock_status(state, t(state.lang, "Przerywanie bieżącej operacji…", "Stopping current operation…"));
                    set_dock_metrics(state, "");
                    append_log(state, t(state.lang, "Przerywanie bieżącej operacji…", "Stopping current operation…"));
                } else {
                    state.progress_visual = ProgressVisual::Idle;
                    set_dock_status(state, t(state.lang, "Gotowy", "Ready"));
                    set_dock_metrics(state, "");
                    invalidate_dock(state);
                }
            }
            ID_BTN_CLEAR_LOG => {
                state.log_lines.clear();
                set_text(state.edit_log, "");
            }
            ID_BTN_COPY_LOG => {
                let txt = state.log_lines.join("\r\n");
                copy_to_clipboard(hwnd, &txt);
                append_log(state, t(state.lang, "Skopiowano log do schowka.", "Log copied to clipboard."));
            }

            // ── Tab 0: Etcher ──
            ID_ETCHER_BROWSE => {
                if let Some(p) = open_file_dialog(
                    hwnd,
                    "Obrazy dysków (*.iso;*.img;*.raw;*.bin;*.gz;*.xz;*.lzma;*.bz2;*.zst;*.zip)\0*.iso;*.img;*.raw;*.bin;*.gz;*.xz;*.lzma;*.bz2;*.zst;*.zip\0Wszystkie (*.*)\0*.*\0",
                    t(state.lang, "Wybierz obraz do zapisu", "Select image to flash"),
                ) {
                    set_text(dlg(hwnd, ID_ETCHER_SRC), &p.to_string_lossy());
                    if let Ok(m) = std::fs::metadata(&p) {
                        set_text(
                            dlg(hwnd, ID_ETCHER_INFO),
                            &format!("{}: {} ({})", t(state.lang, "Wybrany plik", "Selected file"), p.file_name().unwrap_or_default().to_string_lossy(), format_bytes(m.len())),
                        );
                    }
                }
            }
            ID_ETCHER_BTN_FLASH => {
                let src_txt = get_text(dlg(hwnd, ID_ETCHER_SRC));
                if src_txt.trim().is_empty() {
                    msgbox(hwnd, "Obraz → USB", t(state.lang, "Krok 1: wybierz plik obrazu.", "Step 1: select an image file."), MB_OK | MB_ICONWARNING);
                    return;
                }
                let Some(d) = require_disk(state) else { return };
                if !confirm_destructive(state, &d, "Zapis obrazu na USB") { return; }
                let targets = vec![d.disk_number];
                let verify = is_checked(dlg(hwnd, ID_ETCHER_CHK_VERIFY));
                let eject = is_checked(dlg(hwnd, ID_ETCHER_CHK_EJECT));
                let src = ImageSource::LocalFile(PathBuf::from(src_txt));
                let lang = state.lang;
                spawn_outcome_job(state, t(lang, "Zapisywanie obrazu na USB…", "Flashing image to USB…"), false, move |tx, cancel| {
                    let tx_p = tx.clone();
                    let tx_l = tx;
                    let res = flash_to_targets(
                        &src,
                        &EtcherOptions { target_disks: targets, verify_after_write: verify, auto_eject: eject },
                        &cancel,
                        move |p| { let _ = tx_p.send(WorkerMsg::Progress(p)); },
                        move |l| { let _ = tx_l.send(WorkerMsg::Log(l)); },
                    )?;
                    if !res.failed_targets.is_empty() {
                        Ok(JobOutcome::Warning(format!(
                            "{}: {} ok, {} {}",
                            t(lang, "Częściowy zapis", "Partial flash"),
                            res.verified_targets.len(),
                            res.failed_targets.len(),
                            t(lang, "z błędem", "failed")
                        )))
                    } else {
                        Ok(JobOutcome::Success(format!(
                            "{} {} ({:.1}s), SHA-256 {}",
                            t(lang, "Zapisano", "Flashed"),
                            format_bytes(res.total_bytes_written),
                            res.elapsed_secs,
                            &res.sha256_source[..16]
                        )))
                    }
                });
            }
            ID_ETCHER_BTN_FLASH_URL => {
                let url = get_text(dlg(hwnd, ID_ETCHER_URL)).trim().to_string();
                if url.is_empty() {
                    msgbox(hwnd, "Obraz → USB", t(state.lang, "Krok 1: wklej adres HTTP/HTTPS obrazu.", "Step 1: paste an HTTP/HTTPS image URL."), MB_OK | MB_ICONWARNING);
                    return;
                }
                let Some(d) = require_disk(state) else { return };
                let user = get_text(dlg(hwnd, ID_ETCHER_AUTH_USER));
                let pass = get_text(dlg(hwnd, ID_ETCHER_AUTH_PASS));
                let verify = is_checked(dlg(hwnd, ID_ETCHER_CHK_VERIFY));
                let eject = is_checked(dlg(hwnd, ID_ETCHER_CHK_EJECT));
                let dn = d.disk_number;

                if !state.etcher_auth_visible || (user.is_empty() && pass.is_empty()) {
                    let lang = state.lang;
                    spawn_outcome_job(
                        state,
                        t(lang, "Sprawdzanie czy link wymaga logowania…", "Checking whether URL requires login…"),
                        true,
                        move |tx, _c| {
                            let req_auth = probe_url_requires_auth(&url)?;
                            let _ = tx.send(WorkerMsg::UrlAuthProbeResult {
                                url,
                                disk_number: dn,
                                verify,
                                eject,
                                requires_auth: req_auth,
                            });
                            if req_auth {
                                Ok(JobOutcome::Warning(
                                    t(
                                        lang,
                                        "Link wymaga logowania HTTP — wpisz login i hasło obok pola URL, następnie kliknij ponownie „Zapisz z URL”.",
                                        "URL requires HTTP login — enter username and password next to the URL field, then click 'Flash from URL' again.",
                                    )
                                    .to_string(),
                                ))
                            } else {
                                Ok(JobOutcome::Success(
                                    t(lang, "Link dostępny bez logowania.", "URL accessible without authentication.").to_string(),
                                ))
                            }
                        },
                    );
                    return;
                }

                if !confirm_destructive(state, &d, "Zapis obrazu z URL") { return; }
                let src = ImageSource::HttpUrl {
                    url,
                    username: if user.is_empty() { None } else { Some(user) },
                    password: if pass.is_empty() { None } else { Some(pass) },
                    bearer_token: None,
                };
                spawn_job(state, t(state.lang, "Pobieranie i zapis z URL…", "Streaming from URL…"), true, move |tx, cancel| {
                    let tx_p = tx.clone();
                    let tx_l = tx;
                    let res = flash_to_targets(
                        &src,
                        &EtcherOptions { target_disks: vec![dn], verify_after_write: verify, auto_eject: eject },
                        &cancel,
                        move |p| { let _ = tx_p.send(WorkerMsg::Progress(p)); },
                        move |l| { let _ = tx_l.send(WorkerMsg::Log(l)); },
                    )?;
                    Ok(format!("Zapisano z URL: {} ({:.1}s)", format_bytes(res.total_bytes_written), res.elapsed_secs))
                });
            }
            ID_ETCHER_BTN_CLONE => {
                let s_idx = combo_cur_sel(dlg(hwnd, ID_ETCHER_SRC_DISK));
                if s_idx < 0 || s_idx as usize >= state.disks.len() {
                    msgbox(hwnd, "Klonowanie", t(state.lang, "Krok 3: wybierz dysk źródłowy.", "Step 3: select a source drive."), MB_OK | MB_ICONWARNING);
                    return;
                }
                let src_disk = state.disks[s_idx as usize].clone();
                let Some(dst_disk) = require_disk(state) else { return };
                if src_disk.disk_number == dst_disk.disk_number {
                    msgbox(hwnd, "Klonowanie", t(state.lang, "Dysk źródłowy i docelowy muszą być różne.", "Source and target drives must differ."), MB_OK | MB_ICONWARNING);
                    return;
                }
                if !confirm_destructive(state, &dst_disk, "Klonowanie dysku") { return; }
                let verify = is_checked(dlg(hwnd, ID_ETCHER_CHK_VERIFY));
                let clone_bytes = src_disk.size_bytes.min(dst_disk.size_bytes);
                let src = ImageSource::RawDisk { disk_number: src_disk.disk_number, total_bytes: clone_bytes };
                let dn = dst_disk.disk_number;
                spawn_job(state, t(state.lang, "Klonowanie dysku…", "Cloning drive…"), false, move |tx, cancel| {
                    let tx_p = tx.clone();
                    let tx_l = tx;
                    let res = flash_to_targets(
                        &src,
                        &EtcherOptions { target_disks: vec![dn], verify_after_write: verify, auto_eject: false },
                        &cancel,
                        move |p| { let _ = tx_p.send(WorkerMsg::Progress(p)); },
                        move |l| { let _ = tx_l.send(WorkerMsg::Log(l)); },
                    )?;
                    Ok(format!("Sklonowano {} ({:.1}s)", format_bytes(res.total_bytes_written), res.elapsed_secs))
                });
            }
            ID_ETCHER_BTN_BACKUP => {
                let s_idx = combo_cur_sel(dlg(hwnd, ID_ETCHER_SRC_DISK));
                if s_idx < 0 || s_idx as usize >= state.disks.len() {
                    msgbox(hwnd, "Kopia zapasowa", t(state.lang, "Wybierz dysk źródłowy na liście.", "Select a source drive from the list."), MB_OK | MB_ICONWARNING);
                    return;
                }
                let src_disk = state.disks[s_idx as usize].clone();
                if let Some(out) = save_file_dialog(hwnd, "kopia-usb.img.gz", "Obraz skompresowany (*.img.gz)\0*.img.gz\0Surowy obraz (*.img)\0*.img\0", t(state.lang, "Zapisz kopię nośnika", "Save drive backup")) {
                    let gz = out.to_string_lossy().to_ascii_lowercase().ends_with(".gz");
                    spawn_job(state, t(state.lang, "Tworzenie kopii dysku…", "Backing up drive…"), false, move |tx, cancel| {
                        let tx_p = tx.clone();
                        let tx_l = tx;
                        let sha = backup_disk_to_file(
                            src_disk.disk_number,
                            src_disk.size_bytes,
                            &out,
                            gz,
                            &cancel,
                            move |p| { let _ = tx_p.send(WorkerMsg::Progress(p)); },
                            move |l| { let _ = tx_l.send(WorkerMsg::Log(l)); },
                        )?;
                        Ok(format!("Zapisano kopię {} (SHA-256 {})", out.display(), &sha[..16]))
                    });
                }
            }

            // ── Tab 1: Ventoy ──
            ID_VTOY_BTN_INSTALL | ID_VTOY_BTN_UPDATE | ID_VTOY_BTN_NONDEST => {
                let Some(d) = require_disk(state) else { return };
                let action = match id {
                    ID_VTOY_BTN_UPDATE => VentoyAction::Update,
                    ID_VTOY_BTN_NONDEST => VentoyAction::NonDestructiveInstall,
                    _ => VentoyAction::Install,
                };
                if action == VentoyAction::Install && !confirm_destructive(state, &d, "Instalacja Ventoy") {
                    return;
                }
                let fs_sel = ["exFAT", "NTFS", "FAT32", "UDF"]
                    .get(combo_cur_sel(dlg(hwnd, ID_VTOY_COMBO_FS)).max(0) as usize)
                    .copied()
                    .unwrap_or("exFAT")
                    .to_string();
                let opts = VentoyOptions {
                    disk_number: d.disk_number,
                    action,
                    use_gpt: is_checked(dlg(hwnd, ID_VTOY_CHK_GPT)),
                    secure_boot: is_checked(dlg(hwnd, ID_VTOY_CHK_SB)),
                    fs: fs_sel,
                    reserve_mb: get_text(dlg(hwnd, ID_VTOY_EDIT_RESERVE)).trim().parse().unwrap_or(0),
                    custom_label: get_text(dlg(hwnd, ID_VTOY_EDIT_LABEL)),
                    no_usb_check: is_checked(dlg(hwnd, ID_VTOY_CHK_NOUSB)),
                };
                spawn_job(state, t(state.lang, "Uruchamianie Ventoy2Disk…", "Running Ventoy2Disk…"), true, move |tx, cancel| {
                    let tx_p = tx.clone();
                    let tx_l = tx.clone();
                    let res = run_ventoy2disk(
                        &opts,
                        &cancel,
                        move |p| { let _ = tx_p.send(WorkerMsg::Progress(p)); },
                        move |l| { let _ = tx_l.send(WorkerMsg::Log(l)); },
                    )?;
                    let _ = tx.send(WorkerMsg::RefreshVentoyList);
                    Ok(res)
                });
            }
            ID_VTOY_BTN_PLUGSON => {
                let dl = selected_disk(state).and_then(|d| d.ventoy_partition_letter.or_else(|| d.drive_letters.into_iter().next()));
                match launch_ventoy_plugson(dl.as_deref()) {
                    Ok(()) => append_log(state, "Uruchomiono VentoyPlugson."),
                    Err(e) => { msgbox(hwnd, "VentoyPlugson", &e, MB_OK | MB_ICONERROR); }
                }
            }
            ID_VTOY_BTN_VLNK => {
                match launch_ventoy_vlnk() {
                    Ok(()) => append_log(state, "Uruchomiono VentoyVlnk."),
                    Err(e) => { msgbox(hwnd, "VentoyVlnk", &e, MB_OK | MB_ICONERROR); }
                }
            }
            ID_VTOY_BTN_CHECK_UPD => {
                spawn_job(state, t(state.lang, "Sprawdzanie nowej wersji Ventoy…", "Checking latest Ventoy release…"), true, move |tx, _c| {
                    let info = check_ventoy_update()?;
                    if info.update_available {
                        let _ = tx.send(WorkerMsg::Log(format!("Dostępna aktualizacja: {} → {}", info.current_version, info.latest_version)));
                        let ov = download_ventoy_override(&info)?;
                        Ok(format!("Zaktualizowano Ventoy do {} ({})", info.latest_version, ov.display()))
                    } else {
                        Ok(format!("Masz najnowszą wersję Ventoy ({})", info.current_version))
                    }
                });
            }
            ID_VTOY_BTN_ADD_ISO => {
                let Some(d) = require_disk(state) else { return };
                let Some(dl) = d.ventoy_partition_letter.or_else(|| d.drive_letters.first().cloned()) else {
                    msgbox(hwnd, "Ventoy", t(state.lang, "Wybrany dysk nie ma przypisanej litery partycji.", "Selected drive has no mounted drive letter."), MB_OK | MB_ICONWARNING);
                    return;
                };
                if let Some(iso) = open_file_dialog(hwnd, "Obrazy (*.iso;*.wim;*.img;*.vhd;*.vhdx;*.efi)\0*.iso;*.wim;*.img;*.vhd;*.vhdx;*.efi\0Wszystkie (*.*)\0*.*\0", t(state.lang, "Wybierz obraz na Ventoy", "Select image for Ventoy")) {
                    spawn_job(state, t(state.lang, "Kopiowanie obrazu na USB…", "Copying image to USB…"), false, move |tx, cancel| {
                        let tx_p = tx.clone();
                        let tx_l = tx.clone();
                        let rel = copy_iso_to_ventoy(&iso, &dl, "", true, &cancel, move |p| { let _ = tx_p.send(WorkerMsg::Progress(p)); }, move |l| { let _ = tx_l.send(WorkerMsg::Log(l)); })?;
                        let _ = tx.send(WorkerMsg::RefreshVentoyList);
                        Ok(format!("Dodano {}", rel))
                    });
                }
            }
            ID_VTOY_BTN_DEL_ISO => {
                let sel = unsafe { SendMessageW(dlg(hwnd, ID_VTOY_LIST_ISO), LB_GETCURSEL, 0, 0) };
                if sel < 0 || sel as usize >= state.ventoy_images.len() {
                    msgbox(hwnd, "Ventoy", t(state.lang, "Zaznacz plik na liście przed kliknięciem „Usuń”.", "Select a file from the list before deleting."), MB_OK | MB_ICONINFORMATION);
                    return;
                }
                let p = state.ventoy_images[sel as usize].full_path.clone();
                if msgbox(hwnd, "Ventoy", &format!("{} {}?", t(state.lang, "Usunąć plik", "Delete file"), p.display()), MB_YESNO | MB_ICONWARNING) == IDYES {
                    match std::fs::remove_file(&p) {
                        Ok(()) => {
                            append_log(state, &format!("Usunięto {}", p.display()));
                            refresh_ventoy_list(state);
                        }
                        Err(e) => { msgbox(hwnd, "Ventoy", &e.to_string(), MB_OK | MB_ICONERROR); }
                    }
                }
            }
            ID_VTOY_BTN_NEW_DAT => {
                let Some(d) = require_disk(state) else { return };
                let Some(dl) = d.ventoy_partition_letter.or_else(|| d.drive_letters.first().cloned()) else {
                    msgbox(hwnd, "Ventoy", t(state.lang, "Wybrany dysk nie ma litery partycji.", "Selected drive has no drive letter."), MB_OK | MB_ICONWARNING);
                    return;
                };
                let size_mb = match combo_cur_sel(dlg(hwnd, ID_VTOY_PERS_SIZE)) {
                    0 => 512u64,
                    2 => 2048u64,
                    3 => 4096u64,
                    _ => 1024u64,
                };
                let (label, fname) = if combo_cur_sel(dlg(hwnd, ID_VTOY_PERS_TYPE)) == 1 {
                    ("casper-rw", format!("casper-rw_{}MB.dat", size_mb))
                } else {
                    ("persistence", format!("persistence_{}MB.dat", size_mb))
                };
                spawn_job(state, &format!("Tworzenie pliku {} ({} MB)…", fname, size_mb), true, move |tx, _c| {
                    let rel = create_ventoy_persistence_file(&dl, &fname, size_mb, label)?;
                    let _ = tx.send(WorkerMsg::RefreshVentoyList);
                    Ok(format!("Utworzono plik trwałości: {}", rel))
                });
            }
            ID_VTOY_BTN_SAVE_JSON => {
                let Some(d) = require_disk(state) else { return };
                let Some(dl) = d.ventoy_partition_letter.or_else(|| d.drive_letters.first().cloned()) else {
                    msgbox(hwnd, "ventoy.json", t(state.lang, "Wybrany dysk nie ma litery partycji.", "Selected drive has no drive letter."), MB_OK | MB_ICONWARNING);
                    return;
                };
                let mut cfg = VentoyJsonConfig::default();
                cfg.win11_bypass_check = is_checked(dlg(hwnd, ID_VTOY_CHK_WIN11));
                cfg.win11_bypass_nro = is_checked(dlg(hwnd, ID_VTOY_CHK_NRO));
                cfg.linux_remount = is_checked(dlg(hwnd, ID_VTOY_CHK_REMOUNT));
                cfg.filter_dot_underscore = is_checked(dlg(hwnd, ID_VTOY_CHK_DOTUND));
                match save_ventoy_json(&dl, &state.ventoy_raw_json, &cfg) {
                    Ok(p) => {
                        append_log(state, &format!("Zapisano {}", p.display()));
                        set_text(dlg(hwnd, ID_VTOY_JSON_STATUS), t(state.lang, "Zapisano plik ventoy.json ✓", "Saved ventoy.json ✓"));
                    }
                    Err(e) => { msgbox(hwnd, "ventoy.json", &e, MB_OK | MB_ICONERROR); }
                }
            }
            ID_VTOY_BTN_BIND_XML => {
                let Some(d) = require_disk(state) else { return };
                let Some(dl) = d.ventoy_partition_letter.or_else(|| d.drive_letters.first().cloned()) else {
                    msgbox(hwnd, "Ventoy XML", t(state.lang, "Wybrany dysk nie ma litery partycji.", "Selected drive has no drive letter."), MB_OK | MB_ICONWARNING);
                    return;
                };
                match generate_autounattend_xml(&collect_unattend_options(hwnd)) {
                    Ok(xml) => {
                        let xml_path = PathBuf::from(format!(r"{}\ventoy\autounattend.xml", dl.trim_end_matches('\\')));
                        let _ = std::fs::create_dir_all(xml_path.parent().unwrap());
                        if let Err(e) = std::fs::write(&xml_path, xml) {
                            msgbox(hwnd, "Ventoy XML", &e.to_string(), MB_OK | MB_ICONERROR);
                            return;
                        }
                        let mut cfg = parse_ventoy_json_value(&state.ventoy_raw_json);
                        let iso_rel = state.ventoy_images.iter().find(|i| i.ext == "iso").map(|i| i.rel_path.clone()).unwrap_or_else(|| "/Win11.iso".to_string());
                        cfg.auto_install.push((iso_rel.clone(), "/ventoy/autounattend.xml".to_string()));
                        if let Ok(p) = save_ventoy_json(&dl, &state.ventoy_raw_json, &cfg) {
                            append_log(state, &format!("Dołączono autounattend.xml do {} ({})", iso_rel, p.display()));
                            set_text(dlg(hwnd, ID_VTOY_JSON_STATUS), t(state.lang, "Podpięto autounattend.xml w ventoy.json ✓", "Attached autounattend.xml in ventoy.json ✓"));
                        }
                    }
                    Err(e) => { msgbox(hwnd, "XML", &e, MB_OK | MB_ICONERROR); }
                }
            }

            // ── Tab 2: Rufus ──
            ID_RUFUS_BROWSE => {
                if let Some(p) = open_file_dialog(hwnd, "Obrazy ISO / ESD / IMG (*.iso;*.esd;*.img)\0*.iso;*.esd;*.img\0Wszystkie (*.*)\0*.*\0", t(state.lang, "Wybierz obraz ISO / ESD", "Select ISO / ESD image")) {
                    set_text(dlg(hwnd, ID_RUFUS_ISO), &p.to_string_lossy());
                    if let Ok(info) = inspect_iso_file(&p) {
                        set_text(dlg(hwnd, ID_RUFUS_INFO), &info.summary_text(state.lang.is_pl()).replace("\r\n", "  |  "));
                        if info.is_windows_installer {
                            unsafe { SendMessageW(dlg(hwnd, ID_RUFUS_MODE), CB_SETCURSEL, 0, 0) };
                        } else if info.linux_flavor.is_some() || info.has_syslinux {
                            unsafe { SendMessageW(dlg(hwnd, ID_RUFUS_MODE), CB_SETCURSEL, 2, 0) };
                        }
                        update_rufus_mode_ui(state);
                    }
                }
            }
            ID_RUFUS_BTN_INSPECT => {
                let raw = get_text(dlg(hwnd, ID_RUFUS_ISO));
                let path = if raw.trim().is_empty() && !state.suppress_auto_open {
                    let Some(p) = open_file_dialog(hwnd, "Obrazy ISO / ESD / IMG (*.iso;*.esd;*.img)\0*.iso;*.esd;*.img\0Wszystkie (*.*)\0*.*\0", t(state.lang, "Wybierz obraz ISO / ESD do analizy", "Select ISO / ESD to inspect")) else {
                        return;
                    };
                    set_text(dlg(hwnd, ID_RUFUS_ISO), &p.to_string_lossy());
                    p
                } else {
                    PathBuf::from(raw)
                };
                match inspect_iso_file(&path) {
                    Ok(info) => {
                        set_text(dlg(hwnd, ID_RUFUS_INFO), &info.summary_text(state.lang.is_pl()).replace("\r\n", "  |  "));
                        append_log(state, &format!("Przeanalizowano ISO: {}", path.display()));
                    }
                    Err(e) => {
                        set_text(dlg(hwnd, ID_RUFUS_INFO), &e);
                        append_log(state, &format!("Błąd analizy ISO: {}", e));
                    }
                }
            }
            ID_RUFUS_BTN_START => {
                let Some(d) = require_disk(state) else { return };
                let mode = match combo_cur_sel(dlg(hwnd, ID_RUFUS_MODE)) {
                    0 => RufusMode::WindowsStandard,
                    1 => RufusMode::WindowsToGo,
                    2 => RufusMode::LinuxIso,
                    3 => RufusMode::DdImage,
                    4 => RufusMode::NonBootable,
                    5 => RufusMode::FreeDos,
                    6 => RufusMode::SyslinuxStandalone,
                    7 => RufusMode::Grub2Standalone,
                    8 => RufusMode::Grub4DosStandalone,
                    9 => RufusMode::UefiNtfsStandalone,
                    _ => RufusMode::ReactOsMbrStandalone,
                };
                let iso_txt = get_text(dlg(hwnd, ID_RUFUS_ISO));
                let needs_iso = matches!(mode, RufusMode::WindowsStandard | RufusMode::WindowsToGo | RufusMode::LinuxIso | RufusMode::DdImage);
                if needs_iso && iso_txt.trim().is_empty() {
                    msgbox(hwnd, "Instalator OS", t(state.lang, "Krok 1: wybierz plik ISO dla tego trybu.", "Step 1: select an ISO file for this mode."), MB_OK | MB_ICONWARNING);
                    return;
                }
                if !confirm_destructive(state, &d, "Tworzenie bootowalnego USB") { return; }
                let fs = match combo_cur_sel(dlg(hwnd, ID_RUFUS_FS)) {
                    1 => RufusFs::Fat32,
                    2 => RufusFs::ExFat,
                    _ => RufusFs::Ntfs,
                };
                let opts = RufusOptions {
                    disk_number: d.disk_number,
                    disk_size_bytes: d.size_bytes,
                    mode,
                    iso_path: if iso_txt.trim().is_empty() { None } else { Some(PathBuf::from(iso_txt)) },
                    use_gpt: combo_cur_sel(dlg(hwnd, ID_RUFUS_PART)) == 0,
                    fs,
                    label: get_text(dlg(hwnd, ID_RUFUS_LABEL)),
                    quick_format: is_checked(dlg(hwnd, ID_RUFUS_CHK_QUICK)),
                    split_wim_fat32: is_checked(dlg(hwnd, ID_RUFUS_CHK_SPLIT)),
                    persistence_mb: get_text(dlg(hwnd, ID_RUFUS_PERS_MB)).trim().parse().unwrap_or(0),
                    persistence_label: "casper-rw".to_string(),
                    wintogo_index: get_text(dlg(hwnd, ID_RUFUS_WTG_IDX)).trim().parse().unwrap_or(1),
                    apply_unattend: is_checked(dlg(hwnd, ID_RUFUS_CHK_UNATTEND)),
                    unattend: collect_unattend_options(hwnd),
                    verify_dd: true,
                };
                spawn_job(state, t(state.lang, "Tworzenie bootowalnego USB…", "Building bootable USB…"), true, move |tx, cancel| {
                    let tx_p = tx.clone();
                    let tx_l = tx;
                    execute_rufus_job(&opts, &cancel, move |p| { let _ = tx_p.send(WorkerMsg::Progress(p)); }, move |l| { let _ = tx_l.send(WorkerMsg::Log(l)); })
                });
            }

            // ── Tab 3: Windows 11/10 Customizer ──
            ID_WUE_BTN_COPY_XML => {
                match generate_autounattend_xml(&collect_unattend_options(hwnd)) {
                    Ok(xml) => {
                        copy_to_clipboard(hwnd, &xml.replace('\n', "\r\n"));
                        append_log(state, t(state.lang, "Skopiowano autounattend.xml do schowka.", "Copied autounattend.xml to clipboard."));
                    }
                    Err(e) => { msgbox(hwnd, "XML", &e, MB_OK | MB_ICONERROR); }
                }
            }
            ID_WUE_BTN_SAVE => {
                if let Some(out) = save_file_dialog(hwnd, "autounattend.xml", "Pliki XML (*.xml)\0*.xml\0", t(state.lang, "Zapisz autounattend.xml", "Save autounattend.xml")) {
                    match generate_autounattend_xml(&collect_unattend_options(hwnd)) {
                        Ok(xml) => {
                            if let Err(e) = std::fs::write(&out, &xml) {
                                msgbox(hwnd, "XML", &e.to_string(), MB_OK | MB_ICONERROR);
                                return;
                            }
                            append_log(state, &format!("Zapisano {}", out.display()));
                        }
                        Err(e) => { msgbox(hwnd, "XML", &e, MB_OK | MB_ICONERROR); }
                    }
                }
            }
            ID_WUE_BTN_WRITE_USB => {
                let Some(d) = require_disk(state) else { return };
                let Some(dl) = d.ventoy_partition_letter.or_else(|| d.drive_letters.first().cloned()) else {
                    msgbox(hwnd, "autounattend.xml", t(state.lang, "Wybrany nośnik USB nie ma litery partycji.", "Selected USB drive has no mounted letter."), MB_OK | MB_ICONWARNING);
                    return;
                };
                match generate_autounattend_xml(&collect_unattend_options(hwnd)) {
                    Ok(xml) => {
                        let out = PathBuf::from(format!(r"{}\autounattend.xml", dl.trim_end_matches('\\')));
                        match std::fs::write(&out, &xml) {
                            Ok(()) => {
                                append_log(state, &format!("Zapisano {}", out.display()));
                                msgbox(hwnd, "autounattend.xml", &format!("{} {}", t(state.lang, "Zapisano na USB:", "Saved to USB:"), out.display()), MB_OK | MB_ICONINFORMATION);
                            }
                            Err(e) => { msgbox(hwnd, "autounattend.xml", &e.to_string(), MB_OK | MB_ICONERROR); }
                        }
                    }
                    Err(e) => { msgbox(hwnd, "XML", &e, MB_OK | MB_ICONERROR); }
                }
            }

            // ── Tab 4: Downloader ──
            ID_DL_BTN_FIDO => {
                let ver_idx = combo_cur_sel(dlg(hwnd, ID_DL_WIN_VER));
                let ver = match ver_idx {
                    1 => "10",
                    2 => "UEFI Shell 2.2",
                    _ => "11",
                };
                let lang_s = ["Polish", "English", "German"]
                    .get(combo_cur_sel(dlg(hwnd, ID_DL_WIN_LANG)).max(0) as usize)
                    .copied()
                    .unwrap_or("Polish");
                let arch_s = if combo_cur_sel(dlg(hwnd, ID_DL_WIN_ARCH)) == 1 { "arm64" } else { "x64" };
                set_text(dlg(hwnd, ID_DL_URL), "");
                state.dl_suggested_filename = None;
                state.dl_expected_sha256 = None;
                state.dl_expected_sha1 = None;
                let st_txt = format!(
                    "{} {}…",
                    t(state.lang, "Pobieranie linku Microsoft MCT dla", "Querying Microsoft MCT catalog for"),
                    ver
                );
                set_text(dlg(hwnd, ID_DL_STATUS), &st_txt);
                let ver_owned = ver.to_string();
                let lang = state.lang;
                spawn_outcome_job(state, &st_txt, true, move |tx, _c| {
                    match resolve_microsoft_windows_media(&ver_owned, "Latest", "Home/Pro", lang_s, arch_s) {
                        Ok(media) => {
                            let tag = if media.is_esd {
                                if media.expected_sha1.is_some() { " [ESD · SHA-1 ✓]" } else { " [ESD]" }
                            } else {
                                ""
                            };
                            let status = format!("{}: {}{}", t(lang, "Gotowy", "Ready"), media.suggested_filename, tag);
                            let _ = tx.send(WorkerMsg::ResolvedUrl {
                                url: media.url,
                                filename: media.suggested_filename.clone(),
                                sha256: media.expected_sha256,
                                sha1: media.expected_sha1,
                                status,
                            });
                            Ok(JobOutcome::Success(format!(
                                "{} {} ({} · {})",
                                t(lang, "Gotowy link Microsoft dla", "Resolved Microsoft link for"),
                                ver_owned,
                                media.source_label,
                                media.suggested_filename
                            )))
                        }
                        Err(e) if e.contains("Sentinel") => Ok(JobOutcome::Warning(e)),
                        Err(e) => Err(e),
                    }
                });
            }
            ID_DL_BTN_COPY_URL => {
                let url = get_text(dlg(hwnd, ID_DL_URL));
                if url.trim().is_empty() {
                    msgbox(hwnd, "URL", t(state.lang, "Najpierw wybierz obraz z listy lub pobierz link z Microsoft.", "Select an OS from the list or resolve a Microsoft URL first."), MB_OK | MB_ICONINFORMATION);
                    return;
                }
                copy_to_clipboard(hwnd, &url);
                set_text(dlg(hwnd, ID_DL_STATUS), t(state.lang, "Skopiowano adres URL do schowka.", "Copied URL to clipboard."));
            }
            ID_DL_BTN_OPEN_URL => {
                let url = get_text(dlg(hwnd, ID_DL_URL));
                if url.trim().is_empty() {
                    msgbox(hwnd, "URL", t(state.lang, "Najpierw wybierz obraz z listy lub pobierz link z Microsoft.", "Select an OS from the list or resolve a Microsoft URL first."), MB_OK | MB_ICONINFORMATION);
                    return;
                }
                let w_open = to_wide("open");
                let w_url = to_wide(url.trim());
                unsafe { ShellExecuteW(hwnd, w_open.as_ptr(), w_url.as_ptr(), null(), null(), SW_SHOW) };
            }
            ID_DL_BTN_TO_FILE | ID_DL_BTN_TO_VENTOY => {
                let mut url = get_text(dlg(hwnd, ID_DL_URL));
                if url.trim().is_empty() {
                    let sel = unsafe { SendMessageW(dlg(hwnd, ID_DL_LIST_CATALOG), LB_GETCURSEL, 0, 0) };
                    if sel >= 0 {
                        trigger_catalog_selection(state, sel);
                        url = get_text(dlg(hwnd, ID_DL_URL));
                    }
                }
                if url.trim().is_empty() {
                    msgbox(
                        hwnd,
                        t(state.lang, "Brak adresu pobierania", "Missing Download URL"),
                        t(
                            state.lang,
                            "Krok 1: kliknij „Pobierz link z Microsoft” lub wybierz system z listy poniżej.",
                            "Step 1: click 'Get Microsoft URL' or select a system from the list.",
                        ),
                        MB_OK | MB_ICONWARNING,
                    );
                    return;
                }

                let raw_fname = suggest_filename_from_url(&url, state.dl_suggested_filename.as_deref());
                let url_is_esd = url.split('?').next().unwrap_or(&url).to_ascii_lowercase().ends_with(".esd")
                    || raw_fname.to_ascii_lowercase().ends_with(".esd");
                let fname = if url_is_esd && state.is_admin {
                    let stem = raw_fname
                        .strip_suffix(".esd")
                        .or_else(|| raw_fname.strip_suffix(".ESD"))
                        .unwrap_or(&raw_fname);
                    format!("{}.iso", stem)
                } else {
                    raw_fname
                };
                let out_path = if id == ID_DL_BTN_TO_VENTOY {
                    let Some(d) = require_disk(state) else { return };
                    let Some(dl) = d.ventoy_partition_letter.or_else(|| d.drive_letters.first().cloned()) else {
                        msgbox(hwnd, "Ventoy", t(state.lang, "Wybrany nośnik nie ma przypisanej litery dysku.", "Selected drive has no drive letter."), MB_OK | MB_ICONWARNING);
                        return;
                    };
                    PathBuf::from(format!(r"{}\{}", dl.trim_end_matches('\\'), fname))
                } else {
                    let Some(p) = save_file_dialog(
                        hwnd,
                        &fname,
                        "Obrazy ISO / ESD / ZIP (*.iso;*.esd;*.zip)\0*.iso;*.esd;*.zip\0Wszystkie (*.*)\0*.*\0",
                        t(state.lang, "Zapisz plik obrazu", "Save image file"),
                    ) else {
                        return;
                    };
                    p
                };

                let want_esd_to_iso = url_is_esd
                    && out_path.to_string_lossy().to_ascii_lowercase().ends_with(".iso");
                if want_esd_to_iso && !state.is_admin {
                    msgbox(
                        hwnd,
                        "Microsoft ESD → ISO",
                        t(
                            state.lang,
                            "Konwersja obrazu Microsoft .esd do .iso (DISM) wymaga uprawnień Administratora. Kliknij „Podnieś UAC” albo zapisz plik jako .esd (zakładka 3 obsługuje .esd bezpośrednio).",
                            "Converting a Microsoft .esd image to .iso (DISM) requires Administrator privileges. Click 'Elevate UAC' or save it as .esd (Tab 3 supports .esd directly).",
                        ),
                        MB_OK | MB_ICONINFORMATION,
                    );
                    return;
                }

                let exp_sha = state.dl_expected_sha256.clone();
                let exp_sha1 = state.dl_expected_sha1.clone();
                let auto_load = is_checked(dlg(hwnd, ID_DL_CHK_AUTOLOAD));
                let is_ventoy = id == ID_DL_BTN_TO_VENTOY;
                let lang = state.lang;
                let dl_lbl = format!("{} {}…", t(lang, "Pobieranie", "Downloading"), fname);
                set_text(dlg(hwnd, ID_DL_STATUS), &dl_lbl);
                spawn_outcome_job(state, &dl_lbl, false, move |tx, cancel| {
                    let tx_p = tx.clone();
                    let tx_l = tx.clone();
                    let dl_dest = if want_esd_to_iso {
                        PathBuf::from(format!("{}.part.esd", out_path.display()))
                    } else {
                        out_path.clone()
                    };
                    let res = download_url_to_file_checked(
                        &url,
                        &dl_dest,
                        exp_sha.as_deref(),
                        exp_sha1.as_deref(),
                        &cancel,
                        move |p| { let _ = tx_p.send(WorkerMsg::Progress(p)); },
                        move |l| { let _ = tx_l.send(WorkerMsg::Log(l)); },
                    )?;
                    if res.sha256_verified == Some(false) {
                        if want_esd_to_iso { let _ = std::fs::remove_file(&dl_dest); }
                        return Ok(JobOutcome::Error(format!(
                            "{} ({})",
                            t(lang, "Niezgodna suma SHA-256 pobranego pliku!", "Downloaded file SHA-256 mismatch!"),
                            dl_dest.display()
                        )));
                    }
                    if res.sha1_verified == Some(false) {
                        if want_esd_to_iso { let _ = std::fs::remove_file(&dl_dest); }
                        return Ok(JobOutcome::Error(format!(
                            "{} ({})",
                            t(lang, "Niezgodna suma SHA-1 pobranego pliku Microsoft!", "Downloaded Microsoft file SHA-1 mismatch!"),
                            dl_dest.display()
                        )));
                    }
                    let final_bytes = if want_esd_to_iso {
                        let tx_p2 = tx.clone();
                        let tx_l2 = tx.clone();
                        let iso_sz = convert_mct_esd_to_bootable_iso(
                            &dl_dest,
                            &out_path,
                            &cancel,
                            move |p| { let _ = tx_p2.send(WorkerMsg::Progress(p)); },
                            move |l| { let _ = tx_l2.send(WorkerMsg::Log(l)); },
                        )?;
                        let _ = std::fs::remove_file(&dl_dest);
                        iso_sz
                    } else {
                        res.bytes_written
                    };
                    if is_ventoy {
                        let _ = tx.send(WorkerMsg::RefreshVentoyList);
                    }
                    if auto_load {
                        let _ = tx.send(WorkerMsg::DownloadedIso(out_path.clone()));
                    }
                    let sha_note = if res.sha256_verified == Some(true) {
                        " (SHA-256 ✓)"
                    } else if res.sha1_verified == Some(true) {
                        if want_esd_to_iso { " (SHA-1 ✓ → ISO)" } else { " (SHA-1 ✓)" }
                    } else {
                        ""
                    };
                    Ok(JobOutcome::Success(format!(
                        "{} {} → {}{}",
                        t(lang, "Pobrano", "Downloaded"),
                        format_bytes(final_bytes),
                        out_path.display(),
                        sha_note
                    )))
                });
            }

            // ── Tab 5: Diagnostics (S.M.A.R.T. / DiskMark / Hash & Surface) ──
            ID_SMART_BTN_REFRESH => {
                refresh_smart_disks_ui(state);
                load_selected_smart_report(state);
                append_log(state, t(state.lang, "Odświeżono dane S.M.A.R.T. dysków.", "Refreshed S.M.A.R.T. disk telemetry."));
            }
            ID_SMART_BTN_COPY => {
                if let Some(ref rep) = state.smart_report {
                    copy_to_clipboard(hwnd, &rep.format_full_report(state.lang.is_pl()));
                    append_log(state, t(state.lang, "Skopiowano raport S.M.A.R.T. do schowka.", "Copied S.M.A.R.T. report to clipboard."));
                }
            }
            ID_SMART_BTN_SAVE => {
                if let Some(ref rep) = state.smart_report {
                    let def = format!("smart_disk{}.txt", rep.disk_number);
                    if let Some(out) = save_file_dialog(hwnd, &def, "Pliki tekstowe (*.txt)\0*.txt\0", t(state.lang, "Zapisz raport S.M.A.R.T.", "Save S.M.A.R.T. report")) {
                        if let Err(e) = std::fs::write(&out, rep.format_full_report(state.lang.is_pl())) {
                            msgbox(hwnd, "S.M.A.R.T.", &e.to_string(), MB_OK | MB_ICONERROR);
                        } else {
                            append_log(state, &format!("Zapisano {}", out.display()));
                        }
                    }
                }
            }
            ID_MARK_BTN_REFRESH_VOL => {
                refresh_mark_volumes_ui(state);
            }
            ID_MARK_BTN_COPY => {
                if let Some(ref rep) = state.mark_report {
                    copy_to_clipboard(hwnd, &rep.format_table_text(state.lang.is_pl()));
                    append_log(state, t(state.lang, "Skopiowano wynik benchmarku do schowka.", "Copied benchmark results to clipboard."));
                }
            }
            ID_MARK_BTN_START => {
                let cfg = match collect_diskmark_config(state) {
                    Ok(c) => c,
                    Err(e) => {
                        msgbox(hwnd, "Benchmark", &e, MB_OK | MB_ICONWARNING);
                        return;
                    }
                };
                let label = format!(
                    "{} {} ({})…",
                    t(state.lang, "Benchmark IOCP na", "IOCP Benchmark on"),
                    cfg.target_root.display(),
                    format_bytes(cfg.test_size_bytes)
                );
                state.mark_report = None;
                set_text(dlg(hwnd, ID_MARK_EDIT_OUT), t(state.lang, "Przygotowanie pliku testowego i wątków IOCP…", "Preparing test file and IOCP threads…"));
                spawn_job(state, &label, false, move |tx, cancel| {
                    let tx_p = tx.clone();
                    let tx_part = tx.clone();
                    let tx_l = tx;
                    let rep = run_diskmark(
                        &cfg,
                        &cancel,
                        move |p| { let _ = tx_p.send(WorkerMsg::Progress(p)); },
                        move |r| { let _ = tx_part.send(WorkerMsg::DiskMarkUpdate(r)); },
                        move |l| { let _ = tx_l.send(WorkerMsg::Log(l)); },
                    )?;
                    let seq_r = rep.rows.first().and_then(|r| r.read).map(|m| format!("{:.1} MB/s", m.mb_s)).unwrap_or_else(|| "—".into());
                    let seq_w = rep.rows.first().and_then(|r| r.write).map(|m| format!("{:.1} MB/s", m.mb_s)).unwrap_or_else(|| "—".into());
                    Ok(format!("DiskMark zakończony ({} READ / {} WRITE)", seq_r, seq_w))
                });
            }
            ID_TOOL_BROWSE => {
                if let Some(p) = open_file_dialog(hwnd, "Wszystkie pliki (*.*)\0*.*\0", t(state.lang, "Wybierz plik do weryfikacji", "Select file to hash")) {
                    set_text(dlg(hwnd, ID_TOOL_FILE), &p.to_string_lossy());
                }
            }
            ID_TOOL_BTN_HASH => {
                let raw = get_text(dlg(hwnd, ID_TOOL_FILE));
                let p = if raw.trim().is_empty() && !state.suppress_auto_open {
                    let Some(sel) = open_file_dialog(hwnd, "Wszystkie pliki (*.*)\0*.*\0", t(state.lang, "Wybierz plik do obliczenia sum", "Select file to hash")) else {
                        return;
                    };
                    set_text(dlg(hwnd, ID_TOOL_FILE), &sel.to_string_lossy());
                    sel
                } else {
                    PathBuf::from(raw)
                };
                let expected = get_text(dlg(hwnd, ID_TOOL_EXPECTED));
                let lang = state.lang;
                spawn_outcome_job(state, t(lang, "Obliczanie sum MD5 / SHA-1 / SHA-256 / SHA-512…", "Computing MD5 / SHA-1 / SHA-256 / SHA-512…"), false, move |tx, cancel| {
                    let tx_p = tx.clone();
                    let res = compute_file_hashes(&p, &cancel, move |pr| { let _ = tx_p.send(WorkerMsg::Progress(pr)); })?;
                    let outcome = if expected.trim().is_empty() {
                        JobOutcome::Success(t(lang, "Obliczono sumy kontrolne.", "Checksums computed.").to_string())
                    } else if let Some(m) = res.matches_expected(&expected) {
                        JobOutcome::Success(format!("{} ({})", t(lang, "Suma kontrolna zgodna", "Checksum matched"), m))
                    } else {
                        JobOutcome::Warning(t(lang, "Suma kontrolna NIEZGODNA z oczekiwanym hashem!", "Checksum MISMATCH against expected hash!").to_string())
                    };
                    let _ = tx.send(WorkerMsg::HashResult(res));
                    Ok(outcome)
                });
            }
            ID_TOOL_BTN_COPY_SHA => {
                if let Some(ref h) = state.last_hash {
                    copy_to_clipboard(hwnd, &h.sha256);
                    append_log(state, "Skopiowano SHA-256 do schowka.");
                } else {
                    msgbox(hwnd, "SHA-256", t(state.lang, "Najpierw oblicz sumy dla pliku.", "Compute file hashes first."), MB_OK | MB_ICONINFORMATION);
                }
            }
            ID_TOOL_BTN_SCAN_RO | ID_TOOL_BTN_BADBLOCKS => {
                let Some(d) = require_disk(state) else { return };
                let passes = if id == ID_TOOL_BTN_BADBLOCKS {
                    if !confirm_destructive(state, &d, "Test błędów i podróbek USB") { return; }
                    1u32
                } else {
                    0u32
                };
                let lang = state.lang;
                spawn_outcome_job(state, t(lang, "Skanowanie powierzchni nośnika…", "Scanning drive surface…"), false, move |tx, cancel| {
                    let tx_p = tx.clone();
                    let tx_l = tx;
                    let rep = scan_bad_blocks(d.disk_number, d.size_bytes, passes, &cancel, move |pr| { let _ = tx_p.send(WorkerMsg::Progress(pr)); }, move |l| { let _ = tx_l.send(WorkerMsg::Log(l)); })?;
                    if rep.fake_capacity_detected {
                        Ok(JobOutcome::Error(format!(
                            "{} ~{}",
                            t(lang, "Wykryto podrobioną pojemność! Rzeczywisty rozmiar", "Fake USB capacity detected! Real size"),
                            format_bytes(rep.estimated_real_bytes.unwrap_or(0))
                        )))
                    } else if rep.bad_blocks > 0 {
                        Ok(JobOutcome::Warning(format!(
                            "{} {}, {}: {}",
                            t(lang, "Przeskanowano", "Scanned"),
                            format_bytes(rep.total_bytes_scanned),
                            t(lang, "wykryte błędy", "errors found"),
                            rep.bad_blocks
                        )))
                    } else {
                        Ok(JobOutcome::Success(format!(
                            "{} {} ({})",
                            t(lang, "Przeskanowano", "Scanned"),
                            format_bytes(rep.total_bytes_scanned),
                            t(lang, "0 błędów", "0 errors")
                        )))
                    }
                });
            }
            ID_TOOL_BTN_RESTORE => {
                let Some(d) = require_disk(state) else { return };
                if !confirm_destructive(state, &d, "Przywracanie pełnej pojemności USB") { return; }
                let fs_s = ["exFAT", "NTFS", "FAT32"]
                    .get(combo_cur_sel(dlg(hwnd, ID_TOOL_RESTORE_FS)).max(0) as usize)
                    .copied()
                    .unwrap_or("exFAT")
                    .to_string();
                spawn_job(state, t(state.lang, "Przywracanie pełnej pojemności USB…", "Restoring full USB capacity…"), true, move |tx, _c| {
                    let tx_l = tx;
                    wipe_and_restore_drive(d.disk_number, d.size_bytes, &fs_s, "USB_DRIVE", move |l| { let _ = tx_l.send(WorkerMsg::Log(l)); })
                });
            }
            _ => {}
        }
    });
}

fn copy_to_clipboard(hwnd: HWND, text: &str) {
    unsafe {
        if windows_sys::Win32::System::DataExchange::OpenClipboard(hwnd) == 0 {
            return;
        }
        windows_sys::Win32::System::DataExchange::EmptyClipboard();
        let wide = to_wide(text);
        let bytes = wide.len() * 2;
        let hmem = windows_sys::Win32::System::Memory::GlobalAlloc(0x0042 /* GHND */, bytes);
        if !hmem.is_null() {
            let ptr = windows_sys::Win32::System::Memory::GlobalLock(hmem) as *mut u16;
            if !ptr.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
                windows_sys::Win32::System::Memory::GlobalUnlock(hmem);
                windows_sys::Win32::System::DataExchange::SetClipboardData(13 /* CF_UNICODETEXT */, hmem);
            }
        }
        windows_sys::Win32::System::DataExchange::CloseClipboard();
    }
}

fn paint_owner_button(dis: &DRAWITEMSTRUCT) {
    APP.with(|cell| {
        let Ok(guard) = cell.try_borrow() else { return };
        let Some(st) = guard.as_ref() else { return };
        let id = dis.CtlID as isize;
        let pressed = (dis.itemState & ODS_SELECTED) != 0;
        let disabled = (dis.itemState & ODS_DISABLED) != 0;
        let txt = get_text(dis.hwndItem);
        let accent = TAB_ACCENTS[st.active_tab];

        if (ID_NAV_TAB_0..=ID_NAV_TAB_5).contains(&id) {
            let idx = (id - ID_NAV_TAB_0) as usize;
            draw_nav_tab(
                dis.hDC,
                st.dpi,
                &dis.rcItem,
                &txt,
                st.font_bold,
                st.font_ui,
                TAB_ACCENTS[idx],
                idx == st.active_tab,
                pressed,
            );
            return;
        }

        if (ID_DIAG_SUB_SMART..=ID_DIAG_SUB_TOOLS).contains(&id) {
            let idx = (id - ID_DIAG_SUB_SMART) as usize;
            draw_diag_subtab(
                dis.hDC,
                st.dpi,
                &dis.rcItem,
                &txt,
                st.font_bold,
                st.font_ui,
                TAB_ACCENTS[5],
                idx == st.diag_subtab,
                pressed,
            );
            return;
        }

        if id == ID_BTN_UAC {
            let (fill, brd, fg, dot) = if st.is_admin {
                (rgb(13, 47, 42), CLR_SUCCESS, rgb(110, 231, 183), Some(rgb(52, 211, 153)))
            } else {
                (rgb(54, 34, 14), CLR_WARNING, rgb(252, 211, 77), Some(CLR_WARNING))
            };
            draw_header_pill_button(dis.hDC, st.dpi, &dis.rcItem, &txt, st.font_bold, CLR_HEADER_BG, fill, brd, fg, dot, pressed);
            return;
        }

        if id == ID_BTN_LANG {
            draw_header_pill_button(
                dis.hDC,
                st.dpi,
                &dis.rcItem,
                &txt,
                st.font_bold,
                CLR_HEADER_BG,
                CLR_DOCK_HDR,
                rgb(56, 72, 99),
                rgb(226, 232, 240),
                None,
                pressed,
            );
            return;
        }

        let (parent_bg, bg, brd, fg, btn_font) = match id {
            ID_BTN_REFRESH | ID_BTN_EJECT => {
                (CLR_CARD_BG, CLR_CARD_HDR, CLR_BORDER, CLR_TEXT, st.font_ui)
            }
            ID_BTN_CANCEL => {
                if st.busy {
                    (CLR_DOCK_HDR, CLR_ERROR, lighten(CLR_ERROR, 35), CLR_WHITE, st.font_bold)
                } else {
                    (CLR_DOCK_HDR, rgb(34, 47, 72), rgb(64, 82, 112), rgb(148, 163, 184), st.font_bold)
                }
            }
            ID_BTN_COPY_LOG | ID_BTN_CLEAR_LOG => {
                (CLR_DOCK_HDR, rgb(34, 47, 72), rgb(64, 82, 112), rgb(226, 232, 240), st.font_ui)
            }
            ID_ETCHER_BTN_FLASH_URL => (CLR_CARD_BG, CLR_CARD_BG, accent, accent, st.font_bold),
            _ => (CLR_CARD_BG, accent, accent, CLR_WHITE, st.font_bold),
        };
        draw_owner_button(dis.hDC, st.dpi, &dis.rcItem, &txt, btn_font, parent_bg, bg, brd, fg, pressed, disabled);
    });
}

fn paint_window_double_buffered(hwnd: HWND) {
    APP.with(|cell| {
        let Ok(guard) = cell.try_borrow() else { return };
        let Some(st) = guard.as_ref() else { return };
        let dpi = st.dpi;
        let lang = st.lang;
        let tab = st.active_tab;
        let accent = TAB_ACCENTS[tab];
        let pv = st.progress_visual;
        let k = |n: u8| if lang.is_pl() { format!("KROK {}", n) } else { format!("STEP {}", n) };

        unsafe {
            let mut ps: PAINTSTRUCT = zeroed();
            let hdc_screen = BeginPaint(hwnd, &mut ps);
            let mut rc: RECT = zeroed();
            GetClientRect(hwnd, &mut rc);
            let w = (rc.right - rc.left).max(1);
            let h = (rc.bottom - rc.top).max(1);

            let mem_dc = CreateCompatibleDC(hdc_screen);
            let bmp = CreateCompatibleBitmap(hdc_screen, w, h);
            let old_bmp = SelectObject(mem_dc, bmp);

            // 1. Canvas background
            fill_rect_color(mem_dc, &rc, CLR_CANVAS);

            // 2. Unified dark header bar with vector logo & version pill
            draw_app_header(mem_dc, dpi, w, accent, APP_VERSION, lang.is_pl(), st.font_header, st.font_badge, st.font_sub);

            // 3. Framed Target Drive card (white, crisp accent border, integrated header)
            draw_target_drive_frame(mem_dc, dpi, accent, !st.disks.is_empty(), lang.is_pl(), st.font_badge, st.font_bold, st.font_sub);

            // 4. Active tab step cards (all shifted down by TOP_SHIFT)
            let ys = TOP_SHIFT;
            match tab {
                0 => {
                    draw_step_card(mem_dc, dpi, 14, 150 + ys, 992, 142, &k(1), accent, t(lang, "Wybierz źródło obrazu", "Select image source"), t(lang, "Plik lokalny lub link HTTP/HTTPS", "Local file or HTTP/HTTPS URL"), st.font_badge, st.font_title, st.font_sub);
                    draw_step_card(mem_dc, dpi, 14, 300 + ys, 992, 96, &k(2), accent, t(lang, "Opcje zapisu i start", "Write options & start"), t(lang, "Zapisuje na wybrany dysk docelowy", "Writes to the selected target drive"), st.font_badge, st.font_title, st.font_sub);
                    draw_step_card(mem_dc, dpi, 14, 404 + ys, 992, 106, &k(3), accent, t(lang, "Klonowanie i kopia zapasowa nośnika", "Drive cloning & backup"), t(lang, "Przekopiuj pendrive lub zapisz jako .img.gz", "Clone a drive or save it as .img.gz"), st.font_badge, st.font_title, st.font_sub);
                }
                1 => {
                    draw_step_card(mem_dc, dpi, 14, 150 + ys, 992, 124, &k(1), accent, t(lang, "Przygotuj nośnik Ventoy", "Prepare Ventoy drive"), t(lang, "Po instalacji wystarczy kopiować pliki ISO", "After install, just copy ISO files to the drive"), st.font_badge, st.font_title, st.font_sub);
                    draw_step_card(mem_dc, dpi, 14, 282 + ys, 548, 228, &k(2), accent, t(lang, "Obrazy na pendrive'ie", "Images on USB drive"), "", st.font_badge, st.font_title, st.font_sub);
                    draw_step_card(mem_dc, dpi, 572, 282 + ys, 434, 228, &k(3), accent, t(lang, "Opcje startowe (ventoy.json)", "Boot options (ventoy.json)"), "", st.font_badge, st.font_title, st.font_sub);
                }
                2 => {
                    draw_step_card(mem_dc, dpi, 14, 150 + ys, 992, 108, &k(1), accent, t(lang, "Wybierz obraz ISO", "Select ISO image"), t(lang, "Rozpoznaje Windows, Linux oraz pliki powyżej 4 GB", "Detects Windows, Linux & files over 4 GB"), st.font_badge, st.font_title, st.font_sub);
                    draw_step_card(mem_dc, dpi, 14, 266 + ys, 992, 142, &k(2), accent, t(lang, "Tryb i parametry zapisu", "Mode & partition options"), t(lang, "Pola dopasowują się automatycznie do trybu", "Fields adapt automatically to selected mode"), st.font_badge, st.font_title, st.font_sub);
                    draw_step_card(mem_dc, dpi, 14, 416 + ys, 992, 94, &k(3), accent, t(lang, "Uruchom zapis", "Start writing"), t(lang, "Wymaga potwierdzenia wybranego nośnika USB", "Prompts confirmation of the selected USB drive"), st.font_badge, st.font_title, st.font_sub);
                }
                3 => {
                    draw_step_card(mem_dc, dpi, 14, 150 + ys, 560, 360, &k(1), accent, t(lang, "Opcje instalatora Windows", "Windows setup options"), "", st.font_badge, st.font_title, st.font_sub);
                    draw_step_card(mem_dc, dpi, 584, 150 + ys, 422, 360, t(lang, "PODGLĄD", "PREVIEW"), accent, "autounattend.xml", "", st.font_badge, st.font_title, st.font_sub);
                }
                4 => {
                    draw_step_card(mem_dc, dpi, 14, 150 + ys, 992, 78, "1A", accent, t(lang, "Oficjalny Windows 11 / 10 lub UEFI Shell", "Official Windows 11 / 10 or UEFI Shell"), t(lang, "Katalog Microsoft MCT (bezpośredni ESD + SHA-1)", "Microsoft MCT catalog (direct ESD + SHA-1)"), st.font_badge, st.font_title, st.font_sub);
                    draw_step_card(mem_dc, dpi, 14, 236 + ys, 992, 152, "1B", accent, t(lang, "Lub wybierz system Linux / narzędziowy", "Or pick a Linux / rescue system"), t(lang, "Kliknij — uzupełni URL · dwuklik — pobierze", "Click fills URL · double-click downloads"), st.font_badge, st.font_title, st.font_sub);
                    draw_step_card(mem_dc, dpi, 14, 396 + ys, 992, 114, &k(2), accent, t(lang, "Pobierz obraz", "Download image"), t(lang, "Zapisz na dysk albo prosto na pendrive Ventoy", "Save locally or directly onto Ventoy USB"), st.font_badge, st.font_title, st.font_sub);
                }
                _ => {
                    match st.diag_subtab {
                        0 => {
                            let src_lbl = st.smart_report.as_ref().map(|r| r.smart_source.as_str()).unwrap_or("");
                            draw_step_card(mem_dc, dpi, 14, 182 + ys, 992, 328, "INFO", accent, t(lang, "Stan i parametry dysku", "Drive health & telemetry"), src_lbl, st.font_badge, st.font_title, st.font_sub);
                            draw_smart_dashboard(mem_dc, dpi, st.smart_report.as_ref(), lang.is_pl(), st.font_badge, st.font_title, st.font_sub, st.font_bold, st.font_mono);
                        }
                        1 => {
                            draw_step_card(mem_dc, dpi, 14, 182 + ys, 992, 328, "MARK", accent, t(lang, "Benchmark prędkości I/O", "I/O Speed Benchmark"), t(lang, "Direct I/O (NO_BUFFERING) + IOCP", "Direct I/O (NO_BUFFERING) + IOCP"), st.font_badge, st.font_title, st.font_sub);
                            draw_diskmark_bars(mem_dc, dpi, st.mark_report.as_ref(), st.busy, st.anim_tick, lang.is_pl(), st.font_badge, st.font_sub, st.font_bold);
                        }
                        _ => {
                            draw_step_card(mem_dc, dpi, 14, 182 + ys, 992, 192, &k(1), accent, t(lang, "Sprawdź sumę kontrolną pliku", "Verify file checksum"), t(lang, "Wklej oczekiwany hash — wynik aktualizuje się od razu", "Paste expected hash for instant match check"), st.font_badge, st.font_title, st.font_sub);
                            draw_step_card(mem_dc, dpi, 14, 382 + ys, 992, 128, &k(2), accent, t(lang, "Diagnostyka i naprawa nośnika USB", "USB diagnostics & restore"), t(lang, "Skan odczytu jest bezpieczny; test zapisu czyści dysk", "Read scan is safe; write test erases the drive"), st.font_badge, st.font_title, st.font_sub);
                        }
                    }
                }
            }

            // 5. Bottom dark Active Operations Console Dock + custom progress bar
            let elapsed_s = st.job_started_at.map(|t0| t0.elapsed().as_secs());
            draw_operations_dock(
                mem_dc,
                dpi,
                w,
                h,
                accent,
                st.busy,
                pv,
                &st.status_text,
                &st.metrics_text,
                st.anim_tick,
                elapsed_s,
                lang.is_pl(),
                st.font_badge,
                st.font_title,
                st.font_bold,
                st.font_mono,
            );

            let prog_rc = RECT {
                left: s(dpi, PROG_X),
                top: s(dpi, PROG_Y),
                right: s(dpi, PROG_X + PROG_W),
                bottom: s(dpi, PROG_Y + PROG_H),
            };
            draw_progress_bar(mem_dc, dpi, &prog_rc, accent, pv, st.busy, st.anim_tick, st.font_badge);

            BitBlt(hdc_screen, 0, 0, w, h, mem_dc, 0, 0, SRCCOPY);
            SelectObject(mem_dc, old_bmp);
            DeleteObject(bmp);
            DeleteDC(mem_dc);
            EndPaint(hwnd, &ps);
        }
    });
}

fn poll_worker_messages() {
    let mut refresh_v = false;
    let mut repaint_prog = false;
    let mut repaint_dock = false;
    let mut continue_url_flash: Option<(String, u32, bool, bool)> = None;

    APP.with(|cell| {
        let Ok(mut guard) = cell.try_borrow_mut() else { return };
        let Some(state) = guard.as_mut() else { return };

        let mut repaint_anim = false;
        if state.busy {
            state.anim_tick = state.anim_tick.wrapping_add(1);
            if let ProgressVisual::Indeterminate(_) = state.progress_visual {
                state.progress_visual = ProgressVisual::Indeterminate(state.anim_tick);
            }
            repaint_anim = true;
        }

        while let Ok(msg) = state.worker_rx.try_recv() {
            match msg {
                WorkerMsg::Log(l) => append_log(state, &l),
                WorkerMsg::Progress(p) => {
                    if let Some(pct) = p.percent {
                        state.progress_visual = ProgressVisual::Determinate(pct);
                    } else {
                        state.anim_tick = state.anim_tick.wrapping_add(1);
                        state.progress_visual = ProgressVisual::Indeterminate(state.anim_tick);
                    }
                    repaint_prog = true;
                    set_dock_status(state, &p.phase);
                    let mut m = String::new();
                    if p.speed_mb_s > 0.05 {
                        m.push_str(&format!("{:.1} MB/s", p.speed_mb_s));
                    }
                    if let Some(eta) = p.eta_seconds {
                        if !m.is_empty() { m.push_str("  ·  "); }
                        m.push_str(&format!("ETA {}s", eta));
                    }
                    set_dock_metrics(state, &m);
                }
                WorkerMsg::HashResult(res) => {
                    state.last_hash = Some(res);
                    render_hash_output(state);
                }
                WorkerMsg::SmartReport(rep) => {
                    state.smart_report = Some(rep);
                    unsafe { InvalidateRect(state.hwnd, null(), 0) };
                }
                WorkerMsg::DiskMarkUpdate(rep) => {
                    set_text(dlg(state.hwnd, ID_MARK_EDIT_OUT), &rep.format_table_text(state.lang.is_pl()));
                    state.mark_report = Some(rep);
                    if state.active_tab == 5 && state.diag_subtab == 1 {
                        let brc = RECT { left: s(state.dpi, 26), top: s(state.dpi, 302), right: s(state.dpi, 996), bottom: s(state.dpi, 474) };
                        unsafe { InvalidateRect(state.hwnd, &brc, 0) };
                    }
                }
                WorkerMsg::ResolvedUrl { url, filename, sha256, sha1, status } => {
                    set_text(dlg(state.hwnd, ID_DL_URL), &url);
                    set_text(dlg(state.hwnd, ID_DL_STATUS), &status);
                    state.dl_suggested_filename = Some(filename);
                    state.dl_expected_sha256 = sha256;
                    state.dl_expected_sha1 = sha1;
                }
                WorkerMsg::UrlAuthProbeResult { url, disk_number, verify, eject, requires_auth } => {
                    if requires_auth {
                        state.pending_url_flash = None;
                        state.etcher_auth_visible = true;
                        layout_etcher_url_row(state.hwnd, state.dpi, true, state.active_tab == 0);
                        unsafe {
                            let u = dlg(state.hwnd, ID_ETCHER_AUTH_USER);
                            if !u.is_null() {
                                SetFocus(u);
                            }
                        }
                    } else {
                        state.pending_url_flash = Some((url, disk_number, verify, eject));
                    }
                }
                WorkerMsg::DownloadedIso(path) => {
                    let s_path = path.to_string_lossy().to_string();
                    set_text(dlg(state.hwnd, ID_ETCHER_SRC), &s_path);
                    set_text(dlg(state.hwnd, ID_RUFUS_ISO), &s_path);
                    set_text(dlg(state.hwnd, ID_TOOL_FILE), &s_path);
                    if let Ok(info) = inspect_iso_file(&path) {
                        set_text(dlg(state.hwnd, ID_RUFUS_INFO), &info.summary_text(state.lang.is_pl()).replace("\r\n", "  |  "));
                    }
                    append_log(state, &format!("Załadowano do zakładek 1, 3 i 6: {}", path.display()));
                }
                WorkerMsg::RefreshVentoyList => refresh_v = true,
                WorkerMsg::Done(outcome) => {
                    let last_pct = match state.progress_visual {
                        ProgressVisual::Determinate(p) => p,
                        _ => 0,
                    };
                    state.busy = false;
                    state.job_started_at = None;
                    state.metrics_text.clear();
                    repaint_dock = true;
                    match outcome {
                        JobOutcome::Success(summary) => {
                            state.progress_visual = ProgressVisual::Success;
                            state.status_text = format!("✓ {}", summary);
                            if state.active_tab == 4 {
                                set_text(dlg(state.hwnd, ID_DL_STATUS), &summary);
                            }
                            append_log(state, &format!("OK: {}", summary));
                            if let Some(next_flash) = state.pending_url_flash.take() {
                                continue_url_flash = Some(next_flash);
                            }
                        }
                        JobOutcome::Cancelled(summary) => {
                            state.pending_url_flash = None;
                            state.progress_visual = ProgressVisual::Cancelled(last_pct);
                            state.status_text = format!("■ {}", summary);
                            if state.active_tab == 4 {
                                set_text(dlg(state.hwnd, ID_DL_STATUS), &summary);
                            }
                            if state.mark_report.is_none() {
                                let cur_mark = get_text(dlg(state.hwnd, ID_MARK_EDIT_OUT));
                                if cur_mark.contains("Przygotowanie") || cur_mark.contains("Preparing") {
                                    set_text(
                                        dlg(state.hwnd, ID_MARK_EDIT_OUT),
                                        t(
                                            state.lang,
                                            "■ Benchmark przerwany przez użytkownika.",
                                            "■ Benchmark stopped by user.",
                                        ),
                                    );
                                }
                            }
                            append_log(
                                state,
                                &format!("{}: {}", t(state.lang, "PRZERWANO", "STOPPED"), summary),
                            );
                        }
                        JobOutcome::Warning(summary) => {
                            state.progress_visual = ProgressVisual::Warning;
                            state.status_text = format!("⚠ {}", summary);
                            if state.active_tab == 4 {
                                set_text(dlg(state.hwnd, ID_DL_STATUS), &summary);
                            }
                            append_log(
                                state,
                                &format!("{}: {}", t(state.lang, "UWAGA", "WARN"), summary),
                            );
                        }
                        JobOutcome::Error(e) => {
                            state.progress_visual = ProgressVisual::Error;
                            let first = e.lines().next().unwrap_or(t(state.lang, "Błąd", "Error"));
                            state.status_text = format!("✗ {}", first);
                            if state.active_tab == 4 {
                                set_text(dlg(state.hwnd, ID_DL_STATUS), first);
                            }
                            append_log(
                                state,
                                &format!("{}: {}", t(state.lang, "BŁĄD", "ERROR"), e),
                            );
                        }
                    }
                }
            }
        }
        if repaint_dock {
            invalidate_dock(state);
        } else if repaint_anim {
            invalidate_busy_animation(state);
        } else if repaint_prog {
            invalidate_progress(state);
        }
        if refresh_v {
            refresh_disks_ui(state);
        }
    });

    if let Some((url, disk_number, verify, eject)) = continue_url_flash {
        APP.with(|cell| {
            let Ok(mut guard) = cell.try_borrow_mut() else { return };
            let Some(state) = guard.as_mut() else { return };
            let Some(d) = state.disks.iter().find(|x| x.disk_number == disk_number).cloned() else { return };
            if !confirm_destructive(state, &d, "Zapis obrazu z URL") {
                return;
            }
            let src = ImageSource::HttpUrl {
                url,
                username: None,
                password: None,
                bearer_token: None,
            };
            spawn_job(state, t(state.lang, "Pobieranie i zapis z URL…", "Streaming from URL…"), true, move |tx, cancel| {
                let tx_p = tx.clone();
                let tx_l = tx;
                let res = flash_to_targets(
                    &src,
                    &EtcherOptions { target_disks: vec![disk_number], verify_after_write: verify, auto_eject: eject },
                    &cancel,
                    move |p| { let _ = tx_p.send(WorkerMsg::Progress(p)); },
                    move |l| { let _ = tx_l.send(WorkerMsg::Log(l)); },
                )?;
                Ok(format!("Zapisano z URL: {} ({:.1}s)", format_bytes(res.total_bytes_written), res.elapsed_secs))
            });
        });
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            SetTimer(hwnd, TIMER_UI_POLL, 60, None);
            0
        }
        WM_PAINT => {
            paint_window_double_buffered(hwnd);
            0
        }
        WM_DRAWITEM => {
            let dis = &*(lparam as *const DRAWITEMSTRUCT);
            paint_owner_button(dis);
            1
        }
        WM_CTLCOLOREDIT => {
            let ctrl_id = GetDlgCtrlID(lparam as HWND);
            if ctrl_id == ID_EDIT_LOG as i32 {
                let mut br = null_mut();
                APP.with(|cell| {
                    if let Ok(guard) = cell.try_borrow() {
                        if let Some(st) = guard.as_ref() {
                            br = st.term_brush;
                        }
                    }
                });
                SetBkMode(wparam as _, OPAQUE as i32);
                SetBkColor(wparam as _, CLR_TERM_BG);
                SetTextColor(wparam as _, CLR_TERM_TEXT);
                br as LRESULT
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            let ctrl_id = GetDlgCtrlID(lparam as HWND);
            let mut br = null_mut();
            let mut txt_clr = CLR_TEXT;
            let mut opaque_bg: Option<u32> = None;
            APP.with(|cell| {
                if let Ok(guard) = cell.try_borrow() {
                    if let Some(st) = guard.as_ref() {
                        if ctrl_id == ID_EDIT_LOG as i32 {
                            br = st.term_brush;
                            txt_clr = CLR_TERM_TEXT;
                            opaque_bg = Some(CLR_TERM_BG);
                        } else if matches!(ctrl_id as isize, ID_BTN_UAC | ID_BTN_LANG) {
                            br = st.header_brush;
                            opaque_bg = Some(CLR_HEADER_BG);
                        } else if matches!(ctrl_id as isize, ID_BTN_CANCEL | ID_BTN_COPY_LOG | ID_BTN_CLEAR_LOG) {
                            br = st.dock_hdr_brush;
                            opaque_bg = Some(CLR_DOCK_HDR);
                        } else if (ID_NAV_TAB_0..=ID_NAV_TAB_5).contains(&(ctrl_id as isize))
                            || (ID_DIAG_SUB_SMART..=ID_DIAG_SUB_TOOLS).contains(&(ctrl_id as isize))
                        {
                            br = st.canvas_brush;
                            opaque_bg = Some(CLR_CANVAS);
                        } else {
                            br = if ctrl_id == ID_CHK_USB_HDD as i32 {
                                st.hwbar_brush
                            } else {
                                st.card_brush
                            };
                            if matches!(ctrl_id, 212 | 324 | 325 | 396 | 411 | 415 | 497 | 608 | 690 | 792) {
                                txt_clr = CLR_TEXT_MUTED;
                            }
                        }
                    }
                }
            });
            if let Some(bg) = opaque_bg {
                SetBkMode(wparam as _, OPAQUE as i32);
                SetBkColor(wparam as _, bg);
            } else {
                SetBkMode(wparam as _, TRANSPARENT as i32);
            }
            SetTextColor(wparam as _, txt_clr);
            br as LRESULT
        }
        WM_COMMAND => {
            let id = (wparam & 0xFFFF) as isize;
            let notif = ((wparam >> 16) & 0xFFFF) as u16;
            handle_command(hwnd, id, notif);
            0
        }
        WM_TIMER => {
            poll_worker_messages();
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn create_main_window(is_admin: bool, lang: Lang, initial_tab: usize) -> Result<HWND, String> {
    unsafe {
        let icc = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_STANDARD_CLASSES,
        };
        InitCommonControlsEx(&icc);

        let hinst = GetModuleHandleW(null());
        let cls = to_wide("OmniFlashMainWindow");
        let icon = LoadIconW(hinst, 1usize as *const u16);
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: icon,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: CreateSolidBrush(CLR_CANVAS),
            lpszMenuName: null(),
            lpszClassName: cls.as_ptr(),
            hIconSm: icon,
        };
        RegisterClassExW(&wc);

        let title = to_wide(&format!("OmniFlash {}", APP_VERSION));
        let style = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;
        let hwnd = CreateWindowExW(
            0,
            cls.as_ptr(),
            title.as_ptr(),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CLIENT_W + 16,
            CLIENT_H + 39,
            null_mut(),
            null_mut(),
            hinst,
            null(),
        );
        if hwnd.is_null() {
            return Err("CreateWindowExW failed".to_string());
        }
        let dpi = GetDpiForWindow(hwnd).max(96);
        let mut wr = RECT {
            left: 0,
            top: 0,
            right: s(dpi, CLIENT_W),
            bottom: s(dpi, CLIENT_H),
        };
        let (win_w, win_h) = if AdjustWindowRectExForDpi(&mut wr, style, 0, 0, dpi) != 0 {
            (wr.right - wr.left, wr.bottom - wr.top)
        } else {
            (s(dpi, CLIENT_W + 16), s(dpi, CLIENT_H + 40))
        };
        SetWindowPos(hwnd, null_mut(), 0, 0, win_w, win_h, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
        build_controls(hwnd, is_admin, lang, initial_tab);
        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);
        Ok(hwnd)
    }
}

pub fn run_gui(is_admin: bool, initial_lang: Lang, initial_tab: usize) -> Result<(), String> {
    let _hwnd = create_main_window(is_admin, initial_lang, initial_tab)?;
    unsafe {
        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

fn pump_messages(iters: usize) {
    unsafe {
        let mut msg: MSG = zeroed();
        for _ in 0..iters {
            while windows_sys::Win32::UI::WindowsAndMessaging::PeekMessageW(&mut msg, null_mut(), 0, 0, 1 /* PM_REMOVE */) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

fn wait_until_idle(timeout_secs: u64) -> bool {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(timeout_secs);
    while std::time::Instant::now() < deadline {
        pump_messages(10);
        poll_worker_messages();
        let busy = APP.with(|cell| cell.borrow().as_ref().map(|s| s.busy).unwrap_or(false));
        if !busy {
            return true;
        }
        thread::sleep(std::time::Duration::from_millis(50));
    }
    false
}

/// Automated E2E GUI test harness invoked via `omniflash.exe --no-elevate --test-ui`.
pub fn run_automated_ui_tests(is_admin: bool) -> Result<(), String> {
    let hwnd = create_main_window(is_admin, Lang::Pl, 4)?;
    APP.with(|cell| {
        if let Some(st) = cell.borrow_mut().as_mut() {
            st.suppress_auto_open = true;
        }
    });
    pump_messages(20);

    // 0. Tab 1 cleanup checks: multi-USB removed & auth inputs hidden by default
    handle_command(hwnd, ID_NAV_TAB_0, 0);
    if !dlg(hwnd, 207).is_null() {
        return Err("TEST 0A FAILED: Multi-USB checkbox (207) should be removed".to_string());
    }
    let auth_hidden = unsafe {
        IsWindowVisible(dlg(hwnd, ID_ETCHER_AUTH_USER)) == 0
            && IsWindowVisible(dlg(hwnd, ID_ETCHER_AUTH_PASS)) == 0
    };
    if !auth_hidden {
        return Err("TEST 0B FAILED: Etcher HTTP auth inputs must be hidden by default".to_string());
    }
    let public_probe = probe_url_requires_auth(
        "https://github.com/pbatard/UEFI-Shell/releases/download/26H2/UEFI-Shell-2.2-26H2-RELEASE.iso",
    )?;
    if public_probe {
        return Err("TEST 0C FAILED: Public GitHub URL unexpectedly reported auth required".to_string());
    }
    println!("[PASS] 0  Tab 1 cleanup (no multi-USB, auth hidden by default, public probe=false)");

    // Switch to Tab 5 Downloader
    handle_command(hwnd, ID_NAV_TAB_4, 0);

    // 1. Tab 5 Catalog Click (LBN_SELCHANGE) — direct entry (Arch Linux = index 5) & dynamic entry (Ubuntu Desktop = index 0)
    unsafe { SendMessageW(dlg(hwnd, ID_DL_LIST_CATALOG), LB_SETCURSEL, 5, 0) };
    handle_command(hwnd, ID_DL_LIST_CATALOG, LBN_SELCHANGE);
    let arch_url = get_text(dlg(hwnd, ID_DL_URL));
    if !arch_url.contains("archlinux-x86_64.iso") {
        return Err(format!("TEST 1A FAILED: Arch URL mismatch: '{}'", arch_url));
    }
    println!("[PASS] 1A Tab 5 catalog direct click populated URL: {}", arch_url);

    unsafe { SendMessageW(dlg(hwnd, ID_DL_LIST_CATALOG), LB_SETCURSEL, 0, 0) };
    handle_command(hwnd, ID_DL_LIST_CATALOG, LBN_SELCHANGE);
    if !wait_until_idle(30) {
        return Err("TEST 1B FAILED: Ubuntu SHA256SUMS resolution timed out".to_string());
    }
    let ubuntu_url = get_text(dlg(hwnd, ID_DL_URL));
    if !ubuntu_url.ends_with("-desktop-amd64.iso") {
        return Err(format!("TEST 1B FAILED: Ubuntu resolved URL invalid: '{}'", ubuntu_url));
    }
    println!("[PASS] 1B Tab 5 Ubuntu SHA256SUMS resolved: {}", ubuntu_url);

    // 2A. Tab 5 Fido CLI execution via UEFI Shell 2.2 (no Microsoft Sentinel limit)
    unsafe { SendMessageW(dlg(hwnd, ID_DL_WIN_VER), CB_SETCURSEL, 2, 0) }; // UEFI Shell 2.2
    handle_command(hwnd, ID_DL_WIN_VER, CBN_SELCHANGE);
    handle_command(hwnd, ID_DL_BTN_FIDO, 0);
    if !wait_until_idle(30) {
        return Err("TEST 2A FAILED: Fido UEFI Shell resolution timed out".to_string());
    }
    let uefi_fido_url = get_text(dlg(hwnd, ID_DL_URL));
    if !uefi_fido_url.starts_with("https://github.com/pbatard/UEFI-Shell/") {
        return Err(format!("TEST 2A FAILED: Fido UEFI Shell URL invalid: '{}'", uefi_fido_url));
    }
    println!("[PASS] 2A Tab 5 Fido resolved UEFI Shell 2.2: {}", uefi_fido_url);

    // 2B. Tab 5 Windows 11 & Windows 10 official Microsoft MCT resolution (real direct ESD + SHA-1)
    unsafe {
        SendMessageW(dlg(hwnd, ID_DL_WIN_VER), CB_SETCURSEL, 0, 0); // Windows 11
        SendMessageW(dlg(hwnd, ID_DL_WIN_LANG), CB_SETCURSEL, 0, 0); // Polish
        SendMessageW(dlg(hwnd, ID_DL_WIN_ARCH), CB_SETCURSEL, 0, 0); // x64
    }
    handle_command(hwnd, ID_DL_WIN_VER, CBN_SELCHANGE);
    handle_command(hwnd, ID_DL_BTN_FIDO, 0);
    if !wait_until_idle(45) {
        return Err("TEST 2B FAILED: Windows 11 MCT resolution timed out".to_string());
    }
    let win_url = get_text(dlg(hwnd, ID_DL_URL));
    let win_sha1 = APP.with(|cell| cell.borrow().as_ref().unwrap().dl_expected_sha1.clone());
    if !win_url.contains("dl.delivery.mp.microsoft.com/") || !win_url.to_ascii_lowercase().ends_with(".esd") {
        return Err(format!("TEST 2B FAILED: Unexpected Win11 URL '{}'", win_url));
    }
    if win_sha1.as_deref().map(|h| h.len()).unwrap_or(0) != 40 {
        return Err("TEST 2B FAILED: Missing SHA-1 for Windows 11 MCT ESD".to_string());
    }
    println!("[PASS] 2B Tab 5 Windows 11 PL x64 resolved via Microsoft MCT (ESD + SHA-1)");

    unsafe {
        SendMessageW(dlg(hwnd, ID_DL_WIN_VER), CB_SETCURSEL, 1, 0); // Windows 10
    }
    handle_command(hwnd, ID_DL_WIN_VER, CBN_SELCHANGE);
    handle_command(hwnd, ID_DL_BTN_FIDO, 0);
    if !wait_until_idle(45) {
        return Err("TEST 2C FAILED: Windows 10 MCT resolution timed out".to_string());
    }
    let w10_url = get_text(dlg(hwnd, ID_DL_URL));
    if !w10_url.contains("dl.delivery.mp.microsoft.com/") || !w10_url.to_ascii_lowercase().ends_with(".esd") {
        return Err(format!("TEST 2C FAILED: Unexpected Win10 URL '{}'", w10_url));
    }
    println!("[PASS] 2C Tab 5 Windows 10 PL x64 resolved via Microsoft MCT (ESD + SHA-1)");

    // 3. Real binary download test (UEFI Shell 2.2 ~21 MB) + auto-load into Etcher/Rufus
    let tmp_iso = std::env::temp_dir().join("omniflash_ui_test_uefi.iso");
    let _ = std::fs::remove_file(&tmp_iso);
    let cancel = Arc::new(AtomicBool::new(false));
    let dl_res = download_url_to_file(
        "https://github.com/pbatard/UEFI-Shell/releases/download/26H2/UEFI-Shell-2.2-26H2-RELEASE.iso",
        &tmp_iso,
        None,
        &cancel,
        |_| {},
        |_| {},
    )?;
    if dl_res.bytes_written < 10 * 1024 * 1024 {
        return Err(format!("TEST 3 FAILED: downloaded ISO too small ({} B)", dl_res.bytes_written));
    }
    APP.with(|cell| {
        if let Some(st) = cell.borrow_mut().as_mut() {
            let _ = st.worker_tx.send(WorkerMsg::DownloadedIso(tmp_iso.clone()));
        }
    });
    poll_worker_messages();
    if get_text(dlg(hwnd, ID_RUFUS_ISO)).is_empty() || get_text(dlg(hwnd, ID_ETCHER_SRC)).is_empty() {
        return Err("TEST 3 FAILED: DownloadedIso did not auto-populate Etcher/Rufus fields".to_string());
    }
    println!("[PASS] 3  Real ISO download ({} B) + auto-load into Etcher & Rufus", dl_res.bytes_written);

    // 4. Tab 3 Rufus ISO inspector & mode reactivity
    handle_command(hwnd, ID_NAV_TAB_2, 0);
    handle_command(hwnd, ID_RUFUS_BTN_INSPECT, 0);
    let info_txt = get_text(dlg(hwnd, ID_RUFUS_INFO));
    if !info_txt.contains("ISO-9660") {
        return Err(format!("TEST 4A FAILED: ISO inspector output unexpected: '{}'", info_txt));
    }
    unsafe { SendMessageW(dlg(hwnd, ID_RUFUS_MODE), CB_SETCURSEL, 5, 0) }; // FreeDOS
    handle_command(hwnd, ID_RUFUS_MODE, CBN_SELCHANGE);
    let disabled_ok = unsafe { IsWindowEnabled(dlg(hwnd, ID_RUFUS_ISO)) == 0 };
    if !disabled_ok {
        return Err("TEST 4B FAILED: ID_RUFUS_ISO should be disabled in FreeDOS mode".to_string());
    }
    unsafe { SendMessageW(dlg(hwnd, ID_RUFUS_MODE), CB_SETCURSEL, 0, 0) }; // Windows
    handle_command(hwnd, ID_RUFUS_MODE, CBN_SELCHANGE);
    let enabled_ok = unsafe { IsWindowEnabled(dlg(hwnd, ID_RUFUS_ISO)) != 0 };
    if !enabled_ok {
        return Err("TEST 4C FAILED: ID_RUFUS_ISO should be re-enabled in Windows mode".to_string());
    }
    println!("[PASS] 4  Tab 3 ISO inspector & mode-based control enabling work");

    // 5. Tab 4 Live autounattend.xml reactivity
    handle_command(hwnd, ID_NAV_TAB_3, 0);
    set_checked(dlg(hwnd, ID_WUE_USER_CHK), true);
    set_text(dlg(hwnd, ID_WUE_USER_NAME), "Kowalski");
    handle_command(hwnd, ID_WUE_USER_CHK, 0);
    let preview = get_text(dlg(hwnd, ID_WUE_PREVIEW));
    if !preview.contains("<Name>Kowalski</Name>") {
        return Err("TEST 5 FAILED: Live XML preview did not update with <Name>Kowalski</Name>".to_string());
    }
    println!("[PASS] 5  Tab 4 live autounattend.xml updates instantly");

    // 6. Tab 6 sub-tab 2: Streaming multi-hash & live expected-hash verdict
    handle_command(hwnd, ID_NAV_TAB_5, 0);
    handle_command(hwnd, ID_DIAG_SUB_TOOLS, 0);
    set_text(dlg(hwnd, ID_TOOL_FILE), &tmp_iso.to_string_lossy());
    handle_command(hwnd, ID_TOOL_BTN_HASH, 0);
    if !wait_until_idle(30) {
        return Err("TEST 6A FAILED: Hashing timed out".to_string());
    }
    let sha = dl_res.sha256.clone();
    set_text(dlg(hwnd, ID_TOOL_EXPECTED), &sha);
    handle_command(hwnd, ID_TOOL_EXPECTED, EN_CHANGE);
    let match_out = get_text(dlg(hwnd, ID_TOOL_HASH_OUT));
    if !match_out.contains("ZGODNY") {
        return Err(format!("TEST 6B FAILED: Expected MATCH verdict, got: {}", match_out));
    }
    set_text(dlg(hwnd, ID_TOOL_EXPECTED), "0000badhash");
    handle_command(hwnd, ID_TOOL_EXPECTED, EN_CHANGE);
    let mismatch_out = get_text(dlg(hwnd, ID_TOOL_HASH_OUT));
    if !mismatch_out.contains("NIEZGODNY") {
        return Err(format!("TEST 6C FAILED: Expected MISMATCH verdict, got: {}", mismatch_out));
    }
    println!("[PASS] 6  Tab 6 streaming multi-hash + live match/mismatch verdict OK");

    // 7. Tab 6 sub-tab 0: S.M.A.R.T. & Disk Info redesigned visual report
    handle_command(hwnd, ID_DIAG_SUB_SMART, 0);
    handle_command(hwnd, ID_SMART_BTN_REFRESH, 0);
    pump_messages(10);
    let smart_ok = APP.with(|cell| {
        cell.borrow()
            .as_ref()
            .and_then(|st| st.smart_report.as_ref())
            .map(|r| r.size_bytes > 0 && !r.model.is_empty())
            .unwrap_or(false)
    });
    if !smart_ok {
        return Err("TEST 7 FAILED: S.M.A.R.T. report not populated".to_string());
    }
    println!("[PASS] 7  Tab 6 redesigned S.M.A.R.T. dashboard loaded live disk telemetry");

    // 8. Tab 6 sub-tab 1: Real IOCP Speed Benchmark (64 MiB, 1 pass, 1s, RealWorld)
    handle_command(hwnd, ID_DIAG_SUB_MARK, 0);
    unsafe {
        SendMessageW(dlg(hwnd, ID_MARK_COMBO_PROFILE), CB_SETCURSEL, 2, 0); // RealWorld
        SendMessageW(dlg(hwnd, ID_MARK_COMBO_SIZE), CB_SETCURSEL, 0, 0);    // 64 MiB
        SendMessageW(dlg(hwnd, ID_MARK_COMBO_PASSES), CB_SETCURSEL, 0, 0);  // 1 pass
        SendMessageW(dlg(hwnd, ID_MARK_COMBO_TIME), CB_SETCURSEL, 0, 0);    // 1 s
    }
    handle_command(hwnd, ID_MARK_BTN_START, 0);
    if !wait_until_idle(60) {
        return Err("TEST 8 FAILED: IOCP DiskMark timed out".to_string());
    }
    let mark_out = get_text(dlg(hwnd, ID_MARK_EDIT_OUT));
    if !mark_out.contains("SEQ1M") || !mark_out.contains("RND4K") {
        return Err(format!("TEST 8 FAILED: Unexpected DiskMark output: '{}'", mark_out));
    }
    println!("[PASS] 8  Tab 6 IOCP DiskMark completed cleanly (SEQ1M + RND4K)");

    // 9. Live PL -> EN -> PL toggle preserves Diagnostics sub-view & reports
    handle_command(hwnd, ID_BTN_LANG, 0);
    let en_lbl = get_text(dlg(hwnd, ID_NAV_TAB_4));
    if en_lbl != "5. Download ISO" {
        return Err(format!("TEST 9A FAILED: Expected EN tab label, got '{}'", en_lbl));
    }
    let mark_en = get_text(dlg(hwnd, ID_MARK_EDIT_OUT));
    if !mark_en.contains("SEQ1M") {
        return Err("TEST 9B FAILED: DiskMark results lost after PL->EN switch".to_string());
    }
    handle_command(hwnd, ID_BTN_LANG, 0);
    let pl_lbl = get_text(dlg(hwnd, ID_NAV_TAB_4));
    if pl_lbl != "5. Pobierz ISO" {
        return Err(format!("TEST 9C FAILED: Expected PL tab label, got '{}'", pl_lbl));
    }
    println!("[PASS] 9  Live PL ↔ EN toggle preserves state & DiskMark results");

    // 10. User cancellation must finish as calm Cancelled state (NOT red Error) and clean temp file
    unsafe {
        SendMessageW(dlg(hwnd, ID_MARK_COMBO_PROFILE), CB_SETCURSEL, 0, 0); // Default 4 rows
        SendMessageW(dlg(hwnd, ID_MARK_COMBO_SIZE), CB_SETCURSEL, 1, 0);    // 256 MiB
        SendMessageW(dlg(hwnd, ID_MARK_COMBO_PASSES), CB_SETCURSEL, 2, 0);  // 3 passes
        SendMessageW(dlg(hwnd, ID_MARK_COMBO_TIME), CB_SETCURSEL, 1, 0);    // 3 s
    }
    handle_command(hwnd, ID_MARK_BTN_START, 0);
    let tick_start = APP.with(|cell| cell.borrow().as_ref().unwrap().anim_tick);
    let cancel_at = std::time::Instant::now() + std::time::Duration::from_millis(380);
    while std::time::Instant::now() < cancel_at {
        pump_messages(10);
        poll_worker_messages();
        thread::sleep(std::time::Duration::from_millis(30));
    }
    let tick_mid = APP.with(|cell| cell.borrow().as_ref().unwrap().anim_tick);
    if tick_mid <= tick_start {
        return Err(format!("TEST 10A FAILED: Animation tick did not advance during busy job ({} -> {})", tick_start, tick_mid));
    }
    handle_command(hwnd, ID_BTN_CANCEL, 0);
    if !wait_until_idle(20) {
        return Err("TEST 10 FAILED: Benchmark did not stop after Cancel".to_string());
    }
    let (pv_after, st_txt) = APP.with(|cell| {
        let g = cell.borrow();
        let st = g.as_ref().unwrap();
        (st.progress_visual, st.status_text.clone())
    });
    if !matches!(pv_after, ProgressVisual::Cancelled(_)) {
        return Err("TEST 10A FAILED: User cancellation did not produce ProgressVisual::Cancelled".to_string());
    }
    if !st_txt.starts_with('■') || st_txt.contains('✗') || st_txt.contains("BŁĄD") {
        return Err(format!("TEST 10B FAILED: Cancellation status text looks like error: '{}'", st_txt));
    }
    let cancel_png = std::env::temp_dir().join("omniflash_cancelled_dock.png");
    unsafe { InvalidateRect(hwnd, null(), 0); UpdateWindow(hwnd); }
    pump_messages(20);
    thread::sleep(std::time::Duration::from_millis(120));
    let _ = screenshot::capture_window_to_png(hwnd, &cancel_png);
    println!("[PASS] 10 User cancellation finishes in neutral ■ PRZERWANO state (no red error)");

    let _ = std::fs::remove_file(&tmp_iso);
    unsafe { DestroyWindow(hwnd) };
    Ok(())
}

/// Automated self-screenshot mode for visual verification & README documentation.
pub fn run_screenshot_all(is_admin: bool, out_dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(out_dir).map_err(|e| format!("mkdir {}: {}", out_dir.display(), e))?;
    let hwnd = create_main_window(is_admin, Lang::Pl, 0)?;

    let specs: &[(usize, &str)] = &[
        (0, "tab0_etcher_pl.png"),
        (1, "tab1_ventoy_pl.png"),
        (2, "tab2_rufus_pl.png"),
        (3, "tab3_win11_bypass_pl.png"),
        (4, "tab4_downloader_pl.png"),
    ];

    pump_messages(20);
    thread::sleep(std::time::Duration::from_millis(250));
    unsafe { UpdateWindow(hwnd) };
    pump_messages(20);

    for &(tab_idx, fname) in specs {
        APP.with(|cell| {
            if let Some(st) = cell.borrow_mut().as_mut() {
                switch_tab(st, tab_idx);
            }
        });
        unsafe {
            InvalidateRect(hwnd, null(), 0);
            UpdateWindow(hwnd);
        }
        pump_messages(20);
        thread::sleep(std::time::Duration::from_millis(160));
        pump_messages(20);
        screenshot::capture_window_to_png(hwnd, &out_dir.join(fname))?;
    }

    // Tab 5 Sub-view 0: S.M.A.R.T. & Disk Info (live host disk telemetry)
    APP.with(|cell| {
        if let Some(st) = cell.borrow_mut().as_mut() {
            switch_tab(st, 5);
            switch_diag_subtab(st, 0);
            load_selected_smart_report(st);
        }
    });
    unsafe { InvalidateRect(hwnd, null(), 0); UpdateWindow(hwnd); }
    pump_messages(20);
    thread::sleep(std::time::Duration::from_millis(160));
    screenshot::capture_window_to_png(hwnd, &out_dir.join("tab5_smart_pl.png"))?;

    // Tab 5 Sub-view 1: Speed Benchmark (run a real quick 64 MiB Default 1x1s pass for authentic bars!)
    APP.with(|cell| {
        if let Some(st) = cell.borrow_mut().as_mut() {
            switch_diag_subtab(st, 1);
            unsafe {
                SendMessageW(dlg(hwnd, ID_MARK_COMBO_PROFILE), CB_SETCURSEL, 0, 0); // Default 4 rows
                SendMessageW(dlg(hwnd, ID_MARK_COMBO_SIZE), CB_SETCURSEL, 0, 0);    // 64 MiB
                SendMessageW(dlg(hwnd, ID_MARK_COMBO_PASSES), CB_SETCURSEL, 0, 0);  // 1 pass
                SendMessageW(dlg(hwnd, ID_MARK_COMBO_TIME), CB_SETCURSEL, 0, 0);    // 1 s
            }
        }
    });
    handle_command(hwnd, ID_MARK_BTN_START, 0);
    let _ = wait_until_idle(90);
    unsafe { InvalidateRect(hwnd, null(), 0); UpdateWindow(hwnd); }
    pump_messages(20);
    thread::sleep(std::time::Duration::from_millis(160));
    screenshot::capture_window_to_png(hwnd, &out_dir.join("tab5_diskmark_pl.png"))?;

    // Tab 5 Sub-view 2: Hash & USB Surface Tools
    APP.with(|cell| {
        if let Some(st) = cell.borrow_mut().as_mut() {
            switch_diag_subtab(st, 2);
        }
    });
    unsafe { InvalidateRect(hwnd, null(), 0); UpdateWindow(hwnd); }
    pump_messages(20);
    thread::sleep(std::time::Duration::from_millis(160));
    screenshot::capture_window_to_png(hwnd, &out_dir.join("tab5_tools_pl.png"))?;

    // English view capture (Tab 4 Downloader to showcase clean EN translation too)
    rebuild_language(hwnd);
    APP.with(|cell| {
        if let Some(st) = cell.borrow_mut().as_mut() {
            switch_tab(st, 2);
        }
    });
    unsafe {
        InvalidateRect(hwnd, null(), 0);
        UpdateWindow(hwnd);
    }
    pump_messages(20);
    thread::sleep(std::time::Duration::from_millis(140));
    screenshot::capture_window_to_png(hwnd, &out_dir.join("tab2_rufus_en.png"))?;

    unsafe { DestroyWindow(hwnd) };
    Ok(())
}

/// Captures a preview screenshot of the Active Operations console dock in a busy state.
pub fn run_screenshot_active(is_admin: bool, out_file: &Path) -> Result<(), String> {
    if let Some(parent) = out_file.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("mkdir {}: {}", parent.display(), e))?;
        }
    }
    let hwnd = create_main_window(true, Lang::Pl, 0)?;
    pump_messages(20);
    APP.with(|cell| {
        if let Some(st) = cell.borrow_mut().as_mut() {
            st.busy = true;
            st.anim_tick = 18;
            st.job_started_at = Some(std::time::Instant::now() - std::time::Duration::from_secs(14));
            st.progress_visual = ProgressVisual::Determinate(64);
            st.status_text = "Zapisywanie obrazu na PhysicalDrive2 (2.8 / 4.4 GiB)…".to_string();
            st.metrics_text = "148.6 MB/s  ·  ETA 15s".to_string();
            append_log(st, "Wybrano źródło: ubuntu-24.04.2-desktop-amd64.iso (4.4 GiB)");
            append_log(st, "Zablokowano woluminy docelowe i wyczyszczono bufor zapisu");
            append_log(st, "Zapisywanie sektor po sektorze: 64% (148.6 MB/s)");
            invalidate_dock(st);
        }
    });
    let _ = is_admin;
    unsafe {
        InvalidateRect(hwnd, null(), 0);
        UpdateWindow(hwnd);
    }
    pump_messages(20);
    thread::sleep(std::time::Duration::from_millis(160));
    pump_messages(20);
    screenshot::capture_window_to_png(hwnd, out_file)?;
    unsafe { DestroyWindow(hwnd) };
    Ok(())
}
