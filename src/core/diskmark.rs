use std::fs;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_IO_PENDING, GENERIC_READ, GENERIC_WRITE, HANDLE,
    INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FlushFileBuffers, GetDiskFreeSpaceExW, ReadFile, WriteFile, CREATE_ALWAYS,
    FILE_ATTRIBUTE_NORMAL, FILE_FLAG_NO_BUFFERING, FILE_FLAG_OVERLAPPED, FILE_FLAG_WRITE_THROUGH,
    FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::IO::{
    CancelIo, CreateIoCompletionPort, GetQueuedCompletionStatus, OVERLAPPED,
};

use super::disks::{enumerate_volumes, format_bytes, to_wide};
use super::etcher::FlashProgress;
use super::raw_io::{AlignedBuffer, ALIGN_BYTES};
use super::smart::query_disk_temperature_c;

#[derive(Debug, Clone)]
pub struct BenchVolume {
    pub letter: String,
    pub label: String,
    pub filesystem: String,
    pub free_bytes: u64,
    pub total_bytes: u64,
    pub disk_number: u32,
}

impl BenchVolume {
    pub fn display_line(&self) -> String {
        let lbl = if self.label.is_empty() {
            "—"
        } else {
            &self.label
        };
        format!(
            "{}  [{}]  {}  ({} / {} free)",
            self.letter,
            self.filesystem,
            lbl,
            format_bytes(self.free_bytes),
            format_bytes(self.total_bytes)
        )
    }
}

pub fn enumerate_benchmark_volumes() -> Vec<BenchVolume> {
    let mut out = Vec::new();
    for v in enumerate_volumes() {
        for letter in v.drive_letters {
            let root = format!(r"{}\", letter.trim_end_matches('\\'));
            let w = to_wide(&root);
            let mut free_avail = 0u64;
            let mut total = 0u64;
            let mut free_total = 0u64;
            let ok = unsafe {
                GetDiskFreeSpaceExW(w.as_ptr(), &mut free_avail, &mut total, &mut free_total)
            };
            if ok != 0 && total > 0 {
                out.push(BenchVolume {
                    letter: format!(r"{}\", letter.trim_end_matches('\\')),
                    label: v.label.clone(),
                    filesystem: v.filesystem.clone(),
                    free_bytes: free_avail,
                    total_bytes: total,
                    disk_number: v.disk_number,
                });
            }
        }
    }
    out.sort_by(|a, b| a.letter.cmp(&b.letter));
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BenchProfile {
    Default,
    Nvme,
    RealWorld,
    Custom {
        block_size: usize,
        queue_depth: usize,
        threads: usize,
    },
}

impl BenchProfile {
    pub fn rows(self) -> Vec<BenchRowSpec> {
        match self {
            BenchProfile::Default => vec![
                BenchRowSpec::seq("SEQ1M Q8T1", 1024 * 1024, 8, 1),
                BenchRowSpec::seq("SEQ1M Q1T1", 1024 * 1024, 1, 1),
                BenchRowSpec::rnd("RND4K Q32T16", 4096, 32, 16),
                BenchRowSpec::rnd("RND4K Q1T1", 4096, 1, 1),
            ],
            BenchProfile::Nvme => vec![
                BenchRowSpec::seq("SEQ1M Q8T1", 1024 * 1024, 8, 1),
                BenchRowSpec::seq("SEQ128K Q32T1", 128 * 1024, 32, 1),
                BenchRowSpec::rnd("RND4K Q32T16", 4096, 32, 16),
                BenchRowSpec::rnd("RND4K Q1T1", 4096, 1, 1),
            ],
            BenchProfile::RealWorld => vec![
                BenchRowSpec::seq("SEQ1M Q1T1", 1024 * 1024, 1, 1),
                BenchRowSpec::rnd("RND4K Q1T1", 4096, 1, 1),
            ],
            BenchProfile::Custom {
                block_size,
                queue_depth,
                threads,
            } => {
                let blk = (block_size.max(4096) / ALIGN_BYTES) * ALIGN_BYTES;
                let q = queue_depth.clamp(1, 256);
                let t = threads.clamp(1, 32);
                let b_lbl = if blk >= 1024 * 1024 {
                    format!("{}M", blk / (1024 * 1024))
                } else {
                    format!("{}K", blk / 1024)
                };
                vec![
                    BenchRowSpec::seq(format!("SEQ{} Q{}T{}", b_lbl, q, t), blk, q, t),
                    BenchRowSpec::rnd(format!("RND{} Q{}T{}", b_lbl, q, t), blk, q, t),
                ]
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct BenchRowSpec {
    pub label: String,
    pub sequential: bool,
    pub block_size: usize,
    pub queue_depth: usize,
    pub threads: usize,
}

impl BenchRowSpec {
    fn seq(label: impl Into<String>, block_size: usize, queue_depth: usize, threads: usize) -> Self {
        Self {
            label: label.into(),
            sequential: true,
            block_size,
            queue_depth,
            threads,
        }
    }
    fn rnd(label: impl Into<String>, block_size: usize, queue_depth: usize, threads: usize) -> Self {
        Self {
            label: label.into(),
            sequential: false,
            block_size,
            queue_depth,
            threads,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataFill {
    Random,
    ZeroFill,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BenchDirection {
    ReadWrite,
    ReadWriteMix,
    ReadOnly,
    WriteOnly,
}

#[derive(Debug, Clone)]
pub struct DiskMarkConfig {
    pub target_root: PathBuf,
    pub disk_number: Option<u32>,
    pub profile: BenchProfile,
    pub test_size_bytes: u64,
    pub passes: u32,
    pub measure_secs: u32,
    pub fill: DataFill,
    pub direction: BenchDirection,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct IoMetric {
    /// Decimal MB/s (1,000,000 B/s), matching CrystalDiskMark standard.
    pub mb_s: f64,
    /// Binary MiB/s (1,048,576 B/s).
    pub mib_s: f64,
    pub iops: f64,
    pub avg_latency_us: f64,
    pub p99_latency_us: f64,
}

#[derive(Debug, Clone)]
pub struct BenchRowResult {
    pub label: String,
    pub read: Option<IoMetric>,
    pub write: Option<IoMetric>,
    pub mix: Option<IoMetric>,
}

#[derive(Debug, Clone)]
pub struct DiskMarkReport {
    pub target_label: String,
    pub test_size_bytes: u64,
    pub passes: u32,
    pub measure_secs: u32,
    pub fill: DataFill,
    pub temp_before_c: Option<i32>,
    pub temp_peak_c: Option<i32>,
    pub rows: Vec<BenchRowResult>,
    /// Live measurement indicator: `(row_index, is_write, live_mb_s)`.
    pub active_step: Option<(usize, bool, f64)>,
}

impl DiskMarkReport {
    pub fn format_table_text(&self, is_pl: bool) -> String {
        let mut out = Vec::new();
        let fill_s = match self.fill {
            DataFill::Random => if is_pl { "Losowe" } else { "Random" },
            DataFill::ZeroFill => "Zero (0x00)",
        };
        let temp_s = match (self.temp_before_c, self.temp_peak_c) {
            (Some(b), Some(p)) => format!("{} °C → {} °C", b, p),
            (Some(b), None) => format!("{} °C", b),
            _ => "—".to_string(),
        };
        out.push(format!(
            "{}  |  {}  |  {}×{} s  |  {}  |  Temp: {}",
            self.target_label,
            format_bytes(self.test_size_bytes),
            self.passes,
            self.measure_secs,
            fill_s,
            temp_s
        ));
        out.push("─".repeat(92));
        out.push(format!(
            "{:<14} {:<6} {:>10} {:>10} {:>11} {:>9} {:>9}",
            if is_pl { "Test" } else { "Test" },
            if is_pl { "Kier." } else { "Dir" },
            "MB/s",
            "MiB/s",
            "IOPS",
            "Avg µs",
            "P99 µs"
        ));
        for row in &self.rows {
            let push_m = |out: &mut Vec<String>, dir: &str, m: Option<IoMetric>| {
                if let Some(m) = m {
                    out.push(format!(
                        "{:<14} {:<6} {:>10.2} {:>10.2} {:>11.0} {:>9.1} {:>9.1}",
                        row.label, dir, m.mb_s, m.mib_s, m.iops, m.avg_latency_us, m.p99_latency_us
                    ));
                }
            };
            push_m(&mut out, if is_pl { "READ" } else { "READ" }, row.read);
            push_m(&mut out, if is_pl { "WRITE" } else { "WRITE" }, row.write);
            push_m(&mut out, "MIX70", row.mix);
        }
        out.join("\r\n")
    }
}

struct TempFileGuard {
    path: PathBuf,
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[derive(Clone, Copy)]
enum PhaseOp {
    Read,
    Write,
    Mix70Read,
}

#[inline]
fn xorshift64(state: &mut u64) -> u64 {
    let mut x = *state;
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    *state = x;
    x.wrapping_mul(0x2545_F491_4F6C_DD1D)
}

fn fill_buffer(buf: &mut [u8], fill: DataFill, seed: u64) {
    match fill {
        DataFill::ZeroFill => buf.fill(0),
        DataFill::Random => {
            let mut s = if seed == 0 { 0x9E37_79B9_7F4A_7C15 } else { seed };
            for chunk in buf.chunks_exact_mut(8) {
                chunk.copy_from_slice(&xorshift64(&mut s).to_le_bytes());
            }
        }
    }
}

fn choose_writable_dir(target_root: &Path) -> Result<(PathBuf, bool), String> {
    let pid = std::process::id();
    let candidate = target_root.join(format!("OmniFlash_DiskMark_{}.tmp", pid));
    if let Ok(f) = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&candidate)
    {
        drop(f);
        let _ = fs::remove_file(&candidate);
        return Ok((candidate, false));
    }

    // Fallback when benchmarking C:\ without admin rights: use user %TEMP% on same volume
    let tmp = std::env::temp_dir();
    let same_drive = target_root
        .to_string_lossy()
        .chars()
        .next()
        .map(|c| c.to_ascii_lowercase())
        == tmp
            .to_string_lossy()
            .chars()
            .next()
            .map(|c| c.to_ascii_lowercase());
    if same_drive {
        let fb = tmp.join(format!("OmniFlash_DiskMark_{}.tmp", pid));
        if let Ok(f) = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&fb)
        {
            drop(f);
            let _ = fs::remove_file(&fb);
            return Ok((fb, true));
        }
    }
    Err(format!(
        "Brak uprawnień zapisu na {} (wybierz inny wolumin lub uruchom jako Administrator).",
        target_root.display()
    ))
}

fn check_free_space(path: &Path, needed: u64) -> Result<(), String> {
    let parent = path.parent().unwrap_or(path);
    let w = to_wide(&parent.to_string_lossy());
    let mut free_avail = 0u64;
    let mut total = 0u64;
    let mut free_tot = 0u64;
    let ok = unsafe { GetDiskFreeSpaceExW(w.as_ptr(), &mut free_avail, &mut total, &mut free_tot) };
    if ok != 0 {
        let margin = 64 * 1024 * 1024u64;
        if free_avail < needed.saturating_add(margin) {
            return Err(format!(
                "Za mało wolnego miejsca: dostępne {}, wymagane {} (+64 MiB marginesu).",
                format_bytes(free_avail),
                format_bytes(needed)
            ));
        }
    }
    Ok(())
}

fn prepare_test_file<P, L>(
    path: &Path,
    size_bytes: u64,
    fill: DataFill,
    cancel: &Arc<AtomicBool>,
    on_progress: &mut P,
    mut on_log: L,
) -> Result<(), String>
where
    P: FnMut(FlashProgress),
    L: FnMut(String),
{
    let w = to_wide(&path.to_string_lossy());
    let h = unsafe {
        CreateFileW(
            w.as_ptr(),
            GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            null(),
            CREATE_ALWAYS,
            FILE_ATTRIBUTE_NORMAL | FILE_FLAG_NO_BUFFERING | FILE_FLAG_WRITE_THROUGH,
            null_mut(),
        )
    };
    if h == INVALID_HANDLE_VALUE {
        return Err(format!(
            "CreateFileW({}) nie powiodło się (Win32 {})",
            path.display(),
            unsafe { GetLastError() }
        ));
    }
    let chunk = 4 * 1024 * 1024usize;
    let mut buf = match AlignedBuffer::new(chunk) {
        Ok(b) => b,
        Err(e) => {
            unsafe { CloseHandle(h) };
            return Err(e);
        }
    };
    fill_buffer(buf.as_mut_slice(), fill, 0xCAFE_BABE_DEAD_BEEF);

    let mut written_total = 0u64;
    let start = Instant::now();
    let mut last_emit = Instant::now();
    let mut res = Ok(());
    while written_total < size_bytes {
        if cancel.load(Ordering::Relaxed) {
            res = Err("Anulowano podczas przygotowywania pliku testowego.".to_string());
            break;
        }
        let to_write = ((size_bytes - written_total) as usize).min(chunk);
        let mut wr = 0u32;
        let ok = unsafe { WriteFile(h, buf.as_slice().as_ptr(), to_write as u32, &mut wr, null_mut()) };
        if ok == 0 || wr as usize != to_write {
            res = Err(format!("Błąd zapisu pliku testowego: Win32 {}", unsafe { GetLastError() }));
            break;
        }
        written_total += to_write as u64;
        if last_emit.elapsed().as_millis() >= 120 {
            let secs = start.elapsed().as_secs_f64().max(0.001);
            let mb_s = (written_total as f64 / 1_000_000.0) / secs;
            let frac = (written_total as f64 / size_bytes.max(1) as f64).clamp(0.0, 1.0);
            let eta = if mb_s > 0.1 {
                Some((((size_bytes.saturating_sub(written_total)) as f64) / (mb_s * 1_000_000.0)) as u64)
            } else {
                None
            };
            on_progress(FlashProgress {
                phase: format!(
                    "DiskMark: przygotowanie pliku ({}/{})",
                    format_bytes(written_total),
                    format_bytes(size_bytes)
                ),
                bytes_done: written_total,
                bytes_total: Some(size_bytes),
                speed_mb_s: mb_s,
                eta_seconds: eta,
                percent: Some(1 + (frac * 9.0) as u32),
            });
            last_emit = Instant::now();
        }
    }
    if res.is_ok() {
        unsafe { FlushFileBuffers(h) };
        on_log(format!(
            "Przygotowano plik testowy {} ({})",
            path.display(),
            format_bytes(size_bytes)
        ));
    }
    unsafe { CloseHandle(h) };
    res
}

const HIST_BINS: usize = 50_000; // 0..50,000 us (1 us per bin, overflow into last bin)

struct WorkerStats {
    bytes: u64,
    ops: u64,
    lat_sum_us: u64,
    hist: Vec<u32>,
}

fn run_iocp_thread(
    path: PathBuf,
    file_size: u64,
    block_size: usize,
    q_thread: usize,
    sequential: bool,
    op: PhaseOp,
    fill: DataFill,
    measure_secs: u32,
    thread_idx: usize,
    num_threads: usize,
    cancel: Arc<AtomicBool>,
    live_bytes: Arc<AtomicU64>,
) -> Result<WorkerStats, String> {
    let access = match op {
        PhaseOp::Read => GENERIC_READ,
        PhaseOp::Write => GENERIC_WRITE,
        PhaseOp::Mix70Read => GENERIC_READ | GENERIC_WRITE,
    };
    let flags = match op {
        PhaseOp::Read => FILE_FLAG_NO_BUFFERING | FILE_FLAG_OVERLAPPED,
        PhaseOp::Write | PhaseOp::Mix70Read => {
            FILE_FLAG_NO_BUFFERING | FILE_FLAG_WRITE_THROUGH | FILE_FLAG_OVERLAPPED
        }
    };
    let w = to_wide(&path.to_string_lossy());
    let h = unsafe {
        CreateFileW(
            w.as_ptr(),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            null(),
            OPEN_EXISTING,
            flags,
            null_mut(),
        )
    };
    if h == INVALID_HANDLE_VALUE {
        return Err(format!("IOCP CreateFileW error {}", unsafe { GetLastError() }));
    }

    let iocp: HANDLE = unsafe { CreateIoCompletionPort(h, null_mut(), 0, 1) };
    if iocp.is_null() {
        let e = unsafe { GetLastError() };
        unsafe { CloseHandle(h) };
        return Err(format!("CreateIoCompletionPort error {}", e));
    }

    let mut aligned = match AlignedBuffer::new(q_thread * block_size) {
        Ok(b) => b,
        Err(e) => {
            unsafe {
                CloseHandle(iocp);
                CloseHandle(h);
            }
            return Err(e);
        }
    };
    fill_buffer(
        aligned.as_mut_slice(),
        fill,
        0x1234_5678_9ABC_DEF0u64 ^ (thread_idx as u64 + 1),
    );

    let total_blocks = (file_size / block_size as u64).max(1);
    let region_blocks = (total_blocks / num_threads as u64).max(1);
    let region_start = (thread_idx as u64) * region_blocks;
    let mut seq_cursor = 0u64;
    let mut rng = 0xA5A5_5A5A_1111_2222u64 ^ ((thread_idx as u64 + 1) * 0x9E37_79B9);
    let mut mix_counter = 0u64;

    let mut ovs: Vec<OVERLAPPED> = (0..q_thread).map(|_| unsafe { std::mem::zeroed() }).collect();
    let mut slot_start: Vec<Instant> = vec![Instant::now(); q_thread];
    let mut in_flight = 0usize;

    let base_ptr = aligned.as_mut_slice().as_mut_ptr();
    let ov_base = ovs.as_ptr() as usize;

    let issue_slot = |slot: usize,
                      ovs: &mut [OVERLAPPED],
                      slot_start: &mut [Instant],
                      seq_cursor: &mut u64,
                      rng: &mut u64,
                      mix_counter: &mut u64|
     -> Result<bool, u32> {
        let blk_idx = if sequential {
            let b = region_start + (*seq_cursor % region_blocks);
            *seq_cursor = seq_cursor.wrapping_add(1);
            b % total_blocks
        } else {
            xorshift64(rng) % total_blocks
        };
        let off = blk_idx * block_size as u64;
        unsafe {
            ovs[slot] = std::mem::zeroed();
            ovs[slot].Anonymous.Anonymous.Offset = (off & 0xFFFF_FFFF) as u32;
            ovs[slot].Anonymous.Anonymous.OffsetHigh = (off >> 32) as u32;
        }
        let is_write = match op {
            PhaseOp::Read => false,
            PhaseOp::Write => true,
            PhaseOp::Mix70Read => {
                let c = *mix_counter;
                *mix_counter = c + 1;
                (c % 10) >= 7
            }
        };
        slot_start[slot] = Instant::now();
        let slot_buf = unsafe { base_ptr.add(slot * block_size) };
        let mut xfer = 0u32;
        let ok = unsafe {
            if is_write {
                WriteFile(h, slot_buf, block_size as u32, &mut xfer, &mut ovs[slot])
            } else {
                ReadFile(h, slot_buf, block_size as u32, &mut xfer, &mut ovs[slot])
            }
        };
        if ok != 0 {
            // Immediate completion still posts a packet to IOCP!
            Ok(true)
        } else {
            let err = unsafe { GetLastError() };
            if err == ERROR_IO_PENDING {
                Ok(true)
            } else {
                Err(err)
            }
        }
    };

    let warmup_end = Instant::now() + Duration::from_millis(250);
    let measure_end = warmup_end + Duration::from_secs(measure_secs.max(1) as u64);

    let mut stats = WorkerStats {
        bytes: 0,
        ops: 0,
        lat_sum_us: 0,
        hist: vec![0u32; HIST_BINS],
    };
    let mut first_err: Option<String> = None;

    for slot in 0..q_thread {
        match issue_slot(
            slot,
            &mut ovs,
            &mut slot_start,
            &mut seq_cursor,
            &mut rng,
            &mut mix_counter,
        ) {
            Ok(true) => in_flight += 1,
            Ok(false) => {}
            Err(e) => {
                first_err = Some(format!("I/O error {}", e));
                break;
            }
        }
    }

    let mut stop_issuing = first_err.is_some();
    let mut pending_live_bytes = 0u64;
    let mut pending_live_ops = 0u32;
    while in_flight > 0 {
        let mut bytes_tx = 0u32;
        let mut key = 0usize;
        let mut ov_ptr: *mut OVERLAPPED = null_mut();
        let ok = unsafe {
            GetQueuedCompletionStatus(iocp, &mut bytes_tx, &mut key, &mut ov_ptr, 500)
        };
        if ov_ptr.is_null() {
            if cancel.load(Ordering::Relaxed) && !stop_issuing {
                stop_issuing = true;
                unsafe { CancelIo(h) };
            }
            continue;
        }
        in_flight -= 1;
        let slot = ((ov_ptr as usize).saturating_sub(ov_base)) / std::mem::size_of::<OVERLAPPED>();
        let now = Instant::now();
        if ok != 0 && now >= warmup_end && slot < q_thread {
            let lat_us = now.duration_since(slot_start[slot]).as_micros() as u64;
            stats.bytes += bytes_tx as u64;
            stats.ops += 1;
            stats.lat_sum_us += lat_us;
            let bin = (lat_us as usize).min(HIST_BINS - 1);
            stats.hist[bin] = stats.hist[bin].saturating_add(1);
            pending_live_bytes += bytes_tx as u64;
            pending_live_ops += 1;
            if pending_live_bytes >= 262_144 || pending_live_ops >= 16 {
                live_bytes.fetch_add(pending_live_bytes, Ordering::Relaxed);
                pending_live_bytes = 0;
                pending_live_ops = 0;
            }
        }

        if !stop_issuing {
            if cancel.load(Ordering::Relaxed) || now >= measure_end {
                stop_issuing = true;
                // Drain remaining in-flight packets naturally (or fast-cancel if user cancelled)
                if cancel.load(Ordering::Relaxed) {
                    unsafe { CancelIo(h) };
                }
            } else if slot < q_thread {
                match issue_slot(
                    slot,
                    &mut ovs,
                    &mut slot_start,
                    &mut seq_cursor,
                    &mut rng,
                    &mut mix_counter,
                ) {
                    Ok(true) => in_flight += 1,
                    Ok(false) => {}
                    Err(e) => {
                        first_err = Some(format!("I/O error {}", e));
                        stop_issuing = true;
                        unsafe { CancelIo(h) };
                    }
                }
            }
        }
    }

    // All in-flight OVERLAPPED packets have been drained; safe to close & drop buffers.
    if pending_live_bytes > 0 {
        live_bytes.fetch_add(pending_live_bytes, Ordering::Relaxed);
    }
    unsafe {
        CloseHandle(iocp);
        CloseHandle(h);
    }

    if let Some(e) = first_err {
        return Err(e);
    }
    Ok(stats)
}

fn measure_phase<T>(
    path: &Path,
    file_size: u64,
    row: &BenchRowSpec,
    op: PhaseOp,
    fill: DataFill,
    measure_secs: u32,
    cancel: &Arc<AtomicBool>,
    mut on_tick: T,
) -> Result<IoMetric, String>
where
    T: FnMut(f64, f64),
{
    let t_count = row.threads.max(1);
    let q_total = row.queue_depth.max(t_count);
    let base_q = q_total / t_count;
    let rem_q = q_total % t_count;
    let live_bytes = Arc::new(AtomicU64::new(0));
    let phase_start = Instant::now();
    let total_dur = 0.25f64 + measure_secs.max(1) as f64;

    let mut handles = Vec::with_capacity(t_count);
    for ti in 0..t_count {
        let q_ti = base_q + if ti < rem_q { 1 } else { 0 };
        let p = path.to_path_buf();
        let c = Arc::clone(cancel);
        let lb = Arc::clone(&live_bytes);
        let blk = row.block_size;
        let seq = row.sequential;
        handles.push(thread::spawn(move || {
            run_iocp_thread(p, file_size, blk, q_ti, seq, op, fill, measure_secs, ti, t_count, c, lb)
        }));
    }

    while !handles.iter().all(|h| h.is_finished()) {
        thread::sleep(Duration::from_millis(120));
        let el = phase_start.elapsed().as_secs_f64();
        let frac = (el / total_dur).clamp(0.0, 0.99);
        let mb_s = if el > 0.30 {
            let meas_el = (el - 0.25).max(0.05);
            (live_bytes.load(Ordering::Relaxed) as f64 / 1_000_000.0) / meas_el
        } else {
            0.0
        };
        on_tick(frac, mb_s);
    }

    let mut total_bytes = 0u64;
    let mut total_ops = 0u64;
    let mut total_lat_us = 0u64;
    let mut merged_hist = vec![0u64; HIST_BINS];
    for h in handles {
        let st = h
            .join()
            .map_err(|_| "IOCP worker thread panicked".to_string())??;
        total_bytes += st.bytes;
        total_ops += st.ops;
        total_lat_us += st.lat_sum_us;
        for (i, &c) in st.hist.iter().enumerate() {
            merged_hist[i] += c as u64;
        }
    }

    if cancel.load(Ordering::Relaxed) {
        return Err("Benchmark anulowany.".to_string());
    }

    let secs = measure_secs.max(1) as f64;
    let mb_s = (total_bytes as f64 / 1_000_000.0) / secs;
    let mib_s = (total_bytes as f64 / 1_048_576.0) / secs;
    let iops = total_ops as f64 / secs;
    let avg_latency_us = if total_ops > 0 {
        total_lat_us as f64 / total_ops as f64
    } else {
        0.0
    };
    let p99_target = ((total_ops as f64) * 0.99).ceil() as u64;
    let mut acc = 0u64;
    let mut p99_us = 0u64;
    for (bin, &cnt) in merged_hist.iter().enumerate() {
        acc += cnt;
        if acc >= p99_target && total_ops > 0 {
            p99_us = bin as u64;
            break;
        }
    }

    Ok(IoMetric {
        mb_s,
        mib_s,
        iops,
        avg_latency_us,
        p99_latency_us: p99_us as f64,
    })
}

pub fn run_diskmark<P, F, L>(
    cfg: &DiskMarkConfig,
    cancel: &Arc<AtomicBool>,
    mut on_progress: P,
    mut on_partial: F,
    mut on_log: L,
) -> Result<DiskMarkReport, String>
where
    P: FnMut(FlashProgress),
    F: FnMut(DiskMarkReport),
    L: FnMut(String),
{
    let aligned_size = (cfg.test_size_bytes.max(64 * 1024 * 1024) / (4 * 1024 * 1024))
        * (4 * 1024 * 1024);
    let passes = cfg.passes.clamp(1, 9);
    let measure_secs = cfg.measure_secs.clamp(1, 10);

    let (tmp_path, used_fallback) = choose_writable_dir(&cfg.target_root)?;
    check_free_space(&tmp_path, aligned_size)?;
    let _guard = TempFileGuard {
        path: tmp_path.clone(),
    };

    if used_fallback {
        on_log(format!(
            "Brak uprawnień zapisu w katalogu głównym — użyto %TEMP%: {}",
            tmp_path.display()
        ));
    }

    let temp_before = cfg.disk_number.and_then(query_disk_temperature_c);
    let mut temp_peak = temp_before;

    let rows_spec = cfg.profile.rows();
    let ops: Vec<PhaseOp> = match cfg.direction {
        BenchDirection::ReadWrite => vec![PhaseOp::Read, PhaseOp::Write],
        BenchDirection::ReadWriteMix => vec![PhaseOp::Read, PhaseOp::Write, PhaseOp::Mix70Read],
        BenchDirection::ReadOnly => vec![PhaseOp::Read],
        BenchDirection::WriteOnly => vec![PhaseOp::Write],
    };

    let mut report = DiskMarkReport {
        target_label: cfg.target_root.to_string_lossy().to_string(),
        test_size_bytes: aligned_size,
        passes,
        measure_secs,
        fill: cfg.fill,
        temp_before_c: temp_before,
        temp_peak_c: temp_peak,
        rows: rows_spec
            .iter()
            .map(|r| BenchRowResult {
                label: r.label.clone(),
                read: None,
                write: None,
                mix: None,
            })
            .collect(),
        active_step: None,
    };

    on_progress(FlashProgress {
        phase: format!("DiskMark: przygotowanie pliku {}", format_bytes(aligned_size)),
        bytes_done: 0,
        bytes_total: Some(aligned_size),
        speed_mb_s: 0.0,
        eta_seconds: None,
        percent: Some(1),
    });
    on_partial(report.clone());
    prepare_test_file(&tmp_path, aligned_size, cfg.fill, cancel, &mut on_progress, &mut on_log)?;
    on_partial(report.clone());

    let total_steps = (rows_spec.len() * ops.len() * passes as usize).max(1);
    let mut done_steps = 0usize;

    for (ri, spec) in rows_spec.iter().enumerate() {
        for &op in &ops {
            let op_name = match op {
                PhaseOp::Read => "READ",
                PhaseOp::Write => "WRITE",
                PhaseOp::Mix70Read => "MIX70",
            };
            let is_write = matches!(op, PhaseOp::Write);
            let mut best: Option<IoMetric> = None;
            for pass in 1..=passes {
                if cancel.load(Ordering::Relaxed) {
                    return Err("Benchmark anulowany.".to_string());
                }
                let step_label = format!(
                    "DiskMark {} {} (przebieg {}/{})",
                    spec.label, op_name, pass, passes
                );
                let pct = 10 + ((done_steps as f64 / total_steps as f64) * 89.0) as u32;
                on_progress(FlashProgress {
                    phase: step_label.clone(),
                    bytes_done: done_steps as u64,
                    bytes_total: Some(total_steps as u64),
                    speed_mb_s: best.map(|b| b.mb_s).unwrap_or(0.0),
                    eta_seconds: Some(((total_steps - done_steps) as u64) * measure_secs as u64),
                    percent: Some(pct.min(99)),
                });

                let m = measure_phase(
                    &tmp_path,
                    aligned_size,
                    spec,
                    op,
                    cfg.fill,
                    measure_secs,
                    cancel,
                    |frac, live_mb_s| {
                        let smooth_steps = (done_steps as f64) + frac;
                        let smooth_pct = 10 + ((smooth_steps / total_steps as f64) * 89.0) as u32;
                        let rem_secs = (((total_steps as f64 - smooth_steps).max(0.0)) * (measure_secs as f64 + 0.25)) as u64;
                        on_progress(FlashProgress {
                            phase: step_label.clone(),
                            bytes_done: done_steps as u64,
                            bytes_total: Some(total_steps as u64),
                            speed_mb_s: if live_mb_s > 0.05 { live_mb_s } else { best.map(|b| b.mb_s).unwrap_or(0.0) },
                            eta_seconds: Some(rem_secs),
                            percent: Some(smooth_pct.min(99)),
                        });
                        if live_mb_s > 0.05 {
                            report.active_step = Some((ri, is_write, live_mb_s));
                            on_partial(report.clone());
                        }
                    },
                )?;
                if best.map(|b| m.mb_s > b.mb_s).unwrap_or(true) {
                    best = Some(m);
                }
                done_steps += 1;

                match op {
                    PhaseOp::Read => report.rows[ri].read = best,
                    PhaseOp::Write => report.rows[ri].write = best,
                    PhaseOp::Mix70Read => report.rows[ri].mix = best,
                }
                report.active_step = None;
                if let Some(dn) = cfg.disk_number {
                    if let Some(t) = query_disk_temperature_c(dn) {
                        temp_peak = Some(temp_peak.map(|p| p.max(t)).unwrap_or(t));
                        report.temp_peak_c = temp_peak;
                    }
                }
                on_partial(report.clone());
            }
            if let Some(b) = best {
                on_log(format!(
                    "{:<13} {:<5} -> {:>8.2} MB/s | {:>8.0} IOPS | avg {:>6.1} µs | p99 {:>6.1} µs",
                    spec.label, op_name, b.mb_s, b.iops, b.avg_latency_us, b.p99_latency_us
                ));
            }
        }
    }

    report.active_step = None;
    on_partial(report.clone());

    on_progress(FlashProgress {
        phase: "DiskMark zakończony".to_string(),
        bytes_done: total_steps as u64,
        bytes_total: Some(total_steps as u64),
        speed_mb_s: report
            .rows
            .first()
            .and_then(|r| r.read)
            .map(|m| m.mb_s)
            .unwrap_or(0.0),
        eta_seconds: Some(0),
        percent: Some(100),
    });

    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iocp_benchmark_measures_and_cleans_temp_file() {
        let dir = std::env::temp_dir().join("omniflash_mark_unit_test");
        let _ = fs::create_dir_all(&dir);
        let cfg = DiskMarkConfig {
            target_root: dir.clone(),
            disk_number: None,
            profile: BenchProfile::RealWorld,
            test_size_bytes: 64 * 1024 * 1024,
            passes: 1,
            measure_secs: 1,
            fill: DataFill::Random,
            direction: BenchDirection::ReadWrite,
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let rep = run_diskmark(&cfg, &cancel, |_| {}, |_| {}, |_| {}).expect("diskmark ok");
        assert_eq!(rep.rows.len(), 2);
        for row in &rep.rows {
            let r = row.read.expect("read metric present");
            let w = row.write.expect("write metric present");
            assert!(r.mb_s > 0.0 && r.iops > 0.0, "invalid read metric {:?}", r);
            assert!(w.mb_s > 0.0 && w.iops > 0.0, "invalid write metric {:?}", w);
        }
        let expected_tmp = dir.join(format!("OmniFlash_DiskMark_{}.tmp", std::process::id()));
        assert!(!expected_tmp.exists(), "temp file must be deleted by RAII guard");
        let _ = fs::remove_dir_all(&dir);
    }
}
