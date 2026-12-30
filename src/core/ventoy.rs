use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use super::disks::{ensure_safe_target_disk, to_wide};
use super::etcher::FlashProgress;
use super::ext_format::create_persistence_dat_file;
use crate::payloads::{ensure_ventoy_dir, extract_zip_to, ventoy_override_dir, ventoy_version};

use windows_sys::Win32::Storage::FileSystem::SetVolumeLabelW;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VentoyAction {
    Install,
    Update,
    NonDestructiveInstall,
}

#[derive(Debug, Clone)]
pub struct VentoyOptions {
    pub disk_number: u32,
    pub action: VentoyAction,
    pub use_gpt: bool,
    pub secure_boot: bool,
    pub fs: String, // "exFAT", "NTFS", "FAT32", "UDF"
    pub reserve_mb: u64,
    pub custom_label: String,
    pub no_usb_check: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VentoyIsoEntry {
    pub rel_path: String,
    pub full_path: PathBuf,
    pub size_bytes: u64,
    pub ext: String,
}

#[derive(Debug, Clone, Default)]
pub struct VentoyJsonConfig {
    pub win11_bypass_check: bool,
    pub win11_bypass_nro: bool,
    pub linux_remount: bool,
    pub filter_dot_underscore: bool,
    pub default_menu_mode: i64, // 0 = List, 1 = Tree
    pub auto_install: Vec<(String, String)>, // (iso_path, xml_path)
    pub persistence: Vec<(String, Vec<String>)>, // (iso_path, [dat_paths])
    pub menu_alias: Vec<(String, String)>, // (iso_path, alias)
}

#[derive(Debug, Clone)]
pub struct VentoyUpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
    pub download_url: Option<String>,
    pub expected_sha256: Option<String>,
}

/// Run official embedded/updated `Ventoy2Disk.exe VTOYCLI` and wait for completion.
pub fn run_ventoy2disk<F, L>(
    opts: &VentoyOptions,
    cancel: &Arc<AtomicBool>,
    mut on_progress: F,
    mut on_log: L,
) -> Result<String, String>
where
    F: FnMut(FlashProgress),
    L: FnMut(String),
{
    ensure_safe_target_disk(opts.disk_number)?;
    let vdir = ensure_ventoy_dir()?;
    let exe = vdir.join("Ventoy2Disk.exe");
    if !exe.is_file() {
        return Err(format!("Ventoy2Disk.exe missing at {}", exe.display()));
    }

    let mut args = vec!["VTOYCLI".to_string()];
    match opts.action {
        VentoyAction::Install => args.push("/I".to_string()),
        VentoyAction::Update => args.push("/U".to_string()),
        VentoyAction::NonDestructiveInstall => {
            args.push("/I".to_string());
            args.push("/NonDest".to_string());
        }
    }
    args.push(format!("/PhyDrive:{}", opts.disk_number));
    if opts.use_gpt {
        args.push("/GPT".to_string());
    }
    if !opts.secure_boot {
        args.push("/NOSB".to_string());
    }
    if opts.action != VentoyAction::Update {
        if !opts.fs.trim().is_empty() {
            args.push(format!("/FS:{}", opts.fs.trim()));
        }
        if opts.reserve_mb > 0 {
            args.push(format!("/R:{}", opts.reserve_mb));
        }
    }
    if opts.no_usb_check {
        args.push("/NOUSBCheck".to_string());
    }

    // Remove stale cli_done.txt / cli_percent.txt
    let done_file = vdir.join("cli_done.txt");
    let pct_file = vdir.join("cli_percent.txt");
    let log_file = vdir.join("log.txt");
    let _ = fs::remove_file(&done_file);
    let _ = fs::remove_file(&pct_file);

    on_log(format!(
        "Launching Ventoy2Disk {} {}",
        ventoy_version(),
        args.join(" ")
    ));

    let mut child = Command::new(&exe)
        .current_dir(&vdir)
        .args(&args)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("Failed launching Ventoy2Disk.exe: {}", e))?;

    let start = Instant::now();
    loop {
        if let Ok(p_str) = fs::read_to_string(&pct_file) {
            if let Ok(p) = p_str.trim().parse::<u32>() {
                on_progress(FlashProgress {
                    phase: format!("Ventoy2Disk ({})", p),
                    bytes_done: p as u64,
                    bytes_total: Some(100),
                    speed_mb_s: 0.0,
                    eta_seconds: None,
                    percent: Some(p.min(100)),
                });
            }
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                let done_code = fs::read_to_string(&done_file)
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                if status.success() && (done_code.is_empty() || done_code == "0") {
                    break;
                }
                let tail = read_log_tail(&log_file, 15);
                return Err(format!(
                    "Ventoy2Disk failed (exit={:?}, cli_done={}).\n{}",
                    status.code(),
                    done_code,
                    tail
                ));
            }
            Ok(None) => {
                if cancel.load(Ordering::Relaxed) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("Ventoy2Disk cancelled by user.".to_string());
                }
                if start.elapsed() > Duration::from_secs(600) {
                    let _ = child.kill();
                    return Err("Ventoy2Disk timed out after 10 minutes.".to_string());
                }
                thread::sleep(Duration::from_millis(250));
            }
            Err(e) => return Err(format!("wait error: {}", e)),
        }
    }

    on_progress(FlashProgress {
        phase: "Ventoy finished".to_string(),
        bytes_done: 100,
        bytes_total: Some(100),
        speed_mb_s: 0.0,
        eta_seconds: Some(0),
        percent: Some(100),
    });

    // Optionally apply custom volume label to the main Ventoy partition
    let lbl = opts.custom_label.trim();
    if !lbl.is_empty() && opts.action != VentoyAction::Update {
        thread::sleep(Duration::from_millis(800));
        if let Some(letter) = super::raw_io::wait_for_partition_letter(opts.disk_number, 1024 * 1024, 6000) {
            let root = format!(r"{}\", letter.trim_end_matches('\\'));
            let w_root = to_wide(&root);
            let w_lbl = to_wide(lbl);
            unsafe {
                if SetVolumeLabelW(w_root.as_ptr(), w_lbl.as_ptr()) != 0 {
                    on_log(format!("Set volume label on {} -> '{}'", root, lbl));
                }
            }
        }
    }

    let msg = format!(
        "Ventoy {} {:?} succeeded on PhysicalDrive{} in {:.1}s",
        ventoy_version(),
        opts.action,
        opts.disk_number,
        start.elapsed().as_secs_f64()
    );
    on_log(msg.clone());
    Ok(msg)
}

fn read_log_tail(path: &Path, max_lines: usize) -> String {
    let Ok(text) = fs::read_to_string(path) else {
        return String::new();
    };
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.len().saturating_sub(max_lines);
    lines[start..].join("\n")
}

pub fn launch_ventoy_plugson(drive_letter: Option<&str>) -> Result<(), String> {
    let vdir = ensure_ventoy_dir()?;
    let exe = vdir.join("VentoyPlugson.exe");
    if !exe.is_file() {
        return Err("VentoyPlugson.exe not found in runtime bundle.".to_string());
    }
    let mut cmd = Command::new(&exe);
    cmd.current_dir(&vdir);
    if let Some(dl) = drive_letter {
        let trimmed = dl.trim().trim_end_matches('\\');
        if !trimmed.is_empty() {
            cmd.arg(trimmed);
        }
    }
    cmd.spawn()
        .map_err(|e| format!("Failed launching VentoyPlugson.exe: {}", e))?;
    Ok(())
}

pub fn launch_ventoy_vlnk() -> Result<(), String> {
    let vdir = ensure_ventoy_dir()?;
    let exe = vdir.join("VentoyVlnk.exe");
    if !exe.is_file() {
        return Err("VentoyVlnk.exe not found in runtime bundle.".to_string());
    }
    Command::new(&exe)
        .current_dir(&vdir)
        .spawn()
        .map_err(|e| format!("Failed launching VentoyVlnk.exe: {}", e))?;
    Ok(())
}

pub fn list_ventoy_images(drive_root: &str) -> Vec<VentoyIsoEntry> {
    let mut out = Vec::new();
    let root = PathBuf::from(format!(r"{}\", drive_root.trim_end_matches('\\')));
    if !root.is_dir() {
        return out;
    }
    walk_images(&root, &root, 0, &mut out);
    out.sort_by(|a, b| a.rel_path.to_lowercase().cmp(&b.rel_path.to_lowercase()));
    out
}

fn walk_images(base: &Path, dir: &Path, depth: usize, out: &mut Vec<VentoyIsoEntry>) {
    if depth > 4 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name.eq_ignore_ascii_case("System Volume Information") {
            continue;
        }
        if path.is_dir() {
            walk_images(base, &path, depth + 1, out);
        } else if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            let lower = ext.to_ascii_lowercase();
            if matches!(lower.as_str(), "iso" | "wim" | "img" | "vhd" | "vhdx" | "efi" | "dat") {
                let rel = path
                    .strip_prefix(base)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                let size_bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
                out.push(VentoyIsoEntry {
                    rel_path: format!("/{}", rel),
                    full_path: path,
                    size_bytes,
                    ext: lower,
                });
            }
        }
    }
}

/// Copy an ISO/IMG/WIM file onto a Ventoy partition with live progress and optional SHA-256 verification.
pub fn copy_iso_to_ventoy<F, L>(
    src_path: &Path,
    drive_root: &str,
    subdir: &str,
    verify: bool,
    cancel: &Arc<AtomicBool>,
    mut on_progress: F,
    mut on_log: L,
) -> Result<String, String>
where
    F: FnMut(FlashProgress),
    L: FnMut(String),
{
    let fname = src_path
        .file_name()
        .ok_or_else(|| "Invalid source filename".to_string())?;
    let mut dst_dir = PathBuf::from(format!(r"{}\", drive_root.trim_end_matches('\\')));
    let sub_clean = subdir.trim().trim_matches('/').trim_matches('\\');
    if !sub_clean.is_empty() {
        dst_dir.push(sub_clean);
    }
    fs::create_dir_all(&dst_dir).map_err(|e| format!("mkdir {}: {}", dst_dir.display(), e))?;
    let dst_path = dst_dir.join(fname);

    let total = fs::metadata(src_path)
        .map_err(|e| format!("stat {}: {}", src_path.display(), e))?
        .len();
    on_log(format!(
        "Copying {} ({} B) -> {}",
        src_path.display(),
        total,
        dst_path.display()
    ));

    let mut src = File::open(src_path).map_err(|e| format!("open src: {}", e))?;
    let mut dst = File::create(&dst_path).map_err(|e| format!("create dst: {}", e))?;
    let mut buf = vec![0u8; 4 * 1024 * 1024];
    let mut hasher = Sha256::new();
    let mut done = 0u64;
    let start = Instant::now();
    let mut last = Instant::now();

    loop {
        if cancel.load(Ordering::Relaxed) {
            drop(dst);
            let _ = fs::remove_file(&dst_path);
            return Err("Copy cancelled by user.".to_string());
        }
        let n = src.read(&mut buf).map_err(|e| format!("read src: {}", e))?;
        if n == 0 {
            break;
        }
        if verify {
            hasher.update(&buf[..n]);
        }
        dst.write_all(&buf[..n])
            .map_err(|e| format!("write dst: {}", e))?;
        done += n as u64;
        if last.elapsed().as_millis() >= 150 {
            let secs = start.elapsed().as_secs_f64().max(0.001);
            let mb_s = (done as f64 / (1024.0 * 1024.0)) / secs;
            let pct = if total > 0 {
                ((done as f64 / total as f64) * 100.0).min(100.0) as u32
            } else {
                0
            };
            let eta = if mb_s > 0.01 {
                Some(((total.saturating_sub(done)) as f64 / (mb_s * 1024.0 * 1024.0)) as u64)
            } else {
                None
            };
            on_progress(FlashProgress {
                phase: "Copying ISO to Ventoy".to_string(),
                bytes_done: done,
                bytes_total: Some(total),
                speed_mb_s: mb_s,
                eta_seconds: eta,
                percent: Some(pct),
            });
            last = Instant::now();
        }
    }
    dst.sync_all().map_err(|e| format!("sync dst: {}", e))?;

    if verify {
        let expected = hex::encode(hasher.finalize());
        on_log(format!("Verifying copied file SHA-256 ({})...", &expected[..16]));
        let mut rd = File::open(&dst_path).map_err(|e| format!("reopen dst: {}", e))?;
        let mut vh = Sha256::new();
        let mut vdone = 0u64;
        let vstart = Instant::now();
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err("Verify cancelled".to_string());
            }
            let n = rd.read(&mut buf).map_err(|e| format!("verify read: {}", e))?;
            if n == 0 {
                break;
            }
            vh.update(&buf[..n]);
            vdone += n as u64;
            if last.elapsed().as_millis() >= 150 {
                let secs = vstart.elapsed().as_secs_f64().max(0.001);
                let pct = if total > 0 {
                    ((vdone as f64 / total as f64) * 100.0).min(100.0) as u32
                } else {
                    0
                };
                on_progress(FlashProgress {
                    phase: "Verifying Ventoy ISO".to_string(),
                    bytes_done: vdone,
                    bytes_total: Some(total),
                    speed_mb_s: (vdone as f64 / (1024.0 * 1024.0)) / secs,
                    eta_seconds: None,
                    percent: Some(pct),
                });
                last = Instant::now();
            }
        }
        let actual = hex::encode(vh.finalize());
        if !actual.eq_ignore_ascii_case(&expected) {
            return Err(format!("SHA-256 mismatch: expected {}, got {}", expected, actual));
        }
        on_log(format!("SHA-256 verified OK: {}", &actual[..16]));
    }

    let rel = format!(
        "/{}{}",
        if sub_clean.is_empty() {
            String::new()
        } else {
            format!("{}/", sub_clean)
        },
        fname.to_string_lossy()
    );
    Ok(rel)
}

pub fn create_ventoy_persistence_file(
    drive_root: &str,
    rel_filename: &str,
    size_mb: u64,
    label: &str,
) -> Result<String, String> {
    let dir = PathBuf::from(format!(r"{}\ventoy", drive_root.trim_end_matches('\\')));
    fs::create_dir_all(&dir).map_err(|e| format!("mkdir {}: {}", dir.display(), e))?;
    let clean_name = rel_filename.trim().trim_start_matches('/').trim_start_matches('\\');
    let path = dir.join(clean_name);
    let write_conf = label.eq_ignore_ascii_case("persistence");
    create_persistence_dat_file(&path, size_mb, label, write_conf)?;
    Ok(format!("/ventoy/{}", clean_name.replace('\\', "/")))
}

fn ventoy_json_path(drive_root: &str) -> PathBuf {
    PathBuf::from(format!(
        r"{}\ventoy\ventoy.json",
        drive_root.trim_end_matches('\\')
    ))
}

/// Parse `/ventoy/ventoy.json` into structured options while preserving unknown keys on save.
pub fn load_ventoy_json(drive_root: &str) -> Result<(VentoyJsonConfig, Value), String> {
    let path = ventoy_json_path(drive_root);
    let raw_val = if path.is_file() {
        let s = fs::read_to_string(&path).map_err(|e| format!("read {}: {}", path.display(), e))?;
        serde_json::from_str::<Value>(&s)
            .map_err(|e| format!("invalid ventoy.json: {}", e))?
    } else {
        Value::Object(Map::new())
    };
    Ok((parse_ventoy_json_value(&raw_val), raw_val))
}

pub fn parse_ventoy_json_value(raw: &Value) -> VentoyJsonConfig {
    let mut cfg = VentoyJsonConfig::default();
    if let Some(arr) = raw.get("control").and_then(|v| v.as_array()) {
        for item in arr {
            if let Some(v) = item.get("VTOY_WIN11_BYPASS_CHECK").and_then(|x| x.as_str()) {
                cfg.win11_bypass_check = v == "1";
            }
            if let Some(v) = item.get("VTOY_WIN11_BYPASS_NRO").and_then(|x| x.as_str()) {
                cfg.win11_bypass_nro = v == "1";
            }
            if let Some(v) = item.get("VTOY_LINUX_REMOUNT").and_then(|x| x.as_str()) {
                cfg.linux_remount = v == "1";
            }
            if let Some(v) = item.get("VTOY_FILT_DOT_UNDERSCORE_FILE").and_then(|x| x.as_str()) {
                cfg.filter_dot_underscore = v == "1";
            }
            if let Some(v) = item.get("VTOY_DEFAULT_MENU_MODE").and_then(|x| x.as_str()) {
                cfg.default_menu_mode = v.parse::<i64>().unwrap_or(0);
            }
        }
    }
    if let Some(arr) = raw.get("auto_install").and_then(|v| v.as_array()) {
        for item in arr {
            if let (Some(img), Some(tmpl)) = (
                item.get("image").and_then(|x| x.as_str()),
                item.get("template").and_then(|x| x.as_str()),
            ) {
                cfg.auto_install.push((img.to_string(), tmpl.to_string()));
            }
        }
    }
    if let Some(arr) = raw.get("persistence").and_then(|v| v.as_array()) {
        for item in arr {
            if let Some(img) = item.get("image").and_then(|x| x.as_str()) {
                let mut backs = Vec::new();
                if let Some(b) = item.get("backend").and_then(|x| x.as_str()) {
                    backs.push(b.to_string());
                } else if let Some(list) = item.get("backend").and_then(|x| x.as_array()) {
                    for e in list {
                        if let Some(s) = e.as_str() {
                            backs.push(s.to_string());
                        }
                    }
                }
                cfg.persistence.push((img.to_string(), backs));
            }
        }
    }
    if let Some(arr) = raw.get("menu_alias").and_then(|v| v.as_array()) {
        for item in arr {
            if let (Some(img), Some(alias)) = (
                item.get("image").and_then(|x| x.as_str()),
                item.get("alias").and_then(|x| x.as_str()),
            ) {
                cfg.menu_alias.push((img.to_string(), alias.to_string()));
            }
        }
    }
    cfg
}

pub fn apply_ventoy_json_config(existing: &Value, cfg: &VentoyJsonConfig) -> Value {
    let mut root = existing.as_object().cloned().unwrap_or_default();

    // Update known control keys while preserving any unknown control entries
    let managed = [
        "VTOY_WIN11_BYPASS_CHECK",
        "VTOY_WIN11_BYPASS_NRO",
        "VTOY_LINUX_REMOUNT",
        "VTOY_FILT_DOT_UNDERSCORE_FILE",
        "VTOY_DEFAULT_MENU_MODE",
    ];
    let mut new_ctrl = Vec::new();
    if let Some(arr) = root.get("control").and_then(|v| v.as_array()) {
        for item in arr {
            if let Some(obj) = item.as_object() {
                if !obj.keys().any(|k| managed.contains(&k.as_str())) {
                    new_ctrl.push(item.clone());
                }
            }
        }
    }
    new_ctrl.push(json!({ "VTOY_WIN11_BYPASS_CHECK": if cfg.win11_bypass_check { "1" } else { "0" } }));
    new_ctrl.push(json!({ "VTOY_WIN11_BYPASS_NRO": if cfg.win11_bypass_nro { "1" } else { "0" } }));
    new_ctrl.push(json!({ "VTOY_LINUX_REMOUNT": if cfg.linux_remount { "1" } else { "0" } }));
    new_ctrl.push(json!({ "VTOY_FILT_DOT_UNDERSCORE_FILE": if cfg.filter_dot_underscore { "1" } else { "0" } }));
    new_ctrl.push(json!({ "VTOY_DEFAULT_MENU_MODE": cfg.default_menu_mode.to_string() }));
    root.insert("control".to_string(), Value::Array(new_ctrl));

    if !cfg.auto_install.is_empty() {
        let arr: Vec<Value> = cfg
            .auto_install
            .iter()
            .map(|(img, tmpl)| json!({ "image": img, "template": tmpl }))
            .collect();
        root.insert("auto_install".to_string(), Value::Array(arr));
    }
    if !cfg.persistence.is_empty() {
        let arr: Vec<Value> = cfg
            .persistence
            .iter()
            .map(|(img, backs)| {
                if backs.len() == 1 {
                    json!({ "image": img, "backend": backs[0] })
                } else {
                    json!({ "image": img, "backend": backs })
                }
            })
            .collect();
        root.insert("persistence".to_string(), Value::Array(arr));
    }
    if !cfg.menu_alias.is_empty() {
        let arr: Vec<Value> = cfg
            .menu_alias
            .iter()
            .map(|(img, alias)| json!({ "image": img, "alias": alias }))
            .collect();
        root.insert("menu_alias".to_string(), Value::Array(arr));
    }

    Value::Object(root)
}

pub fn save_ventoy_json(drive_root: &str, existing: &Value, cfg: &VentoyJsonConfig) -> Result<PathBuf, String> {
    let path = ventoy_json_path(drive_root);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {}", parent.display(), e))?;
    }
    let merged = apply_ventoy_json_config(existing, cfg);
    let text = serde_json::to_string_pretty(&merged)
        .map_err(|e| format!("serialize ventoy.json: {}", e))?;
    fs::write(&path, text).map_err(|e| format!("write {}: {}", path.display(), e))?;
    Ok(path)
}

/// Check GitHub Releases for a newer upstream Ventoy Windows release.
pub fn check_ventoy_update() -> Result<VentoyUpdateInfo, String> {
    let current = ventoy_version();
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(20))
        .build();
    let val: Value = agent
        .get("https://api.github.com/repos/ventoy/Ventoy/releases/latest")
        .set("User-Agent", "OmniFlash/1.0")
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("GitHub API error: {}", e))?
        .into_json()
        .map_err(|e| format!("JSON parse error: {}", e))?;

    let tag = val
        .get("tag_name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim_start_matches('v')
        .to_string();

    let mut download_url = None;
    let mut sha_url = None;
    if let Some(assets) = val.get("assets").and_then(|v| v.as_array()) {
        for a in assets {
            let name = a.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let url = a
                .get("browser_download_url")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            if name.ends_with("-windows.zip") {
                download_url = url;
            } else if name == "sha256.txt" {
                sha_url = url;
            }
        }
    }

    let mut expected_sha256 = None;
    if let Some(su) = sha_url {
        if let Ok(resp) = agent.get(&su).set("User-Agent", "OmniFlash/1.0").call() {
            if let Ok(txt) = resp.into_string() {
                for line in txt.lines() {
                    if line.contains("-windows.zip") {
                        expected_sha256 = line.split_whitespace().next().map(|s| s.to_string());
                        break;
                    }
                }
            }
        }
    }

    let update_available = !tag.is_empty() && tag != current.trim_start_matches('v');
    Ok(VentoyUpdateInfo {
        current_version: current,
        latest_version: tag,
        update_available,
        download_url,
        expected_sha256,
    })
}

/// Download and verify a newer Ventoy release into `%LOCALAPPDATA%\OmniFlash\ventoy-override`.
pub fn download_ventoy_override(info: &VentoyUpdateInfo) -> Result<PathBuf, String> {
    let url = info
        .download_url
        .as_deref()
        .ok_or_else(|| "No Windows zip download URL found.".to_string())?;
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(180))
        .build();
    let resp = agent
        .get(url)
        .set("User-Agent", "OmniFlash/1.0")
        .call()
        .map_err(|e| format!("Download failed: {}", e))?;
    let mut data = Vec::new();
    resp.into_reader()
        .read_to_end(&mut data)
        .map_err(|e| format!("Read body failed: {}", e))?;

    if let Some(expected) = info.expected_sha256.as_deref() {
        let mut h = Sha256::new();
        h.update(&data);
        let actual = hex::encode(h.finalize());
        if !actual.eq_ignore_ascii_case(expected) {
            return Err(format!(
                "SHA-256 verification failed for Ventoy update! Expected {}, got {}",
                expected, actual
            ));
        }
    }

    let tmp_extract = std::env::temp_dir().join(format!("omniflash-vtoy-upd-{}", std::process::id()));
    if tmp_extract.exists() {
        fs::remove_dir_all(&tmp_extract).ok();
    }
    extract_zip_to(&data, &tmp_extract)?;

    // Move inner `ventoy-X.Y.Z` folder contents into override dir
    let mut inner = tmp_extract.clone();
    for entry in fs::read_dir(&tmp_extract).map_err(|e| e.to_string())?.flatten() {
        if entry.path().is_dir() && entry.path().join("Ventoy2Disk.exe").is_file() {
            inner = entry.path();
            break;
        }
    }
    let ov = ventoy_override_dir();
    if ov.exists() {
        fs::remove_dir_all(&ov).ok();
    }
    fs::create_dir_all(&ov).map_err(|e| format!("mkdir override: {}", e))?;
    copy_dir_recursive(&inner, &ov)?;
    // Prefer X64 binaries when available
    let x64_2d = ov.join("altexe").join("Ventoy2Disk_X64.exe");
    if x64_2d.is_file() {
        let _ = fs::copy(&x64_2d, ov.join("Ventoy2Disk.exe"));
    }
    let x64_pl = ov.join("altexe").join("VentoyPlugson_X64.exe");
    if x64_pl.is_file() {
        let _ = fs::copy(&x64_pl, ov.join("VentoyPlugson.exe"));
    }
    let _ = fs::remove_dir_all(&tmp_extract);
    Ok(ov)
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| format!("mkdir {}: {}", dst.display(), e))?;
    for entry in fs::read_dir(src).map_err(|e| e.to_string())?.flatten() {
        let sp = entry.path();
        let dp = dst.join(entry.file_name());
        if sp.is_dir() {
            copy_dir_recursive(&sp, &dp)?;
        } else {
            io::copy(
                &mut File::open(&sp).map_err(|e| e.to_string())?,
                &mut File::create(&dp).map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ventoy_json_roundtrip_preserves_unknown_keys() {
        let existing = json!({
            "theme": {
                "file": "/ventoy/theme/custom.txt",
                "gfxmode": "1920x1080"
            },
            "control": [
                { "VTOY_MENU_TIMEOUT": "15" },
                { "VTOY_WIN11_BYPASS_CHECK": "0" }
            ],
            "injection": [
                { "image": "/linux.iso", "archive": "/extra.tar.gz" }
            ]
        });

        let mut cfg = parse_ventoy_json_value(&existing);
        assert!(!cfg.win11_bypass_check);
        cfg.win11_bypass_check = true;
        cfg.win11_bypass_nro = true;
        cfg.default_menu_mode = 1;
        cfg.auto_install.push((
            "/win11.iso".to_string(),
            "/ventoy/autounattend.xml".to_string(),
        ));

        let merged = apply_ventoy_json_config(&existing, &cfg);
        assert_eq!(merged["theme"]["file"], "/ventoy/theme/custom.txt");
        assert_eq!(merged["injection"][0]["archive"], "/extra.tar.gz");
        let ctrl = merged["control"].as_array().unwrap();
        assert!(ctrl.iter().any(|o| o.get("VTOY_MENU_TIMEOUT").and_then(|v| v.as_str()) == Some("15")));
        assert!(ctrl.iter().any(|o| o.get("VTOY_WIN11_BYPASS_CHECK").and_then(|v| v.as_str()) == Some("1")));
        assert!(ctrl.iter().any(|o| o.get("VTOY_WIN11_BYPASS_NRO").and_then(|v| v.as_str()) == Some("1")));
        assert_eq!(merged["auto_install"][0]["template"], "/ventoy/autounattend.xml");
    }
}
