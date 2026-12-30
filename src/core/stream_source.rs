use base64::Engine;
use bzip2_rs::DecoderReader as Bz2Decoder;
use flate2::read::GzDecoder;
use lzma_rs::{lzma_decompress, xz_decompress};
use ruzstd::StreamingDecoder as ZstdDecoder;
use std::fs::File;
use std::io::{self, BufReader, Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use zip::ZipArchive;

#[derive(Debug, Clone)]
pub enum ImageSource {
    LocalFile(PathBuf),
    HttpUrl {
        url: String,
        username: Option<String>,
        password: Option<String>,
        bearer_token: Option<String>,
    },
    RawDisk {
        disk_number: u32,
        total_bytes: u64,
    },
}

impl ImageSource {
    pub fn display_name(&self) -> String {
        match self {
            ImageSource::LocalFile(p) => p
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| p.display().to_string()),
            ImageSource::HttpUrl { url, .. } => url.clone(),
            ImageSource::RawDisk { disk_number, .. } => format!(r"\\.\PhysicalDrive{}", disk_number),
        }
    }
}

pub struct OpenedStream {
    pub reader: Box<dyn Read + Send>,
    pub expected_bytes: Option<u64>,
    pub detected_format: String,
    pub inner_name: String,
}

fn is_image_ext(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".img")
        || lower.ends_with(".iso")
        || lower.ends_with(".raw")
        || lower.ends_with(".bin")
        || lower.ends_with(".vhd")
        || lower.ends_with(".dmg")
        || lower.ends_with(".dsk")
}

/// Detect compression format from file extension or magic bytes and return a streaming `Read`.
pub fn wrap_decompressor(
    reader: Box<dyn Read + Send>,
    name_hint: &str,
    compressed_len: Option<u64>,
) -> Result<OpenedStream, String> {
    let lower = name_hint.to_ascii_lowercase();
    if lower.ends_with(".gz") || lower.ends_with(".gzip") {
        let inner = name_hint
            .strip_suffix(".gz")
            .or_else(|| name_hint.strip_suffix(".gzip"))
            .unwrap_or(name_hint)
            .to_string();
        return Ok(OpenedStream {
            reader: Box::new(GzDecoder::new(reader)),
            expected_bytes: None,
            detected_format: "GZIP".to_string(),
            inner_name: inner,
        });
    }
    if lower.ends_with(".bz2") || lower.ends_with(".bzip2") {
        let inner = name_hint
            .strip_suffix(".bz2")
            .or_else(|| name_hint.strip_suffix(".bzip2"))
            .unwrap_or(name_hint)
            .to_string();
        return Ok(OpenedStream {
            reader: Box::new(Bz2Decoder::new(reader)),
            expected_bytes: None,
            detected_format: "BZIP2".to_string(),
            inner_name: inner,
        });
    }
    if lower.ends_with(".zst") || lower.ends_with(".zstd") {
        let inner = name_hint
            .strip_suffix(".zst")
            .or_else(|| name_hint.strip_suffix(".zstd"))
            .unwrap_or(name_hint)
            .to_string();
        let dec = ZstdDecoder::new(reader)
            .map_err(|e| format!("ZSTD decoder init failed: {}", e))?;
        return Ok(OpenedStream {
            reader: Box::new(dec),
            expected_bytes: None,
            detected_format: "ZSTD".to_string(),
            inner_name: inner,
        });
    }
    if lower.ends_with(".xz") {
        let inner = name_hint.strip_suffix(".xz").unwrap_or(name_hint).to_string();
        let mut br = BufReader::with_capacity(256 * 1024, reader);
        let (tx, rx) = std::sync::mpsc::sync_channel::<io::Result<Vec<u8>>>(8);
        std::thread::spawn(move || {
            let mut pipe_w = ChannelWriter { tx };
            let res = xz_decompress(&mut br, &mut pipe_w);
            if let Err(e) = res {
                let _ = pipe_w
                    .tx
                    .send(Err(io::Error::new(io::ErrorKind::InvalidData, e.to_string())));
            }
        });
        return Ok(OpenedStream {
            reader: Box::new(ChannelReader { rx, buf: Vec::new(), pos: 0 }),
            expected_bytes: None,
            detected_format: "XZ".to_string(),
            inner_name: inner,
        });
    }
    if lower.ends_with(".lzma") {
        let inner = name_hint
            .strip_suffix(".lzma")
            .unwrap_or(name_hint)
            .to_string();
        let mut br = BufReader::with_capacity(256 * 1024, reader);
        let (tx, rx) = std::sync::mpsc::sync_channel::<io::Result<Vec<u8>>>(8);
        std::thread::spawn(move || {
            let mut pipe_w = ChannelWriter { tx };
            let res = lzma_decompress(&mut br, &mut pipe_w);
            if let Err(e) = res {
                let _ = pipe_w
                    .tx
                    .send(Err(io::Error::new(io::ErrorKind::InvalidData, e.to_string())));
            }
        });
        return Ok(OpenedStream {
            reader: Box::new(ChannelReader { rx, buf: Vec::new(), pos: 0 }),
            expected_bytes: None,
            detected_format: "LZMA".to_string(),
            inner_name: inner,
        });
    }

    Ok(OpenedStream {
        reader,
        expected_bytes: compressed_len,
        detected_format: "RAW".to_string(),
        inner_name: name_hint.to_string(),
    })
}

fn open_zip_image_file(path: &Path) -> Result<OpenedStream, String> {
    let f = File::open(path).map_err(|e| format!("open {}: {}", path.display(), e))?;
    let mut archive =
        ZipArchive::new(f).map_err(|e| format!("invalid zip {}: {}", path.display(), e))?;

    // Auto-select the largest image entry inside the ZIP (preferring .img/.iso/.raw/.bin)
    let mut best_img: Option<(usize, u64, String)> = None;
    let mut best_any: Option<(usize, u64, String)> = None;
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| format!("zip entry error: {}", e))?;
        if entry.is_dir() {
            continue;
        }
        let sz = entry.size();
        let nm = entry.name().to_string();
        if is_image_ext(&nm) {
            if best_img.as_ref().map(|b| sz > b.1).unwrap_or(true) {
                best_img = Some((i, sz, nm.clone()));
            }
        }
        if best_any.as_ref().map(|b| sz > b.1).unwrap_or(true) {
            best_any = Some((i, sz, nm));
        }
    }
    let (idx, size, name) = best_img
        .or(best_any)
        .ok_or_else(|| "ZIP archive contains no files".to_string())?;

    // Stream entry out through a bounded channel so OwnedZipEntry stays safely on its reader thread
    let path_owned = path.to_path_buf();
    let (tx, rx) = std::sync::mpsc::sync_channel::<io::Result<Vec<u8>>>(8);
    std::thread::spawn(move || {
        let res = (|| -> io::Result<()> {
            let f = File::open(&path_owned)?;
            let mut arch = ZipArchive::new(f)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
            let mut entry = arch
                .by_index(idx)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
            let mut buf = vec![0u8; 256 * 1024];
            loop {
                let n = entry.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                if tx.send(Ok(buf[..n].to_vec())).is_err() {
                    break;
                }
            }
            Ok(())
        })();
        if let Err(e) = res {
            let _ = tx.send(Err(e));
        }
    });

    Ok(OpenedStream {
        reader: Box::new(ChannelReader {
            rx,
            buf: Vec::new(),
            pos: 0,
        }),
        expected_bytes: Some(size),
        detected_format: "ZIP".to_string(),
        inner_name: name,
    })
}

/// Probe a remote HTTP/HTTPS URL to determine whether the server demands authentication (HTTP 401/407).
/// Uses HEAD first, falling back to a 1-byte Range GET when servers reject HEAD.
pub fn probe_url_requires_auth(url: &str) -> Result<bool, String> {
    let trimmed = url.trim();
    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        return Err("URL musi zaczynać się od http:// lub https://".to_string());
    }
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(12))
        .timeout_read(std::time::Duration::from_secs(12))
        .build();
    let ua = "OmniFlash/1.4 (https://github.com/iokime/omniflash)";

    match agent.head(trimmed).set("User-Agent", ua).call() {
        Ok(_) => return Ok(false),
        Err(ureq::Error::Status(401 | 407, _)) => return Ok(true),
        Err(ureq::Error::Status(403 | 405 | 501, _)) => {
            // Server does not allow HEAD; retry with a 1-byte Range GET below.
        }
        Err(ureq::Error::Status(code, _)) => {
            return Err(format!("Serwer odpowiedział kodem HTTP {} dla {}", code, trimmed));
        }
        Err(e) => {
            return Err(format!("Nie udało się sprawdzić adresu {}: {}", trimmed, e));
        }
    }

    match agent
        .get(trimmed)
        .set("User-Agent", ua)
        .set("Range", "bytes=0-0")
        .call()
    {
        Ok(_) => Ok(false),
        Err(ureq::Error::Status(401 | 407, _)) => Ok(true),
        Err(ureq::Error::Status(code, _)) => {
            Err(format!("Serwer odpowiedział kodem HTTP {} dla {}", code, trimmed))
        }
        Err(e) => Err(format!("Nie udało się sprawdzić adresu {}: {}", trimmed, e)),
    }
}

pub fn open_image_source(source: &ImageSource) -> Result<OpenedStream, String> {
    match source {
        ImageSource::LocalFile(path) => {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            if name.to_ascii_lowercase().ends_with(".zip") {
                return open_zip_image_file(path);
            }
            let f = File::open(path).map_err(|e| format!("open {}: {}", path.display(), e))?;
            let len = f.metadata().ok().map(|m| m.len());
            wrap_decompressor(Box::new(BufReader::with_capacity(1024 * 1024, f)), &name, len)
        }
        ImageSource::HttpUrl {
            url,
            username,
            password,
            bearer_token,
        } => {
            let agent = ureq::AgentBuilder::new()
                .timeout_connect(std::time::Duration::from_secs(30))
                .build();
            let mut req = agent
                .get(url)
                .set("User-Agent", "OmniFlash/1.0 (https://github.com/iokime/omniflash)");
            if let Some(tok) = bearer_token.as_deref().filter(|s| !s.trim().is_empty()) {
                req = req.set("Authorization", &format!("Bearer {}", tok.trim()));
            } else if let Some(user) = username.as_deref().filter(|s| !s.is_empty()) {
                let creds = format!("{}:{}", user, password.as_deref().unwrap_or(""));
                let encoded = base64::engine::general_purpose::STANDARD.encode(creds.as_bytes());
                req = req.set("Authorization", &format!("Basic {}", encoded));
            }
            let resp = req
                .call()
                .map_err(|e| format!("HTTP request failed for {}: {}", url, e))?;
            let content_len = resp
                .header("Content-Length")
                .and_then(|v| v.parse::<u64>().ok());
            let clean_url = url.split('?').next().unwrap_or(url);
            let name = clean_url.rsplit('/').next().unwrap_or("remote.img").to_string();
            let reader: Box<dyn Read + Send> = Box::new(resp.into_reader());
            if name.to_ascii_lowercase().ends_with(".zip") {
                // Download zip to temp file for seekable ZipArchive access
                let tmp = std::env::temp_dir().join(format!(
                    "omniflash-url-{}.zip",
                    std::process::id()
                ));
                let mut f = File::create(&tmp).map_err(|e| format!("tmp zip: {}", e))?;
                let mut r = reader;
                io::copy(&mut r, &mut f).map_err(|e| format!("download zip: {}", e))?;
                return open_zip_image_file(&tmp);
            }
            wrap_decompressor(reader, &name, content_len)
        }
        ImageSource::RawDisk {
            disk_number,
            total_bytes,
        } => {
            let disk = Arc::new(super::raw_io::RawDisk::open_read(*disk_number)?);
            let reader = RawDiskStreamReader {
                disk,
                offset: 0,
                limit: *total_bytes,
                aligned: super::raw_io::AlignedBuffer::new(4 * 1024 * 1024)?,
                pos_in_buf: 0,
                valid_in_buf: 0,
            };
            Ok(OpenedStream {
                reader: Box::new(reader),
                expected_bytes: Some(*total_bytes),
                detected_format: "DISK_CLONE".to_string(),
                inner_name: format!("PhysicalDrive{}", disk_number),
            })
        }
    }
}

struct RawDiskStreamReader {
    disk: Arc<super::raw_io::RawDisk>,
    offset: u64,
    limit: u64,
    aligned: super::raw_io::AlignedBuffer,
    pos_in_buf: usize,
    valid_in_buf: usize,
}

impl Read for RawDiskStreamReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.pos_in_buf >= self.valid_in_buf {
            if self.offset >= self.limit {
                return Ok(0);
            }
            let remaining = self.limit - self.offset;
            let raw_want = (remaining as usize).min(self.aligned.len());
            let aligned_want = raw_want
                .div_ceil(super::raw_io::ALIGN_BYTES)
                .max(1)
                * super::raw_io::ALIGN_BYTES;
            let read_len = aligned_want.min(self.aligned.len());
            let got = self
                .disk
                .read_aligned_at(self.offset, &mut self.aligned.as_mut_slice()[..read_len])
                .map_err(|e| io::Error::new(io::ErrorKind::Other, e))?;
            if got == 0 {
                return Ok(0);
            }
            let logical = got.min(remaining as usize);
            self.offset += logical as u64;
            self.pos_in_buf = 0;
            self.valid_in_buf = logical;
        }
        let avail = self.valid_in_buf - self.pos_in_buf;
        let take = avail.min(out.len());
        out[..take].copy_from_slice(
            &self.aligned.as_slice()[self.pos_in_buf..self.pos_in_buf + take],
        );
        self.pos_in_buf += take;
        Ok(take)
    }
}

struct ChannelWriter {
    tx: std::sync::mpsc::SyncSender<io::Result<Vec<u8>>>,
}

impl io::Write for ChannelWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        self.tx
            .send(Ok(buf.to_vec()))
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "reader closed"))?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct ChannelReader {
    rx: std::sync::mpsc::Receiver<io::Result<Vec<u8>>>,
    buf: Vec<u8>,
    pos: usize,
}

impl Read for ChannelReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while self.pos >= self.buf.len() {
            match self.rx.recv() {
                Ok(Ok(chunk)) => {
                    self.buf = chunk;
                    self.pos = 0;
                }
                Ok(Err(e)) => return Err(e),
                Err(_) => return Ok(0),
            }
        }
        let take = (self.buf.len() - self.pos).min(out.len());
        out[..take].copy_from_slice(&self.buf[self.pos..self.pos + take]);
        self.pos += take;
        Ok(take)
    }
}

/// Helper used by tests to decompress a byte slice with auto-detected format.
#[allow(dead_code)]
pub fn decompress_bytes_for_test(data: Vec<u8>, name_hint: &str) -> Result<Vec<u8>, String> {
    let mut opened = wrap_decompressor(Box::new(Cursor::new(data)), name_hint, None)?;
    let mut out = Vec::new();
    opened
        .reader
        .read_to_end(&mut out)
        .map_err(|e| format!("decompress error: {}", e))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::io::Write;

    #[test]
    fn archive_streaming_gzip_and_xz_roundtrip() {
        let payload: Vec<u8> = (0..100_000u32).map(|i| (i.wrapping_mul(31) & 0xFF) as u8).collect();

        // GZIP
        let mut gz_buf = Vec::new();
        {
            let mut enc = GzEncoder::new(&mut gz_buf, Compression::fast());
            enc.write_all(&payload).unwrap();
            enc.finish().unwrap();
        }
        let dec_gz = decompress_bytes_for_test(gz_buf, "test.img.gz").expect("gz failed");
        assert_eq!(dec_gz, payload);

        // XZ
        let mut xz_buf = Vec::new();
        lzma_rs::xz_compress(&mut Cursor::new(&payload), &mut xz_buf).expect("xz compress");
        let dec_xz = decompress_bytes_for_test(xz_buf, "test.img.xz").expect("xz failed");
        assert_eq!(dec_xz, payload);
    }
}
