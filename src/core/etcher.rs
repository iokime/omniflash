use flate2::write::GzEncoder;
use flate2::Compression;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::Instant;

use super::disks::{eject_disk, ensure_safe_target_disk};
use super::raw_io::{AlignedBuffer, RawDisk, ALIGN_BYTES};
use super::stream_source::{open_image_source, ImageSource};

pub const CHUNK_SIZE: usize = 4 * 1024 * 1024; // 4 MiB aligned chunks

#[derive(Debug, Clone)]
pub struct FlashProgress {
    pub phase: String,
    pub bytes_done: u64,
    pub bytes_total: Option<u64>,
    pub speed_mb_s: f64,
    pub eta_seconds: Option<u64>,
    pub percent: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct FlashResult {
    pub total_bytes_written: u64,
    pub sha256_source: String,
    pub verified_targets: Vec<u32>,
    pub failed_targets: Vec<(u32, String)>,
    pub elapsed_secs: f64,
}

#[derive(Debug, Clone)]
pub struct EtcherOptions {
    pub target_disks: Vec<u32>,
    pub verify_after_write: bool,
    pub auto_eject: bool,
}

/// balenaEtcher-equivalent engine: streams any raw, compressed (`.gz/.xz/.lzma/.bz2/.zst/.zip`),
/// HTTP/HTTPS URL, or physical disk source simultaneously to 1..N target drives in parallel with
/// rolling SHA-256 and full post-flush cache-bypassed readback verification.
pub fn flash_to_targets<F, L>(
    source: &ImageSource,
    opts: &EtcherOptions,
    cancel: &Arc<AtomicBool>,
    mut on_progress: F,
    mut on_log: L,
) -> Result<FlashResult, String>
where
    F: FnMut(FlashProgress),
    L: FnMut(String),
{
    if opts.target_disks.is_empty() {
        return Err("No target drive selected.".to_string());
    }
    for &dn in &opts.target_disks {
        ensure_safe_target_disk(dn)?;
    }

    let start = Instant::now();
    on_log(format!("Opening source: {}", source.display_name()));
    let mut opened = open_image_source(source)?;
    let total_est = opened.expected_bytes;
    on_log(format!(
        "Source format: {} | Target drives: {:?}",
        opened.detected_format, opts.target_disks
    ));

    // Lock and open all targets BEFORE streaming any bytes
    let mut writers = Vec::with_capacity(opts.target_disks.len());
    let mut senders = Vec::with_capacity(opts.target_disks.len());
    for &dn in &opts.target_disks {
        on_log(format!("Locking and dismounting PhysicalDrive{}...", dn));
        let disk = RawDisk::open_write(dn, true)?;
        let (tx, rx) = mpsc::sync_channel::<Option<(u64, Arc<Vec<u8>>)>>(4);
        let cancel_w = Arc::clone(cancel);
        let handle = thread::spawn(move || -> Result<(), String> {
            let mut aligned = AlignedBuffer::new(CHUNK_SIZE)?;
            while let Ok(Some((offset, chunk))) = rx.recv() {
                if cancel_w.load(Ordering::Relaxed) {
                    return Err("Cancelled by user".to_string());
                }
                let raw_len = chunk.len();
                let padded_len = raw_len.div_ceil(ALIGN_BYTES) * ALIGN_BYTES;
                aligned.as_mut_slice()[..raw_len].copy_from_slice(&chunk);
                if padded_len > raw_len {
                    aligned.as_mut_slice()[raw_len..padded_len].fill(0);
                }
                disk.write_aligned_at(offset, &aligned.as_slice()[..padded_len])?;
            }
            disk.flush()?;
            disk.update_properties();
            Ok(())
        });
        senders.push((dn, tx));
        writers.push((dn, handle));
    }

    // Stream read -> rolling SHA-256 -> fan out to all target writers
    let mut hasher = Sha256::new();
    let mut read_buf = vec![0u8; CHUNK_SIZE];
    let mut total_written = 0u64;
    let mut last_report = Instant::now();

    loop {
        if cancel.load(Ordering::Relaxed) {
            for (_, tx) in senders.drain(..) {
                let _ = tx.send(None);
            }
            return Err("Operation cancelled by user.".to_string());
        }

        let mut filled = 0usize;
        while filled < CHUNK_SIZE {
            match opened.reader.read(&mut read_buf[filled..]) {
                Ok(0) => break,
                Ok(n) => filled += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(format!("Source read error: {}", e)),
            }
        }
        if filled == 0 {
            break;
        }

        hasher.update(&read_buf[..filled]);
        let shared = Arc::new(read_buf[..filled].to_vec());
        let offset = total_written;
        for (dn, tx) in &senders {
            tx.send(Some((offset, Arc::clone(&shared))))
                .map_err(|_| format!("Writer thread for PhysicalDrive{} exited unexpectedly", dn))?;
        }
        total_written += filled as u64;

        if last_report.elapsed().as_millis() >= 150 {
            let secs = start.elapsed().as_secs_f64().max(0.001);
            let mb_s = (total_written as f64 / (1024.0 * 1024.0)) / secs;
            let (pct, eta) = match total_est {
                Some(t) if t > 0 => {
                    let p = ((total_written as f64 / t as f64) * 100.0).min(100.0) as u32;
                    let rem = t.saturating_sub(total_written) as f64;
                    let bps = (total_written as f64 / secs).max(1.0);
                    (Some(p), Some((rem / bps) as u64))
                }
                _ => (None, None),
            };
            on_progress(FlashProgress {
                phase: format!("Flashing ({} target(s))", opts.target_disks.len()),
                bytes_done: total_written,
                bytes_total: total_est,
                speed_mb_s: mb_s,
                eta_seconds: eta,
                percent: pct,
            });
            last_report = Instant::now();
        }
    }

    // Signal EOF and join all writer threads
    for (_, tx) in senders.drain(..) {
        let _ = tx.send(None);
    }

    let source_sha256 = hex::encode(hasher.finalize());
    let mut ok_disks = Vec::new();
    let mut failed_disks = Vec::new();
    for (dn, h) in writers {
        match h.join() {
            Ok(Ok(())) => {
                on_log(format!("Write completed & flushed on PhysicalDrive{}", dn));
                ok_disks.push(dn);
            }
            Ok(Err(e)) => {
                on_log(format!("ERROR on PhysicalDrive{}: {}", dn, e));
                failed_disks.push((dn, e));
            }
            Err(_) => {
                failed_disks.push((dn, "Writer thread panicked".to_string()));
            }
        }
    }

    if total_written == 0 {
        return Err("Source produced 0 bytes — nothing written.".to_string());
    }
    if cancel.load(Ordering::Relaxed) {
        return Err("Operation cancelled by user.".to_string());
    }

    // Full post-flush SHA-256 verification pass (cache-bypassed FILE_FLAG_NO_BUFFERING)
    let mut verified_targets = Vec::new();
    if opts.verify_after_write {
        for dn in ok_disks {
            if cancel.load(Ordering::Relaxed) {
                return Err("Verification cancelled by user.".to_string());
            }
            on_log(format!(
                "Verifying PhysicalDrive{} (SHA-256 readback of {} bytes)...",
                dn, total_written
            ));
            let v_start = Instant::now();
            match verify_disk_sha256(
                dn,
                total_written,
                &source_sha256,
                cancel,
                &mut on_progress,
                v_start,
            ) {
                Ok(()) => {
                    on_log(format!("VERIFIED OK: PhysicalDrive{} matches SHA-256 {}", dn, &source_sha256[..16]));
                    verified_targets.push(dn);
                }
                Err(e) => {
                    on_log(format!("VERIFY FAILED on PhysicalDrive{}: {}", dn, e));
                    failed_disks.push((dn, e));
                }
            }
        }
    } else {
        verified_targets = ok_disks;
    }

    if opts.auto_eject {
        for &dn in &verified_targets {
            if let Err(e) = eject_disk(dn) {
                on_log(format!("Warning: could not eject PhysicalDrive{}: {}", dn, e));
            } else {
                on_log(format!("Safely ejected PhysicalDrive{}", dn));
            }
        }
    }

    if verified_targets.is_empty() && !failed_disks.is_empty() {
        return Err(format!(
            "Write/verify failed on PhysicalDrive{}: {}",
            failed_disks[0].0, failed_disks[0].1
        ));
    }

    Ok(FlashResult {
        total_bytes_written: total_written,
        sha256_source: source_sha256,
        verified_targets,
        failed_targets: failed_disks,
        elapsed_secs: start.elapsed().as_secs_f64(),
    })
}

pub fn verify_disk_sha256<F>(
    disk_number: u32,
    expected_len: u64,
    expected_sha256: &str,
    cancel: &Arc<AtomicBool>,
    on_progress: &mut F,
    start: Instant,
) -> Result<(), String>
where
    F: FnMut(FlashProgress),
{
    let disk = RawDisk::open_read(disk_number)?;
    let mut aligned = AlignedBuffer::new(CHUNK_SIZE)?;
    let mut hasher = Sha256::new();
    let mut done = 0u64;
    let mut last_report = Instant::now();

    while done < expected_len {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled".to_string());
        }
        let rem = (expected_len - done) as usize;
        let logical = rem.min(CHUNK_SIZE);
        let aligned_len = logical.div_ceil(ALIGN_BYTES) * ALIGN_BYTES;
        let got = disk.read_aligned_at(done, &mut aligned.as_mut_slice()[..aligned_len])?;
        if got < logical {
            return Err(format!(
                "Unexpected EOF during verify at {} (got {} < {})",
                done, got, logical
            ));
        }
        hasher.update(&aligned.as_slice()[..logical]);
        done += logical as u64;

        if last_report.elapsed().as_millis() >= 150 {
            let secs = start.elapsed().as_secs_f64().max(0.001);
            let mb_s = (done as f64 / (1024.0 * 1024.0)) / secs;
            let pct = ((done as f64 / expected_len as f64) * 100.0).min(100.0) as u32;
            let bps = (done as f64 / secs).max(1.0);
            let eta = ((expected_len.saturating_sub(done)) as f64 / bps) as u64;
            on_progress(FlashProgress {
                phase: format!("Verifying Disk {}", disk_number),
                bytes_done: done,
                bytes_total: Some(expected_len),
                speed_mb_s: mb_s,
                eta_seconds: Some(eta),
                percent: Some(pct),
            });
            last_report = Instant::now();
        }
    }

    let actual = hex::encode(hasher.finalize());
    if !actual.eq_ignore_ascii_case(expected_sha256) {
        return Err(format!(
            "SHA-256 mismatch! Expected {}, read back {}",
            expected_sha256, actual
        ));
    }
    Ok(())
}

/// Backup an entire physical disk (or trimmed length) to a local `.img` or `.img.gz` file.
pub fn backup_disk_to_file<F, L>(
    disk_number: u32,
    total_bytes: u64,
    out_path: &Path,
    gzip_compress: bool,
    cancel: &Arc<AtomicBool>,
    mut on_progress: F,
    mut on_log: L,
) -> Result<String, String>
where
    F: FnMut(FlashProgress),
    L: FnMut(String),
{
    let start = Instant::now();
    on_log(format!(
        "Backing up PhysicalDrive{} ({} bytes) -> {}",
        disk_number,
        total_bytes,
        out_path.display()
    ));
    let disk = RawDisk::open_read(disk_number)?;
    let file = File::create(out_path)
        .map_err(|e| format!("create {}: {}", out_path.display(), e))?;
    let mut writer: Box<dyn Write> = if gzip_compress {
        Box::new(GzEncoder::new(BufWriter::with_capacity(1024 * 1024, file), Compression::fast()))
    } else {
        Box::new(BufWriter::with_capacity(1024 * 1024, file))
    };

    let mut aligned = AlignedBuffer::new(CHUNK_SIZE)?;
    let mut hasher = Sha256::new();
    let mut done = 0u64;
    let mut last_report = Instant::now();

    while done < total_bytes {
        if cancel.load(Ordering::Relaxed) {
            drop(writer);
            let _ = std::fs::remove_file(out_path);
            return Err("Backup cancelled by user.".to_string());
        }
        let rem = (total_bytes - done) as usize;
        let logical = rem.min(CHUNK_SIZE);
        let aligned_len = logical.div_ceil(ALIGN_BYTES) * ALIGN_BYTES;
        let got = disk.read_aligned_at(done, &mut aligned.as_mut_slice()[..aligned_len])?;
        if got == 0 {
            break;
        }
        let take = got.min(logical);
        hasher.update(&aligned.as_slice()[..take]);
        writer
            .write_all(&aligned.as_slice()[..take])
            .map_err(|e| format!("write error: {}", e))?;
        done += take as u64;

        if last_report.elapsed().as_millis() >= 150 {
            let secs = start.elapsed().as_secs_f64().max(0.001);
            let mb_s = (done as f64 / (1024.0 * 1024.0)) / secs;
            let pct = ((done as f64 / total_bytes as f64) * 100.0).min(100.0) as u32;
            let bps = (done as f64 / secs).max(1.0);
            let eta = ((total_bytes.saturating_sub(done)) as f64 / bps) as u64;
            on_progress(FlashProgress {
                phase: format!("Backing up Disk {}", disk_number),
                bytes_done: done,
                bytes_total: Some(total_bytes),
                speed_mb_s: mb_s,
                eta_seconds: Some(eta),
                percent: Some(pct),
            });
            last_report = Instant::now();
        }
    }

    writer.flush().map_err(|e| format!("flush error: {}", e))?;
    let sha = hex::encode(hasher.finalize());
    on_log(format!("Backup complete. Raw SHA-256: {}", sha));
    Ok(sha)
}
