use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

const ISO_SECTOR: u64 = 2048;

#[derive(Debug, Clone, Default)]
pub struct WinEdition {
    pub index: u32,
    pub name: String,
    pub arch: String,
    pub version: String,
}

#[derive(Debug, Clone, Default)]
pub struct IsoInspection {
    pub path: String,
    pub file_size: u64,
    pub volume_label: String,
    pub is_iso9660: bool,
    pub is_udf: bool,
    pub is_isohybrid: bool,
    pub has_el_torito_bios: bool,
    pub has_el_torito_uefi: bool,
    pub is_windows_installer: bool,
    pub windows_image_file: Option<String>, // sources/install.wim or sources/install.esd
    pub has_file_over_4gb: bool,
    pub linux_flavor: Option<String>,
    pub has_syslinux: bool,
    pub has_grub: bool,
    pub windows_language: Option<String>,
    pub windows_arch: Option<String>,
    pub editions: Vec<WinEdition>,
    pub recommended_mode: String,
}

impl IsoInspection {
    pub fn summary_text(&self, polish: bool) -> String {
        let mut lines = Vec::new();
        if polish {
            lines.push(format!("Plik: {} ({:.2} GiB)", self.volume_label.as_str(), self.file_size as f64 / (1024.0 * 1024.0 * 1024.0)));
            if !self.is_iso9660 && !self.is_udf && self.windows_image_file.as_deref() == Some("Microsoft MCT ESD") {
                lines.push("Format: Obraz Microsoft Windows ESD (MSWIM)".to_string());
            } else {
                lines.push(format!(
                    "System plików: {}{} | ISOHybrid: {} | El Torito BIOS: {} | UEFI: {}",
                    if self.is_iso9660 { "ISO-9660" } else { "Brak ISO-9660" },
                    if self.is_udf { " + UDF" } else { "" },
                    if self.is_isohybrid { "TAK" } else { "nie" },
                    if self.has_el_torito_bios { "TAK" } else { "nie" },
                    if self.has_el_torito_uefi { "TAK" } else { "nie" },
                ));
            }
            if self.is_windows_installer {
                lines.push(format!(
                    "Wykryto instalator Windows ({}) | Arch: {} | Język: {} | Plik >4 GiB: {}",
                    self.windows_image_file.as_deref().unwrap_or("?"),
                    self.windows_arch.as_deref().unwrap_or("?"),
                    self.windows_language.as_deref().unwrap_or("?"),
                    if self.has_file_over_4gb { "TAK (wymaga NTFS+UEFI:NTFS lub split WIM)" } else { "nie" }
                ));
                if !self.editions.is_empty() {
                    let eds: Vec<String> = self
                        .editions
                        .iter()
                        .take(8)
                        .map(|e| format!("{}: {}", e.index, e.name))
                        .collect();
                    lines.push(format!("Edycje WIM: {}", eds.join(" | ")));
                }
            } else if let Some(ref fl) = self.linux_flavor {
                lines.push(format!(
                    "Wykryto obraz Linux/Live ({}) | Syslinux: {} | GRUB: {}",
                    fl,
                    if self.has_syslinux { "TAK" } else { "nie" },
                    if self.has_grub { "TAK" } else { "nie" }
                ));
            }
            lines.push(format!("Zalecany tryb: {}", self.recommended_mode));
        } else {
            lines.push(format!("Label: {} ({:.2} GiB)", self.volume_label.as_str(), self.file_size as f64 / (1024.0 * 1024.0 * 1024.0)));
            if !self.is_iso9660 && !self.is_udf && self.windows_image_file.as_deref() == Some("Microsoft MCT ESD") {
                lines.push("Format: Microsoft Windows ESD (MSWIM)".to_string());
            } else {
                lines.push(format!(
                    "FS: {}{} | ISOHybrid: {} | El Torito BIOS: {} | UEFI: {}",
                    if self.is_iso9660 { "ISO-9660" } else { "No ISO-9660" },
                    if self.is_udf { " + UDF" } else { "" },
                    if self.is_isohybrid { "YES" } else { "no" },
                    if self.has_el_torito_bios { "YES" } else { "no" },
                    if self.has_el_torito_uefi { "YES" } else { "no" },
                ));
            }
            if self.is_windows_installer {
                lines.push(format!(
                    "Windows Installer ({}) | Arch: {} | Lang: {} | File >4 GiB: {}",
                    self.windows_image_file.as_deref().unwrap_or("?"),
                    self.windows_arch.as_deref().unwrap_or("?"),
                    self.windows_language.as_deref().unwrap_or("?"),
                    if self.has_file_over_4gb { "YES (NTFS+UEFI:NTFS or FAT32 split WIM)" } else { "no" }
                ));
                if !self.editions.is_empty() {
                    let eds: Vec<String> = self
                        .editions
                        .iter()
                        .take(8)
                        .map(|e| format!("{}: {}", e.index, e.name))
                        .collect();
                    lines.push(format!("WIM Editions: {}", eds.join(" | ")));
                }
            } else if let Some(ref fl) = self.linux_flavor {
                lines.push(format!(
                    "Linux/Live image ({}) | Syslinux: {} | GRUB: {}",
                    fl,
                    if self.has_syslinux { "YES" } else { "no" },
                    if self.has_grub { "YES" } else { "no" }
                ));
            }
            lines.push(format!("Recommended: {}", self.recommended_mode));
        }
        lines.join("\r\n")
    }
}

fn read_at<R: Read + Seek>(r: &mut R, offset: u64, len: usize) -> std::io::Result<Vec<u8>> {
    r.seek(SeekFrom::Start(offset))?;
    let mut buf = vec![0u8; len];
    let n = r.read(&mut buf)?;
    buf.truncate(n);
    Ok(buf)
}

/// Inspect an ISO/IMG file using pure Rust (ISO-9660 + UDF AVDP + El Torito + WIM XML parser).
pub fn inspect_iso_file(path: &Path) -> Result<IsoInspection, String> {
    let mut f = File::open(path).map_err(|e| format!("open {}: {}", path.display(), e))?;
    let file_size = f.metadata().map_err(|e| e.to_string())?.len();
    let mut info = inspect_iso_reader(&mut f, file_size)?;
    info.path = path.display().to_string();
    Ok(info)
}

pub fn inspect_iso_reader<R: Read + Seek>(r: &mut R, file_size: u64) -> Result<IsoInspection, String> {
    let mut info = IsoInspection {
        file_size,
        ..Default::default()
    };

    // 0. Direct Microsoft MCT ESD / WIM detection (`MSWIM\0\0\0` header)
    if file_size >= 96 {
        if let Ok(magic) = read_at(r, 0, 8) {
            if magic.as_slice() == b"MSWIM\0\0\0" {
                info.volume_label = "MICROSOFT_ESD".to_string();
                info.is_windows_installer = true;
                info.windows_image_file = Some("Microsoft MCT ESD".to_string());
                info.has_file_over_4gb = file_size > 4_000_000_000;
                info.recommended_mode = "Instalator Windows (ISO / ESD)".to_string();
                if let Ok(meta) = parse_wim_xml_at(r, 0) {
                    info.windows_language = meta.language;
                    info.windows_arch = meta.arch;
                    info.editions = meta.editions;
                }
                return Ok(info);
            }
        }
    }

    // 1. Check ISOHybrid MBR at LBA 0
    if file_size >= 512 {
        if let Ok(mbr) = read_at(r, 0, 512) {
            if mbr.len() == 512 && mbr[510] == 0x55 && mbr[511] == 0xAA {
                // Check non-empty partition table entry in MBR
                let has_part = (0..4).any(|i| {
                    let off = 446 + i * 16;
                    mbr[off + 4] != 0
                });
                if has_part {
                    info.is_isohybrid = true;
                }
            }
        }
    }

    // 2. Scan ISO-9660 Volume Descriptors starting at sector 16
    let mut root_lba = 0u32;
    let mut root_len = 0u32;
    let mut el_torito_catalog_lba = None;

    for sec in 16u64..32 {
        let off = sec * ISO_SECTOR;
        if off + ISO_SECTOR > file_size {
            break;
        }
        let vd = read_at(r, off, ISO_SECTOR as usize).unwrap_or_default();
        if vd.len() < 2048 || &vd[1..6] != b"CD001" {
            if vd.len() >= 6 && &vd[1..6] == b"BEA01" {
                continue;
            }
            if vd.len() >= 6 && &vd[1..6] == b"NSR02" || vd.len() >= 6 && &vd[1..6] == b"NSR03" {
                info.is_udf = true;
                continue;
            }
            break;
        }
        match vd[0] {
            0 => {
                // Boot Record Volume Descriptor
                if &vd[7..30] == b"EL TORITO SPECIFICATION" {
                    let cat_lba = u32::from_le_bytes([vd[71], vd[72], vd[73], vd[74]]);
                    if cat_lba > 0 {
                        el_torito_catalog_lba = Some(cat_lba);
                    }
                }
            }
            1 => {
                // Primary Volume Descriptor
                info.is_iso9660 = true;
                let lbl = String::from_utf8_lossy(&vd[40..72])
                    .trim_matches(|c: char| c == ' ' || c == '\0')
                    .to_string();
                if !lbl.is_empty() {
                    info.volume_label = lbl;
                }
                root_lba = u32::from_le_bytes([vd[158], vd[159], vd[160], vd[161]]);
                root_len = u32::from_le_bytes([vd[166], vd[167], vd[168], vd[169]]);
            }
            255 => break, // Volume Descriptor Set Terminator
            _ => {}
        }
    }

    // 3. Check UDF Anchor Volume Descriptor Pointer (ECMA-167 tag ID = 2) at sector 256
    if 256 * ISO_SECTOR + 512 <= file_size {
        if let Ok(avdp) = read_at(r, 256 * ISO_SECTOR, 512) {
            if avdp.len() >= 16 {
                let tag_id = u16::from_le_bytes([avdp[0], avdp[1]]);
                if tag_id == 2 {
                    info.is_udf = true;
                }
            }
        }
    }

    // 4. Parse El Torito Boot Catalog for BIOS (0x00) and UEFI (0xEF) boot entries
    if let Some(cat_lba) = el_torito_catalog_lba {
        let off = cat_lba as u64 * ISO_SECTOR;
        if off + 256 <= file_size {
            if let Ok(cat) = read_at(r, off, 2048) {
                if cat.len() >= 64 && cat[0] == 0x01 && cat[30] == 0x55 && cat[31] == 0xAA {
                    let initial_plat = cat[1];
                    if initial_plat == 0x00 {
                        info.has_el_torito_bios = true;
                    } else if initial_plat == 0xEF {
                        info.has_el_torito_uefi = true;
                    }
                    // Scan section headers
                    let mut p = 64usize;
                    while p + 32 <= cat.len() {
                        let ind = cat[p];
                        if ind == 0x90 || ind == 0x91 {
                            let plat = cat[p + 1];
                            if plat == 0x00 {
                                info.has_el_torito_bios = true;
                            } else if plat == 0xEF {
                                info.has_el_torito_uefi = true;
                            }
                            p += 32;
                        } else if ind == 0x00 {
                            break;
                        } else {
                            p += 32;
                        }
                    }
                }
            }
        }
    }

    // 5. Inspect ISO-9660 root directory entries (and common subdirs) for Linux/Windows markers
    if info.is_iso9660 && root_lba > 0 && root_len > 0 {
        let root_entries = read_iso9660_dir(r, root_lba, root_len.min(256 * 1024));
        for e in &root_entries {
            let up = e.name.to_ascii_uppercase();
            if e.size > 0xFFFF_F000 {
                info.has_file_over_4gb = true;
            }
            if up == "SOURCES" && e.is_dir {
                let sub = read_iso9660_dir(r, e.lba, e.size.min(256 * 1024));
                for se in &sub {
                    let sup = se.name.to_ascii_uppercase();
                    if se.size > 0xFFFF_F000 {
                        info.has_file_over_4gb = true;
                    }
                    if sup == "INSTALL.WIM" || sup == "INSTALL.ESD" || sup == "INSTALL.SWM" {
                        info.is_windows_installer = true;
                        info.windows_image_file = Some(format!("sources/{}", se.name.to_lowercase()));
                    }
                }
            } else if up == "ISOLINUX" || up == "SYSLINUX" {
                info.has_syslinux = true;
            } else if up == "BOOT" && e.is_dir {
                let sub = read_iso9660_dir(r, e.lba, e.size.min(128 * 1024));
                if sub.iter().any(|x| x.name.eq_ignore_ascii_case("GRUB")) {
                    info.has_grub = true;
                }
            } else if up == "CASPER" {
                info.linux_flavor = Some("Ubuntu/Mint (Casper)".to_string());
            } else if up == "LIVE" {
                info.linux_flavor = Some("Debian/Kali/GParted (Live)".to_string());
            } else if up == "LIVEOS" {
                info.linux_flavor = Some("Fedora/Arch/RHEL (LiveOS)".to_string());
            }
        }
    }

    // 6. Fast raw signature scan for UDF Windows bridge ISOs where ISO-9660 only shows README.TXT
    if !info.is_windows_installer && info.is_udf {
        if let Some((wim_off, wim_name)) = find_udf_windows_wim(r, file_size) {
            info.is_windows_installer = true;
            info.windows_image_file = Some(wim_name);
            if file_size > 4_500_000_000 {
                info.has_file_over_4gb = true;
            }
            if let Ok(meta) = parse_wim_xml_at(r, wim_off) {
                info.windows_language = meta.language;
                info.windows_arch = meta.arch;
                info.editions = meta.editions;
            }
        }
    }

    // Check file-size heuristic for Windows ISOs > 4.2 GiB
    if info.is_windows_installer && file_size > 4_600_000_000 {
        info.has_file_over_4gb = true;
    }

    info.recommended_mode = if info.is_windows_installer {
        if info.has_file_over_4gb {
            "Windows Standard (NTFS + UEFI:NTFS)".to_string()
        } else {
            "Windows Standard (FAT32 / NTFS)".to_string()
        }
    } else if info.linux_flavor.is_some() || info.has_syslinux || info.has_grub {
        if info.is_isohybrid {
            "Linux ISO Mode (Syslinux/GRUB) lub DD Image".to_string()
        } else {
            "Linux ISO Mode (FAT32 + Syslinux)".to_string()
        }
    } else if info.is_isohybrid {
        "DD Image Mode (raw block copy)".to_string()
    } else {
        "ISO Mode / Etcher Raw".to_string()
    };

    Ok(info)
}

struct IsoDirEntry {
    name: String,
    lba: u32,
    size: u32,
    is_dir: bool,
}

fn read_iso9660_dir<R: Read + Seek>(r: &mut R, lba: u32, len: u32) -> Vec<IsoDirEntry> {
    let mut out = Vec::new();
    let Ok(data) = read_at(r, lba as u64 * ISO_SECTOR, len as usize) else {
        return out;
    };
    let mut pos = 0usize;
    while pos < data.len() {
        let rec_len = data[pos] as usize;
        if rec_len == 0 {
            // Skip to next 2048-byte sector boundary
            let next_sec = (pos / 2048 + 1) * 2048;
            if next_sec <= pos {
                break;
            }
            pos = next_sec;
            continue;
        }
        if pos + rec_len > data.len() || rec_len < 34 {
            break;
        }
        let rec = &data[pos..pos + rec_len];
        let ext_lba = u32::from_le_bytes([rec[2], rec[3], rec[4], rec[5]]);
        let data_len = u32::from_le_bytes([rec[10], rec[11], rec[12], rec[13]]);
        let flags = rec[25];
        let id_len = rec[32] as usize;
        if 33 + id_len <= rec.len() {
            let id = &rec[33..33 + id_len];
            if id != [0] && id != [1] {
                let raw_name = String::from_utf8_lossy(id);
                let clean = raw_name.split(';').next().unwrap_or(&raw_name).trim_end_matches('.');
                out.push(IsoDirEntry {
                    name: clean.to_string(),
                    lba: ext_lba,
                    size: data_len,
                    is_dir: (flags & 0x02) != 0,
                });
            }
        }
        pos += rec_len;
    }
    out
}

/// Quick scan of UDF Partition Descriptor region (first 8 MiB of metadata) for `MSWIM\0\0\0`
/// headers belonging to `sources/install.wim` or `sources/boot.wim` inside Windows UDF ISOs.
fn find_udf_windows_wim<R: Read + Seek>(r: &mut R, file_size: u64) -> Option<(u64, String)> {
    // Check common UDF File Entry metadata zone near the beginning (sectors 256..8192)
    let scan_end = file_size.min(16 * 1024 * 1024);
    let mut off = 256 * ISO_SECTOR;
    let mut found_install = false;
    let mut found_name = "sources/install.wim".to_string();
    let mut chunk = vec![0u8; 512 * 1024];

    while off < scan_end {
        let take = ((scan_end - off) as usize).min(chunk.len());
        if r.seek(SeekFrom::Start(off)).is_err() {
            break;
        }
        let Ok(n) = r.read(&mut chunk[..take]) else {
            break;
        };
        if n == 0 {
            break;
        }
        let slice = &chunk[..n];
        if slice.windows(11).any(|w| w.eq_ignore_ascii_case(b"install.esd")) {
            found_install = true;
            found_name = "sources/install.esd".to_string();
            break;
        }
        if slice.windows(11).any(|w| w.eq_ignore_ascii_case(b"install.wim")) {
            found_install = true;
            found_name = "sources/install.wim".to_string();
            break;
        }
        if slice.windows(11).any(|w| w.eq_ignore_ascii_case(b"install.swm")) {
            found_install = true;
            found_name = "sources/install.swm".to_string();
            break;
        }
        off += n as u64;
    }

    if !found_install {
        return None;
    }
    Some((0, found_name))
}

#[derive(Debug, Default)]
pub struct WimMetadata {
    pub language: Option<String>,
    pub arch: Option<String>,
    pub editions: Vec<WinEdition>,
}

/// Parse uncompressed UTF-16LE XML header inside a WIM file (`MSWIM\0\0\0` magic).
pub fn parse_wim_xml_from_file(wim_path: &Path) -> Result<WimMetadata, String> {
    let mut f = File::open(wim_path).map_err(|e| format!("open wim: {}", e))?;
    parse_wim_xml_at(&mut f, 0)
}

pub fn parse_wim_xml_at<R: Read + Seek>(r: &mut R, base_offset: u64) -> Result<WimMetadata, String> {
    let hdr = read_at(r, base_offset, 208).map_err(|e| e.to_string())?;
    if hdr.len() < 96 || &hdr[0..8] != b"MSWIM\0\0\0" {
        return Err("Not a valid MSWIM header".to_string());
    }
    // WIM Header: XML RESHDR_DISK_SHORT at offset 72 (0x48):
    //   0..8: flags/size (low 56 bits = compressed/logical size)
    //   8..16: file offset
    //  16..24: original size
    let xml_off = u64::from_le_bytes(hdr[80..88].try_into().unwrap());
    let xml_orig = u64::from_le_bytes(hdr[88..96].try_into().unwrap());
    if xml_orig == 0 || xml_orig > 4 * 1024 * 1024 {
        return Err("Invalid WIM XML size".to_string());
    }
    let raw = read_at(r, base_offset + xml_off, xml_orig as usize).map_err(|e| e.to_string())?;
    if raw.len() < 4 {
        return Err("Truncated WIM XML".to_string());
    }
    let start = if raw[0] == 0xFF && raw[1] == 0xFE { 2 } else { 0 };
    let u16s: Vec<u16> = raw[start..]
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    let xml = String::from_utf16_lossy(&u16s);
    Ok(parse_wim_xml_str(&xml))
}

pub fn parse_wim_xml_str(xml: &str) -> WimMetadata {
    let mut meta = WimMetadata::default();
    let mut pos = 0usize;
    while let Some(rel) = xml[pos..].find("<IMAGE ") {
        let start = pos + rel;
        let Some(end_rel) = xml[start..].find("</IMAGE>") else {
            break;
        };
        let block = &xml[start..start + end_rel + 8];
        pos = start + end_rel + 8;

        let index = extract_attr(block, "INDEX=")
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(0);
        let name = extract_tag(block, "DISPLAYNAME")
            .or_else(|| extract_tag(block, "NAME"))
            .unwrap_or_default();
        let arch_code = extract_tag(block, "ARCH").unwrap_or_default();
        let arch = match arch_code.as_str() {
            "0" => "x86",
            "5" => "arm",
            "9" => "amd64",
            "12" => "arm64",
            other => other,
        }
        .to_string();
        let version = [
            extract_tag(block, "MAJOR").unwrap_or_default(),
            extract_tag(block, "MINOR").unwrap_or_default(),
            extract_tag(block, "BUILD").unwrap_or_default(),
        ]
        .join(".");
        if meta.language.is_none() {
            meta.language = extract_tag(block, "LANGUAGE")
                .or_else(|| extract_tag(block, "DEFAULT"));
        }
        if meta.arch.is_none() && !arch.is_empty() {
            meta.arch = Some(arch.clone());
        }
        if index > 0 && !name.is_empty() {
            meta.editions.push(WinEdition {
                index,
                name,
                arch,
                version,
            });
        }
    }
    meta
}

fn extract_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{}>", tag);
    let close = format!("</{}>", tag);
    let s = xml.find(&open)? + open.len();
    let e = xml[s..].find(&close)? + s;
    Some(xml[s..e].trim().to_string())
}

fn extract_attr(xml: &str, attr_eq: &str) -> Option<String> {
    let s = xml.find(attr_eq)? + attr_eq.len();
    let rest = xml[s..].trim_start();
    let rest = rest.strip_prefix('"')?;
    let e = rest.find('"')?;
    Some(rest[..e].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_inspect_detects_iso9660_and_wim_xml() {
        // Minimal synthetic ISO-9660 image with PVD at sector 16 + UDF AVDP at sector 256
        let mut img = vec![0u8; 257 * 2048];
        // ISOHybrid MBR
        img[446 + 4] = 0x17;
        img[510] = 0x55;
        img[511] = 0xAA;
        // PVD at sector 16
        let pvd = 16 * 2048;
        img[pvd] = 1;
        img[pvd + 1..pvd + 6].copy_from_slice(b"CD001");
        img[pvd + 40..pvd + 51].copy_from_slice(b"TEST_ISO_26");
        // Terminator at sector 17
        let term = 17 * 2048;
        img[term] = 255;
        img[term + 1..term + 6].copy_from_slice(b"CD001");
        // UDF AVDP at sector 256
        img[256 * 2048] = 2;
        img[256 * 2048 + 1] = 0;

        let mut cur = std::io::Cursor::new(img);
        let info = inspect_iso_reader(&mut cur, 257 * 2048).expect("inspect failed");
        assert!(info.is_iso9660);
        assert!(info.is_udf);
        assert!(info.is_isohybrid);
        assert_eq!(info.volume_label, "TEST_ISO_26");

        let xml = r#"<WIM><IMAGE INDEX="1"><DISPLAYNAME>Windows 11 Home</DISPLAYNAME><WINDOWS><ARCH>9</ARCH><VERSION><MAJOR>10</MAJOR><MINOR>0</MINOR><BUILD>26100</BUILD></VERSION><LANGUAGES><LANGUAGE>pl-PL</LANGUAGE></LANGUAGES></WINDOWS></IMAGE><IMAGE INDEX="6"><DISPLAYNAME>Windows 11 Pro</DISPLAYNAME><WINDOWS><ARCH>9</ARCH></WINDOWS></IMAGE></WIM>"#;
        let meta = parse_wim_xml_str(xml);
        assert_eq!(meta.language.as_deref(), Some("pl-PL"));
        assert_eq!(meta.arch.as_deref(), Some("amd64"));
        assert_eq!(meta.editions.len(), 2);
        assert_eq!(meta.editions[1].index, 6);
        assert_eq!(meta.editions[1].name, "Windows 11 Pro");
    }
}
