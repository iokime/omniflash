use md5::Md5;
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha512};
use std::fs::File;
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use super::disks::{ensure_safe_target_disk, format_bytes};
use super::etcher::FlashProgress;
use super::fat32_format::{format_fat32, Fat32BootCode};
use super::raw_io::{
    wait_for_partition_letter, AlignedBuffer, AlignedDiskWriter, MbrPartSpec, RawDisk,
    ALIGN_BYTES,
};

#[derive(Debug, Clone)]
pub struct MultiHashResult {
    pub file_size: u64,
    pub md5: String,
    pub sha1: String,
    pub sha256: String,
    pub sha512: String,
}

impl MultiHashResult {
    pub fn matches_expected(&self, expected_raw: &str) -> Option<&'static str> {
        let e = expected_raw.trim().to_ascii_lowercase();
        if e.is_empty() {
            return None;
        }
        if e == self.md5 {
            Some("MD5 MATCH")
        } else if e == self.sha1 {
            Some("SHA-1 MATCH")
        } else if e == self.sha256 {
            Some("SHA-256 MATCH")
        } else if e == self.sha512 {
            Some("SHA-512 MATCH")
        } else {
            None
        }
    }
}

/// Compute MD5, SHA-1, SHA-256, and SHA-512 in a single streaming pass.
pub fn compute_file_hashes<F>(
    path: &Path,
    cancel: &Arc<AtomicBool>,
    mut on_progress: F,
) -> Result<MultiHashResult, String>
where
    F: FnMut(FlashProgress),
{
    let mut f = File::open(path).map_err(|e| format!("open {}: {}", path.display(), e))?;
    let total = f.metadata().map_err(|e| e.to_string())?.len();
    let mut h_md5 = Md5::new();
    let mut h_sha1 = Sha1::new();
    let mut h_sha256 = Sha256::new();
    let mut h_sha512 = Sha512::new();

    let mut buf = vec![0u8; 2 * 1024 * 1024];
    let mut done = 0u64;
    let start = Instant::now();
    let mut last = Instant::now();

    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("Hash computation cancelled.".to_string());
        }
        let n = f.read(&mut buf).map_err(|e| format!("read error: {}", e))?;
        if n == 0 {
            break;
        }
        let s = &buf[..n];
        h_md5.update(s);
        h_sha1.update(s);
        h_sha256.update(s);
        h_sha512.update(s);
        done += n as u64;
        if last.elapsed().as_millis() >= 120 {
            let secs = start.elapsed().as_secs_f64().max(0.001);
            let mb_s = (done as f64 / (1024.0 * 1024.0)) / secs;
            let pct = if total > 0 {
                ((done as f64 / total as f64) * 100.0).min(100.0) as u32
            } else {
                100
            };
            on_progress(FlashProgress {
                phase: "Hashing (MD5/SHA1/SHA256/SHA512)".to_string(),
                bytes_done: done,
                bytes_total: Some(total),
                speed_mb_s: mb_s,
                eta_seconds: None,
                percent: Some(pct),
            });
            last = Instant::now();
        }
    }

    Ok(MultiHashResult {
        file_size: total,
        md5: hex::encode(h_md5.finalize()),
        sha1: hex::encode(h_sha1.finalize()),
        sha256: hex::encode(h_sha256.finalize()),
        sha512: hex::encode(h_sha512.finalize()),
    })
}

/// Deterministic LBA-salted watermark generator so counterfeit USB drives that alias/wrap
/// high LBAs back onto lower LBAs are immediately caught during readback.
#[inline]
pub fn fill_lba_watermark(buf: &mut [u8], base_byte_offset: u64, pass_seed: u64) {
    let mut off = 0usize;
    while off + 512 <= buf.len() {
        let lba = (base_byte_offset + off as u64) / 512;
        let mut x = lba ^ pass_seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        for chunk in buf[off..off + 512].chunks_exact_mut(8) {
            x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9).wrapping_add(0x94D0_49BB_1331_11EB);
            x ^= x >> 30;
            chunk.copy_from_slice(&x.to_le_bytes());
        }
        off += 512;
    }
}

#[inline]
pub fn verify_lba_watermark(buf: &[u8], base_byte_offset: u64, pass_seed: u64) -> Option<u64> {
    let mut expected = [0u8; 512];
    let mut off = 0usize;
    while off + 512 <= buf.len() {
        let lba = (base_byte_offset + off as u64) / 512;
        fill_lba_watermark(&mut expected, base_byte_offset + off as u64, pass_seed);
        if buf[off..off + 512] != expected {
            return Some(lba);
        }
        off += 512;
    }
    None
}

#[derive(Debug, Clone)]
pub struct BadBlockReport {
    pub disk_number: u32,
    pub total_bytes_scanned: u64,
    pub bad_blocks: usize,
    pub fake_capacity_detected: bool,
    pub first_corrupt_offset: Option<u64>,
    pub estimated_real_bytes: Option<u64>,
}

/// Non-destructive read-only surface scan OR destructive LBA-watermarked bad-blocks / fake-USB test.
pub fn scan_bad_blocks<F, L>(
    disk_number: u32,
    disk_size_bytes: u64,
    destructive_write_passes: u32, // 0 = read-only safe scan, 1..4 = write+verify watermark passes
    cancel: &Arc<AtomicBool>,
    mut on_progress: F,
    mut on_log: L,
) -> Result<BadBlockReport, String>
where
    F: FnMut(FlashProgress),
    L: FnMut(String),
{
    const CHUNK: usize = 4 * 1024 * 1024;
    let total_aligned = disk_size_bytes & !(ALIGN_BYTES as u64 - 1);
    let mut report = BadBlockReport {
        disk_number,
        total_bytes_scanned: 0,
        bad_blocks: 0,
        fake_capacity_detected: false,
        first_corrupt_offset: None,
        estimated_real_bytes: None,
    };

    if destructive_write_passes == 0 {
        on_log(format!(
            "Starting NON-DESTRUCTIVE read scan on PhysicalDrive{} ({})...",
            disk_number,
            format_bytes(total_aligned)
        ));
        let disk = RawDisk::open_read(disk_number)?;
        let mut buf = AlignedBuffer::new(CHUNK)?;
        let mut off = 0u64;
        let start = Instant::now();
        let mut last = Instant::now();
        while off < total_aligned {
            if cancel.load(Ordering::Relaxed) {
                return Err("Scan cancelled.".to_string());
            }
            let len = ((total_aligned - off) as usize).min(CHUNK);
            if let Err(e) = disk.read_aligned_at(off, &mut buf.as_mut_slice()[..len]) {
                report.bad_blocks += 1;
                if report.first_corrupt_offset.is_none() {
                    report.first_corrupt_offset = Some(off);
                }
                on_log(format!("BAD BLOCK at {}: {}", format_bytes(off), e));
            }
            off += len as u64;
            report.total_bytes_scanned = off;
            if last.elapsed().as_millis() >= 150 {
                let secs = start.elapsed().as_secs_f64().max(0.001);
                on_progress(FlashProgress {
                    phase: "Read-only surface scan".to_string(),
                    bytes_done: off,
                    bytes_total: Some(total_aligned),
                    speed_mb_s: (off as f64 / (1024.0 * 1024.0)) / secs,
                    eta_seconds: None,
                    percent: Some(((off as f64 / total_aligned.max(1) as f64) * 100.0) as u32),
                });
                last = Instant::now();
            }
        }
        return Ok(report);
    }

    ensure_safe_target_disk(disk_number)?;
    let passes = destructive_write_passes.clamp(1, 4);
    let disk = RawDisk::open_write(disk_number, true)?;
    let mut buf = AlignedBuffer::new(CHUNK)?;

    for pass in 0..passes {
        let seed = 0x55AA_1122_3344_0000u64 ^ (pass as u64 + 1);
        on_log(format!(
            "Pass {}/{}: writing LBA-watermarked blocks across {} ...",
            pass + 1,
            passes,
            format_bytes(total_aligned)
        ));
        let start = Instant::now();
        let mut last = Instant::now();
        let mut off = 0u64;
        while off < total_aligned {
            if cancel.load(Ordering::Relaxed) {
                return Err("Bad-block test cancelled.".to_string());
            }
            let len = ((total_aligned - off) as usize).min(CHUNK);
            fill_lba_watermark(&mut buf.as_mut_slice()[..len], off, seed);
            if let Err(e) = disk.write_aligned_at(off, &buf.as_slice()[..len]) {
                report.bad_blocks += 1;
                on_log(format!("WRITE ERROR at {}: {}", format_bytes(off), e));
            }
            off += len as u64;
            if last.elapsed().as_millis() >= 150 {
                let secs = start.elapsed().as_secs_f64().max(0.001);
                on_progress(FlashProgress {
                    phase: format!("BadBlocks Pass {}/{} (Write)", pass + 1, passes),
                    bytes_done: off,
                    bytes_total: Some(total_aligned),
                    speed_mb_s: (off as f64 / (1024.0 * 1024.0)) / secs,
                    eta_seconds: None,
                    percent: Some(((off as f64 / total_aligned.max(1) as f64) * 100.0) as u32),
                });
                last = Instant::now();
            }
        }
        disk.flush()?;

        on_log(format!(
            "Pass {}/{}: reading back & verifying watermarks (counterfeit wrap detection)...",
            pass + 1,
            passes
        ));
        let vstart = Instant::now();
        off = 0;
        while off < total_aligned {
            if cancel.load(Ordering::Relaxed) {
                return Err("Bad-block verify cancelled.".to_string());
            }
            let len = ((total_aligned - off) as usize).min(CHUNK);
            if let Err(e) = disk.read_aligned_at(off, &mut buf.as_mut_slice()[..len]) {
                report.bad_blocks += 1;
                if report.first_corrupt_offset.is_none() {
                    report.first_corrupt_offset = Some(off);
                }
                on_log(format!("READ ERROR at {}: {}", format_bytes(off), e));
            } else if let Some(bad_lba) = verify_lba_watermark(&buf.as_slice()[..len], off, seed) {
                report.bad_blocks += 1;
                let bad_off = bad_lba * 512;
                if report.first_corrupt_offset.is_none() {
                    report.first_corrupt_offset = Some(bad_off);
                }
                if !report.fake_capacity_detected && bad_off < total_aligned / 2 {
                    report.fake_capacity_detected = true;
                    report.estimated_real_bytes = Some(bad_off);
                    on_log(format!(
                        "FAKE USB / ADDRESS WRAP ALERT at {}! Counterfeit drive overwrote earlier sectors.",
                        format_bytes(bad_off)
                    ));
                } else {
                    on_log(format!("DATA CORRUPTION at LBA {} ({})", bad_lba, format_bytes(bad_off)));
                }
            }
            off += len as u64;
            report.total_bytes_scanned = off;
            if last.elapsed().as_millis() >= 150 {
                let secs = vstart.elapsed().as_secs_f64().max(0.001);
                on_progress(FlashProgress {
                    phase: format!("BadBlocks Pass {}/{} (Verify)", pass + 1, passes),
                    bytes_done: off,
                    bytes_total: Some(total_aligned),
                    speed_mb_s: (off as f64 / (1024.0 * 1024.0)) / secs,
                    eta_seconds: None,
                    percent: Some(((off as f64 / total_aligned.max(1) as f64) * 100.0) as u32),
                });
                last = Instant::now();
            }
        }
    }
    Ok(report)
}

/// 1-click drive capacity restorer: wipes primary & backup MBR/GPT headers, creates a single
/// full-disk MBR partition, and formats it to `exFAT`, `NTFS`, or pure-Rust `Large FAT32`.
pub fn wipe_and_restore_drive<L>(
    disk_number: u32,
    disk_size_bytes: u64,
    filesystem: &str, // "exFAT", "NTFS", "FAT32"
    label: &str,
    mut on_log: L,
) -> Result<String, String>
where
    L: FnMut(String),
{
    ensure_safe_target_disk(disk_number)?;
    let lbl = if label.trim().is_empty() { "USB_DRIVE" } else { label.trim() };
    let start_off = 1024 * 1024u64;
    let part_len = (disk_size_bytes.saturating_sub(2 * 1024 * 1024)) & !(512u64 - 1);
    if part_len < 34 * 1024 * 1024 {
        return Err("Drive too small to restore.".to_string());
    }

    on_log(format!("Wiping MBR/GPT headers on PhysicalDrive{}...", disk_number));
    {
        let raw = RawDisk::open_write(disk_number, true)?;
        raw.zero_partition_tables(disk_size_bytes)?;
        let part_type = match filesystem.to_ascii_uppercase().as_str() {
            "FAT32" => 0x0C,
            _ => 0x07, // NTFS / exFAT
        };
        raw.create_mbr_layout(&[MbrPartSpec {
            start_offset: start_off,
            length: part_len,
            part_type,
            bootable: false,
        }])?;

        if filesystem.eq_ignore_ascii_case("FAT32") {
            on_log(format!("Formatting Large FAT32 ({})...", format_bytes(part_len)));
            let mut writer = AlignedDiskWriter::new(&raw)?;
            format_fat32(
                &mut writer,
                start_off,
                part_len,
                (start_off / 512) as u32,
                lbl,
                Fat32BootCode::None,
            )?;
            raw.update_properties();
            return Ok(format!(
                "Restored PhysicalDrive{} as single {} FAT32 volume '{}'",
                disk_number,
                format_bytes(part_len),
                lbl
            ));
        }
    }

    let letter = wait_for_partition_letter(disk_number, start_off, 8000)
        .ok_or_else(|| "Windows did not assign a drive letter to the restored partition yet.".to_string())?;
    let fs_arg = if filesystem.eq_ignore_ascii_case("NTFS") { "NTFS" } else { "EXFAT" };
    on_log(format!("Running format.com {} /FS:{} /Q /V:{} /Y ...", letter, fs_arg, lbl));
    let out = Command::new("format.com")
        .creation_flags(CREATE_NO_WINDOW)
        .args([
            letter.as_str(),
            &format!("/FS:{}", fs_arg),
            "/Q",
            &format!("/V:{}", lbl),
            "/Y",
        ])
        .output()
        .map_err(|e| format!("format.com failed: {}", e))?;
    if !out.status.success() {
        return Err(format!(
            "format.com failed (exit {:?}): {}",
            out.status.code(),
            String::from_utf8_lossy(&out.stdout)
        ));
    }
    Ok(format!(
        "Restored PhysicalDrive{} ({}) as {} '{}'",
        disk_number,
        letter,
        fs_arg,
        lbl
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_hash_vectors_match_rfc() {
        let dir = std::env::temp_dir().join("omniflash-hash-test.bin");
        std::fs::write(&dir, b"abc").unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let res = compute_file_hashes(&dir, &cancel, |_| {}).unwrap();
        let _ = std::fs::remove_file(&dir);
        assert_eq!(res.md5, "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(res.sha1, "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(
            res.sha256,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(res.matches_expected(&res.sha256), Some("SHA-256 MATCH"));
    }

    #[test]
    fn fake_usb_wrap_detection_catches_aliased_lba() {
        let mut buf = vec![0u8; 4096];
        let seed = 0x1234_5678u64;
        fill_lba_watermark(&mut buf, 0, seed);
        // Valid at offset 0
        assert!(verify_lba_watermark(&buf, 0, seed).is_none());
        // Simulate counterfeit USB returning LBA 0 data when reading offset 8 GiB
        let bad = verify_lba_watermark(&buf, 8 * 1024 * 1024 * 1024, seed);
        assert!(bad.is_some());
    }
}
