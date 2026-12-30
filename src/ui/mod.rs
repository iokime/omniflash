pub mod screenshot;

use std::cell::RefCell;
use std::mem::{size_of, zeroed};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::thread;

use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect,
    InvalidateRect, SetBkMode, SetTextColor, UpdateWindow, DT_LEFT, DT_SINGLELINE, DT_VCENTER,
    HBRUSH, HFONT, PAINTSTRUCT, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::{
    InitCommonControlsEx, INITCOMMONCONTROLSEX, ICC_PROGRESS_CLASS, ICC_STANDARD_CLASSES,
    ICC_TAB_CLASSES, NMHDR, PBM_SETPOS, PBM_SETRANGE32, TCM_GETCURSEL, TCM_INSERTITEMW,
    TCM_SETCURSEL, TCIF_TEXT, TCITEMW, TCN_SELCHANGE,
};
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, GetSaveFileNameW, OPENFILENAMEW, OFN_FILEMUSTEXIST, OFN_OVERWRITEPROMPT,
    OFN_PATHMUSTEXIST,
};
use windows_sys::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
    GetDlgCtrlID, GetMessageW, GetWindowTextLengthW, GetWindowTextW, LoadCursorW, LoadIconW,
    MessageBoxW, PostQuitMessage, RegisterClassExW, SendMessageW, SetTimer, SetWindowPos,
    SetWindowTextW, ShowWindow, TranslateMessage, BM_GETCHECK, BM_SETCHECK, CB_ADDSTRING,
    CB_GETCURSEL, CB_RESETCONTENT, CB_SETCURSEL, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, HMENU,
    IDC_ARROW, LB_ADDSTRING, LB_GETCURSEL, LB_RESETCONTENT, MB_ICONERROR, MB_ICONINFORMATION,
    MB_ICONWARNING, MB_OK, MB_YESNO, IDYES, MSG, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER,
    SW_HIDE, SW_SHOW, WM_COMMAND, WM_CREATE, WM_CTLCOLORBTN, WM_CTLCOLORSTATIC, WM_DESTROY,
    WM_NOTIFY, WM_PAINT, WM_SETFONT, WM_TIMER, WNDCLASSEXW, WS_BORDER, WS_CHILD,
    WS_EX_CLIENTEDGE, WS_OVERLAPPEDWINDOW, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};

// Typed u32 style constants avoiding i32/u32 BitOr mismatch in windows-sys 0.59
const BST_UNCHECKED: usize = 0;
const BST_CHECKED: usize = 1;
const BS_PUSHBUTTON: u32 = windows_sys::Win32::UI::WindowsAndMessaging::BS_PUSHBUTTON as u32;
const BS_AUTOCHECKBOX: u32 = windows_sys::Win32::UI::WindowsAndMessaging::BS_AUTOCHECKBOX as u32;
const CBS_DROPDOWNLIST: u32 = windows_sys::Win32::UI::WindowsAndMessaging::CBS_DROPDOWNLIST as u32;
const ES_AUTOHSCROLL: u32 = windows_sys::Win32::UI::WindowsAndMessaging::ES_AUTOHSCROLL as u32;
const ES_AUTOVSCROLL: u32 = windows_sys::Win32::UI::WindowsAndMessaging::ES_AUTOVSCROLL as u32;
const ES_MULTILINE: u32 = windows_sys::Win32::UI::WindowsAndMessaging::ES_MULTILINE as u32;
const ES_READONLY: u32 = windows_sys::Win32::UI::WindowsAndMessaging::ES_READONLY as u32;

use crate::core::disks::{eject_disk, enumerate_disks, format_bytes, from_wide_nul, to_wide, DiskInfo};
use crate::core::downloader::{curated_iso_catalog, download_url_to_file, resolve_windows_iso_url_via_fido};
use crate::core::etcher::{backup_disk_to_file, flash_to_targets, EtcherOptions, FlashProgress};
use crate::core::iso_inspect::inspect_iso_file;
use crate::core::rufus::{execute_rufus_job, RufusFs, RufusMode, RufusOptions};
use crate::core::stream_source::ImageSource;
use crate::core::tools::{compute_file_hashes, scan_bad_blocks, wipe_and_restore_drive};
use crate::core::unattend::{generate_autounattend_xml, UnattendOptions};
use crate::core::ventoy::{
    check_ventoy_update, copy_iso_to_ventoy, create_ventoy_persistence_file,
    download_ventoy_override, launch_ventoy_plugson, launch_ventoy_vlnk, list_ventoy_images,
    load_ventoy_json, run_ventoy2disk, save_ventoy_json, VentoyAction, VentoyIsoEntry,
    VentoyJsonConfig, VentoyOptions,
};
use crate::i18n::{t, Lang};
use crate::payloads::{ventoy_version, APP_VERSION};

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

const CLR_HEADER_BG: COLORREF = rgb(16, 36, 62);
const CLR_ETCHER_ACCENT: COLORREF = rgb(46, 196, 238);
const CLR_VENTOY_ACCENT: COLORREF = rgb(46, 204, 132);
const CLR_RUFUS_ACCENT: COLORREF = rgb(246, 178, 58);
const CLR_BG: COLORREF = rgb(244, 246, 249);
const CLR_TEXT: COLORREF = rgb(24, 34, 48);
const CLR_SUBTEXT: COLORREF = rgb(202, 216, 232);
const CLR_WHITE: COLORREF = rgb(255, 255, 255);

// Control IDs
const ID_COMBO_DISK: isize = 100;
const ID_BTN_REFRESH: isize = 101;
const ID_CHK_USB_HDD: isize = 102;
const ID_BTN_EJECT: isize = 103;
const ID_BTN_LANG: isize = 104;
const ID_BTN_UAC: isize = 105;
const ID_TAB: isize = 110;
const ID_PROGRESS: isize = 120;
const ID_BTN_CANCEL: isize = 121;
const ID_BTN_COPY_LOG: isize = 122;
const ID_EDIT_LOG: isize = 123;
const ID_LBL_STATUS: isize = 124;

// Tab 0: Etcher
const ID_ETCHER_SRC: isize = 200;
const ID_ETCHER_BROWSE: isize = 201;
const ID_ETCHER_URL: isize = 202;
const ID_ETCHER_AUTH_USER: isize = 203;
const ID_ETCHER_AUTH_PASS: isize = 204;
const ID_ETCHER_CHK_VERIFY: isize = 205;
const ID_ETCHER_CHK_EJECT: isize = 206;
const ID_ETCHER_CHK_MULTI: isize = 207;
const ID_ETCHER_BTN_FLASH: isize = 208;
const ID_ETCHER_BTN_FLASH_URL: isize = 209;
const ID_ETCHER_BTN_CLONE: isize = 210;
const ID_ETCHER_BTN_BACKUP: isize = 211;
const ID_ETCHER_INFO: isize = 212;
const ID_ETCHER_SRC_DISK: isize = 213;

// Tab 1: Ventoy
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

// Tab 2: Rufus
const ID_RUFUS_ISO: isize = 400;
const ID_RUFUS_BROWSE: isize = 401;
const ID_RUFUS_INSPECT: isize = 402;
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

// Tab 3: Windows 11/10 Bypass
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
const ID_WUE_BTN_PREVIEW: isize = 510;
const ID_WUE_BTN_SAVE: isize = 511;
const ID_WUE_PREVIEW: isize = 512;

// Tab 4: Downloader
const ID_DL_WIN_VER: isize = 600;
const ID_DL_WIN_LANG: isize = 601;
const ID_DL_WIN_ARCH: isize = 602;
const ID_DL_BTN_FIDO: isize = 603;
const ID_DL_LIST_CATALOG: isize = 604;
const ID_DL_URL: isize = 605;
const ID_DL_BTN_TO_FILE: isize = 606;
const ID_DL_BTN_TO_VENTOY: isize = 607;
const ID_DL_STATUS: isize = 608;

// Tab 5: Tools & Hash
const ID_TOOL_FILE: isize = 700;
const ID_TOOL_BROWSE: isize = 701;
const ID_TOOL_EXPECTED: isize = 702;
const ID_TOOL_BTN_HASH: isize = 703;
const ID_TOOL_HASH_OUT: isize = 704;
const ID_TOOL_BTN_SCAN_RO: isize = 705;
const ID_TOOL_BTN_BADBLOCKS: isize = 706;
const ID_TOOL_RESTORE_FS: isize = 707;
const ID_TOOL_BTN_RESTORE: isize = 708;

const TIMER_UI_POLL: usize = 1;

enum WorkerMsg {
    Log(String),
    Progress(FlashProgress),
    Done(Result<String, String>),
    HashResult(String),
    ResolvedUrl(String),
    RefreshVentoyList,
}

struct AppState {
    hwnd: HWND,
    lang: Lang,
    is_admin: bool,
    dpi: u32,
    font_ui: HFONT,
    font_bold: HFONT,
    font_mono: HFONT,
    bg_brush: HBRUSH,
    white_brush: HBRUSH,
    disks: Vec<DiskInfo>,
    ventoy_images: Vec<VentoyIsoEntry>,
    ventoy_raw_json: serde_json::Value,
    active_tab: usize,
    tab_controls: [Vec<HWND>; 6],
    worker_rx: Receiver<WorkerMsg>,
    worker_tx: Sender<WorkerMsg>,
    cancel_flag: Arc<AtomicBool>,
    busy: bool,
    log_lines: Vec<String>,
    // Frequently referenced HWNDs
    combo_disk: HWND,
    chk_usb_hdd: HWND,
    btn_lang: HWND,
    btn_uac: HWND,
    tab_ctrl: HWND,
    progress_bar: HWND,
    lbl_status: HWND,
    edit_log: HWND,
    btn_cancel: HWND,
    // Controls map stored by ID via GetDlgItem helper
}

thread_local! {
    static APP: RefCell<Option<AppState>> = const { RefCell::new(None) };
}

fn s(dpi: u32, px: i32) -> i32 {
    (px * dpi as i32) / 96
}

fn dlg(hwnd: HWND, id: isize) -> HWND {
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetDlgItem(hwnd, id as i32) }
}

fn get_text(hwnd: HWND) -> String {
    unsafe {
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
    let w = to_wide(text);
    unsafe { SetWindowTextW(hwnd, w.as_ptr()) };
}

fn is_checked(hwnd: HWND) -> bool {
    unsafe { SendMessageW(hwnd, BM_GETCHECK, 0, 0) == BST_CHECKED as isize }
}

fn set_checked(hwnd: HWND, v: bool) {
    unsafe {
        SendMessageW(
            hwnd,
            BM_SETCHECK,
            if v { BST_CHECKED } else { BST_UNCHECKED } as usize,
            0,
        );
    }
}

fn combo_cur_sel(hwnd: HWND) -> isize {
    unsafe { SendMessageW(hwnd, CB_GETCURSEL, 0, 0) }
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
                    "— Nie wykryto pendrive'a USB (zaznacz USB HDD/SSD) —",
                    "— No removable USB drive detected (check USB HDD/SSD) —",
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

fn selected_disk(state: &AppState) -> Option<DiskInfo> {
    let idx = combo_cur_sel(state.combo_disk);
    if idx >= 0 && (idx as usize) < state.disks.len() {
        Some(state.disks[idx as usize].clone())
    } else {
        None
    }
}

fn refresh_ventoy_list(state: &mut AppState) {
    let list_hwnd = dlg(state.hwnd, ID_VTOY_LIST_ISO);
    if list_hwnd.is_null() {
        return;
    }
    unsafe { SendMessageW(list_hwnd, LB_RESETCONTENT, 0, 0) };
    state.ventoy_images.clear();
    let Some(disk) = selected_disk(state) else {
        return;
    };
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
        if let Ok((cfg, raw)) = load_ventoy_json(dl) {
            state.ventoy_raw_json = raw;
            set_checked(dlg(state.hwnd, ID_VTOY_CHK_WIN11), cfg.win11_bypass_check);
            set_checked(dlg(state.hwnd, ID_VTOY_CHK_NRO), cfg.win11_bypass_nro);
            set_checked(dlg(state.hwnd, ID_VTOY_CHK_REMOUNT), cfg.linux_remount);
            set_checked(dlg(state.hwnd, ID_VTOY_CHK_DOTUND), cfg.filter_dot_underscore);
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
    unsafe {
        SendMessageW(state.tab_ctrl, TCM_SETCURSEL, state.active_tab, 0);
        InvalidateRect(state.hwnd, null(), 1);
    }
}

fn confirm_destructive(state: &AppState, disk: &DiskInfo, op_name: &str) -> bool {
    let body = if state.lang.is_pl() {
        format!(
            "UWAGA: Operacja '{}' TRWALE USUNIE DANE na dysku:\n\n{}\n\nCzy na pewno chcesz kontynuować?",
            op_name,
            disk.display_line(true)
        )
    } else {
        format!(
            "WARNING: '{}' will PERMANENTLY ERASE ALL DATA on:\n\n{}\n\nAre you sure you want to continue?",
            op_name,
            disk.display_line(false)
        )
    };
    msgbox(
        state.hwnd,
        t(state.lang, "Potwierdzenie zapisu na dysk", "Confirm Disk Write"),
        &body,
        MB_YESNO | MB_ICONWARNING,
    ) == IDYES
}

fn spawn_job<F>(state: &mut AppState, label: &str, f: F)
where
    F: FnOnce(Sender<WorkerMsg>, Arc<AtomicBool>) -> Result<String, String> + Send + 'static,
{
    if state.busy {
        msgbox(
            state.hwnd,
            "OmniFlash",
            t(
                state.lang,
                "Inna operacja jest już w toku. Poczekaj lub kliknij Anuluj.",
                "Another operation is already running. Wait or click Cancel.",
            ),
            MB_OK | MB_ICONINFORMATION,
        );
        return;
    }
    state.busy = true;
    state.cancel_flag.store(false, Ordering::Relaxed);
    set_text(state.lbl_status, label);
    append_log(state, label);
    let tx = state.worker_tx.clone();
    let cancel = Arc::clone(&state.cancel_flag);
    thread::spawn(move || {
        let tx2 = tx.clone();
        let res = f(tx, cancel);
        let _ = tx2.send(WorkerMsg::Done(res));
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

fn build_controls(hwnd: HWND, is_admin: bool, lang: Lang, initial_tab: usize) {
    let dpi = unsafe {
        let d = GetDpiForWindow(hwnd);
        if d >= 72 { d } else { 96 }
    };
    let make_font = |pt: i32, weight: i32, face: &str| -> HFONT {
        let wf = to_wide(face);
        let height = -((pt * dpi as i32) / 72);
        unsafe {
            CreateFontW(height, 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 0, 0, wf.as_ptr())
        }
    };
    let font_ui = make_font(9, 400, "Segoe UI");
    let font_bold = make_font(9, 600, "Segoe UI");
    let font_mono = make_font(9, 400, "Consolas");
    let bg_brush = unsafe { CreateSolidBrush(CLR_BG) };
    let white_brush = unsafe { CreateSolidBrush(CLR_WHITE) };

    // Top bar (below 64px navy header)
    let _lbl_d = mk_ctrl(hwnd, "STATIC", t(lang, "Dysk docelowy:", "Target drive:"), 0, 0, 16, 76, 100, 22, 90, font_bold, dpi);
    let combo_disk = mk_ctrl(hwnd, "COMBOBOX", "", CBS_DROPDOWNLIST | WS_VSCROLL | WS_TABSTOP | WS_VISIBLE, 0, 118, 72, 470, 260, ID_COMBO_DISK, font_ui, dpi);
    let _b_ref = mk_ctrl(hwnd, "BUTTON", t(lang, "Odśwież", "Refresh"), BS_PUSHBUTTON | WS_TABSTOP | WS_VISIBLE, 0, 596, 72, 76, 26, ID_BTN_REFRESH, font_ui, dpi);
    let chk_usb_hdd = mk_ctrl(hwnd, "BUTTON", "USB HDD/SSD", BS_AUTOCHECKBOX | WS_TABSTOP | WS_VISIBLE, 0, 680, 74, 106, 22, ID_CHK_USB_HDD, font_ui, dpi);
    let _b_ej = mk_ctrl(hwnd, "BUTTON", t(lang, "Wysuń", "Eject"), BS_PUSHBUTTON | WS_TABSTOP | WS_VISIBLE, 0, 792, 72, 64, 26, ID_BTN_EJECT, font_ui, dpi);
    let btn_lang = mk_ctrl(hwnd, "BUTTON", lang.code(), BS_PUSHBUTTON | WS_TABSTOP | WS_VISIBLE, 0, 864, 72, 96, 26, ID_BTN_LANG, font_bold, dpi);

    // Header UAC badge button (drawn inside top header right corner)
    let btn_uac = mk_ctrl(
        hwnd,
        "BUTTON",
        if is_admin {
            t(lang, "ADMIN ✓", "ADMIN ✓")
        } else {
            t(lang, "Podnieś UAC", "Elevate UAC")
        },
        BS_PUSHBUTTON | WS_TABSTOP | WS_VISIBLE,
        0,
        850,
        18,
        112,
        28,
        ID_BTN_UAC,
        font_bold,
        dpi,
    );

    // Ensure labels are visible
    unsafe { ShowWindow(_lbl_d, SW_SHOW) };

    // Tab Control
    let tab_ctrl = mk_ctrl(hwnd, "SysTabControl32", "", WS_VISIBLE | WS_TABSTOP, 0, 14, 106, 950, 384, ID_TAB, font_bold, dpi);
    let tab_names = [
        t(lang, "1. Etcher (Flash / Klon)", "1. Etcher (Flash / Clone)"),
        t(lang, "2. Ventoy (Multi-Boot)", "2. Ventoy (Multi-Boot)"),
        t(lang, "3. Rufus (Bootowalny USB)", "3. Rufus (Bootable USB)"),
        t(lang, "4. Windows 11/10 Bypass", "4. Windows 11/10 Bypass"),
        t(lang, "5. Pobieranie ISO", "5. ISO Downloader"),
        t(lang, "6. Narzędzia i Hash", "6. Tools / Hash"),
    ];
    for (i, nm) in tab_names.iter().enumerate() {
        let mut wn = to_wide(nm);
        let item = TCITEMW {
            mask: TCIF_TEXT,
            dwState: 0,
            dwStateMask: 0,
            pszText: wn.as_mut_ptr(),
            cchTextMax: 0,
            iImage: -1,
            lParam: 0,
        };
        unsafe { SendMessageW(tab_ctrl, TCM_INSERTITEMW, i, &item as *const _ as isize) };
    }

    // Bottom persistent status + progress + log panel
    let lbl_status = mk_ctrl(hwnd, "STATIC", t(lang, "Gotowy — OmniFlash 3-w-1 (balenaEtcher + Ventoy + Rufus)", "Ready — OmniFlash 3-in-1 (balenaEtcher + Ventoy + Rufus)"), WS_VISIBLE, 0, 16, 498, 690, 22, ID_LBL_STATUS, font_bold, dpi);
    let btn_cancel = mk_ctrl(hwnd, "BUTTON", t(lang, "Anuluj", "Cancel"), BS_PUSHBUTTON | WS_TABSTOP | WS_VISIBLE, 0, 796, 494, 80, 26, ID_BTN_CANCEL, font_ui, dpi);
    let _b_cpy = mk_ctrl(hwnd, "BUTTON", t(lang, "Kopiuj log", "Copy log"), BS_PUSHBUTTON | WS_TABSTOP | WS_VISIBLE, 0, 882, 494, 82, 26, ID_BTN_COPY_LOG, font_ui, dpi);
    let progress_bar = mk_ctrl(hwnd, "msctls_progress32", "", WS_VISIBLE, 0, 16, 524, 948, 22, ID_PROGRESS, font_ui, dpi);
    unsafe { SendMessageW(progress_bar, PBM_SETRANGE32, 0, 100) };
    let edit_log = mk_ctrl(
        hwnd,
        "EDIT",
        "",
        WS_VISIBLE | WS_VSCROLL | ES_MULTILINE | ES_AUTOVSCROLL | ES_READONLY,
        WS_EX_CLIENTEDGE,
        16,
        552,
        948,
        118,
        ID_EDIT_LOG,
        font_mono,
        dpi,
    );

    let mut tab_controls: [Vec<HWND>; 6] = Default::default();
    let add = |tc: &mut [Vec<HWND>; 6], ti: usize, h: HWND| tc[ti].push(h);

    // ── TAB 0: BALENA ETCHER ──
    add(&mut tab_controls, 0, mk_ctrl(hwnd, "STATIC", t(lang, "Plik obrazu (.iso, .img, .raw, .gz, .xz, .bz2, .zst, .zip):", "Image file (.iso, .img, .raw, .gz, .xz, .bz2, .zst, .zip):"), 0, 0, 32, 146, 500, 20, 290, font_bold, dpi));
    add(&mut tab_controls, 0, mk_ctrl(hwnd, "EDIT", "", ES_AUTOHSCROLL | WS_TABSTOP, WS_EX_CLIENTEDGE, 32, 168, 790, 26, ID_ETCHER_SRC, font_ui, dpi));
    add(&mut tab_controls, 0, mk_ctrl(hwnd, "BUTTON", t(lang, "Przeglądaj…", "Browse…"), BS_PUSHBUTTON | WS_TABSTOP, 0, 830, 168, 114, 26, ID_ETCHER_BROWSE, font_ui, dpi));

    add(&mut tab_controls, 0, mk_ctrl(hwnd, "STATIC", t(lang, "Flash bezpośrednio z URL (HTTP/HTTPS, opcjonalne logowanie):", "Flash directly from URL (HTTP/HTTPS, optional auth):"), 0, 0, 32, 208, 500, 20, 291, font_bold, dpi));
    add(&mut tab_controls, 0, mk_ctrl(hwnd, "EDIT", "", ES_AUTOHSCROLL | WS_TABSTOP, WS_EX_CLIENTEDGE, 32, 230, 520, 26, ID_ETCHER_URL, font_ui, dpi));
    add(&mut tab_controls, 0, mk_ctrl(hwnd, "STATIC", "User:", 0, 0, 560, 234, 40, 20, 292, font_ui, dpi));
    add(&mut tab_controls, 0, mk_ctrl(hwnd, "EDIT", "", ES_AUTOHSCROLL | WS_TABSTOP, WS_EX_CLIENTEDGE, 600, 230, 100, 26, ID_ETCHER_AUTH_USER, font_ui, dpi));
    add(&mut tab_controls, 0, mk_ctrl(hwnd, "STATIC", "Pass:", 0, 0, 708, 234, 40, 20, 293, font_ui, dpi));
    add(&mut tab_controls, 0, mk_ctrl(hwnd, "EDIT", "", ES_AUTOHSCROLL | WS_TABSTOP, WS_EX_CLIENTEDGE, 748, 230, 100, 26, ID_ETCHER_AUTH_PASS, font_ui, dpi));
    add(&mut tab_controls, 0, mk_ctrl(hwnd, "BUTTON", t(lang, "Flash URL", "Flash URL"), BS_PUSHBUTTON | WS_TABSTOP, 0, 856, 230, 88, 26, ID_ETCHER_BTN_FLASH_URL, font_bold, dpi));

    let cv = mk_ctrl(hwnd, "BUTTON", t(lang, "Weryfikuj SHA-256 po zapisie (cache-bypass)", "Verify SHA-256 after write (cache-bypass)"), BS_AUTOCHECKBOX | WS_TABSTOP, 0, 32, 272, 340, 22, ID_ETCHER_CHK_VERIFY, font_ui, dpi);
    set_checked(cv, true);
    add(&mut tab_controls, 0, cv);
    add(&mut tab_controls, 0, mk_ctrl(hwnd, "BUTTON", t(lang, "Bezpiecznie wysuń dysk po zakończeniu", "Safely eject drive when finished"), BS_AUTOCHECKBOX | WS_TABSTOP, 0, 380, 272, 280, 22, ID_ETCHER_CHK_EJECT, font_ui, dpi));
    add(&mut tab_controls, 0, mk_ctrl(hwnd, "BUTTON", t(lang, "Zapis równoległy na wszystkie USB", "Parallel flash to all USB drives"), BS_AUTOCHECKBOX | WS_TABSTOP, 0, 670, 272, 270, 22, ID_ETCHER_CHK_MULTI, font_ui, dpi));

    add(&mut tab_controls, 0, mk_ctrl(hwnd, "BUTTON", t(lang, "FLASHUJ OBRAZ NA USB (Etcher)", "FLASH IMAGE TO USB (Etcher)"), BS_PUSHBUTTON | WS_TABSTOP, 0, 32, 308, 300, 40, ID_ETCHER_BTN_FLASH, font_bold, dpi));
    add(&mut tab_controls, 0, mk_ctrl(hwnd, "STATIC", t(lang, "Dysk źródłowy do klonowania / backupu:", "Source drive for clone / backup:"), 0, 0, 32, 366, 280, 20, 294, font_bold, dpi));
    add(&mut tab_controls, 0, mk_ctrl(hwnd, "COMBOBOX", "", CBS_DROPDOWNLIST | WS_VSCROLL | WS_TABSTOP, 0, 32, 388, 530, 200, ID_ETCHER_SRC_DISK, font_ui, dpi));
    add(&mut tab_controls, 0, mk_ctrl(hwnd, "BUTTON", t(lang, "Klonuj dysk → cel", "Clone drive → target"), BS_PUSHBUTTON | WS_TABSTOP, 0, 574, 386, 174, 30, ID_ETCHER_BTN_CLONE, font_ui, dpi));
    add(&mut tab_controls, 0, mk_ctrl(hwnd, "BUTTON", t(lang, "Backup → .img.gz", "Backup → .img.gz"), BS_PUSHBUTTON | WS_TABSTOP, 0, 756, 386, 188, 30, ID_ETCHER_BTN_BACKUP, font_ui, dpi));
    add(&mut tab_controls, 0, mk_ctrl(hwnd, "STATIC", t(lang, "Wspiera strumieniową dekompresję w locie bez rozpakowywania na dysk (.gz, .xz, .lzma, .bz2, .zst, .zip), autoryzację HTTP Basic oraz równoległy zapis 1→N.", "Streams & decompresses on-the-fly without staging to disk (.gz, .xz, .lzma, .bz2, .zst, .zip), HTTP Basic auth, and parallel 1→N drive flashing."), 0, 0, 32, 434, 910, 40, ID_ETCHER_INFO, font_ui, dpi));

    // ── TAB 1: VENTOY ──
    add(&mut tab_controls, 1, mk_ctrl(hwnd, "STATIC", &format!("Ventoy Engine v{} (wbudowany offline + auto-updater)", ventoy_version()), 0, 0, 32, 144, 520, 20, 390, font_bold, dpi));
    add(&mut tab_controls, 1, mk_ctrl(hwnd, "STATIC", t(lang, "System plików:", "Filesystem:"), 0, 0, 32, 174, 100, 20, 391, font_ui, dpi));
    let vfs = mk_ctrl(hwnd, "COMBOBOX", "", CBS_DROPDOWNLIST | WS_TABSTOP, 0, 134, 170, 100, 140, ID_VTOY_COMBO_FS, font_ui, dpi);
    for f in ["exFAT", "NTFS", "FAT32", "UDF"] { combo_add(vfs, f); }
    unsafe { SendMessageW(vfs, CB_SETCURSEL, 0, 0) };
    add(&mut tab_controls, 1, vfs);

    let vgpt = mk_ctrl(hwnd, "BUTTON", "GPT (UEFI)", BS_AUTOCHECKBOX | WS_TABSTOP, 0, 248, 172, 100, 22, ID_VTOY_CHK_GPT, font_ui, dpi);
    set_checked(vgpt, true);
    add(&mut tab_controls, 1, vgpt);
    let vsb = mk_ctrl(hwnd, "BUTTON", "Secure Boot", BS_AUTOCHECKBOX | WS_TABSTOP, 0, 354, 172, 110, 22, ID_VTOY_CHK_SB, font_ui, dpi);
    set_checked(vsb, true);
    add(&mut tab_controls, 1, vsb);
    add(&mut tab_controls, 1, mk_ctrl(hwnd, "BUTTON", "NOUSBCheck", BS_AUTOCHECKBOX | WS_TABSTOP, 0, 470, 172, 110, 22, ID_VTOY_CHK_NOUSB, font_ui, dpi));

    add(&mut tab_controls, 1, mk_ctrl(hwnd, "STATIC", t(lang, "Rezerwa (MB):", "Reserve (MB):"), 0, 0, 588, 174, 92, 20, 392, font_ui, dpi));
    add(&mut tab_controls, 1, mk_ctrl(hwnd, "EDIT", "0", ES_AUTOHSCROLL | WS_TABSTOP, WS_EX_CLIENTEDGE, 682, 170, 68, 24, ID_VTOY_EDIT_RESERVE, font_ui, dpi));
    add(&mut tab_controls, 1, mk_ctrl(hwnd, "STATIC", t(lang, "Etykieta:", "Label:"), 0, 0, 760, 174, 62, 20, 393, font_ui, dpi));
    add(&mut tab_controls, 1, mk_ctrl(hwnd, "EDIT", "Ventoy", ES_AUTOHSCROLL | WS_TABSTOP, WS_EX_CLIENTEDGE, 824, 170, 120, 24, ID_VTOY_EDIT_LABEL, font_ui, dpi));

    add(&mut tab_controls, 1, mk_ctrl(hwnd, "BUTTON", t(lang, "Zainstaluj Ventoy (/I)", "Install Ventoy (/I)"), BS_PUSHBUTTON | WS_TABSTOP, 0, 32, 204, 160, 30, ID_VTOY_BTN_INSTALL, font_bold, dpi));
    add(&mut tab_controls, 1, mk_ctrl(hwnd, "BUTTON", t(lang, "Aktualizuj (/U)", "Update (/U)"), BS_PUSHBUTTON | WS_TABSTOP, 0, 198, 204, 130, 30, ID_VTOY_BTN_UPDATE, font_ui, dpi));
    add(&mut tab_controls, 1, mk_ctrl(hwnd, "BUTTON", t(lang, "Bez utraty danych", "Non-destructive"), BS_PUSHBUTTON | WS_TABSTOP, 0, 334, 204, 150, 30, ID_VTOY_BTN_NONDEST, font_ui, dpi));
    add(&mut tab_controls, 1, mk_ctrl(hwnd, "BUTTON", "VentoyPlugson", BS_PUSHBUTTON | WS_TABSTOP, 0, 490, 204, 130, 30, ID_VTOY_BTN_PLUGSON, font_ui, dpi));
    add(&mut tab_controls, 1, mk_ctrl(hwnd, "BUTTON", "VentoyVlnk", BS_PUSHBUTTON | WS_TABSTOP, 0, 626, 204, 110, 30, ID_VTOY_BTN_VLNK, font_ui, dpi));
    add(&mut tab_controls, 1, mk_ctrl(hwnd, "BUTTON", t(lang, "Sprawdź aktualizację", "Check update"), BS_PUSHBUTTON | WS_TABSTOP, 0, 742, 204, 202, 30, ID_VTOY_BTN_CHECK_UPD, font_ui, dpi));

    // Left: ISO manager list
    add(&mut tab_controls, 1, mk_ctrl(hwnd, "STATIC", t(lang, "Obrazy ISO / WIM / IMG / VHD / DAT na dysku Ventoy:", "Images (ISO / WIM / IMG / VHD / DAT) on Ventoy drive:"), 0, 0, 32, 248, 490, 20, 394, font_bold, dpi));
    add(&mut tab_controls, 1, mk_ctrl(hwnd, "LISTBOX", "", WS_VSCROLL | WS_BORDER | WS_TABSTOP, WS_EX_CLIENTEDGE, 32, 270, 500, 160, ID_VTOY_LIST_ISO, font_mono, dpi));
    add(&mut tab_controls, 1, mk_ctrl(hwnd, "BUTTON", t(lang, "+ Kopiuj ISO (+SHA256)", "+ Copy ISO (+SHA256)"), BS_PUSHBUTTON | WS_TABSTOP, 0, 32, 438, 174, 28, ID_VTOY_BTN_ADD_ISO, font_ui, dpi));
    add(&mut tab_controls, 1, mk_ctrl(hwnd, "BUTTON", t(lang, "Usuń zaznaczony", "Delete selected"), BS_PUSHBUTTON | WS_TABSTOP, 0, 212, 438, 144, 28, ID_VTOY_BTN_DEL_ISO, font_ui, dpi));
    add(&mut tab_controls, 1, mk_ctrl(hwnd, "BUTTON", t(lang, "+ Plik .dat (1 GB)", "+ Persistence .dat"), BS_PUSHBUTTON | WS_TABSTOP, 0, 362, 438, 170, 28, ID_VTOY_BTN_NEW_DAT, font_ui, dpi));

    // Right: Native ventoy.json studio
    add(&mut tab_controls, 1, mk_ctrl(hwnd, "STATIC", t(lang, "Konfigurator /ventoy/ventoy.json:", "Native /ventoy/ventoy.json studio:"), 0, 0, 550, 248, 380, 20, 395, font_bold, dpi));
    add(&mut tab_controls, 1, mk_ctrl(hwnd, "BUTTON", "VTOY_WIN11_BYPASS_CHECK (TPM/RAM/SB)", BS_AUTOCHECKBOX | WS_TABSTOP, 0, 550, 274, 390, 24, ID_VTOY_CHK_WIN11, font_ui, dpi));
    add(&mut tab_controls, 1, mk_ctrl(hwnd, "BUTTON", "VTOY_WIN11_BYPASS_NRO (konto lokalne)", BS_AUTOCHECKBOX | WS_TABSTOP, 0, 550, 302, 390, 24, ID_VTOY_CHK_NRO, font_ui, dpi));
    add(&mut tab_controls, 1, mk_ctrl(hwnd, "BUTTON", "VTOY_LINUX_REMOUNT", BS_AUTOCHECKBOX | WS_TABSTOP, 0, 550, 330, 390, 24, ID_VTOY_CHK_REMOUNT, font_ui, dpi));
    add(&mut tab_controls, 1, mk_ctrl(hwnd, "BUTTON", "VTOY_FILT_DOT_UNDERSCORE_FILE (macOS)", BS_AUTOCHECKBOX | WS_TABSTOP, 0, 550, 358, 390, 24, ID_VTOY_CHK_DOTUND, font_ui, dpi));
    add(&mut tab_controls, 1, mk_ctrl(hwnd, "BUTTON", t(lang, "Zapisz ventoy.json", "Save ventoy.json"), BS_PUSHBUTTON | WS_TABSTOP, 0, 550, 394, 186, 32, ID_VTOY_BTN_SAVE_JSON, font_bold, dpi));
    add(&mut tab_controls, 1, mk_ctrl(hwnd, "BUTTON", t(lang, "Podpnij autounattend.xml", "Bind autounattend.xml"), BS_PUSHBUTTON | WS_TABSTOP, 0, 744, 394, 200, 32, ID_VTOY_BTN_BIND_XML, font_ui, dpi));

    // ── TAB 2: RUFUS ──
    add(&mut tab_controls, 2, mk_ctrl(hwnd, "STATIC", t(lang, "Obraz ISO / IMG (Windows 10/11, Linux, LiveCD):", "ISO / IMG image (Windows 10/11, Linux, LiveCD):"), 0, 0, 32, 146, 500, 20, 490, font_bold, dpi));
    add(&mut tab_controls, 2, mk_ctrl(hwnd, "EDIT", "", ES_AUTOHSCROLL | WS_TABSTOP, WS_EX_CLIENTEDGE, 32, 168, 670, 26, ID_RUFUS_ISO, font_ui, dpi));
    add(&mut tab_controls, 2, mk_ctrl(hwnd, "BUTTON", t(lang, "Przeglądaj…", "Browse…"), BS_PUSHBUTTON | WS_TABSTOP, 0, 710, 168, 110, 26, ID_RUFUS_BROWSE, font_ui, dpi));
    add(&mut tab_controls, 2, mk_ctrl(hwnd, "BUTTON", t(lang, "Analizuj ISO", "Inspect ISO"), BS_PUSHBUTTON | WS_TABSTOP, 0, 828, 168, 116, 26, ID_RUFUS_BTN_INSPECT, font_ui, dpi));

    add(&mut tab_controls, 2, mk_ctrl(hwnd, "STATIC", t(lang, "Tryb / Bootloader:", "Boot mode / loader:"), 0, 0, 32, 208, 140, 20, 491, font_bold, dpi));
    let rmode = mk_ctrl(hwnd, "COMBOBOX", "", CBS_DROPDOWNLIST | WS_VSCROLL | WS_TABSTOP, 0, 32, 228, 330, 240, ID_RUFUS_MODE, font_ui, dpi);
    for m in [
        "Windows Standard (ISO + UEFI:NTFS / FAT32)",
        "Windows To Go (DISM + BCDBoot)",
        "Linux / Rescue ISO (Syslinux + Persistence)",
        "DD Image Mode (raw block copy)",
        "Non-bootable (Format only)",
        "FreeDOS (bootowalny DOS)",
        "Syslinux 6.03 (standalone)",
        "GRUB2 BIOS (standalone)",
        "Grub4DOS (grldr.mbr)",
        "UEFI:NTFS (standalone ESP)",
        "ReactOS MBR (standalone)",
    ] { combo_add(rmode, m); }
    unsafe { SendMessageW(rmode, CB_SETCURSEL, 0, 0) };
    add(&mut tab_controls, 2, rmode);

    add(&mut tab_controls, 2, mk_ctrl(hwnd, "STATIC", t(lang, "Schemat:", "Scheme:"), 0, 0, 376, 208, 80, 20, 492, font_bold, dpi));
    let rpart = mk_ctrl(hwnd, "COMBOBOX", "", CBS_DROPDOWNLIST | WS_TABSTOP, 0, 376, 228, 110, 120, ID_RUFUS_PART, font_ui, dpi);
    combo_add(rpart, "GPT (UEFI)");
    combo_add(rpart, "MBR (BIOS)");
    unsafe { SendMessageW(rpart, CB_SETCURSEL, 0, 0) };
    add(&mut tab_controls, 2, rpart);

    add(&mut tab_controls, 2, mk_ctrl(hwnd, "STATIC", t(lang, "System plików:", "Filesystem:"), 0, 0, 498, 208, 100, 20, 493, font_bold, dpi));
    let rfs = mk_ctrl(hwnd, "COMBOBOX", "", CBS_DROPDOWNLIST | WS_TABSTOP, 0, 498, 228, 120, 120, ID_RUFUS_FS, font_ui, dpi);
    combo_add(rfs, "NTFS");
    combo_add(rfs, "FAT32 (>32GB)");
    combo_add(rfs, "exFAT");
    unsafe { SendMessageW(rfs, CB_SETCURSEL, 0, 0) };
    add(&mut tab_controls, 2, rfs);

    add(&mut tab_controls, 2, mk_ctrl(hwnd, "STATIC", t(lang, "Etykieta:", "Label:"), 0, 0, 630, 208, 90, 20, 494, font_bold, dpi));
    add(&mut tab_controls, 2, mk_ctrl(hwnd, "EDIT", "OMNIFLASH", ES_AUTOHSCROLL | WS_TABSTOP, WS_EX_CLIENTEDGE, 630, 228, 140, 25, ID_RUFUS_LABEL, font_ui, dpi));

    add(&mut tab_controls, 2, mk_ctrl(hwnd, "STATIC", "Persist (MB):", 0, 0, 782, 208, 86, 20, 495, font_bold, dpi));
    add(&mut tab_controls, 2, mk_ctrl(hwnd, "EDIT", "0", ES_AUTOHSCROLL | WS_TABSTOP, WS_EX_CLIENTEDGE, 782, 228, 76, 25, ID_RUFUS_PERS_MB, font_ui, dpi));

    add(&mut tab_controls, 2, mk_ctrl(hwnd, "STATIC", "WTG Idx:", 0, 0, 868, 208, 70, 20, 496, font_bold, dpi));
    add(&mut tab_controls, 2, mk_ctrl(hwnd, "EDIT", "1", ES_AUTOHSCROLL | WS_TABSTOP, WS_EX_CLIENTEDGE, 868, 228, 76, 25, ID_RUFUS_WTG_IDX, font_ui, dpi));

    let rq = mk_ctrl(hwnd, "BUTTON", t(lang, "Szybkie formatowanie", "Quick format"), BS_AUTOCHECKBOX | WS_TABSTOP, 0, 32, 268, 200, 22, ID_RUFUS_CHK_QUICK, font_ui, dpi);
    set_checked(rq, true);
    add(&mut tab_controls, 2, rq);
    let rsp = mk_ctrl(hwnd, "BUTTON", t(lang, "Dziel install.wim >4GB (FAT32 SWM)", "Split install.wim >4GB (FAT32 SWM)"), BS_AUTOCHECKBOX | WS_TABSTOP, 0, 240, 268, 290, 22, ID_RUFUS_CHK_SPLIT, font_ui, dpi);
    set_checked(rsp, true);
    add(&mut tab_controls, 2, rsp);
    let run = mk_ctrl(hwnd, "BUTTON", t(lang, "Zastosuj opcje Windows 11/10 (z zakładki 4)", "Apply Windows 11/10 bypasses (from Tab 4)"), BS_AUTOCHECKBOX | WS_TABSTOP, 0, 540, 268, 390, 22, ID_RUFUS_CHK_UNATTEND, font_ui, dpi);
    set_checked(run, true);
    add(&mut tab_controls, 2, run);

    add(&mut tab_controls, 2, mk_ctrl(hwnd, "EDIT", t(lang, "Wybierz obraz ISO i kliknij „Analizuj ISO”, aby sprawdzić ISO-9660/UDF, El Torito BIOS/UEFI, ISOHybrid oraz wykryć pliki >4 GiB.", "Select an ISO and click 'Inspect ISO' to analyze ISO-9660/UDF, El Torito BIOS/UEFI, ISOHybrid, and >4 GiB files."), ES_MULTILINE | ES_READONLY | WS_VSCROLL, WS_EX_CLIENTEDGE, 32, 304, 912, 108, ID_RUFUS_INFO, font_mono, dpi));
    add(&mut tab_controls, 2, mk_ctrl(hwnd, "BUTTON", t(lang, "START — UTWÓRZ BOOTOWALNY USB (Rufus)", "START — CREATE BOOTABLE USB (Rufus)"), BS_PUSHBUTTON | WS_TABSTOP, 0, 32, 424, 380, 40, ID_RUFUS_BTN_START, font_bold, dpi));

    // ── TAB 3: WINDOWS 11/10 BYPASS ──
    let c_tpm = mk_ctrl(hwnd, "BUTTON", t(lang, "1. Omiń wymagania TPM 2.0, Secure Boot, 4 GB RAM, CPU i dysku (LabConfig)", "1. Bypass TPM 2.0, Secure Boot, 4 GB RAM, CPU & storage checks (LabConfig)"), BS_AUTOCHECKBOX | WS_TABSTOP, 0, 32, 148, 540, 24, ID_WUE_TPM, font_ui, dpi);
    set_checked(c_tpm, true);
    add(&mut tab_controls, 3, c_tpm);
    let c_nro = mk_ctrl(hwnd, "BUTTON", t(lang, "2. Omiń wymóg konta Microsoft online (BypassNRO=1)", "2. Bypass mandatory Microsoft online account (BypassNRO=1)"), BS_AUTOCHECKBOX | WS_TABSTOP, 0, 32, 178, 520, 24, ID_WUE_NRO, font_ui, dpi);
    set_checked(c_nro, true);
    add(&mut tab_controls, 3, c_nro);
    add(&mut tab_controls, 3, mk_ctrl(hwnd, "BUTTON", t(lang, "3. Utwórz lokalne konto Administratora:", "3. Create local Administrator account:"), BS_AUTOCHECKBOX | WS_TABSTOP, 0, 32, 208, 300, 24, ID_WUE_USER_CHK, font_ui, dpi));
    add(&mut tab_controls, 3, mk_ctrl(hwnd, "EDIT", "User", ES_AUTOHSCROLL | WS_TABSTOP, WS_EX_CLIENTEDGE, 340, 208, 170, 24, ID_WUE_USER_NAME, font_ui, dpi));
    let c_loc = mk_ctrl(hwnd, "BUTTON", t(lang, "4. Kopiuj ustawienia regionalne i klawiaturę z tego PC", "4. Duplicate regional settings & keyboard from this PC"), BS_AUTOCHECKBOX | WS_TABSTOP, 0, 32, 238, 500, 24, ID_WUE_LOCALE, font_ui, dpi);
    set_checked(c_loc, true);
    add(&mut tab_controls, 3, c_loc);
    let c_pri = mk_ctrl(hwnd, "BUTTON", t(lang, "5. Wyłącz telemetrię i pytania o prywatność (ProtectYourPC=3)", "5. Disable data collection & privacy prompts (ProtectYourPC=3)"), BS_AUTOCHECKBOX | WS_TABSTOP, 0, 32, 268, 520, 24, ID_WUE_PRIVACY, font_ui, dpi);
    set_checked(c_pri, true);
    add(&mut tab_controls, 3, c_pri);
    let c_bl = mk_ctrl(hwnd, "BUTTON", t(lang, "6. Wyłącz automatyczne szyfrowanie BitLocker", "6. Disable automatic BitLocker device encryption"), BS_AUTOCHECKBOX | WS_TABSTOP, 0, 32, 298, 520, 24, ID_WUE_BITLOCKER, font_ui, dpi);
    set_checked(c_bl, true);
    add(&mut tab_controls, 3, c_bl);
    let c_qol = mk_ctrl(hwnd, "BUTTON", t(lang, "7. Rufus QoL (wyłącz Copilot, Fast Startup, OneDrive, Teams, klasyczne menu)", "7. Rufus QoL (disable Copilot, Fast Startup, OneDrive, Teams, classic menu)"), BS_AUTOCHECKBOX | WS_TABSTOP, 0, 32, 328, 540, 24, ID_WUE_QOL, font_ui, dpi);
    set_checked(c_qol, true);
    add(&mut tab_controls, 3, c_qol);
    add(&mut tab_controls, 3, mk_ctrl(hwnd, "BUTTON", t(lang, "8. Ukryj dyski wewnętrzne w Windows To Go (SanPolicy=4)", "8. Keep internal drives offline for Windows To Go (SanPolicy=4)"), BS_AUTOCHECKBOX | WS_TABSTOP, 0, 32, 358, 520, 24, ID_WUE_OFFLINE_WTG, font_ui, dpi));
    add(&mut tab_controls, 3, mk_ctrl(hwnd, "BUTTON", t(lang, "9. Wdróż politykę bootloadera Windows UEFI CA 2023 (SkuSiPolicy.p7b)", "9. Apply Windows UEFI CA 2023 bootloader policy (SkuSiPolicy.p7b)"), BS_AUTOCHECKBOX | WS_TABSTOP, 0, 32, 388, 520, 24, ID_WUE_CA2023, font_ui, dpi));

    add(&mut tab_controls, 3, mk_ctrl(hwnd, "BUTTON", t(lang, "Podgląd XML", "Preview XML"), BS_PUSHBUTTON | WS_TABSTOP, 0, 32, 426, 160, 32, ID_WUE_BTN_PREVIEW, font_bold, dpi));
    add(&mut tab_controls, 3, mk_ctrl(hwnd, "BUTTON", t(lang, "Zapisz autounattend.xml…", "Save autounattend.xml…"), BS_PUSHBUTTON | WS_TABSTOP, 0, 202, 426, 220, 32, ID_WUE_BTN_SAVE, font_ui, dpi));
    add(&mut tab_controls, 3, mk_ctrl(hwnd, "EDIT", "", ES_MULTILINE | ES_READONLY | WS_VSCROLL | ES_AUTOVSCROLL, WS_EX_CLIENTEDGE, 584, 148, 360, 310, ID_WUE_PREVIEW, font_mono, dpi));

    // ── TAB 4: ISO DOWNLOADER ──
    add(&mut tab_controls, 4, mk_ctrl(hwnd, "STATIC", t(lang, "Oficjalny Windows 11/10 ISO (Microsoft via Fido.ps1):", "Official Windows 11/10 ISO (Microsoft via Fido.ps1):"), 0, 0, 32, 146, 520, 20, 690, font_bold, dpi));
    let wver = mk_ctrl(hwnd, "COMBOBOX", "", CBS_DROPDOWNLIST | WS_TABSTOP, 0, 32, 170, 120, 120, ID_DL_WIN_VER, font_ui, dpi);
    combo_add(wver, "11");
    combo_add(wver, "10");
    unsafe { SendMessageW(wver, CB_SETCURSEL, 0, 0) };
    add(&mut tab_controls, 4, wver);
    let wlang = mk_ctrl(hwnd, "COMBOBOX", "", CBS_DROPDOWNLIST | WS_TABSTOP, 0, 160, 170, 150, 120, ID_DL_WIN_LANG, font_ui, dpi);
    combo_add(wlang, "Polish");
    combo_add(wlang, "English");
    combo_add(wlang, "German");
    unsafe { SendMessageW(wlang, CB_SETCURSEL, 0, 0) };
    add(&mut tab_controls, 4, wlang);
    let warch = mk_ctrl(hwnd, "COMBOBOX", "", CBS_DROPDOWNLIST | WS_TABSTOP, 0, 318, 170, 100, 120, ID_DL_WIN_ARCH, font_ui, dpi);
    combo_add(warch, "x64");
    combo_add(warch, "arm64");
    unsafe { SendMessageW(warch, CB_SETCURSEL, 0, 0) };
    add(&mut tab_controls, 4, warch);
    add(&mut tab_controls, 4, mk_ctrl(hwnd, "BUTTON", t(lang, "Pobierz link z Microsoft (Fido)", "Resolve Microsoft URL (Fido)"), BS_PUSHBUTTON | WS_TABSTOP, 0, 428, 168, 250, 28, ID_DL_BTN_FIDO, font_bold, dpi));

    add(&mut tab_controls, 4, mk_ctrl(hwnd, "STATIC", t(lang, "Katalog oficjalnych obrazów Linux / Rescue / UEFI Shell:", "Curated official Linux / Rescue / UEFI Shell ISOs:"), 0, 0, 32, 210, 520, 20, 691, font_bold, dpi));
    let cat_list = mk_ctrl(hwnd, "LISTBOX", "", WS_VSCROLL | WS_BORDER | WS_TABSTOP, WS_EX_CLIENTEDGE, 32, 232, 912, 134, ID_DL_LIST_CATALOG, font_mono, dpi);
    for c in curated_iso_catalog() {
        list_add(cat_list, &format!("[{:6}] {} — {}", c.category, c.name, c.url));
    }
    add(&mut tab_controls, 4, cat_list);

    add(&mut tab_controls, 4, mk_ctrl(hwnd, "STATIC", t(lang, "URL pobierania:", "Download URL:"), 0, 0, 32, 378, 120, 20, 692, font_bold, dpi));
    add(&mut tab_controls, 4, mk_ctrl(hwnd, "EDIT", "", ES_AUTOHSCROLL | WS_TABSTOP, WS_EX_CLIENTEDGE, 32, 398, 912, 26, ID_DL_URL, font_ui, dpi));
    add(&mut tab_controls, 4, mk_ctrl(hwnd, "BUTTON", t(lang, "Pobierz na dysk lokalny…", "Download to local file…"), BS_PUSHBUTTON | WS_TABSTOP, 0, 32, 434, 240, 34, ID_DL_BTN_TO_FILE, font_bold, dpi));
    add(&mut tab_controls, 4, mk_ctrl(hwnd, "BUTTON", t(lang, "Pobierz prosto na USB Ventoy", "Download directly to Ventoy USB"), BS_PUSHBUTTON | WS_TABSTOP, 0, 284, 434, 270, 34, ID_DL_BTN_TO_VENTOY, font_ui, dpi));
    add(&mut tab_controls, 4, mk_ctrl(hwnd, "STATIC", "", 0, 0, 570, 442, 370, 20, ID_DL_STATUS, font_ui, dpi));

    // ── TAB 5: TOOLS & HASH ──
    add(&mut tab_controls, 5, mk_ctrl(hwnd, "STATIC", t(lang, "Kalkulator sum kontrolnych (MD5 + SHA-1 + SHA-256 + SHA-512):", "Streaming checksum calculator (MD5 + SHA-1 + SHA-256 + SHA-512):"), 0, 0, 32, 146, 560, 20, 790, font_bold, dpi));
    add(&mut tab_controls, 5, mk_ctrl(hwnd, "EDIT", "", ES_AUTOHSCROLL | WS_TABSTOP, WS_EX_CLIENTEDGE, 32, 168, 690, 26, ID_TOOL_FILE, font_ui, dpi));
    add(&mut tab_controls, 5, mk_ctrl(hwnd, "BUTTON", t(lang, "Wybierz plik…", "Select file…"), BS_PUSHBUTTON | WS_TABSTOP, 0, 730, 168, 110, 26, ID_TOOL_BROWSE, font_ui, dpi));
    add(&mut tab_controls, 5, mk_ctrl(hwnd, "BUTTON", t(lang, "Oblicz hashe", "Compute hashes"), BS_PUSHBUTTON | WS_TABSTOP, 0, 846, 168, 98, 26, ID_TOOL_BTN_HASH, font_bold, dpi));
    add(&mut tab_controls, 5, mk_ctrl(hwnd, "STATIC", t(lang, "Oczekiwany hash (opcjonalnie):", "Expected hash (optional):"), 0, 0, 32, 204, 220, 20, 791, font_ui, dpi));
    add(&mut tab_controls, 5, mk_ctrl(hwnd, "EDIT", "", ES_AUTOHSCROLL | WS_TABSTOP, WS_EX_CLIENTEDGE, 256, 202, 688, 24, ID_TOOL_EXPECTED, font_mono, dpi));
    add(&mut tab_controls, 5, mk_ctrl(hwnd, "EDIT", "", ES_MULTILINE | ES_READONLY | WS_VSCROLL, WS_EX_CLIENTEDGE, 32, 236, 912, 108, ID_TOOL_HASH_OUT, font_mono, dpi));

    add(&mut tab_controls, 5, mk_ctrl(hwnd, "STATIC", t(lang, "Diagnostyka USB, wykrywanie podróbek (fake capacity) i przywracanie pełnej pojemności:", "USB diagnostics, counterfeit capacity detector & 1-click full capacity restorer:"), 0, 0, 32, 358, 780, 20, 792, font_bold, dpi));
    add(&mut tab_controls, 5, mk_ctrl(hwnd, "BUTTON", t(lang, "Skan odczytu (bezpieczny)", "Read-only scan (safe)"), BS_PUSHBUTTON | WS_TABSTOP, 0, 32, 388, 220, 36, ID_TOOL_BTN_SCAN_RO, font_ui, dpi));
    add(&mut tab_controls, 5, mk_ctrl(hwnd, "BUTTON", t(lang, "Test Bad Blocks + Fake USB (niszczący)", "Bad Blocks + Fake USB (destructive)"), BS_PUSHBUTTON | WS_TABSTOP, 0, 264, 388, 280, 36, ID_TOOL_BTN_BADBLOCKS, font_ui, dpi));

    let rfs_rst = mk_ctrl(hwnd, "COMBOBOX", "", CBS_DROPDOWNLIST | WS_TABSTOP, 0, 580, 394, 110, 120, ID_TOOL_RESTORE_FS, font_ui, dpi);
    for f in ["exFAT", "NTFS", "FAT32"] { combo_add(rfs_rst, f); }
    unsafe { SendMessageW(rfs_rst, CB_SETCURSEL, 0, 0) };
    add(&mut tab_controls, 5, rfs_rst);
    add(&mut tab_controls, 5, mk_ctrl(hwnd, "BUTTON", t(lang, "Przywróć pełną pojemność USB", "Restore full USB capacity"), BS_PUSHBUTTON | WS_TABSTOP, 0, 698, 388, 246, 36, ID_TOOL_BTN_RESTORE, font_bold, dpi));

    let (tx, rx) = channel();
    let mut state = AppState {
        hwnd,
        lang,
        is_admin,
        dpi,
        font_ui,
        font_bold,
        font_mono,
        bg_brush,
        white_brush,
        disks: Vec::new(),
        ventoy_images: Vec::new(),
        ventoy_raw_json: serde_json::json!({}),
        active_tab: initial_tab,
        tab_controls,
        worker_rx: rx,
        worker_tx: tx,
        cancel_flag: Arc::new(AtomicBool::new(false)),
        busy: false,
        log_lines: Vec::new(),
        combo_disk,
        chk_usb_hdd,
        btn_lang,
        btn_uac,
        tab_ctrl,
        progress_bar,
        lbl_status,
        edit_log,
        btn_cancel,
    };

    // Pre-populate autounattend preview on Tab 4 (Win32 EDIT requires CRLF)
    if let Ok(xml) = generate_autounattend_xml(&collect_unattend_options(hwnd)) {
        set_text(dlg(hwnd, ID_WUE_PREVIEW), &xml.replace('\n', "\r\n"));
    }

    refresh_disks_ui(&mut state);
    append_log(
        &mut state,
        &format!(
            "OmniFlash v{} ready | Ventoy {} | Admin: {}",
            APP_VERSION,
            ventoy_version(),
            if is_admin { "YES" } else { "NO (read-only mode)" }
        ),
    );
    switch_tab(&mut state, initial_tab);
    APP.with(|cell| *cell.borrow_mut() = Some(state));
}

fn rebuild_language(hwnd: HWND) {
    // Destroy child windows and recreate cleanly in toggled language
    let (next_lang, is_admin, tab, logs) = APP.with(|cell| {
        let mut guard = cell.borrow_mut();
        let st = guard.as_mut().unwrap();
        let nl = st.lang.toggle();
        let tab = st.active_tab;
        let adm = st.is_admin;
        let logs = st.log_lines.clone();
        unsafe {
            let mut child = windows_sys::Win32::UI::WindowsAndMessaging::GetWindow(hwnd, 5); // GW_CHILD
            while !child.is_null() {
                let next = windows_sys::Win32::UI::WindowsAndMessaging::GetWindow(child, 2); // GW_HWNDNEXT
                DestroyWindow(child);
                child = next;
            }
            if !st.font_ui.is_null() { DeleteObject(st.font_ui); }
            if !st.font_bold.is_null() { DeleteObject(st.font_bold); }
            if !st.font_mono.is_null() { DeleteObject(st.font_mono); }
            if !st.bg_brush.is_null() { DeleteObject(st.bg_brush); }
            if !st.white_brush.is_null() { DeleteObject(st.white_brush); }
        }
        (nl, adm, tab, logs)
    });
    build_controls(hwnd, is_admin, next_lang, tab);
    APP.with(|cell| {
        if let Some(st) = cell.borrow_mut().as_mut() {
            st.log_lines = logs;
            set_text(st.edit_log, &st.log_lines.join("\r\n"));
        }
    });
    unsafe { InvalidateRect(hwnd, null(), 1) };
}

fn handle_command(hwnd: HWND, id: isize, notif: u16) {
    // Handle catalog listbox selection to populate URL box
    if id == ID_DL_LIST_CATALOG && notif == 1 /* LBN_SELCHANGE */ {
        let lb = dlg(hwnd, ID_DL_LIST_CATALOG);
        let sel = unsafe { SendMessageW(lb, windows_sys::Win32::UI::WindowsAndMessaging::LB_GETCURSEL, 0, 0) };
        if sel >= 0 {
            if let Some(item) = curated_iso_catalog().get(sel as usize) {
                set_text(dlg(hwnd, ID_DL_URL), item.url);
            }
        }
        return;
    }

    APP.with(|cell| {
        let mut guard = cell.borrow_mut();
        let Some(state) = guard.as_mut() else { return };

        match id {
            ID_BTN_REFRESH | ID_CHK_USB_HDD => refresh_disks_ui(state),
            ID_COMBO_DISK if notif == 1 /* CBN_SELCHANGE */ => refresh_ventoy_list(state),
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
                            }
                        }
                    }
                }
            }
            ID_BTN_EJECT => {
                if let Some(d) = selected_disk(state) {
                    match eject_disk(d.disk_number) {
                        Ok(()) => {
                            append_log(state, &format!("Ejected PhysicalDrive{}", d.disk_number));
                            refresh_disks_ui(state);
                        }
                        Err(e) => append_log(state, &format!("Eject error: {}", e)),
                    }
                }
            }
            ID_BTN_CANCEL => {
                state.cancel_flag.store(true, Ordering::Relaxed);
                append_log(state, t(state.lang, "Wysyłanie żądania anulowania…", "Cancellation requested…"));
            }
            ID_BTN_COPY_LOG => {
                let txt = state.log_lines.join("\r\n");
                copy_to_clipboard(hwnd, &txt);
                append_log(state, t(state.lang, "Skopiowano log do schowka.", "Log copied to clipboard."));
            }

            // ── Etcher ──
            ID_ETCHER_BROWSE => {
                if let Some(p) = open_file_dialog(
                    hwnd,
                    "Disk Images (*.iso;*.img;*.raw;*.bin;*.gz;*.xz;*.lzma;*.bz2;*.zst;*.zip)\0*.iso;*.img;*.raw;*.bin;*.gz;*.xz;*.lzma;*.bz2;*.zst;*.zip\0All (*.*)\0*.*\0",
                    t(state.lang, "Wybierz obraz do zapisu", "Select image to flash"),
                ) {
                    set_text(dlg(hwnd, ID_ETCHER_SRC), &p.to_string_lossy());
                }
            }
            ID_ETCHER_BTN_FLASH => {
                let src_txt = get_text(dlg(hwnd, ID_ETCHER_SRC));
                if src_txt.trim().is_empty() {
                    msgbox(hwnd, "Etcher", t(state.lang, "Wybierz plik obrazu!", "Select an image file!"), MB_OK | MB_ICONWARNING);
                    return;
                }
                let multi = is_checked(dlg(hwnd, ID_ETCHER_CHK_MULTI));
                let targets: Vec<u32> = if multi {
                    state.disks.iter().filter(|d| !d.is_system).map(|d| d.disk_number).collect()
                } else {
                    selected_disk(state).into_iter().map(|d| d.disk_number).collect()
                };
                if targets.is_empty() {
                    msgbox(hwnd, "Etcher", t(state.lang, "Brak wybranego dysku USB!", "No USB target selected!"), MB_OK | MB_ICONWARNING);
                    return;
                }
                if let Some(d) = selected_disk(state) {
                    if !confirm_destructive(state, &d, "Etcher Raw Flash") { return; }
                }
                let verify = is_checked(dlg(hwnd, ID_ETCHER_CHK_VERIFY));
                let eject = is_checked(dlg(hwnd, ID_ETCHER_CHK_EJECT));
                let src = ImageSource::LocalFile(PathBuf::from(src_txt));
                spawn_job(state, "Etcher: Flashing image…", move |tx, cancel| {
                    let tx_p = tx.clone();
                    let tx_l = tx;
                    let res = flash_to_targets(
                        &src,
                        &EtcherOptions { target_disks: targets, verify_after_write: verify, auto_eject: eject },
                        &cancel,
                        move |p| { let _ = tx_p.send(WorkerMsg::Progress(p)); },
                        move |l| { let _ = tx_l.send(WorkerMsg::Log(l)); },
                    )?;
                    Ok(format!("Etcher OK: {} written ({:.1}s), SHA-256 {}", format_bytes(res.total_bytes_written), res.elapsed_secs, &res.sha256_source[..16]))
                });
            }
            ID_ETCHER_BTN_FLASH_URL => {
                let url = get_text(dlg(hwnd, ID_ETCHER_URL));
                if url.trim().is_empty() {
                    msgbox(hwnd, "Etcher URL", t(state.lang, "Wklej bezpośredni link HTTP/HTTPS!", "Paste a direct HTTP/HTTPS URL!"), MB_OK | MB_ICONWARNING);
                    return;
                }
                let Some(d) = selected_disk(state) else { return };
                if !confirm_destructive(state, &d, "Etcher Flash from URL") { return; }
                let user = get_text(dlg(hwnd, ID_ETCHER_AUTH_USER));
                let pass = get_text(dlg(hwnd, ID_ETCHER_AUTH_PASS));
                let verify = is_checked(dlg(hwnd, ID_ETCHER_CHK_VERIFY));
                let eject = is_checked(dlg(hwnd, ID_ETCHER_CHK_EJECT));
                let src = ImageSource::HttpUrl {
                    url,
                    username: if user.is_empty() { None } else { Some(user) },
                    password: if pass.is_empty() { None } else { Some(pass) },
                    bearer_token: None,
                };
                let dn = d.disk_number;
                spawn_job(state, "Etcher: Streaming from URL…", move |tx, cancel| {
                    let tx_p = tx.clone();
                    let tx_l = tx;
                    let res = flash_to_targets(
                        &src,
                        &EtcherOptions { target_disks: vec![dn], verify_after_write: verify, auto_eject: eject },
                        &cancel,
                        move |p| { let _ = tx_p.send(WorkerMsg::Progress(p)); },
                        move |l| { let _ = tx_l.send(WorkerMsg::Log(l)); },
                    )?;
                    Ok(format!("Etcher URL OK: {} written ({:.1}s)", format_bytes(res.total_bytes_written), res.elapsed_secs))
                });
            }
            ID_ETCHER_BTN_CLONE => {
                let s_idx = combo_cur_sel(dlg(hwnd, ID_ETCHER_SRC_DISK));
                if s_idx < 0 || s_idx as usize >= state.disks.len() { return; }
                let src_disk = state.disks[s_idx as usize].clone();
                let Some(dst_disk) = selected_disk(state) else { return };
                if src_disk.disk_number == dst_disk.disk_number {
                    msgbox(hwnd, "Clone", t(state.lang, "Dysk źródłowy i docelowy muszą być różne!", "Source and target drives must be different!"), MB_OK | MB_ICONWARNING);
                    return;
                }
                if !confirm_destructive(state, &dst_disk, "Disk Clone") { return; }
                let verify = is_checked(dlg(hwnd, ID_ETCHER_CHK_VERIFY));
                let clone_bytes = src_disk.size_bytes.min(dst_disk.size_bytes);
                let src = ImageSource::RawDisk { disk_number: src_disk.disk_number, total_bytes: clone_bytes };
                let dn = dst_disk.disk_number;
                spawn_job(state, "Etcher: Cloning disk…", move |tx, cancel| {
                    let tx_p = tx.clone();
                    let tx_l = tx;
                    let res = flash_to_targets(
                        &src,
                        &EtcherOptions { target_disks: vec![dn], verify_after_write: verify, auto_eject: false },
                        &cancel,
                        move |p| { let _ = tx_p.send(WorkerMsg::Progress(p)); },
                        move |l| { let _ = tx_l.send(WorkerMsg::Log(l)); },
                    )?;
                    Ok(format!("Clone complete: {} ({:.1}s)", format_bytes(res.total_bytes_written), res.elapsed_secs))
                });
            }
            ID_ETCHER_BTN_BACKUP => {
                let s_idx = combo_cur_sel(dlg(hwnd, ID_ETCHER_SRC_DISK));
                if s_idx < 0 || s_idx as usize >= state.disks.len() { return; }
                let src_disk = state.disks[s_idx as usize].clone();
                if let Some(out) = save_file_dialog(hwnd, "backup.img.gz", "GZip Image (*.img.gz)\0*.img.gz\0Raw Image (*.img)\0*.img\0", "Save disk backup") {
                    let gz = out.to_string_lossy().to_ascii_lowercase().ends_with(".gz");
                    spawn_job(state, "Backing up disk…", move |tx, cancel| {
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
                        Ok(format!("Backup OK -> {} (SHA-256 {})", out.display(), &sha[..16]))
                    });
                }
            }

            // ── Ventoy ──
            ID_VTOY_BTN_INSTALL | ID_VTOY_BTN_UPDATE | ID_VTOY_BTN_NONDEST => {
                let Some(d) = selected_disk(state) else { return };
                let action = match id {
                    ID_VTOY_BTN_UPDATE => VentoyAction::Update,
                    ID_VTOY_BTN_NONDEST => VentoyAction::NonDestructiveInstall,
                    _ => VentoyAction::Install,
                };
                if action == VentoyAction::Install && !confirm_destructive(state, &d, "Ventoy Install (/I)") {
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
                spawn_job(state, "Running Ventoy2Disk…", move |tx, _c| {
                    let tx_p = tx.clone();
                    let tx_l = tx.clone();
                    let res = run_ventoy2disk(
                        &opts,
                        move |p| { let _ = tx_p.send(WorkerMsg::Progress(p)); },
                        move |l| { let _ = tx_l.send(WorkerMsg::Log(l)); },
                    )?;
                    let _ = tx.send(WorkerMsg::RefreshVentoyList);
                    Ok(res)
                });
            }
            ID_VTOY_BTN_PLUGSON => {
                let dl = selected_disk(state).and_then(|d| d.ventoy_partition_letter.or_else(|| d.drive_letters.into_iter().next()));
                if let Err(e) = launch_ventoy_plugson(dl.as_deref()) {
                    msgbox(hwnd, "VentoyPlugson", &e, MB_OK | MB_ICONERROR);
                } else {
                    append_log(state, "Launched VentoyPlugson.exe");
                }
            }
            ID_VTOY_BTN_VLNK => {
                if let Err(e) = launch_ventoy_vlnk() {
                    msgbox(hwnd, "VentoyVlnk", &e, MB_OK | MB_ICONERROR);
                } else {
                    append_log(state, "Launched VentoyVlnk.exe");
                }
            }
            ID_VTOY_BTN_CHECK_UPD => {
                spawn_job(state, "Checking latest Ventoy on GitHub…", move |tx, _c| {
                    let info = check_ventoy_update()?;
                    if info.update_available {
                        let _ = tx.send(WorkerMsg::Log(format!("Update found: {} -> {}. Downloading & verifying SHA-256…", info.current_version, info.latest_version)));
                        let ov = download_ventoy_override(&info)?;
                        Ok(format!("Ventoy updated to {} in {}", info.latest_version, ov.display()))
                    } else {
                        Ok(format!("Ventoy is up to date ({})", info.current_version))
                    }
                });
            }
            ID_VTOY_BTN_ADD_ISO => {
                let Some(d) = selected_disk(state) else { return };
                let Some(dl) = d.ventoy_partition_letter.or_else(|| d.drive_letters.first().cloned()) else { return };
                if let Some(iso) = open_file_dialog(hwnd, "Boot Images (*.iso;*.wim;*.img;*.vhd;*.vhdx;*.efi)\0*.iso;*.wim;*.img;*.vhd;*.vhdx;*.efi\0All (*.*)\0*.*\0", "Copy ISO to Ventoy") {
                    spawn_job(state, "Copying ISO to Ventoy…", move |tx, cancel| {
                        let tx_p = tx.clone();
                        let tx_l = tx.clone();
                        let rel = copy_iso_to_ventoy(&iso, &dl, "", true, &cancel, move |p| { let _ = tx_p.send(WorkerMsg::Progress(p)); }, move |l| { let _ = tx_l.send(WorkerMsg::Log(l)); })?;
                        let _ = tx.send(WorkerMsg::RefreshVentoyList);
                        Ok(format!("Added {} to Ventoy USB", rel))
                    });
                }
            }
            ID_VTOY_BTN_DEL_ISO => {
                let sel = unsafe { SendMessageW(dlg(hwnd, ID_VTOY_LIST_ISO), LB_GETCURSEL, 0, 0) };
                if sel >= 0 && (sel as usize) < state.ventoy_images.len() {
                    let p = state.ventoy_images[sel as usize].full_path.clone();
                    if msgbox(hwnd, "Ventoy", &format!("Delete {}?", p.display()), MB_YESNO | MB_ICONWARNING) == IDYES {
                        let _ = std::fs::remove_file(&p);
                        refresh_ventoy_list(state);
                    }
                }
            }
            ID_VTOY_BTN_NEW_DAT => {
                let Some(d) = selected_disk(state) else { return };
                let Some(dl) = d.ventoy_partition_letter.or_else(|| d.drive_letters.first().cloned()) else { return };
                spawn_job(state, "Creating 1 GiB persistence .dat…", move |tx, _c| {
                    let rel = create_ventoy_persistence_file(&dl, "persistence_1GB.dat", 1024, "persistence")?;
                    let _ = tx.send(WorkerMsg::RefreshVentoyList);
                    Ok(format!("Created ext4 persistence image: {}", rel))
                });
            }
            ID_VTOY_BTN_SAVE_JSON => {
                let Some(d) = selected_disk(state) else { return };
                let Some(dl) = d.ventoy_partition_letter.or_else(|| d.drive_letters.first().cloned()) else { return };
                let mut cfg = VentoyJsonConfig::default();
                cfg.win11_bypass_check = is_checked(dlg(hwnd, ID_VTOY_CHK_WIN11));
                cfg.win11_bypass_nro = is_checked(dlg(hwnd, ID_VTOY_CHK_NRO));
                cfg.linux_remount = is_checked(dlg(hwnd, ID_VTOY_CHK_REMOUNT));
                cfg.filter_dot_underscore = is_checked(dlg(hwnd, ID_VTOY_CHK_DOTUND));
                match save_ventoy_json(&dl, &state.ventoy_raw_json, &cfg) {
                    Ok(p) => append_log(state, &format!("Saved {}", p.display())),
                    Err(e) => { msgbox(hwnd, "ventoy.json", &e, MB_OK | MB_ICONERROR); }
                }
            }
            ID_VTOY_BTN_BIND_XML => {
                let Some(d) = selected_disk(state) else { return };
                let Some(dl) = d.ventoy_partition_letter.or_else(|| d.drive_letters.first().cloned()) else { return };
                let uopts = collect_unattend_options(hwnd);
                match generate_autounattend_xml(&uopts) {
                    Ok(xml) => {
                        let xml_path = PathBuf::from(format!(r"{}\ventoy\autounattend.xml", dl.trim_end_matches('\\')));
                        let _ = std::fs::create_dir_all(xml_path.parent().unwrap());
                        if let Err(e) = std::fs::write(&xml_path, xml) {
                            msgbox(hwnd, "Ventoy XML", &e.to_string(), MB_OK | MB_ICONERROR);
                            return;
                        }
                        let mut cfg = crate::core::ventoy::parse_ventoy_json_value(&state.ventoy_raw_json);
                        let iso_rel = state.ventoy_images.iter().find(|i| i.ext == "iso").map(|i| i.rel_path.clone()).unwrap_or_else(|| "/Win11.iso".to_string());
                        cfg.auto_install.push((iso_rel.clone(), "/ventoy/autounattend.xml".to_string()));
                        if let Ok(p) = save_ventoy_json(&dl, &state.ventoy_raw_json, &cfg) {
                            append_log(state, &format!("Generated autounattend.xml & bound to {} in {}", iso_rel, p.display()));
                        }
                    }
                    Err(e) => { msgbox(hwnd, "XML", &e, MB_OK | MB_ICONERROR); }
                }
            }

            // ── Rufus ──
            ID_RUFUS_BROWSE => {
                if let Some(p) = open_file_dialog(hwnd, "ISO / Disk Images (*.iso;*.img)\0*.iso;*.img\0All (*.*)\0*.*\0", "Select ISO") {
                    set_text(dlg(hwnd, ID_RUFUS_ISO), &p.to_string_lossy());
                    if let Ok(info) = inspect_iso_file(&p) {
                        set_text(dlg(hwnd, ID_RUFUS_INFO), &info.summary_text(state.lang.is_pl()));
                        if info.is_windows_installer {
                            unsafe { SendMessageW(dlg(hwnd, ID_RUFUS_MODE), CB_SETCURSEL, 0, 0) };
                        } else if info.linux_flavor.is_some() || info.has_syslinux {
                            unsafe { SendMessageW(dlg(hwnd, ID_RUFUS_MODE), CB_SETCURSEL, 2, 0) };
                        }
                    }
                }
            }
            ID_RUFUS_BTN_INSPECT => {
                let p = PathBuf::from(get_text(dlg(hwnd, ID_RUFUS_ISO)));
                match inspect_iso_file(&p) {
                    Ok(info) => set_text(dlg(hwnd, ID_RUFUS_INFO), &info.summary_text(state.lang.is_pl())),
                    Err(e) => set_text(dlg(hwnd, ID_RUFUS_INFO), &e),
                }
            }
            ID_RUFUS_BTN_START => {
                let Some(d) = selected_disk(state) else {
                    msgbox(hwnd, "Rufus", t(state.lang, "Wybierz dysk USB!", "Select a USB drive!"), MB_OK | MB_ICONWARNING);
                    return;
                };
                if !confirm_destructive(state, &d, "Rufus Bootable USB") { return; }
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
                let fs = match combo_cur_sel(dlg(hwnd, ID_RUFUS_FS)) {
                    1 => RufusFs::Fat32,
                    2 => RufusFs::ExFat,
                    _ => RufusFs::Ntfs,
                };
                let iso_txt = get_text(dlg(hwnd, ID_RUFUS_ISO));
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
                spawn_job(state, "Rufus: Building bootable USB…", move |tx, cancel| {
                    let tx_p = tx.clone();
                    let tx_l = tx;
                    execute_rufus_job(&opts, &cancel, move |p| { let _ = tx_p.send(WorkerMsg::Progress(p)); }, move |l| { let _ = tx_l.send(WorkerMsg::Log(l)); })
                });
            }

            // ── Tab 3: Windows Bypass ──
            ID_WUE_BTN_PREVIEW => {
                match generate_autounattend_xml(&collect_unattend_options(hwnd)) {
                    Ok(xml) => set_text(dlg(hwnd, ID_WUE_PREVIEW), &xml.replace('\n', "\r\n")),
                    Err(e) => set_text(dlg(hwnd, ID_WUE_PREVIEW), &e),
                }
            }
            ID_WUE_BTN_SAVE => {
                if let Some(out) = save_file_dialog(hwnd, "autounattend.xml", "XML (*.xml)\0*.xml\0", "Save autounattend.xml") {
                    match generate_autounattend_xml(&collect_unattend_options(hwnd)) {
                        Ok(xml) => {
                            let _ = std::fs::write(&out, &xml);
                            set_text(dlg(hwnd, ID_WUE_PREVIEW), &xml.replace('\n', "\r\n"));
                            append_log(state, &format!("Saved {}", out.display()));
                        }
                        Err(e) => { msgbox(hwnd, "autounattend.xml", &e, MB_OK | MB_ICONERROR); }
                    }
                }
            }

            // ── Tab 4: Downloader ──
            ID_DL_BTN_FIDO => {
                let ver = if combo_cur_sel(dlg(hwnd, ID_DL_WIN_VER)) == 1 { "10" } else { "11" };
                let lang_s = ["Polish", "English", "German"]
                    .get(combo_cur_sel(dlg(hwnd, ID_DL_WIN_LANG)).max(0) as usize)
                    .copied()
                    .unwrap_or("Polish");
                let arch_s = if combo_cur_sel(dlg(hwnd, ID_DL_WIN_ARCH)) == 1 { "arm64" } else { "x64" };
                spawn_job(state, "Resolving Microsoft ISO via Fido.ps1…", move |tx, _c| {
                    let url = resolve_windows_iso_url_via_fido(ver, "Latest", "Home/Pro", lang_s, arch_s)?;
                    let _ = tx.send(WorkerMsg::ResolvedUrl(url.clone()));
                    Ok(format!("Resolved official Windows {} URL!", ver))
                });
            }
            ID_DL_BTN_TO_FILE => {
                let url = get_text(dlg(hwnd, ID_DL_URL));
                if url.trim().is_empty() { return; }
                let fname = url.split('?').next().unwrap_or(&url).rsplit('/').next().unwrap_or("download.iso");
                if let Some(out) = save_file_dialog(hwnd, fname, "ISO Images (*.iso)\0*.iso\0All (*.*)\0*.*\0", "Save ISO") {
                    spawn_job(state, "Downloading ISO…", move |tx, cancel| {
                        let tx_p = tx.clone();
                        let tx_l = tx;
                        let n = download_url_to_file(&url, &out, &cancel, move |p| { let _ = tx_p.send(WorkerMsg::Progress(p)); }, move |l| { let _ = tx_l.send(WorkerMsg::Log(l)); })?;
                        Ok(format!("Downloaded {} -> {}", format_bytes(n), out.display()))
                    });
                }
            }
            ID_DL_BTN_TO_VENTOY => {
                let url = get_text(dlg(hwnd, ID_DL_URL));
                if url.trim().is_empty() { return; }
                let Some(d) = selected_disk(state) else { return };
                let Some(dl) = d.ventoy_partition_letter.or_else(|| d.drive_letters.first().cloned()) else { return };
                let fname = url.split('?').next().unwrap_or(&url).rsplit('/').next().unwrap_or("download.iso").to_string();
                let out = PathBuf::from(format!(r"{}\{}", dl.trim_end_matches('\\'), fname));
                spawn_job(state, "Downloading ISO directly to Ventoy USB…", move |tx, cancel| {
                    let tx_p = tx.clone();
                    let tx_l = tx.clone();
                    let n = download_url_to_file(&url, &out, &cancel, move |p| { let _ = tx_p.send(WorkerMsg::Progress(p)); }, move |l| { let _ = tx_l.send(WorkerMsg::Log(l)); })?;
                    let _ = tx.send(WorkerMsg::RefreshVentoyList);
                    Ok(format!("Saved {} to Ventoy: {}", format_bytes(n), out.display()))
                });
            }

            // ── Tab 5: Tools ──
            ID_TOOL_BROWSE => {
                if let Some(p) = open_file_dialog(hwnd, "All files (*.*)\0*.*\0", "Select file to hash") {
                    set_text(dlg(hwnd, ID_TOOL_FILE), &p.to_string_lossy());
                }
            }
            ID_TOOL_BTN_HASH => {
                let p = PathBuf::from(get_text(dlg(hwnd, ID_TOOL_FILE)));
                let expected = get_text(dlg(hwnd, ID_TOOL_EXPECTED));
                spawn_job(state, "Computing MD5 / SHA-1 / SHA-256 / SHA-512…", move |tx, cancel| {
                    let tx_p = tx.clone();
                    let res = compute_file_hashes(&p, &cancel, move |pr| { let _ = tx_p.send(WorkerMsg::Progress(pr)); })?;
                    let status = if expected.trim().is_empty() {
                        String::new()
                    } else if let Some(m) = res.matches_expected(&expected) {
                        format!("\r\nVERIFY: ✅ {}", m)
                    } else {
                        "\r\nVERIFY: ❌ MISMATCH!".to_string()
                    };
                    let formatted = format!(
                        "Size:    {}\r\nMD5:     {}\r\nSHA-1:   {}\r\nSHA-256: {}\r\nSHA-512: {}{}",
                        format_bytes(res.file_size), res.md5, res.sha1, res.sha256, res.sha512, status
                    );
                    let _ = tx.send(WorkerMsg::HashResult(formatted));
                    Ok("Hash calculation finished.".to_string())
                });
            }
            ID_TOOL_BTN_SCAN_RO | ID_TOOL_BTN_BADBLOCKS => {
                let Some(d) = selected_disk(state) else { return };
                let passes = if id == ID_TOOL_BTN_BADBLOCKS {
                    if !confirm_destructive(state, &d, "Destructive Bad Blocks & Fake USB Test") { return; }
                    1u32
                } else {
                    0u32
                };
                spawn_job(state, "Scanning drive surface…", move |tx, cancel| {
                    let tx_p = tx.clone();
                    let tx_l = tx;
                    let rep = scan_bad_blocks(d.disk_number, d.size_bytes, passes, &cancel, move |pr| { let _ = tx_p.send(WorkerMsg::Progress(pr)); }, move |l| { let _ = tx_l.send(WorkerMsg::Log(l)); })?;
                    if rep.fake_capacity_detected {
                        Ok(format!("FAKE USB DETECTED! Estimated real capacity ~{}", format_bytes(rep.estimated_real_bytes.unwrap_or(0))))
                    } else {
                        Ok(format!("Scan complete: {} scanned, {} bad blocks", format_bytes(rep.total_bytes_scanned), rep.bad_blocks))
                    }
                });
            }
            ID_TOOL_BTN_RESTORE => {
                let Some(d) = selected_disk(state) else { return };
                if !confirm_destructive(state, &d, "Restore Full USB Capacity") { return; }
                let fs_s = ["exFAT", "NTFS", "FAT32"]
                    .get(combo_cur_sel(dlg(hwnd, ID_TOOL_RESTORE_FS)).max(0) as usize)
                    .copied()
                    .unwrap_or("exFAT")
                    .to_string();
                spawn_job(state, "Restoring full drive capacity…", move |tx, _c| {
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

fn paint_header(hwnd: HWND) {
    APP.with(|cell| {
        let guard = cell.borrow();
        let dpi = guard.as_ref().map(|s| s.dpi).unwrap_or(96);
        let lang = guard.as_ref().map(|s| s.lang).unwrap_or(Lang::Pl);
        let font_title = guard.as_ref().map(|s| s.font_bold).unwrap_or(null_mut());
        let font_sub = guard.as_ref().map(|s| s.font_ui).unwrap_or(null_mut());

        unsafe {
            let mut ps: PAINTSTRUCT = zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc: RECT = zeroed();
            GetClientRect(hwnd, &mut rc);

            // Background
            let bg = CreateSolidBrush(CLR_BG);
            FillRect(hdc, &rc, bg);
            DeleteObject(bg);

            // Deep navy header bar
            let h_rc = RECT { left: 0, top: 0, right: rc.right, bottom: s(dpi, 60) };
            let hb = CreateSolidBrush(CLR_HEADER_BG);
            FillRect(hdc, &h_rc, hb);
            DeleteObject(hb);

            // 3-color brand stripe (Etcher cyan | Ventoy emerald | Rufus amber)
            let third = rc.right / 3;
            let bar_top = s(dpi, 60);
            let bar_bot = s(dpi, 64);
            for (l, r, c) in [
                (0, third, CLR_ETCHER_ACCENT),
                (third, third * 2, CLR_VENTOY_ACCENT),
                (third * 2, rc.right, CLR_RUFUS_ACCENT),
            ] {
                let b_rc = RECT { left: l, top: bar_top, right: r, bottom: bar_bot };
                let br = CreateSolidBrush(c);
                FillRect(hdc, &b_rc, br);
                DeleteObject(br);
            }

            SetBkMode(hdc, TRANSPARENT as i32);
            let old_f = windows_sys::Win32::Graphics::Gdi::SelectObject(hdc, font_title);
            SetTextColor(hdc, CLR_WHITE);
            let mut t_rc = RECT { left: s(dpi, 18), top: s(dpi, 10), right: s(dpi, 760), bottom: s(dpi, 34) };
            let title = to_wide(&format!("OmniFlash v{}  —  Portable 3-w-1 USB Studio", APP_VERSION));
            DrawTextW(hdc, title.as_ptr(), -1, &mut t_rc, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

            windows_sys::Win32::Graphics::Gdi::SelectObject(hdc, font_sub);
            SetTextColor(hdc, CLR_SUBTEXT);
            let mut s_rc = RECT { left: s(dpi, 18), top: s(dpi, 34), right: s(dpi, 820), bottom: s(dpi, 54) };
            let sub = to_wide(t(
                lang,
                "balenaEtcher (flash/URL/klon)  •  Ventoy (multi-boot/ventoy.json)  •  Rufus (Win11 bypass/UEFI:NTFS/FAT32/Linux)",
                "balenaEtcher (flash/URL/clone)  •  Ventoy (multi-boot/ventoy.json)  •  Rufus (Win11 bypass/UEFI:NTFS/FAT32/Linux)",
            ));
            DrawTextW(hdc, sub.as_ptr(), -1, &mut s_rc, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
            windows_sys::Win32::Graphics::Gdi::SelectObject(hdc, old_f);

            EndPaint(hwnd, &ps);
        }
    });
}

fn poll_worker_messages() {
    APP.with(|cell| {
        let mut guard = cell.borrow_mut();
        let Some(state) = guard.as_mut() else { return };
        let mut refresh_v = false;
        while let Ok(msg) = state.worker_rx.try_recv() {
            match msg {
                WorkerMsg::Log(l) => append_log(state, &l),
                WorkerMsg::Progress(p) => {
                    if let Some(pct) = p.percent {
                        unsafe { SendMessageW(state.progress_bar, PBM_SETPOS, pct as usize, 0) };
                    }
                    let eta_s = p
                        .eta_seconds
                        .map(|e| format!(" | ETA {}s", e))
                        .unwrap_or_default();
                    let spd = if p.speed_mb_s > 0.05 {
                        format!(" | {:.1} MB/s", p.speed_mb_s)
                    } else {
                        String::new()
                    };
                    set_text(state.lbl_status, &format!("{}{}{}", p.phase, spd, eta_s));
                }
                WorkerMsg::HashResult(txt) => {
                    set_text(dlg(state.hwnd, ID_TOOL_HASH_OUT), &txt);
                }
                WorkerMsg::ResolvedUrl(u) => {
                    set_text(dlg(state.hwnd, ID_DL_URL), &u);
                }
                WorkerMsg::RefreshVentoyList => {
                    refresh_v = true;
                }
                WorkerMsg::Done(res) => {
                    state.busy = false;
                    match res {
                        Ok(summary) => {
                            unsafe { SendMessageW(state.progress_bar, PBM_SETPOS, 100, 0) };
                            set_text(state.lbl_status, &format!("✅ {}", summary));
                            append_log(state, &format!("DONE: {}", summary));
                        }
                        Err(e) => {
                            set_text(state.lbl_status, &format!("❌ {}", e.lines().next().unwrap_or("Error")));
                            append_log(state, &format!("ERROR: {}", e));
                        }
                    }
                }
            }
        }
        if refresh_v {
            refresh_disks_ui(state);
        }
    });
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            SetTimer(hwnd, TIMER_UI_POLL, 120, None);
            0
        }
        WM_PAINT => {
            paint_header(hwnd);
            0
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            let ctrl_id = GetDlgCtrlID(lparam as HWND);
            let mut br = null_mut();
            APP.with(|cell| {
                if let Some(st) = cell.borrow().as_ref() {
                    br = if ctrl_id >= 200 {
                        st.white_brush
                    } else {
                        st.bg_brush
                    };
                }
            });
            SetBkMode(wparam as _, TRANSPARENT as i32);
            SetTextColor(wparam as _, CLR_TEXT);
            br as LRESULT
        }
        WM_NOTIFY => {
            let hdr = &*(lparam as *const NMHDR);
            if hdr.idFrom == ID_TAB as usize && hdr.code == TCN_SELCHANGE {
                let idx = SendMessageW(hdr.hwndFrom, TCM_GETCURSEL, 0, 0).max(0) as usize;
                APP.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        switch_tab(st, idx);
                    }
                });
            }
            0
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
            dwICC: ICC_STANDARD_CLASSES | ICC_TAB_CLASSES | ICC_PROGRESS_CLASS,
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
            hbrBackground: CreateSolidBrush(CLR_BG),
            lpszMenuName: null(),
            lpszClassName: cls.as_ptr(),
            hIconSm: icon,
        };
        RegisterClassExW(&wc);

        let title = to_wide(&format!("OmniFlash v{} — balenaEtcher + Ventoy + Rufus", APP_VERSION));
        let hwnd = CreateWindowExW(
            0,
            cls.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            996,
            724,
            null_mut(),
            null_mut(),
            hinst,
            null(),
        );
        if hwnd.is_null() {
            return Err("CreateWindowExW failed".to_string());
        }
        // Scale outer window size for exact Per-Monitor-V2 DPI client area (980 x 684 logical px)
        let dpi = GetDpiForWindow(hwnd).max(96);
        let mut wr = RECT {
            left: 0,
            top: 0,
            right: s(dpi, 980),
            bottom: s(dpi, 684),
        };
        let (win_w, win_h) = if AdjustWindowRectExForDpi(&mut wr, WS_OVERLAPPEDWINDOW, 0, 0, dpi) != 0 {
            (wr.right - wr.left, wr.bottom - wr.top)
        } else {
            (s(dpi, 996), s(dpi, 724))
        };
        SetWindowPos(
            hwnd,
            null_mut(),
            0,
            0,
            win_w,
            win_h,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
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
        (5, "tab5_tools_pl.png"),
    ];

    // Warm up window paint before capturing first tab
    pump_messages(20);
    std::thread::sleep(std::time::Duration::from_millis(250));
    unsafe { UpdateWindow(hwnd) };
    pump_messages(20);

    for &(tab_idx, fname) in specs {
        APP.with(|cell| {
            if let Some(st) = cell.borrow_mut().as_mut() {
                switch_tab(st, tab_idx);
            }
        });
        unsafe {
            InvalidateRect(hwnd, null(), 1);
            UpdateWindow(hwnd);
        }
        pump_messages(20);
        std::thread::sleep(std::time::Duration::from_millis(160));
        pump_messages(20);
        screenshot::capture_window_to_png(hwnd, &out_dir.join(fname))?;
    }

    // Also capture 1 English view to verify live bilingual switch
    rebuild_language(hwnd);
    APP.with(|cell| {
        if let Some(st) = cell.borrow_mut().as_mut() {
            switch_tab(st, 2);
        }
    });
    pump_messages(15);
    screenshot::capture_window_to_png(hwnd, &out_dir.join("tab2_rufus_en.png"))?;

    unsafe { DestroyWindow(hwnd) };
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
