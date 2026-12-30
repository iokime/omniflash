use std::fs::{self, File};
use std::io::{Read, Write};
use std::mem::zeroed;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::Vhd::{
    AttachVirtualDisk, DetachVirtualDisk, GetVirtualDiskPhysicalPath, OpenVirtualDisk,
    ATTACH_VIRTUAL_DISK_FLAG_NO_DRIVE_LETTER, ATTACH_VIRTUAL_DISK_FLAG_READ_ONLY,
    OPEN_VIRTUAL_DISK_FLAG_NONE, VIRTUAL_DISK_ACCESS_ATTACH_RO,
    VIRTUAL_DISK_ACCESS_DETACH, VIRTUAL_DISK_ACCESS_GET_INFO, VIRTUAL_STORAGE_TYPE,
};

use super::disks::{ensure_safe_target_disk, format_bytes, from_wide_nul, to_wide, volumes_on_disk};
use super::downloader::{extract_mct_esd_to_dir, wim_image_count_via_dism};
use super::etcher::{flash_to_targets, EtcherOptions, FlashProgress};
use super::ext_format::format_ext_persistence;
use super::fat32_format::{format_fat32, Fat32BootCode};
use super::raw_io::{
    wait_for_partition_letter, write_mbr_boot_code, AlignedBuffer, AlignedDiskWriter,
    GptPartSpec, MbrPartSpec, RawDisk, ALIGN_BYTES, GUID_BASIC_DATA, GUID_EFI_SYSTEM,
};
use super::stream_source::ImageSource;
use super::unattend::{generate_autounattend_xml, UnattendOptions};
use crate::payloads::{
    ensure_syslinux_dir, extract_freedos_to, grub2_core_img, uefi_ntfs_img, BR_FAT32FD,
    GRLDR_MBR, GRUB2_BOOT_IMG, MBR_GPT_SYSLINUX, MBR_REACTOS, MBR_SYSLINUX, MBR_WIN7,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RufusMode {
    WindowsStandard,
    WindowsToGo,
    LinuxIso,
    DdImage,
    NonBootable,
    FreeDos,
    SyslinuxStandalone,
    Grub2Standalone,
    Grub4DosStandalone,
    UefiNtfsStandalone,
    ReactOsMbrStandalone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RufusFs {
    Ntfs,
    Fat32,
    ExFat,
}

#[derive(Debug, Clone)]
pub struct RufusOptions {
    pub disk_number: u32,
    pub disk_size_bytes: u64,
    pub mode: RufusMode,
    pub iso_path: Option<PathBuf>,
    pub use_gpt: bool,
    pub fs: RufusFs,
    pub label: String,
    pub quick_format: bool,
    pub split_wim_fat32: bool,
    pub persistence_mb: u64,
    pub persistence_label: String, // "casper-rw" or "persistence"
    pub wintogo_index: u32,
    pub apply_unattend: bool,
    pub unattend: UnattendOptions,
    pub verify_dd: bool,
}

/// RAII guard for a read-only mounted ISO virtual disk (`virtdisk.dll`).
pub struct MountedIso {
    handle: HANDLE,
    pub mount_root: PathBuf,
    pub disk_number: u32,
}

impl MountedIso {
    pub fn mount_readonly(iso_path: &Path) -> Result<Self, String> {
        let w_path = to_wide(&iso_path.to_string_lossy());
        let mut vst: VIRTUAL_STORAGE_TYPE = unsafe { zeroed() };
        vst.DeviceId = 1; // VIRTUAL_STORAGE_TYPE_DEVICE_ISO
        vst.VendorId = windows_sys::core::GUID {
            data1: 0xEC98_4AEC,
            data2: 0xA0F9,
            data3: 0x47E9,
            data4: [0x90, 0x1F, 0x71, 0x41, 0x5A, 0x66, 0x34, 0x5B],
        };

        let mut handle: HANDLE = INVALID_HANDLE_VALUE;
        let res = unsafe {
            OpenVirtualDisk(
                &vst,
                w_path.as_ptr(),
                VIRTUAL_DISK_ACCESS_ATTACH_RO
                    | VIRTUAL_DISK_ACCESS_GET_INFO
                    | VIRTUAL_DISK_ACCESS_DETACH,
                OPEN_VIRTUAL_DISK_FLAG_NONE,
                null(),
                &mut handle,
            )
        };
        if res != 0 {
            return Err(format!("OpenVirtualDisk failed (Win32 {}): {}", res, iso_path.display()));
        }

        let attach_res = unsafe {
            AttachVirtualDisk(
                handle,
                null_mut(),
                ATTACH_VIRTUAL_DISK_FLAG_READ_ONLY | ATTACH_VIRTUAL_DISK_FLAG_NO_DRIVE_LETTER,
                0,
                null(),
                null(),
            )
        };
        if attach_res != 0 {
            unsafe { CloseHandle(handle) };
            return Err(format!("AttachVirtualDisk failed (Win32 {})", attach_res));
        }

        let mut pbuf = vec![0u16; 260];
        let mut pbytes = (pbuf.len() * 2) as u32;
        let p_res = unsafe {
            GetVirtualDiskPhysicalPath(handle, &mut pbytes, pbuf.as_mut_ptr())
        };
        if p_res != 0 {
            unsafe {
                DetachVirtualDisk(handle, 0, 0);
                CloseHandle(handle);
            }
            return Err(format!("GetVirtualDiskPhysicalPath failed (Win32 {})", p_res));
        }
        let phys = from_wide_nul(&pbuf);
        let disk_number = phys
            .trim_start_matches(r"\\.\CDROM")
            .trim_start_matches(r"\\.\PhysicalDrive")
            .parse::<u32>()
            .unwrap_or(999);

        // Wait for Windows volume GUID to appear for this mounted CDROM
        let mut mount_root = None;
        for _ in 0..24 {
            for v in volumes_on_disk(disk_number) {
                if !v.drive_letters.is_empty() {
                    mount_root = Some(PathBuf::from(format!(r"{}\", v.drive_letters[0])));
                    break;
                }
                let g = PathBuf::from(&v.volume_guid);
                if g.is_dir() {
                    mount_root = Some(g);
                    break;
                }
            }
            if mount_root.is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(200));
        }

        // Fallback: use PowerShell Get-DiskImage mount volume lookup (handles CDROM devices cleanly)
        if mount_root.is_none() {
            if let Ok(out) = Command::new("powershell.exe")
                .creation_flags(CREATE_NO_WINDOW)
                .args([
                    "-NoProfile",
                    "-Command",
                    &format!(
                        "(Get-DiskImage -ImagePath '{}' | Get-Volume).DriveLetter",
                        iso_path.to_string_lossy().replace('\'', "''")
                    ),
                ])
                .output()
            {
                let dl = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if dl.len() == 1 && dl.as_bytes()[0].is_ascii_alphabetic() {
                    mount_root = Some(PathBuf::from(format!(r"{}:\", dl)));
                }
            }
        }

        let Some(root) = mount_root else {
            // Detach and try standard Mount-DiskImage fallback via caller
            unsafe {
                DetachVirtualDisk(handle, 0, 0);
                CloseHandle(handle);
            }
            return Err("Could not resolve mounted ISO volume path.".to_string());
        };

        Ok(Self {
            handle,
            mount_root: root,
            disk_number,
        })
    }
}

impl Drop for MountedIso {
    fn drop(&mut self) {
        if self.handle != INVALID_HANDLE_VALUE && !self.handle.is_null() {
            unsafe {
                DetachVirtualDisk(self.handle, 0, 0);
                CloseHandle(self.handle);
            }
            self.handle = INVALID_HANDLE_VALUE;
        }
    }
}

/// Alternate reliable ISO mount using PowerShell `Mount-DiskImage` (works seamlessly with UDF Windows ISOs).
pub struct PsMountedIso {
    iso_path: PathBuf,
    pub mount_root: PathBuf,
}

impl PsMountedIso {
    pub fn mount(iso_path: &Path) -> Result<Self, String> {
        let escaped = iso_path.to_string_lossy().replace('\'', "''");
        let script = format!(
            "$img = Mount-DiskImage -ImagePath '{}' -PassThru -StorageType ISO; Start-Sleep -Milliseconds 300; ($img | Get-Volume).DriveLetter",
            escaped
        );
        let out = Command::new("powershell.exe")
            .creation_flags(CREATE_NO_WINDOW)
            .args(["-NoProfile", "-Command", &script])
            .output()
            .map_err(|e| format!("Mount-DiskImage failed: {}", e))?;
        let dl = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if dl.len() == 1 && dl.as_bytes()[0].is_ascii_alphabetic() {
            return Ok(Self {
                iso_path: iso_path.to_path_buf(),
                mount_root: PathBuf::from(format!(r"{}:\", dl)),
            });
        }
        Err(format!(
            "Mount-DiskImage returned no drive letter. stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        ))
    }
}

impl Drop for PsMountedIso {
    fn drop(&mut self) {
        let escaped = self.iso_path.to_string_lossy().replace('\'', "''");
        let _ = Command::new("powershell.exe")
            .creation_flags(CREATE_NO_WINDOW)
            .args([
                "-NoProfile",
                "-Command",
                &format!("Dismount-DiskImage -ImagePath '{}' | Out-Null", escaped),
            ])
            .output();
    }
}

fn dir_total_bytes(root: &Path, skip_rel: Option<&str>) -> u64 {
    let mut sum = 0u64;
    walk_sum(root, root, skip_rel, &mut sum);
    sum
}

fn walk_sum(base: &Path, cur: &Path, skip_rel: Option<&str>, sum: &mut u64) {
    let Ok(entries) = fs::read_dir(cur) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk_sum(base, &p, skip_rel, sum);
        } else {
            let rel = p
                .strip_prefix(base)
                .unwrap_or(&p)
                .to_string_lossy()
                .replace('\\', "/")
                .to_ascii_lowercase();
            if let Some(sk) = skip_rel {
                if rel == sk.to_ascii_lowercase() {
                    continue;
                }
            }
            *sum += e.metadata().map(|m| m.len()).unwrap_or(0);
        }
    }
}

fn copy_tree_with_progress<F>(
    src_root: &Path,
    dst_root: &Path,
    skip_rel: Option<&str>,
    total_bytes: u64,
    phase: &str,
    cancel: &Arc<AtomicBool>,
    on_progress: &mut F,
) -> Result<u64, String>
where
    F: FnMut(FlashProgress),
{
    let mut copied = 0u64;
    let start = Instant::now();
    let mut last = Instant::now();
    let mut buf = vec![0u8; 2 * 1024 * 1024];

    fn rec<F2: FnMut(FlashProgress)>(
        base: &Path,
        src: &Path,
        dst: &Path,
        skip_rel: Option<&str>,
        total_bytes: u64,
        phase: &str,
        copied: &mut u64,
        buf: &mut [u8],
        start: Instant,
        last: &mut Instant,
        cancel: &Arc<AtomicBool>,
        on_progress: &mut F2,
    ) -> Result<(), String> {
        fs::create_dir_all(dst).map_err(|e| format!("mkdir {}: {}", dst.display(), e))?;
        let entries = fs::read_dir(src).map_err(|e| format!("readdir {}: {}", src.display(), e))?;
        for e in entries.flatten() {
            if cancel.load(Ordering::Relaxed) {
                return Err("Cancelled by user.".to_string());
            }
            let sp = e.path();
            let dp = dst.join(e.file_name());
            if sp.is_dir() {
                rec(base, &sp, &dp, skip_rel, total_bytes, phase, copied, buf, start, last, cancel, on_progress)?;
            } else {
                let rel = sp
                    .strip_prefix(base)
                    .unwrap_or(&sp)
                    .to_string_lossy()
                    .replace('\\', "/")
                    .to_ascii_lowercase();
                if let Some(sk) = skip_rel {
                    if rel == sk.to_ascii_lowercase() {
                        continue;
                    }
                }
                let mut rf = File::open(&sp).map_err(|err| format!("open {}: {}", sp.display(), err))?;
                let mut wf = File::create(&dp).map_err(|err| format!("create {}: {}", dp.display(), err))?;
                loop {
                    if cancel.load(Ordering::Relaxed) {
                        return Err("Cancelled by user.".to_string());
                    }
                    let n = rf.read(buf).map_err(|err| format!("read {}: {}", sp.display(), err))?;
                    if n == 0 {
                        break;
                    }
                    wf.write_all(&buf[..n]).map_err(|err| format!("write {}: {}", dp.display(), err))?;
                    *copied += n as u64;
                    if last.elapsed().as_millis() >= 150 {
                        let secs = start.elapsed().as_secs_f64().max(0.001);
                        let mb_s = (*copied as f64 / (1024.0 * 1024.0)) / secs;
                        let pct = if total_bytes > 0 {
                            ((*copied as f64 / total_bytes as f64) * 100.0).min(100.0) as u32
                        } else {
                            0
                        };
                        let eta = if mb_s > 0.05 {
                            Some(((total_bytes.saturating_sub(*copied)) as f64 / (mb_s * 1024.0 * 1024.0)) as u64)
                        } else {
                            None
                        };
                        on_progress(FlashProgress {
                            phase: phase.to_string(),
                            bytes_done: *copied,
                            bytes_total: Some(total_bytes),
                            speed_mb_s: mb_s,
                            eta_seconds: eta,
                            percent: Some(pct),
                        });
                        *last = Instant::now();
                    }
                }
            }
        }
        Ok(())
    }

    rec(src_root, src_root, dst_root, skip_rel, total_bytes, phase, &mut copied, &mut buf, start, &mut last, cancel, on_progress)?;
    Ok(copied)
}

fn run_format_com(letter: &str, fs_arg: &str, label: &str, quick: bool) -> Result<(), String> {
    let mut args = vec![
        letter.trim_end_matches('\\').to_string(),
        format!("/FS:{}", fs_arg),
        format!("/V:{}", label),
        "/Y".to_string(),
    ];
    if quick {
        args.push("/Q".to_string());
    }
    let out = Command::new("format.com")
        .creation_flags(CREATE_NO_WINDOW)
        .args(&args)
        .output()
        .map_err(|e| format!("format.com failed: {}", e))?;
    if !out.status.success() {
        return Err(format!(
            "format.com failed ({:?}): {}",
            out.status.code(),
            String::from_utf8_lossy(&out.stdout)
        ));
    }
    Ok(())
}

fn is_wim_or_esd_file(path: &Path) -> bool {
    let Ok(mut f) = File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 8];
    f.read_exact(&mut magic).is_ok() && &magic == b"MSWIM\0\0\0"
}

/// Write `uefi-ntfs.img` (1 MiB FAT12/16 ESP containing NTFS/exFAT UEFI drivers) onto disk offset.
fn flash_uefi_ntfs_partition(raw: &RawDisk, offset: u64) -> Result<(), String> {
    let img = uefi_ntfs_img()?;
    let mut aligned = AlignedBuffer::new(img.len())?;
    aligned.as_mut_slice()[..img.len()].copy_from_slice(&img);
    raw.write_aligned_at(offset, &aligned.as_slice()[..img.len().div_ceil(ALIGN_BYTES) * ALIGN_BYTES])?;
    raw.flush()?;
    Ok(())
}

/// Main Rufus execution entrypoint covering all modes.
pub fn execute_rufus_job<F, L>(
    opts: &RufusOptions,
    cancel: &Arc<AtomicBool>,
    mut on_progress: F,
    mut on_log: L,
) -> Result<String, String>
where
    F: FnMut(FlashProgress),
    L: FnMut(String),
{
    ensure_safe_target_disk(opts.disk_number)?;
    let lbl = if opts.label.trim().is_empty() {
        "OMNIFLASH"
    } else {
        opts.label.trim()
    };

    match opts.mode {
        RufusMode::DdImage => {
            let iso = opts
                .iso_path
                .clone()
                .ok_or_else(|| "Select an ISO/IMG file for DD mode.".to_string())?;
            let res = flash_to_targets(
                &ImageSource::LocalFile(iso),
                &EtcherOptions {
                    target_disks: vec![opts.disk_number],
                    verify_after_write: opts.verify_dd,
                    auto_eject: false,
                },
                cancel,
                on_progress,
                on_log,
            )?;
            Ok(format!(
                "DD mode complete: {} written (SHA-256 {})",
                format_bytes(res.total_bytes_written),
                &res.sha256_source[..16]
            ))
        }

        RufusMode::NonBootable => {
            let start_off = 1024 * 1024u64;
            let part_len = (opts.disk_size_bytes.saturating_sub(2 * 1024 * 1024)) & !(512u64 - 1);
            on_log(format!("Creating {} partition ({:?})...", if opts.use_gpt { "GPT" } else { "MBR" }, opts.fs));
            {
                let raw = RawDisk::open_write(opts.disk_number, true)?;
                if !opts.quick_format {
                    on_log("Full zero-fill selected — clearing drive...".to_string());
                    let mut zbuf = AlignedBuffer::new(4 * 1024 * 1024)?;
                    zbuf.as_mut_slice().fill(0);
                    let mut off = 0u64;
                    let total = opts.disk_size_bytes & !(ALIGN_BYTES as u64 - 1);
                    while off < total {
                        if cancel.load(Ordering::Relaxed) {
                            return Err("Cancelled.".to_string());
                        }
                        let take = ((total - off) as usize).min(zbuf.len());
                        raw.write_aligned_at(off, &zbuf.as_slice()[..take])?;
                        off += take as u64;
                        on_progress(FlashProgress {
                            phase: "Zeroing drive".to_string(),
                            bytes_done: off,
                            bytes_total: Some(total),
                            speed_mb_s: 0.0,
                            eta_seconds: None,
                            percent: Some(((off as f64 / total.max(1) as f64) * 100.0) as u32),
                        });
                    }
                } else {
                    raw.zero_partition_tables(opts.disk_size_bytes)?;
                }

                if opts.use_gpt {
                    raw.create_gpt_layout(
                        opts.disk_size_bytes,
                        &[GptPartSpec {
                            start_offset: start_off,
                            length: part_len,
                            type_guid: GUID_BASIC_DATA,
                            attributes: 0,
                            name: lbl.to_string(),
                        }],
                    )?;
                } else {
                    let pt = if opts.fs == RufusFs::Fat32 { 0x0C } else { 0x07 };
                    raw.create_mbr_layout(&[MbrPartSpec {
                        start_offset: start_off,
                        length: part_len,
                        part_type: pt,
                        bootable: false,
                    }])?;
                }
                if opts.fs == RufusFs::Fat32 {
                    let mut writer = AlignedDiskWriter::new(&raw)?;
                    format_fat32(&mut writer, start_off, part_len, (start_off / 512) as u32, lbl, Fat32BootCode::None)?;
                    raw.update_properties();
                    return Ok(format!("Formatted {} as Large FAT32 '{}'", format_bytes(part_len), lbl));
                }
            }
            let letter = wait_for_partition_letter(opts.disk_number, start_off, 8000)
                .ok_or_else(|| "Windows did not assign a drive letter.".to_string())?;
            let fs_str = if opts.fs == RufusFs::Ntfs { "NTFS" } else { "EXFAT" };
            run_format_com(&letter, fs_str, lbl, true)?;
            Ok(format!("Formatted {} ({}) as {} '{}'", letter, format_bytes(part_len), fs_str, lbl))
        }

        RufusMode::FreeDos => {
            let start_off = 1024 * 1024u64;
            let part_len = (opts.disk_size_bytes.saturating_sub(2 * 1024 * 1024)) & !(512u64 - 1);
            on_log("Creating bootable FreeDOS Large FAT32 USB...".to_string());
            {
                let raw = RawDisk::open_write(opts.disk_number, true)?;
                raw.zero_partition_tables(opts.disk_size_bytes)?;
                raw.create_mbr_layout(&[MbrPartSpec {
                    start_offset: start_off,
                    length: part_len,
                    part_type: 0x0C,
                    bootable: true,
                }])?;
                let mut writer = AlignedDiskWriter::new(&raw)?;
                format_fat32(
                    &mut writer,
                    start_off,
                    part_len,
                    (start_off / 512) as u32,
                    lbl,
                    Fat32BootCode::AtOffset52(BR_FAT32FD),
                )?;
                raw.update_properties();
            }
            write_mbr_boot_code(opts.disk_number, MBR_WIN7)?;
            let letter = wait_for_partition_letter(opts.disk_number, start_off, 8000)
                .ok_or_else(|| "Windows did not mount FreeDOS partition.".to_string())?;
            let root = PathBuf::from(format!(r"{}\", letter));
            let count = extract_freedos_to(&root)?;
            fs::write(root.join("FDCONFIG.SYS"), "DOS=HIGH,UMB\r\nFILES=40\r\nBUFFERS=20\r\n").ok();
            fs::write(root.join("AUTOEXEC.BAT"), "@echo off\r\necho OmniFlash FreeDOS Boot USB Ready\r\n").ok();
            on_log(format!("Extracted {} FreeDOS system files to {}", count, root.display()));
            Ok(format!("FreeDOS bootable USB created on {}", letter))
        }

        RufusMode::UefiNtfsStandalone => {
            let start_off = 1024 * 1024u64;
            let uefi_len = 1024 * 1024u64;
            let p1_len = (opts.disk_size_bytes.saturating_sub(3 * 1024 * 1024)) & !(512u64 - 1);
            let p2_off = (start_off + p1_len).div_ceil(1024 * 1024) * 1024 * 1024;
            on_log("Creating NTFS + UEFI:NTFS dual-partition drive...".to_string());
            {
                let raw = RawDisk::open_write(opts.disk_number, true)?;
                raw.zero_partition_tables(opts.disk_size_bytes)?;
                raw.create_mbr_layout(&[
                    MbrPartSpec {
                        start_offset: start_off,
                        length: p2_off - start_off,
                        part_type: 0x07,
                        bootable: true,
                    },
                    MbrPartSpec {
                        start_offset: p2_off,
                        length: uefi_len,
                        part_type: 0xEF,
                        bootable: false,
                    },
                ])?;
                flash_uefi_ntfs_partition(&raw, p2_off)?;
            }
            write_mbr_boot_code(opts.disk_number, MBR_WIN7)?;
            let letter = wait_for_partition_letter(opts.disk_number, start_off, 8000)
                .ok_or_else(|| "Windows did not mount NTFS partition.".to_string())?;
            run_format_com(&letter, "NTFS", lbl, opts.quick_format)?;
            Ok(format!("UEFI:NTFS drive created on {} (with 1 MiB UEFI:NTFS ESP)", letter))
        }

        RufusMode::SyslinuxStandalone => {
            let start_off = 1024 * 1024u64;
            let part_len = (opts.disk_size_bytes.saturating_sub(2 * 1024 * 1024)) & !(512u64 - 1);
            let sl_dir = ensure_syslinux_dir()?;
            {
                let raw = RawDisk::open_write(opts.disk_number, true)?;
                raw.zero_partition_tables(opts.disk_size_bytes)?;
                if opts.use_gpt {
                    raw.create_gpt_layout(
                        opts.disk_size_bytes,
                        &[GptPartSpec {
                            start_offset: start_off,
                            length: part_len,
                            type_guid: GUID_BASIC_DATA,
                            attributes: 1 << 2, // legacy BIOS bootable
                            name: lbl.to_string(),
                        }],
                    )?;
                } else {
                    raw.create_mbr_layout(&[MbrPartSpec {
                        start_offset: start_off,
                        length: part_len,
                        part_type: 0x0C,
                        bootable: true,
                    }])?;
                }
                let mut writer = AlignedDiskWriter::new(&raw)?;
                format_fat32(&mut writer, start_off, part_len, (start_off / 512) as u32, lbl, Fat32BootCode::None)?;
                raw.update_properties();
            }
            write_mbr_boot_code(opts.disk_number, if opts.use_gpt { MBR_GPT_SYSLINUX } else { MBR_SYSLINUX })?;
            let letter = wait_for_partition_letter(opts.disk_number, start_off, 8000)
                .ok_or_else(|| "Windows did not mount Syslinux partition.".to_string())?;
            let out = Command::new(sl_dir.join("syslinux64.exe"))
                .creation_flags(CREATE_NO_WINDOW)
                .args(["-m", "-a", "-d", "/syslinux", &letter])
                .output()
                .map_err(|e| format!("syslinux64.exe failed: {}", e))?;
            if !out.status.success() {
                on_log(format!("syslinux64 stderr: {}", String::from_utf8_lossy(&out.stderr)));
            }
            let cfg_dir = PathBuf::from(format!(r"{}\syslinux", letter));
            fs::create_dir_all(&cfg_dir).ok();
            for m in ["ldlinux.c32", "libcom32.c32", "libutil.c32", "mboot.c32", "menu.c32", "vesamenu.c32"] {
                let _ = fs::copy(sl_dir.join(m), cfg_dir.join(m));
            }
            fs::write(cfg_dir.join("syslinux.cfg"), "DEFAULT menu.c32\nPROMPT 0\nTIMEOUT 50\nMENU TITLE OmniFlash Syslinux 6.03\n").ok();
            Ok(format!("Syslinux 6.03 bootable drive created on {}", letter))
        }

        RufusMode::Grub2Standalone => {
            let start_off = 1024 * 1024u64;
            let part_len = (opts.disk_size_bytes.saturating_sub(2 * 1024 * 1024)) & !(512u64 - 1);
            let core = grub2_core_img()?;
            {
                let raw = RawDisk::open_write(opts.disk_number, true)?;
                raw.zero_partition_tables(opts.disk_size_bytes)?;
                raw.create_mbr_layout(&[MbrPartSpec {
                    start_offset: start_off,
                    length: part_len,
                    part_type: 0x0C,
                    bootable: true,
                }])?;
                let mut writer = AlignedDiskWriter::new(&raw)?;
                format_fat32(&mut writer, start_off, part_len, (start_off / 512) as u32, lbl, Fat32BootCode::None)?;
                // Write GRUB2 core.img into post-MBR gap starting at LBA 1 (offset 512)
                let gap_len = core.len().min((start_off - 512) as usize);
                let mut sec = AlignedBuffer::new(gap_len + 512)?;
                raw.read_aligned_at(0, &mut sec.as_mut_slice()[..ALIGN_BYTES])?;
                sec.as_mut_slice()[..440].copy_from_slice(&GRUB2_BOOT_IMG[..440]);
                sec.as_mut_slice()[512..512 + gap_len].copy_from_slice(&core[..gap_len]);
                sec.as_mut_slice()[510] = 0x55;
                sec.as_mut_slice()[511] = 0xAA;
                let wlen = (512 + gap_len).div_ceil(ALIGN_BYTES) * ALIGN_BYTES;
                raw.write_aligned_at(0, &sec.as_slice()[..wlen])?;
                raw.flush()?;
                raw.update_properties();
            }
            let letter = wait_for_partition_letter(opts.disk_number, start_off, 8000)
                .ok_or_else(|| "Windows did not mount GRUB2 partition.".to_string())?;
            let gdir = PathBuf::from(format!(r"{}\boot\grub", letter));
            fs::create_dir_all(&gdir).ok();
            fs::write(gdir.join("grub.cfg"), "set timeout=5\nmenuentry \"OmniFlash GRUB2 Ready\" {\n  echo \"Add your kernels/ISOs here\"\n}\n").ok();
            Ok(format!("GRUB2 BIOS bootable drive created on {}", letter))
        }

        RufusMode::Grub4DosStandalone | RufusMode::ReactOsMbrStandalone => {
            let start_off = 1024 * 1024u64;
            let part_len = (opts.disk_size_bytes.saturating_sub(2 * 1024 * 1024)) & !(512u64 - 1);
            {
                let raw = RawDisk::open_write(opts.disk_number, true)?;
                raw.zero_partition_tables(opts.disk_size_bytes)?;
                raw.create_mbr_layout(&[MbrPartSpec {
                    start_offset: start_off,
                    length: part_len,
                    part_type: 0x0C,
                    bootable: true,
                }])?;
                let mut writer = AlignedDiskWriter::new(&raw)?;
                format_fat32(&mut writer, start_off, part_len, (start_off / 512) as u32, lbl, Fat32BootCode::None)?;
                raw.flush()?;
                raw.update_properties();
            }
            let mbr_bytes = if opts.mode == RufusMode::Grub4DosStandalone {
                GRLDR_MBR
            } else {
                MBR_REACTOS
            };
            write_mbr_boot_code(opts.disk_number, mbr_bytes)?;
            let name = if opts.mode == RufusMode::Grub4DosStandalone { "Grub4DOS (grldr.mbr)" } else { "ReactOS MBR" };
            Ok(format!("{} drive prepared on PhysicalDrive{}", name, opts.disk_number))
        }

        RufusMode::WindowsStandard => {
            let iso = opts
                .iso_path
                .clone()
                .ok_or_else(|| "Select a Windows 10/11 ISO or ESD file first.".to_string())?;
            let is_direct_esd = is_wim_or_esd_file(&iso);
            let (_mounted_ps, iso_root_opt, need_wim_split, wim_src_opt) = if is_direct_esd {
                on_log(format!("Detected direct Microsoft MCT ESD image: {}", iso.display()));
                (None, None, false, None)
            } else {
                on_log(format!("Mounting Windows ISO read-only: {}", iso.display()));
                let m = PsMountedIso::mount(&iso)?;
                let root = m.mount_root.clone();
                on_log(format!("ISO mounted at {}", root.display()));
                let install_wim = root.join("sources").join("install.wim");
                let wim_size = fs::metadata(&install_wim).map(|mt| mt.len()).unwrap_or(0);
                let split = opts.fs == RufusFs::Fat32 && wim_size > 4_000_000_000 && opts.split_wim_fat32;
                (Some(m), Some(root), split, Some(install_wim))
            };
            let use_uefi_ntfs = opts.fs == RufusFs::Ntfs;

            let start_off = 1024 * 1024u64;
            let uefi_len = 1024 * 1024u64;
            let p1_len = if use_uefi_ntfs {
                (opts.disk_size_bytes.saturating_sub(3 * 1024 * 1024)) & !(1024 * 1024 - 1)
            } else {
                (opts.disk_size_bytes.saturating_sub(2 * 1024 * 1024)) & !(512u64 - 1)
            };
            let p2_off = start_off + p1_len;

            {
                let raw = RawDisk::open_write(opts.disk_number, true)?;
                raw.zero_partition_tables(opts.disk_size_bytes)?;
                if opts.use_gpt && !use_uefi_ntfs {
                    raw.create_gpt_layout(
                        opts.disk_size_bytes,
                        &[GptPartSpec {
                            start_offset: start_off,
                            length: p1_len,
                            type_guid: GUID_BASIC_DATA,
                            attributes: 0,
                            name: lbl.to_string(),
                        }],
                    )?;
                } else if use_uefi_ntfs {
                    raw.create_mbr_layout(&[
                        MbrPartSpec {
                            start_offset: start_off,
                            length: p1_len,
                            part_type: 0x07,
                            bootable: true,
                        },
                        MbrPartSpec {
                            start_offset: p2_off,
                            length: uefi_len,
                            part_type: 0xEF,
                            bootable: false,
                        },
                    ])?;
                    flash_uefi_ntfs_partition(&raw, p2_off)?;
                } else {
                    raw.create_mbr_layout(&[MbrPartSpec {
                        start_offset: start_off,
                        length: p1_len,
                        part_type: 0x0C,
                        bootable: true,
                    }])?;
                }

                if opts.fs == RufusFs::Fat32 {
                    let mut writer = AlignedDiskWriter::new(&raw)?;
                    format_fat32(&mut writer, start_off, p1_len, (start_off / 512) as u32, lbl, Fat32BootCode::None)?;
                    raw.update_properties();
                }
            }

            if !opts.use_gpt || use_uefi_ntfs {
                write_mbr_boot_code(opts.disk_number, MBR_WIN7)?;
            }

            let letter = wait_for_partition_letter(opts.disk_number, start_off, 10_000)
                .ok_or_else(|| "Windows did not mount target USB partition.".to_string())?;
            if use_uefi_ntfs {
                on_log(format!("Formatting {} as NTFS...", letter));
                run_format_com(&letter, "NTFS", lbl, true)?;
            }

            let dst_root = PathBuf::from(format!(r"{}\", letter));
            if is_direct_esd {
                extract_mct_esd_to_dir(&iso, &dst_root, cancel, &mut on_progress, &mut on_log)?;
            } else if let Some(iso_root) = iso_root_opt {
                let skip = if need_wim_split {
                    Some("sources/install.wim")
                } else {
                    None
                };
                let total = dir_total_bytes(&iso_root, skip);
                on_log(format!("Copying Windows ISO files ({}) to {}...", format_bytes(total), dst_root.display()));
                copy_tree_with_progress(&iso_root, &dst_root, skip, total, "Copying Windows ISO", cancel, &mut on_progress)?;

                if need_wim_split {
                    if let Some(install_wim) = wim_src_opt {
                        on_log("Splitting >4 GiB sources\\install.wim into FAT32-safe SWM chunks via DISM...".to_string());
                        let swm_dst = dst_root.join("sources").join("install.swm");
                        let out = Command::new("dism.exe")
                            .creation_flags(CREATE_NO_WINDOW)
                            .args([
                                "/Split-Image",
                                &format!("/ImageFile:{}", install_wim.display()),
                                &format!("/SWMFile:{}", swm_dst.display()),
                                "/FileSize:3800",
                            ])
                            .output()
                            .map_err(|e| format!("dism /Split-Image failed: {}", e))?;
                        if !out.status.success() {
                            return Err(format!("DISM WIM split failed: {}", String::from_utf8_lossy(&out.stdout)));
                        }
                        on_log("WIM split complete (install.swm / install2.swm).".to_string());
                    }
                }
            }

            if opts.apply_unattend {
                let xml = generate_autounattend_xml(&opts.unattend)?;
                fs::write(dst_root.join("autounattend.xml"), xml)
                    .map_err(|e| format!("write autounattend.xml: {}", e))?;
                on_log("Injected Rufus-style autounattend.xml (Windows 11/10 customizations).".to_string());
            }

            Ok(format!("Bootable Windows USB created on {} ({})", letter, if use_uefi_ntfs { "NTFS + UEFI:NTFS" } else { "FAT32" }))
        }

        RufusMode::WindowsToGo => {
            let iso = opts
                .iso_path
                .clone()
                .ok_or_else(|| "Select a Windows 10/11 ISO or ESD file for Windows To Go.".to_string())?;
            let is_direct_esd = is_wim_or_esd_file(&iso);
            let (_mounted_ps, wim, idx) = if is_direct_esd {
                let cnt = wim_image_count_via_dism(&iso).unwrap_or(0);
                let mut i = opts.wintogo_index.max(1);
                if cnt >= 4 && i <= 3 {
                    i += 3;
                }
                on_log(format!("Using direct Microsoft ESD for Windows To Go (index {})", i));
                (None, iso.clone(), i)
            } else {
                on_log("Mounting Windows ISO for Windows To Go...".to_string());
                let m = PsMountedIso::mount(&iso)?;
                let iso_root = m.mount_root.clone();
                let w = if iso_root.join("sources").join("install.wim").is_file() {
                    iso_root.join("sources").join("install.wim")
                } else {
                    iso_root.join("sources").join("install.esd")
                };
                if !w.is_file() {
                    return Err("Could not find sources\\install.wim or install.esd in ISO.".to_string());
                }
                (Some(m), w, opts.wintogo_index.max(1))
            };

            let esp_off = 1024 * 1024u64;
            let esp_len = 260 * 1024 * 1024u64;
            let os_off = esp_off + esp_len;
            let os_len = (opts.disk_size_bytes.saturating_sub(os_off + 2 * 1024 * 1024)) & !(1024 * 1024 - 1);
            {
                let raw = RawDisk::open_write(opts.disk_number, true)?;
                raw.zero_partition_tables(opts.disk_size_bytes)?;
                raw.create_gpt_layout(
                    opts.disk_size_bytes,
                    &[
                        GptPartSpec {
                            start_offset: esp_off,
                            length: esp_len,
                            type_guid: GUID_EFI_SYSTEM,
                            attributes: 0,
                            name: "EFI".to_string(),
                        },
                        GptPartSpec {
                            start_offset: os_off,
                            length: os_len,
                            type_guid: GUID_BASIC_DATA,
                            attributes: 0,
                            name: lbl.to_string(),
                        },
                    ],
                )?;
                let mut writer = AlignedDiskWriter::new(&raw)?;
                format_fat32(&mut writer, esp_off, esp_len, (esp_off / 512) as u32, "EFI", Fat32BootCode::None)?;
                raw.update_properties();
            }

            let os_letter = wait_for_partition_letter(opts.disk_number, os_off, 10_000)
                .ok_or_else(|| "Windows did not mount Windows To Go OS partition.".to_string())?;
            run_format_com(&os_letter, "NTFS", lbl, true)?;
            on_log(format!("Applying image index {} to {} via DISM (this takes several minutes)...", idx, os_letter));
            let out = Command::new("dism.exe")
                .creation_flags(CREATE_NO_WINDOW)
                .args([
                    "/Apply-Image",
                    &format!("/ImageFile:{}", wim.display()),
                    &format!("/Index:{}", idx),
                    &format!("/ApplyDir:{}\\", os_letter),
                ])
                .output()
                .map_err(|e| format!("DISM /Apply-Image failed: {}", e))?;
            if !out.status.success() {
                return Err(format!("DISM Apply-Image failed: {}", String::from_utf8_lossy(&out.stdout)));
            }

            // Configure EFI boot via bcdboot
            if let Some(esp_letter) = wait_for_partition_letter(opts.disk_number, esp_off, 5000) {
                let _ = Command::new("bcdboot.exe")
                    .creation_flags(CREATE_NO_WINDOW)
                    .args([
                        &format!(r"{}\Windows", os_letter),
                        "/s",
                        &esp_letter,
                        "/f",
                        "UEFI",
                    ])
                    .output();
            }

            if opts.apply_unattend {
                let mut uopts = opts.unattend.clone();
                uopts.offline_internal_drives = true;
                let xml = generate_autounattend_xml(&uopts)?;
                let panther = PathBuf::from(format!(r"{}\Windows\Panther", os_letter));
                fs::create_dir_all(&panther).ok();
                fs::write(panther.join("unattend.xml"), xml).ok();
                on_log("Wrote Windows To Go unattend.xml (SanPolicy=4).".to_string());
            }
            Ok(format!("Windows To Go deployed to {} (index {})", os_letter, idx))
        }

        RufusMode::LinuxIso => {
            let iso = opts
                .iso_path
                .clone()
                .ok_or_else(|| "Select a Linux/Rescue ISO file first.".to_string())?;
            let _mounted_ps = PsMountedIso::mount(&iso)?;
            let iso_root = _mounted_ps.mount_root.clone();

            let pers_bytes = opts.persistence_mb.saturating_mul(1024 * 1024);
            let start_off = 1024 * 1024u64;
            let p1_len = opts
                .disk_size_bytes
                .saturating_sub(2 * 1024 * 1024 + pers_bytes)
                & !(1024 * 1024 - 1);
            let p2_off = start_off + p1_len;

            {
                let raw = RawDisk::open_write(opts.disk_number, true)?;
                raw.zero_partition_tables(opts.disk_size_bytes)?;
                if pers_bytes >= 16 * 1024 * 1024 {
                    raw.create_mbr_layout(&[
                        MbrPartSpec {
                            start_offset: start_off,
                            length: p1_len,
                            part_type: 0x0C,
                            bootable: true,
                        },
                        MbrPartSpec {
                            start_offset: p2_off,
                            length: pers_bytes,
                            part_type: 0x83, // Linux native
                            bootable: false,
                        },
                    ])?;
                } else {
                    raw.create_mbr_layout(&[MbrPartSpec {
                        start_offset: start_off,
                        length: p1_len,
                        part_type: 0x0C,
                        bootable: true,
                    }])?;
                }
                let mut writer = AlignedDiskWriter::new(&raw)?;
                format_fat32(&mut writer, start_off, p1_len, (start_off / 512) as u32, lbl, Fat32BootCode::None)?;
                if pers_bytes >= 16 * 1024 * 1024 {
                    let plbl = if opts.persistence_label.trim().is_empty() {
                        "casper-rw"
                    } else {
                        opts.persistence_label.trim()
                    };
                    let write_conf = plbl.eq_ignore_ascii_case("persistence");
                    on_log(format!("Formatting ext4 persistence partition ({} MiB, label='{}')...", opts.persistence_mb, plbl));
                    format_ext_persistence(&mut writer, p2_off, pers_bytes, plbl, write_conf)?;
                }
                raw.update_properties();
            }

            let letter = wait_for_partition_letter(opts.disk_number, start_off, 10_000)
                .ok_or_else(|| "Windows did not mount Linux FAT32 partition.".to_string())?;
            let dst_root = PathBuf::from(format!(r"{}\", letter));
            let total = dir_total_bytes(&iso_root, None);
            copy_tree_with_progress(&iso_root, &dst_root, None, total, "Copying Linux ISO", cancel, &mut on_progress)?;

            // Adapt isolinux -> syslinux and install Syslinux 6.03 BIOS bootloader
            if dst_root.join("isolinux").is_dir() && !dst_root.join("syslinux").is_dir() {
                let _ = fs::rename(dst_root.join("isolinux"), dst_root.join("syslinux"));
                if dst_root.join("syslinux").join("isolinux.cfg").is_file() {
                    let _ = fs::rename(
                        dst_root.join("syslinux").join("isolinux.cfg"),
                        dst_root.join("syslinux").join("syslinux.cfg"),
                    );
                }
            }
            if dst_root.join("syslinux").is_dir() {
                let sl_dir = ensure_syslinux_dir()?;
                let _ = Command::new(sl_dir.join("syslinux64.exe"))
                    .creation_flags(CREATE_NO_WINDOW)
                    .args(["-m", "-a", "-d", "/syslinux", &letter])
                    .output();
                write_mbr_boot_code(opts.disk_number, MBR_SYSLINUX)?;
            } else {
                write_mbr_boot_code(opts.disk_number, MBR_WIN7)?;
            }

            // Inject `persistent` parameter when persistence partition was requested
            if pers_bytes >= 16 * 1024 * 1024 {
                for cfg_rel in ["boot/grub/grub.cfg", "syslinux/syslinux.cfg"] {
                    let cfg_p = dst_root.join(cfg_rel);
                    if let Ok(text) = fs::read_to_string(&cfg_p) {
                        if !text.contains("persistent") {
                            let updated = text
                                .replace("quiet splash", "quiet splash persistent")
                                .replace("boot=live", "boot=live persistence");
                            let _ = fs::write(&cfg_p, updated);
                        }
                    }
                }
            }

            Ok(format!("Linux Live USB created on {}{}", letter, if pers_bytes >= 16 * 1024 * 1024 { format!(" (+{} MiB persistence)", opts.persistence_mb) } else { String::new() }))
        }
    }
}
