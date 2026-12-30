use flate2::read::GzDecoder;
use std::fs::{self, File};
use std::io::{self, Cursor, Read, Write};
use std::path::{Path, PathBuf};
use zip::ZipArchive;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

pub static VENTOY_BUNDLE_ZIP: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/ventoy_bundle.zip"));
pub static SYSLINUX_BUNDLE_ZIP: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/syslinux_bundle.zip"));
pub static FREEDOS_BUNDLE_ZIP: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/freedos_bundle.zip"));
pub static UEFI_NTFS_IMG_GZ: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/uefi_ntfs.img.gz"));
pub static GRLDR_MBR: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/grldr.mbr"));
pub static GRUB2_BOOT_IMG: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/grub2_boot.img"));
pub static GRUB2_CORE_IMG_GZ: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/grub2_core.img.gz"));
pub static MBR_WIN7: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/mbr_win7.bin"));
pub static MBR_SYSLINUX: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/mbr_syslinux.bin"));
pub static MBR_GPT_SYSLINUX: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/mbr_gpt_syslinux.bin"));
pub static MBR_REACTOS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/mbr_reactos.bin"));
pub static BR_FAT32FD: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/br_fat32fd_0x52.bin"));
pub static BR_FAT32NT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/br_fat32nt_0x52.bin"));
pub static BR_NTFS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/br_ntfs_0x54.bin"));
pub static FIDO_PS1: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/Fido.ps1"));

pub fn has_embedded_ventoy() -> bool {
    !VENTOY_BUNDLE_ZIP.is_empty()
}

pub fn runtime_root_dir() -> PathBuf {
    std::env::temp_dir().join(format!("OmniFlash-Runtime-{}", APP_VERSION))
}

pub fn ventoy_override_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("OmniFlash").join("ventoy-override")
}

pub fn uefi_ntfs_img() -> Result<Vec<u8>, String> {
    let mut dec = GzDecoder::new(Cursor::new(UEFI_NTFS_IMG_GZ));
    let mut out = Vec::with_capacity(1024 * 1024);
    dec.read_to_end(&mut out)
        .map_err(|e| format!("Failed decompressing uefi-ntfs.img: {}", e))?;
    Ok(out)
}

pub fn grub2_core_img() -> Result<Vec<u8>, String> {
    let mut dec = GzDecoder::new(Cursor::new(GRUB2_CORE_IMG_GZ));
    let mut out = Vec::with_capacity(64 * 1024);
    dec.read_to_end(&mut out)
        .map_err(|e| format!("Failed decompressing grub2 core.img: {}", e))?;
    Ok(out)
}

pub fn fido_script() -> &'static str {
    std::str::from_utf8(FIDO_PS1).unwrap_or("")
}

pub fn extract_zip_to(zip_bytes: &[u8], dest: &Path) -> Result<usize, String> {
    fs::create_dir_all(dest).map_err(|e| format!("mkdir {}: {}", dest.display(), e))?;
    let mut archive = ZipArchive::new(Cursor::new(zip_bytes))
        .map_err(|e| format!("Invalid embedded zip archive: {}", e))?;
    let mut count = 0usize;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("Zip entry read error: {}", e))?;
        let rel = entry
            .enclosed_name()
            .ok_or_else(|| format!("Unsafe zip path: {}", entry.name()))?;
        let out_path = dest.join(rel);
        if entry.is_dir() {
            fs::create_dir_all(&out_path)
                .map_err(|e| format!("mkdir {}: {}", out_path.display(), e))?;
            continue;
        }
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("mkdir {}: {}", parent.display(), e))?;
        }
        let mut out_file = File::create(&out_path)
            .map_err(|e| format!("create {}: {}", out_path.display(), e))?;
        io::copy(&mut entry, &mut out_file)
            .map_err(|e| format!("extract {}: {}", out_path.display(), e))?;
        out_file.flush().ok();
        count += 1;
    }
    Ok(count)
}

pub fn ensure_ventoy_dir() -> Result<PathBuf, String> {
    // Prefer user-updated online Ventoy override if valid
    let ov = ventoy_override_dir();
    if ov.join("Ventoy2Disk.exe").is_file() && ov.join("ventoy").join("version").is_file() {
        return Ok(ov);
    }
    if !has_embedded_ventoy() {
        return Err("Embedded Ventoy payload is disabled in this build.".to_string());
    }
    let dir = runtime_root_dir().join("ventoy");
    let marker = dir.join("ventoy").join("version");
    let exe = dir.join("Ventoy2Disk.exe");
    if marker.is_file() && exe.is_file() {
        return Ok(dir);
    }
    if dir.exists() {
        fs::remove_dir_all(&dir).ok();
    }
    extract_zip_to(VENTOY_BUNDLE_ZIP, &dir)?;
    Ok(dir)
}

pub fn ventoy_version() -> String {
    let ov = ventoy_override_dir().join("ventoy").join("version");
    if let Ok(s) = fs::read_to_string(&ov) {
        let t = s.trim();
        if !t.is_empty() {
            return t.to_string();
        }
    }
    if !has_embedded_ventoy() {
        return "none".to_string();
    }
    if let Ok(mut archive) = ZipArchive::new(Cursor::new(VENTOY_BUNDLE_ZIP)) {
        if let Ok(mut entry) = archive.by_name("ventoy/version") {
            let mut s = String::new();
            if entry.read_to_string(&mut s).is_ok() {
                let t = s.trim();
                if !t.is_empty() {
                    return t.to_string();
                }
            }
        }
    }
    "unknown".to_string()
}

pub fn ensure_syslinux_dir() -> Result<PathBuf, String> {
    let dir = runtime_root_dir().join("syslinux");
    if dir.join("syslinux64.exe").is_file() && dir.join("mbr.bin").is_file() {
        return Ok(dir);
    }
    if dir.exists() {
        fs::remove_dir_all(&dir).ok();
    }
    extract_zip_to(SYSLINUX_BUNDLE_ZIP, &dir)?;
    Ok(dir)
}

pub fn extract_freedos_to(dest_root: &Path) -> Result<usize, String> {
    extract_zip_to(FREEDOS_BUNDLE_ZIP, dest_root)
}

pub fn ensure_fido_path() -> Result<PathBuf, String> {
    let dir = runtime_root_dir().join("fido");
    fs::create_dir_all(&dir).map_err(|e| format!("mkdir {}: {}", dir.display(), e))?;
    let path = dir.join("Fido.ps1");
    let need_write = match fs::metadata(&path) {
        Ok(m) => m.len() != FIDO_PS1.len() as u64,
        Err(_) => true,
    };
    if need_write {
        fs::write(&path, FIDO_PS1)
            .map_err(|e| format!("write {}: {}", path.display(), e))?;
    }
    Ok(path)
}

#[derive(Debug, Clone)]
pub struct PayloadReport {
    pub ventoy_version: String,
    pub ventoy_bundle_bytes: usize,
    pub syslinux_bundle_bytes: usize,
    pub freedos_bundle_bytes: usize,
    pub uefi_ntfs_bytes: usize,
    pub grub2_core_bytes: usize,
    pub grldr_mbr_bytes: usize,
    pub fido_bytes: usize,
    pub ms_sys_ok: bool,
}

pub fn verify_all_payloads() -> Result<PayloadReport, String> {
    let uefi = uefi_ntfs_img()?;
    if uefi.len() != 1024 * 1024 || &uefi[510..512] != [0x55, 0xAA] {
        return Err(format!(
            "uefi-ntfs.img invalid: len={}, sig={:02X}{:02X}",
            uefi.len(),
            uefi.get(510).copied().unwrap_or(0),
            uefi.get(511).copied().unwrap_or(0)
        ));
    }

    let grub2_core = grub2_core_img()?;
    if grub2_core.len() < 16 * 1024 {
        return Err("grub2 core.img too small".to_string());
    }
    if GRUB2_BOOT_IMG.len() != 512 {
        return Err("grub2 boot.img must be 512 bytes".to_string());
    }
    if GRLDR_MBR.len() < 512 {
        return Err("grldr.mbr too small".to_string());
    }

    let ms_sys_ok = MBR_WIN7.len() >= 400
        && MBR_SYSLINUX.len() >= 400
        && MBR_GPT_SYSLINUX.len() >= 400
        && MBR_REACTOS.len() >= 250
        && BR_FAT32FD.len() >= 300
        && BR_FAT32NT.len() >= 300
        && BR_NTFS.len() >= 300;
    if !ms_sys_ok {
        return Err("One or more ms-sys boot record templates have unexpected size".to_string());
    }

    // Validate embedded zip structures without writing to disk
    {
        let z = ZipArchive::new(Cursor::new(SYSLINUX_BUNDLE_ZIP))
            .map_err(|e| format!("syslinux_bundle.zip invalid: {}", e))?;
        if z.len() < 9 {
            return Err(format!("syslinux_bundle.zip missing entries: {}", z.len()));
        }
    }
    {
        let z = ZipArchive::new(Cursor::new(FREEDOS_BUNDLE_ZIP))
            .map_err(|e| format!("freedos_bundle.zip invalid: {}", e))?;
        if z.len() < 10 {
            return Err(format!("freedos_bundle.zip missing entries: {}", z.len()));
        }
    }
    if has_embedded_ventoy() {
        let z = ZipArchive::new(Cursor::new(VENTOY_BUNDLE_ZIP))
            .map_err(|e| format!("ventoy_bundle.zip invalid: {}", e))?;
        if z.len() < 10 {
            return Err(format!("ventoy_bundle.zip missing entries: {}", z.len()));
        }
    }
    if fido_script().len() < 10_000 || !fido_script().contains("Windows") {
        return Err("Fido.ps1 payload invalid".to_string());
    }

    Ok(PayloadReport {
        ventoy_version: ventoy_version(),
        ventoy_bundle_bytes: VENTOY_BUNDLE_ZIP.len(),
        syslinux_bundle_bytes: SYSLINUX_BUNDLE_ZIP.len(),
        freedos_bundle_bytes: FREEDOS_BUNDLE_ZIP.len(),
        uefi_ntfs_bytes: uefi.len(),
        grub2_core_bytes: grub2_core.len(),
        grldr_mbr_bytes: GRLDR_MBR.len(),
        fido_bytes: FIDO_PS1.len(),
        ms_sys_ok,
    })
}
