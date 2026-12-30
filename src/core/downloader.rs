use sha1::Sha1;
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

const MCT_WIN11_CATALOG_URL: &str = "https://go.microsoft.com/fwlink/?LinkId=2156292";
const MCT_WIN10_CATALOG_URL: &str = "https://go.microsoft.com/fwlink/?LinkId=841361";

#[derive(Debug, Clone)]
pub struct ResolvedMicrosoftMedia {
    pub url: String,
    pub suggested_filename: String,
    pub expected_sha1: Option<String>,
    pub expected_sha256: Option<String>,
    pub is_esd: bool,
    pub source_label: String,
}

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
    pub sha1: String,
    pub sha1_verified: Option<bool>,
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

fn extract_xml_tag<'a>(block: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{}>", tag);
    let close = format!("</{}>", tag);
    let s = block.find(&open)? + open.len();
    let e = block[s..].find(&close)? + s;
    Some(block[s..e].trim())
}

/// Pure-Rust parser for Microsoft Media Creation Tool `products.xml` catalog files.
pub fn parse_mct_products_xml(
    xml: &str,
    lang_code: &str,
    arch: &str,
) -> Result<ResolvedMicrosoftMedia, String> {
    let want_lang = lang_code.to_ascii_lowercase();
    let want_arch = if arch.eq_ignore_ascii_case("arm64") {
        "arm64"
    } else {
        "x64"
    };

    let mut fallback_match: Option<ResolvedMicrosoftMedia> = None;
    let mut pos = 0usize;
    while let Some(rel_start) = xml[pos..].find("<File ") {
        let start = pos + rel_start;
        let Some(rel_end) = xml[start..].find("</File>") else {
            break;
        };
        let end = start + rel_end + "</File>".len();
        let block = &xml[start..end];
        pos = end;

        let Some(lc) = extract_xml_tag(block, "LanguageCode") else { continue };
        let Some(ar) = extract_xml_tag(block, "Architecture") else { continue };
        let Some(fp) = extract_xml_tag(block, "FilePath") else { continue };
        let Some(fname) = extract_xml_tag(block, "FileName") else { continue };
        let sha1 = extract_xml_tag(block, "Sha1").map(|s| s.to_ascii_lowercase());

        if !lc.eq_ignore_ascii_case(&want_lang) || !ar.eq_ignore_ascii_case(want_arch) {
            continue;
        }
        let fp_clean = fp.replace("&amp;", "&");
        let fp_low = fp_clean.to_ascii_lowercase();
        if !(fp_low.starts_with("http://") || fp_low.starts_with("https://"))
            || !fp_low.contains(".microsoft.com/")
        {
            continue;
        }
        let is_consumer = fname.to_ascii_uppercase().contains("CLIENTCONSUMER_RET")
            || fname.to_ascii_uppercase().contains("CLIENTCOMBINED_RET");
        let candidate = ResolvedMicrosoftMedia {
            url: fp_clean,
            suggested_filename: fname.to_string(),
            expected_sha1: sha1.filter(|h| h.len() == 40),
            expected_sha256: None,
            is_esd: fname.to_ascii_lowercase().ends_with(".esd"),
            source_label: "Microsoft MCT".to_string(),
        };
        if is_consumer {
            return Ok(candidate);
        }
        if fallback_match.is_none() {
            fallback_match = Some(candidate);
        }
    }

    fallback_match.ok_or_else(|| {
        format!(
            "Nie znaleziono oficjalnego obrazu Microsoft dla języka '{}' i architektury '{}'.",
            lang_code, want_arch
        )
    })
}

fn lang_name_to_mct_code(language: &str) -> &'static str {
    let low = language.to_ascii_lowercase();
    if low.starts_with("pol") || low == "pl" || low == "pl-pl" {
        "pl-pl"
    } else if low.starts_with("ger") || low.starts_with("niem") || low == "de" || low == "de-de" {
        "de-de"
    } else {
        "en-us"
    }
}

/// Resolve an official retail Windows 11/10 ESD directly from Microsoft's public Media Creation Tool
/// catalog (`go.microsoft.com/fwlink` `.cab` → `expand.exe` → `products.xml`).
/// Completely avoids Microsoft's web-form Sentinel bot-gate and includes official SHA-1 integrity hash.
pub fn resolve_microsoft_mct_esd(
    win_version: &str,
    language: &str,
    arch: &str,
) -> Result<ResolvedMicrosoftMedia, String> {
    let (catalog_url, ver_tag) = if win_version == "10" {
        (MCT_WIN10_CATALOG_URL, "10")
    } else {
        (MCT_WIN11_CATALOG_URL, "11")
    };

    let cache_dir = std::env::temp_dir().join("omniflash-mct-cache");
    std::fs::create_dir_all(&cache_dir).map_err(|e| format!("mkdir cache: {}", e))?;
    let cab_path = cache_dir.join(format!("products-win{}.cab", ver_tag));
    let xml_path = cache_dir.join(format!("products-win{}.xml", ver_tag));

    let cache_fresh = xml_path
        .metadata()
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .map(|age| age.as_secs() < 3600)
        .unwrap_or(false)
        && xml_path.metadata().map(|m| m.len() > 1024).unwrap_or(false);

    if !cache_fresh {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(15))
            .timeout_read(Duration::from_secs(25))
            .build();
        let resp = agent
            .get(catalog_url)
            .set("User-Agent", "OmniFlash/1.4")
            .call()
            .map_err(|e| format!("Błąd pobierania katalogu Microsoft MCT (Win{}): {}", ver_tag, e))?;
        let mut bytes = Vec::new();
        resp.into_reader()
            .read_to_end(&mut bytes)
            .map_err(|e| format!("Błąd odczytu katalogu CAB: {}", e))?;
        if bytes.len() < 256 || &bytes[..4] != b"MSCF" {
            return Err("Pobrany katalog Microsoft nie jest poprawnym plikiem CAB.".to_string());
        }
        std::fs::write(&cab_path, &bytes).map_err(|e| format!("Zapis CAB: {}", e))?;

        let _ = std::fs::remove_file(&xml_path);
        let out = Command::new("expand.exe")
            .creation_flags(CREATE_NO_WINDOW)
            .arg(&cab_path)
            .arg(&xml_path)
            .output()
            .map_err(|e| format!("Nie udało się uruchomić expand.exe: {}", e))?;
        if !out.status.success() || !xml_path.is_file() {
            return Err(format!(
                "expand.exe nie wypakował products.xml (kod {:?}).",
                out.status.code()
            ));
        }
    }

    let xml = std::fs::read_to_string(&xml_path)
        .map_err(|e| format!("Błąd odczytu {}: {}", xml_path.display(), e))?;
    parse_mct_products_xml(&xml, lang_name_to_mct_code(language), arch)
}

/// Primary entry point for Tab 5 Microsoft/UEFI resolution.
/// Uses Microsoft's official Media Creation Tool catalog for Windows 11/10 (fast, reliable, SHA-1 verified),
/// with Fido.ps1 kept for UEFI Shell 2.2 or fallback if the MCT catalog is unreachable.
pub fn resolve_microsoft_windows_media(
    win_version: &str,
    release: &str,
    edition: &str,
    language: &str,
    arch: &str,
) -> Result<ResolvedMicrosoftMedia, String> {
    if win_version.to_ascii_lowercase().starts_with("uefi") {
        let url = resolve_windows_iso_url_via_fido(win_version, release, edition, language, arch)?;
        let fname = suggest_filename_from_url(&url, None);
        return Ok(ResolvedMicrosoftMedia {
            url,
            suggested_filename: fname,
            expected_sha1: None,
            expected_sha256: None,
            is_esd: false,
            source_label: "GitHub (pbatard/UEFI-Shell)".to_string(),
        });
    }

    match resolve_microsoft_mct_esd(win_version, language, arch) {
        Ok(media) => Ok(media),
        Err(mct_err) => {
            // Fallback to Fido.ps1 if MCT catalog endpoint fails unexpectedly
            match resolve_windows_iso_url_via_fido(win_version, release, edition, language, arch) {
                Ok(url) => {
                    let fname = suggest_filename_from_url(&url, None);
                    let is_esd = fname.to_ascii_lowercase().ends_with(".esd");
                    Ok(ResolvedMicrosoftMedia {
                        url,
                        suggested_filename: fname,
                        expected_sha1: None,
                        expected_sha256: None,
                        is_esd,
                        source_label: "Microsoft (Fido)".to_string(),
                    })
                }
                Err(fido_err) => Err(format!("{} | Fallback Fido: {}", mct_err, fido_err)),
            }
        }
    }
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
    on_progress: F,
    on_log: L,
) -> Result<DownloadResult, String>
where
    F: FnMut(FlashProgress),
    L: FnMut(String),
{
    download_url_to_file_checked(url, dest_path, expected_sha256, None, cancel, on_progress, on_log)
}

/// Stream-download an HTTP/HTTPS ISO/ESD/ZIP image to `dest_path`, rejecting HTML error pages,
/// using `Wget/1.21.4` UA for SourceForge mirrors, and verifying optional SHA-256 and/or SHA-1.
pub fn download_url_to_file_checked<F, L>(
    url: &str,
    dest_path: &Path,
    expected_sha256: Option<&str>,
    expected_sha1: Option<&str>,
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
        "OmniFlash/1.4"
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
            "Serwer zwrócił stronę HTML ({}) zamiast pliku obrazu.",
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
    let mut sha256_hasher = Sha256::new();
    let mut sha1_hasher = Sha1::new();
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
                return Err("Pobrano stronę HTML zamiast pliku obrazu.".to_string());
            }
        }
        sha256_hasher.update(&buf[..n]);
        sha1_hasher.update(&buf[..n]);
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
                phase: "Pobieranie obrazu".to_string(),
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
    let actual_sha256 = hex::encode(sha256_hasher.finalize());
    let actual_sha1 = hex::encode(sha1_hasher.finalize());
    let sha256_verified = expected_sha256.map(|exp| actual_sha256.eq_ignore_ascii_case(exp.trim()));
    let sha1_verified = expected_sha1.map(|exp| actual_sha1.eq_ignore_ascii_case(exp.trim()));

    if sha256_verified == Some(false) {
        on_log(format!(
            "OSTRZEŻENIE: niezgodna suma SHA-256! Oczekiwano {}, otrzymano {}",
            expected_sha256.unwrap_or(""),
            actual_sha256
        ));
    } else if sha256_verified == Some(true) {
        on_log(format!("SHA-256 zweryfikowany poprawnie: {}", &actual_sha256[..16]));
    }

    if sha1_verified == Some(false) {
        on_log(format!(
            "OSTRZEŻENIE: niezgodna suma SHA-1! Oczekiwano {}, otrzymano {}",
            expected_sha1.unwrap_or(""),
            actual_sha1
        ));
    } else if sha1_verified == Some(true) {
        on_log(format!("SHA-1 zweryfikowany poprawnie: {}", &actual_sha1[..16]));
    }

    on_log(format!(
        "Zapisano: {} ({:.1} MiB)",
        dest_path.display(),
        done as f64 / (1024.0 * 1024.0)
    ));
    Ok(DownloadResult {
        bytes_written: done,
        sha256: actual_sha256,
        sha256_verified,
        sha1: actual_sha1,
        sha1_verified,
    })
}

/// Return image count from a WIM/ESD file using built-in Windows `dism.exe` (requires UAC).
pub fn wim_image_count_via_dism(path: &Path) -> Result<u32, String> {
    let out = Command::new("dism.exe")
        .creation_flags(CREATE_NO_WINDOW)
        .args(["/English", "/Get-WimInfo"])
        .arg(format!("/WimFile:{}", path.display()))
        .output()
        .map_err(|e| format!("dism.exe /Get-WimInfo failed: {}", e))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    if !out.status.success() {
        return Err(format!(
            "DISM nie mógł odczytać pliku ESD/WIM (kod {:?}): {}",
            out.status.code(),
            stdout.lines().take(4).collect::<Vec<_>>().join(" ")
        ));
    }
    let count = stdout
        .lines()
        .filter(|l| l.trim_start().starts_with("Index :"))
        .count() as u32;
    if count == 0 {
        return Err("Brak indeksów obrazów w pliku ESD/WIM.".to_string());
    }
    Ok(count)
}

/// Extract a Microsoft MCT `.esd` (Index 1 = Setup media, 2 = WinPE, 3 = WinSetup, 4..N = OS editions)
/// directly into `target_dir` using `dism.exe` (requires Administrator).
pub fn extract_mct_esd_to_dir<F, L>(
    esd_path: &Path,
    target_dir: &Path,
    cancel: &Arc<AtomicBool>,
    mut on_progress: F,
    mut on_log: L,
) -> Result<(), String>
where
    F: FnMut(FlashProgress),
    L: FnMut(String),
{
    let count = wim_image_count_via_dism(esd_path)?;
    if count < 4 {
        return Err(format!(
            "Ten plik ESD zawiera tylko {} indeks(ów) — oczekiwano pełnego obrazu Microsoft MCT (≥4).",
            count
        ));
    }
    let os_count = count - 3;
    let total_steps = 2 + os_count;
    let mut step = 0u32;
    let mut emit = |phase: &str, s_idx: u32| {
        let pct = ((s_idx as f64 / total_steps.max(1) as f64) * 100.0).min(100.0) as u32;
        on_progress(FlashProgress {
            phase: phase.to_string(),
            bytes_done: s_idx as u64,
            bytes_total: Some(total_steps as u64),
            speed_mb_s: 0.0,
            eta_seconds: None,
            percent: Some(pct),
        });
    };

    if cancel.load(Ordering::Relaxed) {
        return Err("Operacja przerwana przez użytkownika.".to_string());
    }
    std::fs::create_dir_all(target_dir).map_err(|e| format!("mkdir {}: {}", target_dir.display(), e))?;
    on_log(format!("DISM: rozpakowywanie plików instalatora (Indeks 1/{})…", count));
    emit("Rozpakowywanie ESD (pliki setup)", step);
    let out1 = Command::new("dism.exe")
        .creation_flags(CREATE_NO_WINDOW)
        .args(["/English", "/Apply-Image"])
        .arg(format!("/ImageFile:{}", esd_path.display()))
        .arg("/Index:1")
        .arg(format!("/ApplyDir:{}", target_dir.display()))
        .output()
        .map_err(|e| format!("dism /Apply-Image failed: {}", e))?;
    if !out1.status.success() {
        return Err(format!("DISM Apply-Image (Indeks 1) błąd: {}", String::from_utf8_lossy(&out1.stdout)));
    }
    step += 1;

    let sources = target_dir.join("sources");
    std::fs::create_dir_all(&sources).map_err(|e| format!("mkdir sources: {}", e))?;
    let boot_wim = sources.join("boot.wim");
    let _ = std::fs::remove_file(&boot_wim);

    for (idx, bootable) in [(2u32, false), (3u32, true)] {
        if cancel.load(Ordering::Relaxed) {
            return Err("Operacja przerwana przez użytkownika.".to_string());
        }
        on_log(format!("DISM: eksport boot.wim (Indeks {})…", idx));
        emit("Budowanie sources\\boot.wim", step);
        let mut cmd = Command::new("dism.exe");
        cmd.creation_flags(CREATE_NO_WINDOW)
            .args(["/English", "/Export-Image"])
            .arg(format!("/SourceImageFile:{}", esd_path.display()))
            .arg(format!("/SourceIndex:{}", idx))
            .arg(format!("/DestinationImageFile:{}", boot_wim.display()))
            .arg("/Compress:max");
        if bootable {
            cmd.arg("/Bootable");
        }
        let out = cmd.output().map_err(|e| format!("dism export boot.wim: {}", e))?;
        if !out.status.success() {
            return Err(format!("DISM boot.wim (Indeks {}) błąd: {}", idx, String::from_utf8_lossy(&out.stdout)));
        }
    }
    step += 1;

    let install_esd = sources.join("install.esd");
    let _ = std::fs::remove_file(&install_esd);
    for idx in 4..=count {
        if cancel.load(Ordering::Relaxed) {
            return Err("Operacja przerwana przez użytkownika.".to_string());
        }
        on_log(format!("DISM: eksport edycji Windows (Indeks {}/{})…", idx, count));
        emit(&format!("Eksport edycji {}/{}", idx - 3, os_count), step);
        let out = Command::new("dism.exe")
            .creation_flags(CREATE_NO_WINDOW)
            .args(["/English", "/Export-Image"])
            .arg(format!("/SourceImageFile:{}", esd_path.display()))
            .arg(format!("/SourceIndex:{}", idx))
            .arg(format!("/DestinationImageFile:{}", install_esd.display()))
            .arg("/Compress:recovery")
            .output()
            .map_err(|e| format!("dism export install.esd: {}", e))?;
        if !out.status.success() {
            return Err(format!("DISM install.esd (Indeks {}) błąd: {}", idx, String::from_utf8_lossy(&out.stdout)));
        }
        step += 1;
    }

    Ok(())
}

struct StagingDirGuard(std::path::PathBuf);
impl Drop for StagingDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Convert a Microsoft MCT `.esd` into a dual-boot (BIOS + UEFI) UDF+ISO9660 `.iso`
/// using built-in Windows `dism.exe` + `IMAPI2FS.MsftFileSystemImage` (requires UAC).
pub fn convert_mct_esd_to_bootable_iso<F, L>(
    esd_path: &Path,
    iso_out_path: &Path,
    cancel: &Arc<AtomicBool>,
    mut on_progress: F,
    mut on_log: L,
) -> Result<u64, String>
where
    F: FnMut(FlashProgress),
    L: FnMut(String),
{
    let parent = iso_out_path.parent().unwrap_or_else(|| Path::new("."));
    let staging = parent.join(format!(".omniflash_esd_stage_{}", std::process::id()));
    let _guard = StagingDirGuard(staging.clone());
    let _ = std::fs::remove_dir_all(&staging);

    extract_mct_esd_to_dir(esd_path, &staging, cancel, &mut on_progress, &mut on_log)?;
    if cancel.load(Ordering::Relaxed) {
        return Err("Operacja przerwana przez użytkownika.".to_string());
    }

    on_progress(FlashProgress {
        phase: "Tworzenie bootowalnego ISO (BIOS + UEFI)…".to_string(),
        bytes_done: 0,
        bytes_total: None,
        speed_mb_s: 0.0,
        eta_seconds: None,
        percent: Some(92),
    });
    on_log(format!("IMAPI2: budowanie {} …", iso_out_path.display()));

    let st_esc = staging.to_string_lossy().replace('\'', "''");
    let out_esc = iso_out_path.to_string_lossy().replace('\'', "''");
    let ps_script = format!(
        r#"$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @"
using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Runtime.InteropServices.ComTypes;
public static class OmniIsoSaver {{
    public static void SaveIStream(object comStream, string outPath) {{
        IStream s = (IStream)comStream;
        byte[] buf = new byte[1024 * 1024];
        IntPtr pcb = Marshal.AllocHGlobal(4);
        try {{
            using (FileStream fs = new FileStream(outPath, FileMode.Create, FileAccess.Write)) {{
                while (true) {{
                    s.Read(buf, buf.Length, pcb);
                    int n = Marshal.ReadInt32(pcb);
                    if (n <= 0) break;
                    fs.Write(buf, 0, n);
                }}
            }}
        }} finally {{
            Marshal.FreeHGlobal(pcb);
        }}
    }}
}}
"@
$fsi = New-Object -ComObject IMAPI2FS.MsftFileSystemImage
$fsi.FileSystemsToCreate = 5
$fsi.UDFRevision = 0x102
$fsi.FreeMediaBlocks = 0
$fsi.VolumeName = 'OMNIFLASH_WIN'
$arr = New-Object System.Collections.ArrayList
$biosPath = Join-Path '{st_esc}' 'boot\etfsboot.com'
if (Test-Path $biosPath) {{
    $bBios = New-Object -ComObject IMAPI2FS.BootOptions
    $bBios.Manufacturer = 'Microsoft'
    $bBios.PlatformId = 0
    $bBios.Emulation = 0
    $sBios = New-Object -ComObject ADODB.Stream
    $sBios.Type = 1; $sBios.Open(); $sBios.LoadFromFile($biosPath)
    $bBios.AssignBootImage($sBios)
    [void]$arr.Add($bBios)
}}
$uefiPath = Join-Path '{st_esc}' 'efi\microsoft\boot\efisys.bin'
if (Test-Path $uefiPath) {{
    $bUefi = New-Object -ComObject IMAPI2FS.BootOptions
    $bUefi.Manufacturer = 'Microsoft'
    $bUefi.PlatformId = 4
    $bUefi.Emulation = 0
    $sUefi = New-Object -ComObject ADODB.Stream
    $sUefi.Type = 1; $sUefi.Open(); $sUefi.LoadFromFile($uefiPath)
    $bUefi.AssignBootImage($sUefi)
    [void]$arr.Add($bUefi)
}}
if ($arr.Count -gt 0) {{ $fsi.BootImageOptionsArray = $arr.ToArray() }}
$fsi.Root.AddTree('{st_esc}', $false)
$res = $fsi.CreateResultImage()
[OmniIsoSaver]::SaveIStream($res.ImageStream, '{out_esc}')"#,
    );

    let out = Command::new("powershell.exe")
        .creation_flags(CREATE_NO_WINDOW)
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &ps_script])
        .output()
        .map_err(|e| format!("IMAPI2 PowerShell failed: {}", e))?;
    if !out.status.success() {
        return Err(format!(
            "Tworzenie ISO przez IMAPI2 nie powiodło się: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }

    let size = std::fs::metadata(iso_out_path)
        .map_err(|e| format!("Nie znaleziono wygenerowanego ISO: {}", e))?
        .len();
    on_log(format!(
        "Utworzono bootowalny ISO: {} ({:.2} GiB)",
        iso_out_path.display(),
        size as f64 / (1024.0 * 1024.0 * 1024.0)
    ));
    Ok(size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_mct_xml_matches_language_and_arch() {
        let sample = r#"<MCT><Catalogs><Catalog><PublishedMedia><Files>
<File id="1"><FileName>26100.4349_CLIENTBUSINESS_VOL_x64FRE_pl-pl.esd</FileName><LanguageCode>pl-pl</LanguageCode><Architecture>x64</Architecture><FilePath>http://dl.delivery.mp.microsoft.com/filestreamingservice/files/aaa/biz.esd</FilePath><Sha1>1111111111111111111111111111111111111111</Sha1></File>
<File id="2"><FileName>26100.4349_CLIENTCONSUMER_RET_x64FRE_pl-pl.esd</FileName><LanguageCode>pl-pl</LanguageCode><Architecture>x64</Architecture><FilePath>http://dl.delivery.mp.microsoft.com/filestreamingservice/files/bbb/pl_x64.esd</FilePath><Sha1>49247D4050890A76779A4609F1A8DC8AD9F1387C</Sha1></File>
<File id="3"><FileName>26100.4349_CLIENTCONSUMER_RET_A64FRE_en-us.esd</FileName><LanguageCode>en-us</LanguageCode><Architecture>ARM64</Architecture><FilePath>http://dl.delivery.mp.microsoft.com/filestreamingservice/files/ccc/en_arm.esd</FilePath><Sha1>ea3b8998b3d5960a36a86a4de31069ee558a1b7c</Sha1></File>
</Files></PublishedMedia></Catalog></Catalogs></MCT>"#;

        let pl = parse_mct_products_xml(sample, "pl-pl", "x64").expect("pl x64 match");
        assert!(pl.suggested_filename.contains("CLIENTCONSUMER_RET_x64FRE_pl-pl.esd"));
        assert_eq!(pl.expected_sha1.as_deref(), Some("49247d4050890a76779a4609f1a8dc8ad9f1387c"));
        assert!(pl.is_esd);

        let en = parse_mct_products_xml(sample, "en-us", "arm64").expect("en arm64 match");
        assert!(en.url.ends_with("en_arm.esd"));
    }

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
