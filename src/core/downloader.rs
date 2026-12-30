use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::etcher::FlashProgress;
use crate::payloads::ensure_fido_path;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Copy)]
pub enum CatalogSource {
    Direct {
        url: &'static str,
        filename: &'static str,
    },
    UbuntuNobleSha256 {
        suffix: &'static str,
        fallback_filename: &'static str,
    },
    DebianCurrentLiveSha256 {
        suffix: &'static str,
        fallback_filename: &'static str,
    },
}

#[derive(Debug, Clone)]
pub struct CatalogIso {
    pub category: &'static str,
    pub name: &'static str,
    pub size_hint: &'static str,
    pub source: CatalogSource,
}

#[derive(Debug, Clone)]
pub struct ResolvedCatalogIso {
    pub url: String,
    pub suggested_filename: String,
    pub expected_sha256: Option<String>,
}

#[derive(Debug, Clone)]
pub struct DownloadResult {
    pub bytes_written: u64,
    pub sha256: String,
    pub sha256_verified: Option<bool>,
}

/// Curated official HTTPS catalog with evergreen SHA256SUMS resolution for moving point-releases.
pub fn curated_iso_catalog() -> &'static [CatalogIso] {
    &[
        CatalogIso {
            category: "Linux",
            name: "Ubuntu 24.04 LTS Desktop (amd64)",
            size_hint: "~5.9 GB",
            source: CatalogSource::UbuntuNobleSha256 {
                suffix: "-desktop-amd64.iso",
                fallback_filename: "ubuntu-24.04-desktop-amd64.iso",
            },
        },
        CatalogIso {
            category: "Linux",
            name: "Ubuntu 24.04 LTS Server (amd64)",
            size_hint: "~3.1 GB",
            source: CatalogSource::UbuntuNobleSha256 {
                suffix: "-live-server-amd64.iso",
                fallback_filename: "ubuntu-24.04-live-server-amd64.iso",
            },
        },
        CatalogIso {
            category: "Linux",
            name: "Debian Live GNOME (amd64)",
            size_hint: "~3.7 GB",
            source: CatalogSource::DebianCurrentLiveSha256 {
                suffix: "-amd64-gnome.iso",
                fallback_filename: "debian-live-amd64-gnome.iso",
            },
        },
        CatalogIso {
            category: "Linux",
            name: "Debian Live Cinnamon (amd64)",
            size_hint: "~3.6 GB",
            source: CatalogSource::DebianCurrentLiveSha256 {
                suffix: "-amd64-cinnamon.iso",
                fallback_filename: "debian-live-amd64-cinnamon.iso",
            },
        },
        CatalogIso {
            category: "Linux",
            name: "Linux Mint 22.1 Cinnamon (amd64)",
            size_hint: "~2.8 GB",
            source: CatalogSource::Direct {
                url: "https://mirrors.edge.kernel.org/linuxmint/stable/22.1/linuxmint-22.1-cinnamon-64bit.iso",
                filename: "linuxmint-22.1-cinnamon-64bit.iso",
            },
        },
        CatalogIso {
            category: "Linux",
            name: "Arch Linux (x86_64)",
            size_hint: "~1.3 GB",
            source: CatalogSource::Direct {
                url: "https://geo.mirror.pkgbuild.com/iso/latest/archlinux-x86_64.iso",
                filename: "archlinux-x86_64.iso",
            },
        },
        CatalogIso {
            category: "Rescue",
            name: "SystemRescue (amd64)",
            size_hint: "~1.4 GB",
            source: CatalogSource::Direct {
                url: "https://sourceforge.net/projects/systemrescuecd/files/latest/download",
                filename: "systemrescue-amd64.iso",
            },
        },
        CatalogIso {
            category: "Rescue",
            name: "GParted Live (amd64)",
            size_hint: "~620 MB",
            source: CatalogSource::Direct {
                url: "https://sourceforge.net/projects/gparted/files/latest/download",
                filename: "gparted-live-amd64.iso",
            },
        },
        CatalogIso {
            category: "Rescue",
            name: "Clonezilla Live (amd64, .zip)",
            size_hint: "~405 MB",
            source: CatalogSource::Direct {
                url: "https://sourceforge.net/projects/clonezilla/files/latest/download",
                filename: "clonezilla-live-amd64.zip",
            },
        },
        CatalogIso {
            category: "Boot",
            name: "UEFI Shell 2.2 (x64 ISO)",
            size_hint: "~21 MB",
            source: CatalogSource::Direct {
                url: "https://github.com/pbatard/UEFI-Shell/releases/download/26H2/UEFI-Shell-2.2-26H2-RELEASE.iso",
                filename: "UEFI-Shell-2.2-26H2-RELEASE.iso",
            },
        },
    ]
}

pub fn catalog_direct_entry(idx: usize) -> Option<ResolvedCatalogIso> {
    let item = curated_iso_catalog().get(idx)?;
    match item.source {
        CatalogSource::Direct { url, filename } => Some(ResolvedCatalogIso {
            url: url.to_string(),
            suggested_filename: filename.to_string(),
            expected_sha256: None,
        }),
        _ => None,
    }
}

pub fn resolve_catalog_entry(idx: usize) -> Result<ResolvedCatalogIso, String> {
    let item = curated_iso_catalog()
        .get(idx)
        .ok_or_else(|| format!("Nieprawidłowy indeks katalogu: {}", idx))?;

    match item.source {
        CatalogSource::Direct { url, filename } => Ok(ResolvedCatalogIso {
            url: url.to_string(),
            suggested_filename: filename.to_string(),
            expected_sha256: None,
        }),
        CatalogSource::UbuntuNobleSha256 {
            suffix,
            fallback_filename,
        } => resolve_from_sha256sums(
            "https://releases.ubuntu.com/noble/",
            suffix,
            fallback_filename,
        ),
        CatalogSource::DebianCurrentLiveSha256 {
            suffix,
            fallback_filename,
        } => resolve_from_sha256sums(
            "https://cdimage.debian.org/debian-cd/current-live/amd64/iso-hybrid/",
            suffix,
            fallback_filename,
        ),
    }
}

fn resolve_from_sha256sums(
    base_url: &str,
    filename_suffix: &str,
    fallback_filename: &str,
) -> Result<ResolvedCatalogIso, String> {
    let sums_url = format!("{}SHA256SUMS", base_url);
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(20))
        .build();
    let resp = agent
        .get(&sums_url)
        .set("User-Agent", "OmniFlash/1.1")
        .call()
        .map_err(|e| format!("Błąd odczytu {}: {}", sums_url, e))?;
    let body = resp
        .into_string()
        .map_err(|e| format!("Błąd pobierania listy sum {}: {}", sums_url, e))?;

    // Pick the newest matching entry (highest version string)
    let mut best: Option<(String, String)> = None;
    for line in body.lines() {
        let mut parts = line.split_whitespace();
        let Some(hash) = parts.next() else { continue };
        let Some(raw_name) = parts.next() else { continue };
        let fname = raw_name.trim_start_matches('*');
        if hash.len() == 64 && fname.ends_with(filename_suffix) {
            if best.as_ref().map(|b| fname > b.0.as_str()).unwrap_or(true) {
                best = Some((fname.to_string(), hash.to_ascii_lowercase()));
            }
        }
    }

    let Some((fname, sha)) = best else {
        return Err(format!(
            "Nie znaleziono pliku *{} w {} (oczekiwano np. {})",
            filename_suffix, sums_url, fallback_filename
        ));
    };

    Ok(ResolvedCatalogIso {
        url: format!("{}{}", base_url, fname),
        suggested_filename: fname,
        expected_sha256: Some(sha),
    })
}

/// Resolve an official retail Windows 11/10 or UEFI Shell ISO URL via embedded `Fido.ps1`.
pub fn resolve_windows_iso_url_via_fido(
    win_version: &str, // "11", "10", or "UEFI Shell 2.2"
    release: &str,     // "Latest"
    edition: &str,     // "Home/Pro"
    language: &str,    // "Polish", "English", "German"
    arch: &str,        // "x64" or "arm64"
) -> Result<String, String> {
    let fido = ensure_fido_path()?;
    let mut cmd = Command::new("powershell.exe");
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd.args([
        "-NoProfile",
        "-ExecutionPolicy",
        "Bypass",
        "-File",
        &fido.to_string_lossy(),
        "-PlatformArch",
        "x64",
    ]);

    if win_version.to_ascii_lowercase().starts_with("uefi") {
        cmd.args(["-Win", win_version, "-Rel", release, "-GetUrl"]);
    } else {
        cmd.args([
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
        ]);
    }

    let output = cmd
        .output()
        .map_err(|e| format!("Nie udało się uruchomić PowerShell (Fido.ps1): {}", e))?;

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();

    if let Some(url) = stdout
        .lines()
        .map(|l| l.trim())
        .find(|l| l.starts_with("https://") || l.starts_with("http://"))
    {
        return Ok(url.to_string());
    }

    if stdout.contains("Sentinel") || stderr.contains("Sentinel") {
        let ms_page = if win_version == "10" {
            "https://www.microsoft.com/pl-pl/software-download/windows10ISO"
        } else {
            "https://www.microsoft.com/pl-pl/software-download/windows11"
        };
        return Err(format!(
            "Serwer Microsoft czasowo odrzucił automatyczne zapytanie (limit Sentinel). Spróbuj za chwilę lub pobierz ISO ze strony: {}",
            ms_page
        ));
    }

    Err(format!(
        "Fido nie zwrócił adresu ISO dla {} (kod {:?}). {} {}",
        win_version,
        output.status.code(),
        stdout.lines().take(3).collect::<Vec<_>>().join(" "),
        stderr.lines().take(3).collect::<Vec<_>>().join(" ")
    ))
}

/// Suggest a clean local filename from a URL (never returning bare `"download"`).
pub fn suggest_filename_from_url(url: &str, fallback: Option<&str>) -> String {
    if let Some(fb) = fallback.filter(|s| !s.trim().is_empty()) {
        return fb.trim().to_string();
    }
    let clean = url.split('?').next().unwrap_or(url);
    let last = clean.rsplit('/').next().unwrap_or("").trim();
    if last.is_empty()
        || last.eq_ignore_ascii_case("download")
        || !last.contains('.')
    {
        "image.iso".to_string()
    } else {
        last.to_string()
    }
}

/// Stream-download an HTTPS ISO/ZIP image to `dest_path`, rejecting HTML error pages,
/// using `Wget/1.21.4` UA for SourceForge mirrors, and verifying optional SHA-256.
pub fn download_url_to_file<F, L>(
    url: &str,
    dest_path: &Path,
    expected_sha256: Option<&str>,
    cancel: &Arc<AtomicBool>,
    mut on_progress: F,
    mut on_log: L,
) -> Result<DownloadResult, String>
where
    F: FnMut(FlashProgress),
    L: FnMut(String),
{
    on_log(format!("Łączenie z {} ...", url));
    let user_agent = if url.to_ascii_lowercase().contains("sourceforge.net") {
        "Wget/1.21.4"
    } else {
        "OmniFlash/1.1"
    };

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(30))
        .build();
    let resp = agent
        .get(url)
        .set("User-Agent", user_agent)
        .call()
        .map_err(|e| format!("Błąd połączenia HTTP: {}", e))?;

    let content_type = resp
        .header("Content-Type")
        .unwrap_or("")
        .to_ascii_lowercase();
    if content_type.starts_with("text/html") {
        return Err(format!(
            "Serwer zwrócił stronę HTML ({}) zamiast pliku obrazu ISO.",
            content_type
        ));
    }

    let total = resp
        .header("Content-Length")
        .and_then(|v| v.parse::<u64>().ok());

    if let Some(parent) = dest_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("mkdir: {}", e))?;
    }
    let mut out = File::create(dest_path)
        .map_err(|e| format!("Nie można utworzyć {}: {}", dest_path.display(), e))?;
    let mut reader = resp.into_reader();
    let mut buf = vec![0u8; 512 * 1024];
    let mut hasher = Sha256::new();
    let mut done = 0u64;
    let start = Instant::now();
    let mut last = Instant::now();

    loop {
        if cancel.load(Ordering::Relaxed) {
            drop(out);
            let _ = std::fs::remove_file(dest_path);
            return Err("Pobieranie anulowane przez użytkownika.".to_string());
        }
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("Błąd odczytu strumienia: {}", e))?;
        if n == 0 {
            break;
        }
        if done == 0 && n >= 15 {
            let head = &buf[..n.min(64)];
            let trimmed = String::from_utf8_lossy(head).trim_start().to_ascii_lowercase();
            if trimmed.starts_with("<!doctype html") || trimmed.starts_with("<html") {
                drop(out);
                let _ = std::fs::remove_file(dest_path);
                return Err("Pobrano stronę HTML zamiast pliku obrazu ISO.".to_string());
            }
        }
        hasher.update(&buf[..n]);
        out.write_all(&buf[..n])
            .map_err(|e| format!("Błąd zapisu pliku: {}", e))?;
        done += n as u64;

        if last.elapsed().as_millis() >= 120 {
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
                phase: "Pobieranie obrazu ISO".to_string(),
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
    let actual_sha = hex::encode(hasher.finalize());
    let sha256_verified = expected_sha256.map(|exp| actual_sha.eq_ignore_ascii_case(exp.trim()));

    if sha256_verified == Some(false) {
        on_log(format!(
            "OSTRZEŻENIE: niezgodna suma SHA-256! Oczekiwano {}, otrzymano {}",
            expected_sha256.unwrap_or(""),
            actual_sha
        ));
    } else if sha256_verified == Some(true) {
        on_log(format!("SHA-256 zweryfikowany poprawnie: {}", &actual_sha[..16]));
    }

    on_log(format!(
        "Zapisano: {} ({:.1} MiB)",
        dest_path.display(),
        done as f64 / (1024.0 * 1024.0)
    ));
    Ok(DownloadResult {
        bytes_written: done,
        sha256: actual_sha,
        sha256_verified,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggest_filename_handles_sourceforge_download() {
        assert_eq!(
            suggest_filename_from_url(
                "https://sourceforge.net/projects/systemrescuecd/files/latest/download",
                Some("systemrescue-amd64.iso")
            ),
            "systemrescue-amd64.iso"
        );
        assert_eq!(
            suggest_filename_from_url(
                "https://sourceforge.net/projects/systemrescuecd/files/latest/download",
                None
            ),
            "image.iso"
        );
        assert_eq!(
            suggest_filename_from_url(
                "https://software.download.prss.microsoft.com/dbazure/Win11.iso?t=abc",
                None
            ),
            "Win11.iso"
        );
    }
}
