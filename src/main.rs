#![cfg_attr(not(test), windows_subsystem = "windows")]
#![allow(dead_code)]

mod core;
mod i18n;
mod payloads;
mod ui;

use std::mem::size_of;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
};
use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOW;

use crate::core::diskmark::{run_diskmark, BenchDirection, BenchProfile, DataFill, DiskMarkConfig};
use crate::core::disks::to_wide;
use crate::core::iso_inspect::inspect_iso_file;
use crate::core::smart::{query_all_disks_smart, query_disk_smart};
use crate::core::tools::compute_file_hashes;
use crate::core::unattend::{generate_autounattend_xml, UnattendOptions};
use crate::i18n::Lang;
use crate::payloads::{verify_all_payloads, APP_VERSION};

fn is_elevated() -> bool {
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut elev = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut ret_len = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            &mut elev as *mut _ as *mut _,
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        );
        CloseHandle(token);
        ok != 0 && elev.TokenIsElevated != 0
    }
}

fn try_relaunch_elevated(args: &[String]) -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let verb = to_wide("runas");
    let exe_w = to_wide(&exe.to_string_lossy());
    let params = args
        .iter()
        .map(|a| format!("\"{}\"", a))
        .collect::<Vec<_>>()
        .join(" ");
    let params_w = to_wide(&params);
    let res = unsafe {
        ShellExecuteW(
            null_mut(),
            verb.as_ptr(),
            exe_w.as_ptr(),
            if params.is_empty() { null() } else { params_w.as_ptr() },
            null(),
            SW_SHOW,
        )
    };
    res as isize > 32
}

fn attach_parent_console_if_cli() {
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();

    // CLI modes attach parent console so stdout/stderr appear in terminal
    let is_cli = args.iter().any(|a| {
        matches!(
            a.as_str(),
            "--self-test"
                | "--version"
                | "--help"
                | "-h"
                | "--inspect-iso"
                | "--hash"
                | "--generate-unattend"
                | "--screenshot-all"
                | "--screenshot-active"
                | "--test-ui"
                | "--disk-info"
                | "--benchmark"
        )
    });

    if is_cli {
        attach_parent_console_if_cli();
    }

    if args.iter().any(|a| a == "--version") {
        println!("OmniFlash v{} (Ventoy {})", APP_VERSION, payloads::ventoy_version());
        return;
    }

    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "OmniFlash v{} — Portable 3-in-1 USB Studio (balenaEtcher + Ventoy + Rufus)\n\
             Usage:\n\
               omniflash.exe                         Launch GUI (prompts UAC for raw disk write)\n\
               omniflash.exe --no-elevate            Launch GUI in read-only mode without UAC\n\
               omniflash.exe --lang en|pl            Initial UI language\n\
               omniflash.exe --self-test             Verify all embedded bootloaders & payloads\n\
               omniflash.exe --inspect-iso <path>    Inspect ISO-9660/UDF/El Torito/WIM metadata\n\
               omniflash.exe --hash <path>           Compute MD5/SHA-1/SHA-256/SHA-512\n\
               omniflash.exe --generate-unattend <p> Write default Win11 bypass autounattend.xml\n\
               omniflash.exe --screenshot-all <dir>  Capture live PNG screenshots of all 6 tabs\n\
               omniflash.exe --screenshot-active <p> Capture active operations dock preview PNG\n\
               omniflash.exe --disk-info [disk#]     Print S.M.A.R.T. / NVMe diagnostics report\n\
               omniflash.exe --benchmark <dir|vol>   Run Direct I/O + IOCP speed benchmark\n\
               omniflash.exe --test-ui               Run automated E2E GUI verification",
            APP_VERSION
        );
        return;
    }

    if args.iter().any(|a| a == "--self-test") {
        match verify_all_payloads() {
            Ok(rep) => {
                println!("SELF-TEST OK — OmniFlash v{}", APP_VERSION);
                println!("  Ventoy version:        {}", rep.ventoy_version);
                println!("  Ventoy bundle:         {} bytes", rep.ventoy_bundle_bytes);
                println!("  Syslinux 6.03 bundle:  {} bytes", rep.syslinux_bundle_bytes);
                println!("  FreeDOS bundle:        {} bytes", rep.freedos_bundle_bytes);
                println!("  UEFI:NTFS image:       {} bytes", rep.uefi_ntfs_bytes);
                println!("  GRUB2 core.img:        {} bytes", rep.grub2_core_bytes);
                println!("  Grub4DOS grldr.mbr:    {} bytes", rep.grldr_mbr_bytes);
                println!("  Fido.ps1 script:       {} bytes", rep.fido_bytes);
                println!("  ms-sys templates OK:   {}", rep.ms_sys_ok);
                let protected = core::disks::get_system_disk_numbers();
                println!("  System disk guard:     protecting {:?}", protected);
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("SELF-TEST FAILED: {}", e);
                std::process::exit(1);
            }
        }
    }

    if let Some(i) = args.iter().position(|a| a == "--inspect-iso") {
        if let Some(p) = args.get(i + 1) {
            match inspect_iso_file(&PathBuf::from(p)) {
                Ok(info) => println!("{}", info.summary_text(false)),
                Err(e) => {
                    eprintln!("Error: {}", e);
                    std::process::exit(1);
                }
            }
            return;
        }
    }

    if let Some(i) = args.iter().position(|a| a == "--hash") {
        if let Some(p) = args.get(i + 1) {
            let cancel = Arc::new(AtomicBool::new(false));
            match compute_file_hashes(&PathBuf::from(p), &cancel, |_| {}) {
                Ok(h) => {
                    println!("MD5:     {}", h.md5);
                    println!("SHA-1:   {}", h.sha1);
                    println!("SHA-256: {}", h.sha256);
                    println!("SHA-512: {}", h.sha512);
                }
                Err(e) => {
                    eprintln!("Error: {}", e);
                    std::process::exit(1);
                }
            }
            return;
        }
    }

    if let Some(i) = args.iter().position(|a| a == "--disk-info") {
        let filter_num = args.get(i + 1).and_then(|s| s.parse::<u32>().ok());
        let reports = if let Some(dn) = filter_num {
            let disks = core::disks::enumerate_disks(true, true);
            disks
                .into_iter()
                .filter(|d| d.disk_number == dn)
                .map(|d| query_disk_smart(&d, true))
                .collect::<Vec<_>>()
        } else {
            query_all_disks_smart(true)
        };
        if reports.is_empty() {
            eprintln!("No matching physical disks found.");
            std::process::exit(1);
        }
        for r in reports {
            println!("{}\n", r.format_full_report(true));
        }
        return;
    }

    if let Some(i) = args.iter().position(|a| a == "--benchmark") {
        let Some(target) = args.get(i + 1) else {
            eprintln!("Usage: omniflash.exe --benchmark <volume_or_dir> [--size-mb N] [--passes N] [--time S] [--profile default|nvme|real]");
            std::process::exit(1);
        };
        let get_arg = |flag: &str| -> Option<String> {
            args.iter()
                .position(|a| a == flag)
                .and_then(|p| args.get(p + 1).cloned())
        };
        let size_mb: u64 = get_arg("--size-mb").and_then(|v| v.parse().ok()).unwrap_or(256);
        let passes: u32 = get_arg("--passes").and_then(|v| v.parse().ok()).unwrap_or(2);
        let time_s: u32 = get_arg("--time").and_then(|v| v.parse().ok()).unwrap_or(3);
        let profile = match get_arg("--profile").as_deref() {
            Some("nvme") => BenchProfile::Nvme,
            Some("real") => BenchProfile::RealWorld,
            _ => BenchProfile::Default,
        };
        let cfg = DiskMarkConfig {
            target_root: PathBuf::from(target),
            disk_number: None,
            profile,
            test_size_bytes: size_mb * 1024 * 1024,
            passes,
            measure_secs: time_s,
            fill: DataFill::Random,
            direction: BenchDirection::ReadWrite,
        };
        let cancel = Arc::new(AtomicBool::new(false));
        match run_diskmark(&cfg, &cancel, |_| {}, |_| {}, |l| println!("{}", l)) {
            Ok(rep) => {
                println!("\n{}", rep.format_table_text(true));
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("Benchmark failed: {}", e);
                std::process::exit(1);
            }
        }
    }

    if let Some(i) = args.iter().position(|a| a == "--generate-unattend") {
        if let Some(p) = args.get(i + 1) {
            match generate_autounattend_xml(&UnattendOptions::default()) {
                Ok(xml) => {
                    std::fs::write(p, xml).expect("write autounattend.xml failed");
                    println!("Wrote {}", p);
                }
                Err(e) => {
                    eprintln!("Error: {}", e);
                    std::process::exit(1);
                }
            }
            return;
        }
    }

    let elevated = is_elevated();
    let no_elevate = args.iter().any(|a| a == "--no-elevate");

    if args.iter().any(|a| a == "--test-ui") {
        match ui::run_automated_ui_tests(elevated) {
            Ok(()) => {
                println!("ALL E2E GUI TESTS PASSED (10/10)");
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("E2E GUI TEST FAILED: {}", e);
                std::process::exit(1);
            }
        }
    }

    if let Some(i) = args.iter().position(|a| a == "--screenshot-all") {
        let dir = args
            .get(i + 1)
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("docs/screenshots"));
        if let Err(e) = ui::run_screenshot_all(elevated, &dir) {
            eprintln!("Screenshot failed: {}", e);
            std::process::exit(1);
        }
        println!("Captured screenshots into {}", dir.display());
        return;
    }

    if let Some(i) = args.iter().position(|a| a == "--screenshot-active") {
        let out = args
            .get(i + 1)
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("omniflash_active_dock.png"));
        if let Err(e) = ui::run_screenshot_active(elevated, &out) {
            eprintln!("Screenshot failed: {}", e);
            std::process::exit(1);
        }
        println!("Captured active operations screenshot to {}", out.display());
        return;
    }

    // Standard double-click launch: request UAC elevation once for full raw disk access
    if !elevated && !no_elevate {
        let mut relaunch_args = args.clone();
        relaunch_args.push("--no-elevate".to_string()); // prevent loop if user stays non-elevated
        if try_relaunch_elevated(&relaunch_args) {
            return;
        }
        // User declined UAC — continue cleanly in read-only mode
    }

    let lang = if let Some(i) = args.iter().position(|a| a == "--lang") {
        if args.get(i + 1).map(|s| s.eq_ignore_ascii_case("en")).unwrap_or(false) {
            Lang::En
        } else {
            Lang::Pl
        }
    } else {
        Lang::Pl
    };

    if let Err(e) = ui::run_gui(elevated, lang, 0) {
        eprintln!("GUI error: {}", e);
        std::process::exit(1);
    }
}
