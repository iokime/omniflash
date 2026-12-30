use flate2::write::GzEncoder;
use flate2::Compression;
use sha2::{Digest, Sha256};
use std::env;
use std::fs::{self, File};
use std::io::{self, Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const VENTOY_ZIP_URL: &str =
    "https://github.com/ventoy/Ventoy/releases/download/v1.1.19/ventoy-1.1.19-windows.zip";
const VENTOY_ZIP_SHA256: &str =
    "08c5b2ffabcb81da89eb24fc3607842cb58ada3ee67579f16682208aef685b00";

const SYSLINUX_ZIP_URL: &str =
    "https://mirrors.edge.kernel.org/pub/linux/utils/boot/syslinux/syslinux-6.03.zip";
const SYSLINUX_ZIP_SHA256: &str =
    "16e61397b9c2d7e347bb09fd92af2bd635ee9063a8676a68dadbf5fc3aa088d9";

const RUFUS_RAW_BASE: &str = "https://raw.githubusercontent.com/pbatard/rufus/master";
const FIDO_URL: &str = "https://raw.githubusercontent.com/pbatard/Fido/master/Fido.ps1";

const FREEDOS_FILES: &[&str] = &[
    "KERNEL.SYS",
    "COMMAND.COM",
    "KEYB.EXE",
    "DISPLAY.EXE",
    "MODE.COM",
    "EGA.CPX",
    "KEYBOARD.SYS",
    "KEYBRD2.SYS",
    "KEYBRD3.SYS",
    "KEYBRD4.SYS",
];

const MS_SYS_HEADERS: &[(&str, &str)] = &[
    ("mbr_win7.h", "mbr_win7.bin"),
    ("mbr_syslinux.h", "mbr_syslinux.bin"),
    ("mbr_gpt_syslinux.h", "mbr_gpt_syslinux.bin"),
    ("mbr_reactos.h", "mbr_reactos.bin"),
    ("br_fat32fd_0x52.h", "br_fat32fd_0x52.bin"),
    ("br_fat32nt_0x52.h", "br_fat32nt_0x52.bin"),
    ("br_ntfs_0x54.h", "br_ntfs_0x54.bin"),
];

fn find_rc_exe() -> Option<PathBuf> {
    if let Some(rc_env) = env::var_os("RC") {
        let p = PathBuf::from(rc_env);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Some(path_var) = env::var_os("PATH") {
        for dir in env::split_paths(&path_var) {
            let candidate = dir.join("rc.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    for root in &[
        r"C:\Program Files (x86)\Windows Kits\10\bin",
        r"C:\Program Files\Windows Kits\10\bin",
    ] {
        let root_path = Path::new(root);
        let Ok(entries) = fs::read_dir(root_path) else {
            continue;
        };
        let mut versions: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        versions.sort();
        versions.reverse();
        for ver_dir in versions {
            for arch in ["x64", "x86"] {
                let candidate = ver_dir.join(arch).join("rc.exe");
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    hex::encode(h.finalize())
}

fn download_cached(
    cache_dir: &Path,
    cache_name: &str,
    url: &str,
    expected_sha256: Option<&str>,
) -> Vec<u8> {
    let cached_path = cache_dir.join(cache_name);
    if cached_path.is_file() {
        let data = fs::read(&cached_path)
            .unwrap_or_else(|e| panic!("failed reading cache {}: {}", cached_path.display(), e));
        if let Some(expected) = expected_sha256 {
            let actual = sha256_hex(&data);
            if actual.eq_ignore_ascii_case(expected) {
                return data;
            }
            println!(
                "cargo:warning=Cache hash mismatch for {} ({}), re-downloading",
                cache_name, actual
            );
        } else {
            return data;
        }
    }

    println!("cargo:warning=Downloading {} ...", url);
    let agent = ureq::AgentBuilder::new()
        .timeout(std::time::Duration::from_secs(180))
        .build();
    let resp = agent
        .get(url)
        .set("User-Agent", "OmniFlash-Build/1.0")
        .call()
        .unwrap_or_else(|e| panic!("failed downloading {}: {}", url, e));
    let mut data = Vec::new();
    resp.into_reader()
        .read_to_end(&mut data)
        .unwrap_or_else(|e| panic!("failed reading response body from {}: {}", url, e));

    if let Some(expected) = expected_sha256 {
        let actual = sha256_hex(&data);
        assert!(
            actual.eq_ignore_ascii_case(expected),
            "SHA-256 mismatch for {}: expected {}, got {}",
            url,
            expected,
            actual
        );
    }

    if let Some(parent) = cached_path.parent() {
        fs::create_dir_all(parent).ok();
    }
    fs::write(&cached_path, &data)
        .unwrap_or_else(|e| panic!("failed writing cache {}: {}", cached_path.display(), e));
    data
}

fn parse_c_byte_array(header_text: &str) -> Vec<u8> {
    let start = header_text
        .find('{')
        .expect("missing '{' in ms-sys header");
    let end = header_text[start..]
        .find('}')
        .map(|i| start + i)
        .expect("missing '}' in ms-sys header");
    let body = &header_text[start + 1..end];

    let mut bytes = Vec::new();
    let mut in_block_comment = false;
    for raw_line in body.lines() {
        let mut line = raw_line;
        if let Some(idx) = line.find("//") {
            line = &line[..idx];
        }
        let chars: Vec<char> = line.chars().collect();
        let mut cleaned = String::with_capacity(line.len());
        let mut i = 0;
        while i < chars.len() {
            if in_block_comment {
                if i + 1 < chars.len() && chars[i] == '*' && chars[i + 1] == '/' {
                    in_block_comment = false;
                    i += 2;
                } else {
                    i += 1;
                }
            } else if i + 1 < chars.len() && chars[i] == '/' && chars[i + 1] == '*' {
                in_block_comment = true;
                i += 2;
            } else {
                cleaned.push(chars[i]);
                i += 1;
            }
        }
        for tok in cleaned.split(',') {
            let t = tok.trim();
            if t.is_empty() {
                continue;
            }
            if let Some(hex_part) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
                let val = u8::from_str_radix(hex_part.trim(), 16)
                    .unwrap_or_else(|e| panic!("invalid hex byte '{}': {}", t, e));
                bytes.push(val);
            } else {
                let val = t
                    .parse::<u8>()
                    .unwrap_or_else(|e| panic!("invalid decimal byte '{}': {}", t, e));
                bytes.push(val);
            }
        }
    }
    assert!(!bytes.is_empty(), "parsed zero bytes from C header");
    bytes
}

fn repack_ventoy_bundle(zip_bytes: &[u8], out_path: &Path) {
    let mut archive =
        ZipArchive::new(Cursor::new(zip_bytes)).expect("invalid ventoy windows zip");
    let out_file = File::create(out_path).expect("failed creating ventoy_bundle.zip");
    let mut writer = ZipWriter::new(out_file);

    let mut written = 0usize;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).expect("zip entry read error");
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().replace('\\', "/");
        // Strip leading "ventoy-1.1.19/"
        let rel = match name.split_once('/') {
            Some((_, r)) => r,
            None => name.as_str(),
        };

        let mapped_name: Option<String> = match rel {
            "altexe/Ventoy2Disk_X64.exe" => Some("Ventoy2Disk.exe".to_string()),
            "altexe/VentoyPlugson_X64.exe" => Some("VentoyPlugson.exe".to_string()),
            "VentoyVlnk.exe" => Some("VentoyVlnk.exe".to_string()),
            "boot/boot.img" => Some("boot/boot.img".to_string()),
            "boot/core.img.xz" => Some("boot/core.img.xz".to_string()),
            "ventoy/version" => Some("ventoy/version".to_string()),
            "ventoy/ventoy.disk.img.xz" => Some("ventoy/ventoy.disk.img.xz".to_string()),
            "ventoy/ventoy_4k.disk.img.xz" => Some("ventoy/ventoy_4k.disk.img.xz".to_string()),
            "ventoy/plugson.tar.xz" => Some("ventoy/plugson.tar.xz".to_string()),
            "ventoy/languages.json" => Some("ventoy/languages.json".to_string()),
            _ if rel.starts_with("plugin/ventoy/") => Some(rel.to_string()),
            _ => None,
        };

        if let Some(target_name) = mapped_name {
            let mut buf = Vec::new();
            entry.read_to_end(&mut buf).expect("failed reading ventoy entry");
            let method = if target_name.ends_with(".xz") || target_name.ends_with(".png") {
                CompressionMethod::Stored
            } else {
                CompressionMethod::Deflated
            };
            let opts = SimpleFileOptions::default().compression_method(method);
            writer
                .start_file(&target_name, opts)
                .expect("failed starting ventoy bundle entry");
            writer.write_all(&buf).expect("failed writing ventoy bundle entry");
            written += 1;
        }
    }

    writer.finish().expect("failed finishing ventoy_bundle.zip");
    assert!(
        written >= 10,
        "unexpectedly few entries in ventoy_bundle.zip: {}",
        written
    );
}

fn repack_syslinux_bundle(zip_bytes: &[u8], out_path: &Path) {
    let want: &[(&str, &str)] = &[
        ("bios/win64/syslinux64.exe", "syslinux64.exe"),
        ("bios/mbr/mbr.bin", "mbr.bin"),
        ("bios/mbr/gptmbr.bin", "gptmbr.bin"),
        ("bios/com32/elflink/ldlinux/ldlinux.c32", "ldlinux.c32"),
        ("bios/com32/lib/libcom32.c32", "libcom32.c32"),
        ("bios/com32/libutil/libutil.c32", "libutil.c32"),
        ("bios/com32/mboot/mboot.c32", "mboot.c32"),
        ("bios/com32/menu/menu.c32", "menu.c32"),
        ("bios/com32/menu/vesamenu.c32", "vesamenu.c32"),
    ];
    let mut archive = ZipArchive::new(Cursor::new(zip_bytes)).expect("invalid syslinux zip");
    let out_file = File::create(out_path).expect("failed creating syslinux_bundle.zip");
    let mut writer = ZipWriter::new(out_file);
    let mut found = 0usize;

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).expect("syslinux entry read error");
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().replace('\\', "/");
        let rel = if name.starts_with("bios/") {
            name.as_str()
        } else {
            match name.split_once('/') {
                Some((_, r)) => r,
                None => name.as_str(),
            }
        };
        if let Some((_, target_name)) = want.iter().find(|(src, _)| *src == rel) {
            let mut buf = Vec::new();
            entry
                .read_to_end(&mut buf)
                .expect("failed reading syslinux entry");
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            writer
                .start_file(*target_name, opts)
                .expect("failed starting syslinux bundle entry");
            writer
                .write_all(&buf)
                .expect("failed writing syslinux bundle entry");
            found += 1;
        }
    }

    writer.finish().expect("failed finishing syslinux_bundle.zip");
    assert_eq!(
        found,
        want.len(),
        "expected {} syslinux files, found {}",
        want.len(),
        found
    );
}

fn build_freedos_bundle(cache_dir: &Path, out_path: &Path) {
    let out_file = File::create(out_path).expect("failed creating freedos_bundle.zip");
    let mut writer = ZipWriter::new(out_file);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    for name in FREEDOS_FILES {
        let url = format!("{}/res/freedos/{}", RUFUS_RAW_BASE, name);
        let data = download_cached(cache_dir, &format!("freedos_{}", name), &url, None);
        writer
            .start_file(*name, opts)
            .expect("failed starting freedos entry");
        writer.write_all(&data).expect("failed writing freedos entry");
    }
    writer.finish().expect("failed finishing freedos_bundle.zip");
}

fn write_gzipped(src: &[u8], out_path: &Path) {
    let f = File::create(out_path)
        .unwrap_or_else(|e| panic!("failed creating {}: {}", out_path.display(), e));
    let mut enc = GzEncoder::new(f, Compression::best());
    enc.write_all(src).expect("gzip write failed");
    enc.finish().expect("gzip finish failed");
}

fn encode_png_rgba(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("png header failed");
        writer.write_image_data(rgba).expect("png write failed");
    }
    out
}

fn render_icon_rgba(size: u32) -> Vec<u8> {
    let s = size as f32;
    let mut buf = vec![0u8; (size * size * 4) as usize];

    for y in 0..size {
        for x in 0..size {
            let u = (x as f32 + 0.5) / s;
            let v = (y as f32 + 0.5) / s;

            // Rounded square badge background
            let rx = (u - 0.5).abs() - 0.34;
            let ry = (v - 0.5).abs() - 0.34;
            let corner_dist = rx.max(0.0).hypot(ry.max(0.0)) + rx.max(ry).min(0.0) - 0.14;

            let idx = ((y * size + x) * 4) as usize;
            if corner_dist > 0.0 {
                continue;
            }
            let alpha = ((-corner_dist) * s * 0.9).clamp(0.0, 1.0);

            // Deep slate-navy to royal teal diagonal gradient
            let t = (u * 0.55 + v * 0.45).clamp(0.0, 1.0);
            let mut r = 14.0 + t * 14.0;
            let mut g = 34.0 + t * 62.0;
            let mut b = 68.0 + t * 92.0;

            // Subtle outer rim highlight
            if corner_dist > -0.035 {
                r += 42.0;
                g += 80.0;
                b += 110.0;
            }

            // USB drive body centered vertically
            let in_cap = u >= 0.34 && u <= 0.66 && v >= 0.15 && v <= 0.30;
            let in_hole_l = u >= 0.40 && u <= 0.46 && v >= 0.19 && v <= 0.26;
            let in_hole_r = u >= 0.54 && u <= 0.60 && v >= 0.19 && v <= 0.26;

            let bx = (u - 0.5).abs() - 0.17;
            let by = (v - 0.57).abs() - 0.21;
            let body_dist = bx.max(0.0).hypot(by.max(0.0)) + bx.max(by).min(0.0) - 0.07;

            if in_cap {
                r = 218.0;
                g = 228.0;
                b = 240.0;
                if in_hole_l || in_hole_r {
                    r = 40.0;
                    g = 58.0;
                    b = 84.0;
                }
            } else if body_dist <= 0.0 {
                // Three horizontal colored bands representing Etcher (cyan), Ventoy (emerald), Rufus (amber)
                if v < 0.48 {
                    r = 46.0;
                    g = 196.0;
                    b = 238.0;
                } else if v < 0.64 {
                    r = 46.0;
                    g = 204.0;
                    b = 132.0;
                } else {
                    r = 246.0;
                    g = 178.0;
                    b = 58.0;
                }
                // Glossy vertical sheen
                let sheen = (1.0 - ((u - 0.38).abs() / 0.14).clamp(0.0, 1.0)) * 34.0;
                r += sheen;
                g += sheen;
                b += sheen;
            }

            // Crisp lightning bolt across center representing fast unified flashing
            let bolt = ((u - (0.56 - (v - 0.38) * 0.42)).abs() < 0.048 && v >= 0.37 && v <= 0.56)
                || ((u - 0.50).abs() < 0.085 && v >= 0.51 && v <= 0.58)
                || ((u - (0.54 - (v - 0.54) * 0.42)).abs() < 0.048 && v >= 0.54 && v <= 0.77);
            if bolt {
                r = 255.0;
                g = 255.0;
                b = 255.0;
            }

            buf[idx] = r.clamp(0.0, 255.0) as u8;
            buf[idx + 1] = g.clamp(0.0, 255.0) as u8;
            buf[idx + 2] = b.clamp(0.0, 255.0) as u8;
            buf[idx + 3] = (alpha * 255.0) as u8;
        }
    }
    buf
}

fn generate_ico(out_path: &Path) {
    let sizes = [16u32, 32, 48, 256];
    let mut pngs: Vec<Vec<u8>> = Vec::with_capacity(sizes.len());
    for &sz in &sizes {
        let rgba = render_icon_rgba(sz);
        pngs.push(encode_png_rgba(sz, sz, &rgba));
    }

    let mut ico = Vec::new();
    // ICONDIR header (6 bytes)
    ico.extend_from_slice(&0u16.to_le_bytes()); // reserved
    ico.extend_from_slice(&1u16.to_le_bytes()); // type = ICO
    ico.extend_from_slice(&(sizes.len() as u16).to_le_bytes());

    let mut offset = 6 + sizes.len() * 16;
    for (i, &sz) in sizes.iter().enumerate() {
        let dim = if sz >= 256 { 0u8 } else { sz as u8 };
        ico.push(dim); // width
        ico.push(dim); // height
        ico.push(0); // color count
        ico.push(0); // reserved
        ico.extend_from_slice(&1u16.to_le_bytes()); // planes
        ico.extend_from_slice(&32u16.to_le_bytes()); // bpp
        ico.extend_from_slice(&(pngs[i].len() as u32).to_le_bytes());
        ico.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += pngs[i].len();
    }
    for p in &pngs {
        ico.extend_from_slice(p);
    }
    fs::write(out_path, ico).expect("failed writing app.ico");
}

fn copy_if_missing_or_changed(src: &Path, dst: &Path) {
    let content = fs::read(src)
        .unwrap_or_else(|e| panic!("failed reading {}: {}", src.display(), e));
    fs::write(dst, content)
        .unwrap_or_else(|e| panic!("failed writing {}: {}", dst.display(), e));
}

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/app.manifest");

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let cache_dir = manifest_dir.join("target").join("bootloader-cache");
    fs::create_dir_all(&cache_dir)?;

    // 1. Download/cache Ventoy v1.1.19 x64 bundle
    let embedded_ventoy = env::var_os("CARGO_FEATURE_EMBEDDED_VENTOY").is_some();
    let ventoy_bundle_out = out_dir.join("ventoy_bundle.zip");
    if embedded_ventoy {
        let ventoy_zip = download_cached(
            &cache_dir,
            "ventoy-1.1.19-windows.zip",
            VENTOY_ZIP_URL,
            Some(VENTOY_ZIP_SHA256),
        );
        repack_ventoy_bundle(&ventoy_zip, &ventoy_bundle_out);
    } else {
        fs::write(&ventoy_bundle_out, b"")?;
    }

    // 2. Download/cache Syslinux 6.03 bundle
    let syslinux_zip = download_cached(
        &cache_dir,
        "syslinux-6.03.zip",
        SYSLINUX_ZIP_URL,
        Some(SYSLINUX_ZIP_SHA256),
    );
    repack_syslinux_bundle(&syslinux_zip, &out_dir.join("syslinux_bundle.zip"));

    // 3. Download/cache Rufus UEFI:NTFS, Grub4DOS, GRUB2, FreeDOS, ms-sys headers, Fido.ps1
    let uefi_ntfs = download_cached(
        &cache_dir,
        "uefi-ntfs.img",
        &format!("{}/res/uefi/uefi-ntfs.img", RUFUS_RAW_BASE),
        None,
    );
    write_gzipped(&uefi_ntfs, &out_dir.join("uefi_ntfs.img.gz"));

    let grldr_mbr = download_cached(
        &cache_dir,
        "grldr.mbr",
        &format!("{}/res/grub/grldr.mbr", RUFUS_RAW_BASE),
        None,
    );
    fs::write(out_dir.join("grldr.mbr"), grldr_mbr)?;

    let grub2_boot = download_cached(
        &cache_dir,
        "grub2_boot.img",
        &format!("{}/res/grub2/boot.img", RUFUS_RAW_BASE),
        None,
    );
    fs::write(out_dir.join("grub2_boot.img"), grub2_boot)?;

    let grub2_core = download_cached(
        &cache_dir,
        "grub2_core.img",
        &format!("{}/res/grub2/core.img", RUFUS_RAW_BASE),
        None,
    );
    write_gzipped(&grub2_core, &out_dir.join("grub2_core.img.gz"));

    build_freedos_bundle(&cache_dir, &out_dir.join("freedos_bundle.zip"));

    for (hdr_name, bin_name) in MS_SYS_HEADERS {
        let raw = download_cached(
            &cache_dir,
            &format!("mssys_{}", hdr_name),
            &format!("{}/src/ms-sys/inc/{}", RUFUS_RAW_BASE, hdr_name),
            None,
        );
        let text = String::from_utf8(raw).expect("ms-sys header not utf8");
        let parsed = parse_c_byte_array(&text);
        fs::write(out_dir.join(bin_name), parsed)?;
    }

    let fido = download_cached(&cache_dir, "Fido.ps1", FIDO_URL, None);
    fs::write(out_dir.join("Fido.ps1"), fido)?;

    // 4. Generate icon + compile Windows resource script (app.ico + app.manifest + VERSIONINFO)
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_os == "windows" {
        let rc_dir = out_dir.join("winres");
        fs::create_dir_all(&rc_dir)?;
        let ico_path = rc_dir.join("app.ico");
        let manifest_dst = rc_dir.join("app.manifest");
        let rc_dst = rc_dir.join("app.rc");
        let res_path = rc_dir.join("app.res");

        generate_ico(&ico_path);
        copy_if_missing_or_changed(
            &manifest_dir.join("assets").join("app.manifest"),
            &manifest_dst,
        );
        copy_if_missing_or_changed(&manifest_dir.join("assets").join("app.rc"), &rc_dst);

        let rc_exe = find_rc_exe()
            .expect("rc.exe not found in PATH or Windows Kits\\10\\bin");
        let status = Command::new(&rc_exe)
            .arg("/nologo")
            .arg("/fo")
            .arg(&res_path)
            .arg(&rc_dst)
            .status()
            .unwrap_or_else(|e| panic!("failed running {}: {}", rc_exe.display(), e));
        assert!(
            status.success() && res_path.is_file(),
            "rc.exe failed compiling {}",
            rc_dst.display()
        );
        if target_env == "msvc" {
            println!("cargo:rustc-link-arg-bin=omniflash={}", res_path.display());
        }
    }

    Ok(())
}
