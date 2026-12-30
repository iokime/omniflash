use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use super::etcher::FlashProgress;
use crate::payloads::ensure_fido_path;

#[derive(Debug, Clone)]
pub struct CatalogIso {
    pub category: &'static str,
    pub name: &'static str,
    pub url: &'static str,
    pub filename: &'static str,
}

/// Curated official HTTPS mirror catalog for Linux & Rescue ISOs.
pub fn curated_iso_catalog() -> &'static [CatalogIso] {
    &[
        CatalogIso {
            category: "Linux",
            name: "Ubuntu 24.04.2 LTS Desktop (amd64)",
            url: "https://releases.ubuntu.com/24.04.2/ubuntu-24.04.2-desktop-amd64.iso",
            filename: "ubuntu-24.04.2-desktop-amd64.iso",
        },
        CatalogIso {
            category: "Linux",
            name: "Ubuntu 24.04.2 LTS Server (amd64)",
            url: "https://releases.ubuntu.com/24.04.2/ubuntu-24.04.2-live-server-amd64.iso",
            filename: "ubuntu-24.04.2-live-server-amd64.iso",
        },
        CatalogIso {
            category: "Linux",
            name: "Debian 12 Live GNOME (amd64)",
            url: "https://cdimage.debian.org/debian-cd/current-live/amd64/iso-hybrid/debian-live-12.9.0-amd64-gnome.iso",
            filename: "debian-live-amd64-gnome.iso",
        },
        CatalogIso {
            category: "Linux",
            name: "Arch Linux (Latest x86_64)",
            url: "https://geo.mirror.pkgbuild.com/iso/latest/archlinux-x86_64.iso",
            filename: "archlinux-x86_64.iso",
        },
        CatalogIso {
            category: "Linux",
            name: "Linux Mint 22.1 Cinnamon (amd64)",
            url: "https://mirrors.edge.kernel.org/linuxmint/stable/22.1/linuxmint-22.1-cinnamon-64bit.iso",
            filename: "linuxmint-22.1-cinnamon-64bit.iso",
        },
        CatalogIso {
            category: "Rescue",
            name: "SystemRescue (Latest x86_64)",
            url: "https://sourceforge.net/projects/systemrescuecd/files/latest/download",
            filename: "systemrescue-amd64.iso",
        },
        CatalogIso {
            category: "Rescue",
            name: "GParted Live (amd64)",
            url: "https://downloads.sourceforge.net/gparted/gparted-live-1.7.0-1-amd64.iso",
            filename: "gparted-live-amd64.iso",
        },
        CatalogIso {
            category: "Rescue",
            name: "Clonezilla Live (amd64)",
            url: "https://downloads.sourceforge.net/clonezilla/clonezilla-live-3.2.1-9-amd64.iso",
            filename: "clonezilla-live-amd64.iso",
        },
        CatalogIso {
            category: "Boot",
            name: "UEFI Shell 2.2 (x64 ISO — pbatard)",
            url: "https://github.com/pbatard/UEFI-Shell/releases/latest/download/uefi-shell.iso",
            filename: "uefi-shell.iso",
        },
    ]
}

/// Resolve an official retail Windows 11/10 direct Microsoft ISO download URL via embedded Fido.ps1.
pub fn resolve_windows_iso_url_via_fido(
    win_version: &str, // "11" or "10"
    release: &str,     // "Latest"
    edition: &str,     // "Home/Pro"
    language: &str,    // "Polish" or "English"
    arch: &str,        // "x64" or "arm64"
) -> Result<String, String> {
    let fido = ensure_fido_path()?;
    let output = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
            &fido.to_string_lossy(),
            "-Win",
            win_version,
            "-Rel",
            release,
            "-Ed",
            edition,
            "-Lang",
            language,
            "-Arch",
            arch,
            "-GetUrl",
        ])
        .output()
        .map_err(|e| format!("Failed launching PowerShell Fido.ps1: {}", e))?;

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();

    if let Some(url) = stdout
        .lines()
        .map(|l| l.trim())
        .find(|l| l.starts_with("https://") || l.starts_with("http://"))
    {
        return Ok(url.to_string());
    }

    Err(format!(
        "Fido could not resolve Windows {} URL (exit {:?}). {}\n{}",
        win_version,
        output.status.code(),
        stdout,
        stderr
    ))
}

/// Stream-download an HTTPS ISO file directly to `dest_path` (which may also be on a Ventoy USB drive).
pub fn download_url_to_file<F, L>(
    url: &str,
    dest_path: &Path,
    cancel: &Arc<AtomicBool>,
    mut on_progress: F,
    mut on_log: L,
) -> Result<u64, String>
where
    F: FnMut(FlashProgress),
    L: FnMut(String),
{
    on_log(format!("Connecting to {} ...", url));
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(30))
        .build();
    let resp = agent
        .get(url)
        .set("User-Agent", "OmniFlash/1.0 (https://github.com/iokime/omniflash)")
        .call()
        .map_err(|e| format!("HTTP error: {}", e))?;
    let total = resp
        .header("Content-Length")
        .and_then(|v| v.parse::<u64>().ok());

    if let Some(parent) = dest_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("mkdir: {}", e))?;
    }
    let mut out = File::create(dest_path)
        .map_err(|e| format!("create {}: {}", dest_path.display(), e))?;
    let mut reader = resp.into_reader();
    let mut buf = vec![0u8; 512 * 1024];
    let mut done = 0u64;
    let start = Instant::now();
    let mut last = Instant::now();

    loop {
        if cancel.load(Ordering::Relaxed) {
            drop(out);
            let _ = std::fs::remove_file(dest_path);
            return Err("Download cancelled by user.".to_string());
        }
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("download read error: {}", e))?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])
            .map_err(|e| format!("download write error: {}", e))?;
        done += n as u64;
        if last.elapsed().as_millis() >= 150 {
            let secs = start.elapsed().as_secs_f64().max(0.001);
            let mb_s = (done as f64 / (1024.0 * 1024.0)) / secs;
            let (pct, eta) = match total {
                Some(t) if t > 0 => {
                    let p = ((done as f64 / t as f64) * 100.0).min(100.0) as u32;
                    let bps = (done as f64 / secs).max(1.0);
                    (Some(p), Some(((t.saturating_sub(done)) as f64 / bps) as u64))
                }
                _ => (None, None),
            };
            on_progress(FlashProgress {
                phase: "Downloading ISO".to_string(),
                bytes_done: done,
                bytes_total: total,
                speed_mb_s: mb_s,
                eta_seconds: eta,
                percent: pct,
            });
            last = Instant::now();
        }
    }

    out.flush().map_err(|e| e.to_string())?;
    on_log(format!(
        "Download complete: {} ({:.1} MiB)",
        dest_path.display(),
        done as f64 / (1024.0 * 1024.0)
    ));
    Ok(done)
}
