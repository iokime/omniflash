use std::collections::HashMap;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{
    CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, GetDiskFreeSpaceExW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::Ioctl::{
    DISK_GEOMETRY_EX, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, IOCTL_STORAGE_QUERY_PROPERTY,
    PropertyStandardQuery, STORAGE_DEVICE_DESCRIPTOR, STORAGE_PROPERTY_QUERY,
};
use windows_sys::Win32::System::IO::DeviceIoControl;

use super::disks::{enumerate_disks, format_bytes, to_wide, DiskInfo};

const IOCTL_STORAGE_PREDICT_FAILURE: u32 = 0x002D_1100;
const SMART_GET_VERSION: u32 = 0x0007_4080;
const SMART_RCV_DRIVE_DATA: u32 = 0x0007_C088;

const PROP_STORAGE_ADAPTER: u32 = 1;
const PROP_ACCESS_ALIGNMENT: u32 = 6;
const PROP_SEEK_PENALTY: u32 = 7;
const PROP_TRIM: u32 = 8;
const PROP_ADAPTER_PROTOCOL: u32 = 49;
const PROP_DEVICE_PROTOCOL: u32 = 50;
const PROP_ADAPTER_TEMP: u32 = 54;
const PROP_DEVICE_TEMP: u32 = 55;

const PROTOCOL_TYPE_NVME: u32 = 3;
const NVME_DATA_TYPE_IDENTIFY: u32 = 1;
const NVME_DATA_TYPE_LOG_PAGE: u32 = 2;
const NVME_LOG_PAGE_HEALTH_INFO: u32 = 0x02;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmartHealth {
    Good(Option<u8>),
    Caution,
    Bad,
    Unknown,
}

impl SmartHealth {
    pub fn label(self, is_pl: bool) -> String {
        match self {
            SmartHealth::Good(Some(pct)) => {
                if is_pl {
                    format!("DOBRY ({}%)", pct)
                } else {
                    format!("GOOD ({}%)", pct)
                }
            }
            SmartHealth::Good(None) => {
                if is_pl {
                    "DOBRY".to_string()
                } else {
                    "GOOD".to_string()
                }
            }
            SmartHealth::Caution => {
                if is_pl {
                    "UWAGA".to_string()
                } else {
                    "CAUTION".to_string()
                }
            }
            SmartHealth::Bad => {
                if is_pl {
                    "ZŁY".to_string()
                } else {
                    "BAD".to_string()
                }
            }
            SmartHealth::Unknown => {
                if is_pl {
                    "BRAK SMART".to_string()
                } else {
                    "NO SMART".to_string()
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct SmartAttributeRow {
    pub id: String,
    pub name: String,
    pub current: String,
    pub worst: String,
    pub threshold: String,
    pub raw_value: String,
    pub status: &'static str, // "OK" | "WARN" | "BAD" | "INFO"
}

#[derive(Debug, Clone)]
pub struct DiskSmartReport {
    pub disk_number: u32,
    pub device_path: String,
    pub model: String,
    pub serial: String,
    pub firmware: String,
    pub bus_type: String,
    pub interface_standard: String,
    pub media_type: String,
    pub rotation_rate: Option<u16>,
    pub size_bytes: u64,
    pub logical_sector: u32,
    pub physical_sector: u32,
    pub max_transfer_bytes: Option<u32>,
    pub drive_letters: Vec<String>,
    pub filesystems: Vec<String>,
    pub free_bytes: Option<u64>,
    pub total_volume_bytes: Option<u64>,
    pub partition_style: String,
    pub is_system: bool,
    pub health: SmartHealth,
    pub health_pct: Option<u8>,
    pub temp_c: Option<i32>,
    pub temp_warn_c: Option<i32>,
    pub temp_crit_c: Option<i32>,
    pub temp_sensors_c: Vec<i32>,
    pub power_on_hours: Option<u64>,
    pub power_cycles: Option<u64>,
    pub unsafe_shutdowns: Option<u64>,
    pub total_read_bytes: Option<u128>,
    pub total_write_bytes: Option<u128>,
    pub host_read_cmds: Option<u128>,
    pub host_write_cmds: Option<u128>,
    pub media_errors: Option<u64>,
    pub available_spare_pct: Option<u8>,
    pub available_spare_thresh_pct: Option<u8>,
    pub critical_warning: Option<u8>,
    pub features: Vec<String>,
    pub smart_source: String,
    pub attributes: Vec<SmartAttributeRow>,
    pub notes: Vec<String>,
}

impl DiskSmartReport {
    pub fn format_table_text(&self, is_pl: bool) -> String {
        let mut lines = Vec::new();
        if self.attributes.is_empty() {
            if is_pl {
                lines.push("Brak tabeli atrybutów S.M.A.R.T. dla tego kontrolera / nośnika.".to_string());
                lines.push("Szczegóły urządzenia i magistrali powyżej pobrano przez Windows Storage IOCTL.".to_string());
            } else {
                lines.push("No S.M.A.R.T. attribute table exposed by this controller / media.".to_string());
                lines.push("Device & bus metadata above were queried via Windows Storage IOCTL.".to_string());
            }
            for n in &self.notes {
                lines.push(format!("  • {}", n));
            }
            return lines.join("\r\n");
        }

        if is_pl {
            lines.push(format!(
                "{:<4} {:<36} {:>7} {:>7} {:>7} {:>16}  {}",
                "ID", "Atrybut", "Bież.", "Najg.", "Próg", "Wartość surowa", "Stan"
            ));
        } else {
            lines.push(format!(
                "{:<4} {:<36} {:>7} {:>7} {:>7} {:>16}  {}",
                "ID", "Attribute", "Cur", "Worst", "Thresh", "Raw Value", "State"
            ));
        }
        lines.push("─".repeat(92));
        for a in &self.attributes {
            let mut nm = a.name.clone();
            if nm.chars().count() > 36 {
                nm = nm.chars().take(35).collect::<String>() + "…";
            }
            lines.push(format!(
                "{:<4} {:<36} {:>7} {:>7} {:>7} {:>16}  {}",
                a.id, nm, a.current, a.worst, a.threshold, a.raw_value, a.status
            ));
        }
        if !self.temp_sensors_c.is_empty() {
            let sens: Vec<String> = self
                .temp_sensors_c
                .iter()
                .enumerate()
                .map(|(i, t)| format!("S{}: {} °C", i + 1, t))
                .collect();
            lines.push(String::new());
            lines.push(format!(
                "{} {}",
                if is_pl { "Czujniki temp.:" } else { "Temp sensors:" },
                sens.join("  ·  ")
            ));
        }
        for n in &self.notes {
            lines.push(format!("• {}", n));
        }
        lines.join("\r\n")
    }

    pub fn format_full_report(&self, is_pl: bool) -> String {
        let mut out = Vec::new();
        out.push(format!(
            "=== Disk {} — {} ({}) ===",
            self.disk_number,
            self.model,
            format_bytes(self.size_bytes)
        ));
        out.push(format!(
            "{}: {} | {}: {} | {}: {}",
            if is_pl { "Stan" } else { "Health" },
            self.health.label(is_pl),
            if is_pl { "Temperatura" } else { "Temperature" },
            self.temp_c
                .map(|t| format!("{} °C", t))
                .unwrap_or_else(|| "—".to_string()),
            if is_pl { "Źródło" } else { "Source" },
            self.smart_source
        ));
        out.push(format!(
            "Firmware: {} | S/N: {} | Bus: {} ({}) | Media: {}",
            if self.firmware.is_empty() { "—" } else { &self.firmware },
            if self.serial.is_empty() { "—" } else { &self.serial },
            self.bus_type,
            self.interface_standard,
            self.media_type
        ));
        out.push(format!(
            "{}: {} B / {} B | {}: {} | {}: {}",
            if is_pl { "Sektory L/P" } else { "Sectors L/P" },
            self.logical_sector,
            self.physical_sector,
            if is_pl { "Styl" } else { "Style" },
            self.partition_style,
            if is_pl { "Woluminy" } else { "Volumes" },
            if self.drive_letters.is_empty() {
                "—".to_string()
            } else {
                self.drive_letters.join(", ")
            }
        ));
        if let (Some(free), Some(tot)) = (self.free_bytes, self.total_volume_bytes) {
            out.push(format!(
                "{}: {} / {}",
                if is_pl { "Wolne miejsce" } else { "Free space" },
                format_bytes(free),
                format_bytes(tot)
            ));
        }
        if !self.features.is_empty() {
            out.push(format!(
                "{}: {}",
                if is_pl { "Funkcje" } else { "Features" },
                self.features.join(", ")
            ));
        }
        let mut counters = Vec::new();
        if let Some(poh) = self.power_on_hours {
            counters.push(format!("POH: {} h", poh));
        }
        if let Some(pc) = self.power_cycles {
            counters.push(format!("Power Cycles: {}", pc));
        }
        if let Some(r) = self.total_read_bytes {
            counters.push(format!("Reads: {}", format_bytes_u128(r)));
        }
        if let Some(w) = self.total_write_bytes {
            counters.push(format!("Writes (TBW): {}", format_bytes_u128(w)));
        }
        if let Some(us) = self.unsafe_shutdowns {
            counters.push(format!("Unsafe Shutdowns: {}", us));
        }
        if let Some(me) = self.media_errors {
            counters.push(format!("Media Errors: {}", me));
        }
        if !counters.is_empty() {
            out.push(counters.join(" | "));
        }
        out.push(String::new());
        out.push(self.format_table_text(is_pl));
        out.join("\r\n")
    }
}

pub fn format_bytes_u128(bytes: u128) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    const TIB: f64 = GIB * 1024.0;
    let b = bytes as f64;
    if b >= TIB {
        format!("{:.2} TiB", b / TIB)
    } else if b >= GIB {
        format!("{:.1} GiB", b / GIB)
    } else if b >= MIB {
        format!("{:.1} MiB", b / MIB)
    } else if b >= KIB {
        format!("{:.1} KiB", b / KIB)
    } else {
        format!("{} B", bytes)
    }
}

pub fn format_decimal_tb(bytes: u128) -> String {
    let b = bytes as f64;
    if b >= 1e12 {
        format!("{:.2} TB", b / 1e12)
    } else if b >= 1e9 {
        format!("{:.1} GB", b / 1e9)
    } else if b >= 1e6 {
        format!("{:.1} MB", b / 1e6)
    } else {
        format!("{} B", bytes)
    }
}

fn read_cstr(buf: &[u8], off: u32) -> String {
    let i = off as usize;
    if i == 0 || i >= buf.len() {
        return String::new();
    }
    let slice = &buf[i..];
    let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    String::from_utf8_lossy(&slice[..end]).trim().to_string()
}

fn read_ascii_trimmed(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .trim_matches(|c: char| c == ' ' || c == '\0' || c.is_control())
        .trim()
        .to_string()
}

fn read_ata_string(bytes: &[u8]) -> String {
    let mut swapped = vec![0u8; bytes.len()];
    for i in (0..bytes.len()).step_by(2) {
        if i + 1 < bytes.len() {
            swapped[i] = bytes[i + 1];
            swapped[i + 1] = bytes[i];
        } else {
            swapped[i] = bytes[i];
        }
    }
    read_ascii_trimmed(&swapped)
}

fn u16_le(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}

fn u32_le(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

fn u128_le(b: &[u8], off: usize) -> u128 {
    let mut arr = [0u8; 16];
    arr.copy_from_slice(&b[off..off + 16]);
    u128::from_le_bytes(arr)
}

fn kelvin_to_c(k: u16) -> Option<i32> {
    if k == 0 || k > 600 {
        None
    } else {
        Some(k as i32 - 273)
    }
}

fn open_disk_best_access(disk_number: u32) -> Result<(HANDLE, bool), String> {
    let path = format!(r"\\.\PhysicalDrive{}", disk_number);
    let wide = to_wide(&path);
    for (access, is_rw) in [
        (GENERIC_READ | GENERIC_WRITE, true),
        (GENERIC_READ, false),
        (0u32, false),
    ] {
        let h = unsafe {
            CreateFileW(
                wide.as_ptr(),
                access,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null(),
                OPEN_EXISTING,
                0,
                null_mut(),
            )
        };
        if h != INVALID_HANDLE_VALUE {
            return Ok((h, is_rw));
        }
    }
    Err(format!("Nie można otworzyć {}", path))
}

fn query_storage_property(h: HANDLE, property_id: u32, out_len: usize) -> Option<Vec<u8>> {
    let mut q: STORAGE_PROPERTY_QUERY = unsafe { zeroed() };
    q.PropertyId = property_id as i32;
    q.QueryType = PropertyStandardQuery;
    let mut out = vec![0u8; out_len];
    let mut ret = 0u32;
    let ok = unsafe {
        DeviceIoControl(
            h,
            IOCTL_STORAGE_QUERY_PROPERTY,
            &q as *const _ as *const _,
            size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            out.as_mut_ptr() as *mut _,
            out.len() as u32,
            &mut ret,
            null_mut(),
        )
    };
    if ok != 0 && ret >= 8 {
        out.truncate(ret as usize);
        Some(out)
    } else {
        None
    }
}

/// Exact winioctl.h ABI layout:
///   0..4:  PropertyId (u32)
///   4..8:  QueryType (u32 = 0)
///   8..48: STORAGE_PROTOCOL_SPECIFIC_DATA (40 bytes)
///   48..:  payload buffer
fn query_protocol_specific(
    h: HANDLE,
    property_id: u32,
    protocol_type: u32,
    data_type: u32,
    req_value: u32,
    sub_value: u32,
    data_len: usize,
) -> Option<Vec<u8>> {
    let header_len = 48usize;
    let total_len = header_len + data_len;
    let mut buf = vec![0u8; total_len];
    buf[0..4].copy_from_slice(&property_id.to_le_bytes());
    buf[4..8].copy_from_slice(&0u32.to_le_bytes()); // PropertyStandardQuery
    buf[8..12].copy_from_slice(&protocol_type.to_le_bytes());
    buf[12..16].copy_from_slice(&data_type.to_le_bytes());
    buf[16..20].copy_from_slice(&req_value.to_le_bytes());
    buf[20..24].copy_from_slice(&sub_value.to_le_bytes());
    buf[24..28].copy_from_slice(&40u32.to_le_bytes()); // ProtocolDataOffset
    buf[28..32].copy_from_slice(&(data_len as u32).to_le_bytes()); // ProtocolDataLength

    let mut ret = 0u32;
    let ok = unsafe {
        DeviceIoControl(
            h,
            IOCTL_STORAGE_QUERY_PROPERTY,
            buf.as_ptr() as *const _,
            buf.len() as u32,
            buf.as_mut_ptr() as *mut _,
            buf.len() as u32,
            &mut ret,
            null_mut(),
        )
    };
    if ok == 0 || (ret as usize) < header_len {
        return None;
    }
    let ret_usize = ret as usize;
    let data_off = u32_le(&buf, 24) as usize;
    let actual_len = u32_le(&buf, 28) as usize;
    if actual_len == 0 {
        return None;
    }
    let start = 8usize.saturating_add(data_off);
    let end = start.saturating_add(actual_len);
    if start >= ret_usize || end > ret_usize {
        return None;
    }
    Some(buf[start..end].to_vec())
}

#[derive(Default)]
pub struct NvmeIdentifyInfo {
    serial: String,
    model: String,
    firmware: String,
    nvme_version: String,
    wctemp_c: Option<i32>,
    cctemp_c: Option<i32>,
    features: Vec<String>,
}

pub fn parse_nvme_identify(data: &[u8]) -> Option<NvmeIdentifyInfo> {
    if data.len() < 528 {
        return None;
    }
    let serial = read_ascii_trimmed(&data[4..24]);
    let model = read_ascii_trimmed(&data[24..64]);
    let firmware = read_ascii_trimmed(&data[64..72]);
    let ver = u32_le(data, 80);
    let nvme_version = if ver != 0 {
        let maj = (ver >> 16) & 0xFFFF;
        let min = (ver >> 8) & 0xFF;
        let ter = ver & 0xFF;
        if ter != 0 {
            format!("NVMe {}.{}.{}", maj, min, ter)
        } else {
            format!("NVMe {}.{}", maj, min)
        }
    } else {
        "NVMe".to_string()
    };

    let mut features = Vec::new();
    let oacs = u16_le(data, 256);
    if oacs & (1 << 1) != 0 {
        features.push("FormatNVM".to_string());
    }
    if oacs & (1 << 3) != 0 {
        features.push("NS-Mgmt".to_string());
    }
    if oacs & (1 << 4) != 0 {
        features.push("Self-Test".to_string());
    }
    if u32_le(data, 328) & 0x07 != 0 {
        features.push("Sanitize".to_string());
    }
    let oncs = u16_le(data, 520);
    if oncs & (1 << 2) != 0 {
        features.push("TRIM/DSM".to_string());
    }
    if oncs & (1 << 3) != 0 {
        features.push("WriteZeroes".to_string());
    }
    if data[525] & 0x01 != 0 {
        features.push("VWC".to_string());
    }

    Some(NvmeIdentifyInfo {
        serial,
        model,
        firmware,
        nvme_version,
        wctemp_c: kelvin_to_c(u16_le(data, 266)),
        cctemp_c: kelvin_to_c(u16_le(data, 268)),
        features,
    })
}

pub fn apply_nvme_health_log(data: &[u8], report: &mut DiskSmartReport, is_pl: bool) -> bool {
    if data.len() < 216 {
        return false;
    }
    let cw = data[0];
    let temp_k = u16_le(data, 1);
    let temp_c = kelvin_to_c(temp_k);
    let spare = data[3];
    let spare_thr = data[4];
    let pct_used = data[5];
    let units_read = u128_le(data, 32);
    let units_written = u128_le(data, 48);
    let host_r = u128_le(data, 64);
    let host_w = u128_le(data, 80);
    let busy_min = u128_le(data, 96);
    let power_cycles = u128_le(data, 112);
    let poh = u128_le(data, 128);
    let unsafe_sd = u128_le(data, 144);
    let media_err = u128_le(data, 160);
    let err_log = u128_le(data, 176);
    let warn_t = u32_le(data, 192);
    let crit_t = u32_le(data, 196);

    let mut sensors = Vec::new();
    for i in 0..8 {
        if let Some(sc) = kelvin_to_c(u16_le(data, 200 + i * 2)) {
            sensors.push(sc);
        }
    }

    let health_pct = 100u8.saturating_sub(pct_used);
    report.critical_warning = Some(cw);
    report.available_spare_pct = Some(spare);
    report.available_spare_thresh_pct = Some(spare_thr);
    report.health_pct = Some(health_pct);
    if temp_c.is_some() {
        report.temp_c = temp_c;
    }
    report.temp_sensors_c = sensors;
    report.total_read_bytes = Some(units_read.saturating_mul(512_000));
    report.total_write_bytes = Some(units_written.saturating_mul(512_000));
    report.host_read_cmds = Some(host_r);
    report.host_write_cmds = Some(host_w);
    report.power_cycles = Some(power_cycles.min(u64::MAX as u128) as u64);
    report.power_on_hours = Some(poh.min(u64::MAX as u128) as u64);
    report.unsafe_shutdowns = Some(unsafe_sd.min(u64::MAX as u128) as u64);
    report.media_errors = Some(media_err.min(u64::MAX as u128) as u64);

    let temp_val = report.temp_c.unwrap_or(0);
    report.health = if cw != 0 || spare < spare_thr || health_pct <= 10 {
        SmartHealth::Bad
    } else if media_err > 0 || health_pct <= 20 || temp_val >= 70 {
        SmartHealth::Caution
    } else {
        SmartHealth::Good(Some(health_pct))
    };

    let bytes_r = units_read.saturating_mul(512_000);
    let bytes_w = units_written.saturating_mul(512_000);
    let row = |id: &str, name_pl: &str, name_en: &str, raw: String, status: &'static str| {
        SmartAttributeRow {
            id: id.to_string(),
            name: if is_pl { name_pl } else { name_en }.to_string(),
            current: "—".to_string(),
            worst: "—".to_string(),
            threshold: "—".to_string(),
            raw_value: raw,
            status,
        }
    };

    report.attributes = vec![
        row(
            "01",
            "Ostrzeżenie krytyczne (Critical Warning)",
            "Critical Warning",
            format!("0x{:02X}", cw),
            if cw == 0 { "OK" } else { "BAD" },
        ),
        row(
            "02",
            "Temperatura kompozytowa",
            "Composite Temperature",
            temp_c.map(|t| format!("{} °C", t)).unwrap_or_else(|| "—".into()),
            if temp_val >= 75 {
                "BAD"
            } else if temp_val >= 65 {
                "WARN"
            } else {
                "OK"
            },
        ),
        row(
            "03",
            "Dostępna przestrzeń zapasowa",
            "Available Spare",
            format!("{}%", spare),
            if spare < spare_thr { "BAD" } else { "OK" },
        ),
        row(
            "04",
            "Próg przestrzeni zapasowej",
            "Available Spare Threshold",
            format!("{}%", spare_thr),
            "INFO",
        ),
        row(
            "05",
            "Zużycie procentowe (Percentage Used)",
            "Percentage Used",
            format!("{}%", pct_used),
            if pct_used >= 90 {
                "BAD"
            } else if pct_used >= 80 {
                "WARN"
            } else {
                "OK"
            },
        ),
        row(
            "06",
            "Jednostki odczytane (Host Reads)",
            "Data Units Read",
            format_decimal_tb(bytes_r),
            "INFO",
        ),
        row(
            "07",
            "Jednostki zapisane (TBW)",
            "Data Units Written (TBW)",
            format_decimal_tb(bytes_w),
            "INFO",
        ),
        row(
            "08",
            "Polecenia odczytu hosta",
            "Host Read Commands",
            format_grouped_u128(host_r),
            "INFO",
        ),
        row(
            "09",
            "Polecenia zapisu hosta",
            "Host Write Commands",
            format_grouped_u128(host_w),
            "INFO",
        ),
        row(
            "0A",
            "Czas zajętości kontrolera",
            "Controller Busy Time",
            format!("{} min", busy_min),
            "INFO",
        ),
        row(
            "0B",
            "Liczba cykli zasilania",
            "Power Cycles",
            format_grouped_u128(power_cycles),
            "INFO",
        ),
        row(
            "0C",
            "Czas pracy (Power-On Hours)",
            "Power-On Hours",
            format!("{} h", poh),
            "INFO",
        ),
        row(
            "0D",
            "Niebezpieczne wyłączenia",
            "Unsafe Shutdowns",
            format_grouped_u128(unsafe_sd),
            if unsafe_sd > 0 { "INFO" } else { "OK" },
        ),
        row(
            "0E",
            "Błędy nośnika i integralności danych",
            "Media & Data Integrity Errors",
            format_grouped_u128(media_err),
            if media_err == 0 { "OK" } else { "WARN" },
        ),
        row(
            "0F",
            "Wpisy w dzienniku błędów",
            "Error Information Log Entries",
            format_grouped_u128(err_log),
            if err_log == 0 { "OK" } else { "INFO" },
        ),
        row(
            "10",
            "Czas temp. ostrzegawczej",
            "Warning Composite Temp. Time",
            format!("{} min", warn_t),
            if warn_t == 0 { "OK" } else { "WARN" },
        ),
        row(
            "11",
            "Czas temp. krytycznej",
            "Critical Composite Temp. Time",
            format!("{} min", crit_t),
            if crit_t == 0 { "OK" } else { "BAD" },
        ),
    ];
    true
}

fn format_grouped_u128(v: u128) -> String {
    let s = v.to_string();
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, &b) in bytes.iter().enumerate() {
        if i > 0 && (bytes.len() - i) % 3 == 0 {
            out.push(' ');
        }
        out.push(b as char);
    }
    out
}

fn ata_attr_name(id: u8, is_pl: bool) -> &'static str {
    match id {
        0x01 => if is_pl { "Błędy odczytu (Read Error Rate)" } else { "Read Error Rate" },
        0x03 => if is_pl { "Czas rozruchu talerzy (Spin-Up)" } else { "Spin-Up Time" },
        0x04 => if is_pl { "Liczba uruchomień/zatrzymań" } else { "Start/Stop Count" },
        0x05 => if is_pl { "Realokowane sektory (Reallocated)" } else { "Reallocated Sectors Count" },
        0x07 => if is_pl { "Błędy pozycjonowania (Seek Error)" } else { "Seek Error Rate" },
        0x09 => if is_pl { "Czas pracy (Power-On Hours)" } else { "Power-On Hours" },
        0x0A => if is_pl { "Ponowne próby rozruchu" } else { "Spin Retry Count" },
        0x0C => if is_pl { "Liczba cykli zasilania" } else { "Power Cycle Count" },
        0xAA => if is_pl { "Dostępne bloki zapasowe" } else { "Available Reserved Space" },
        0xAB => if is_pl { "Błędy programowania SSD" } else { "SSD Program Fail Count" },
        0xAC => if is_pl { "Błędy kasowania SSD" } else { "SSD Erase Fail Count" },
        0xAD => if is_pl { "Zużycie pamięci NAND (Wear)" } else { "SSD Wear Leveling Count" },
        0xAE => if is_pl { "Nagłe utraty zasilania" } else { "Unexpected Power Loss" },
        0xB1 => if is_pl { "Zakres zużycia (Wear Range)" } else { "Wear Range Delta" },
        0xB4 => if is_pl { "Nieużyte bloki zapasowe" } else { "Unused Reserved Block Count" },
        0xBB => if is_pl { "Zgłoszone błędy nienaprawialne" } else { "Reported Uncorrectable Errors" },
        0xBC => if is_pl { "Limit czasu poleceń" } else { "Command Timeout" },
        0xBE => if is_pl { "Temperatura przepływu powietrza" } else { "Airflow Temperature" },
        0xC0 => if is_pl { "Awaryjne parkowania głowicy" } else { "Power-Off Retract Count" },
        0xC2 => if is_pl { "Temperatura" } else { "Temperature" },
        0xC4 => if is_pl { "Zdarzenia realokacji" } else { "Reallocation Event Count" },
        0xC5 => if is_pl { "Sektory niestabilne (Pending)" } else { "Current Pending Sector Count" },
        0xC6 => if is_pl { "Sektory nienaprawialne (Offline)" } else { "Offline Uncorrectable" },
        0xC7 => if is_pl { "Błędy CRC interfejsu UltraDMA" } else { "UltraDMA CRC Error Count" },
        0xE7 => if is_pl { "Pozostałe życie SSD (SSD Life Left)" } else { "SSD Life Left" },
        0xE8 => if is_pl { "Pozostała przestrzeń zapasowa" } else { "Endurance Remaining" },
        0xE9 => if is_pl { "Wskaźnik zużycia nośnika" } else { "Media Wearout Indicator" },
        0xF1 => if is_pl { "Łączne zapisy hosta (LBAs)" } else { "Total LBAs Written" },
        0xF2 => if is_pl { "Łączne odczyty hosta (LBAs)" } else { "Total LBAs Read" },
        _ => if is_pl { "Atrybut producenta" } else { "Vendor Specific" },
    }
}

pub fn parse_ata_smart_pages(
    attrs_page: &[u8],
    thresh_page: Option<&[u8]>,
    predict_failure: bool,
    report: &mut DiskSmartReport,
    is_pl: bool,
) -> bool {
    if attrs_page.len() < 362 {
        return false;
    }
    let mut thresholds = HashMap::new();
    if let Some(tp) = thresh_page {
        if tp.len() >= 362 {
            for i in 0..30 {
                let base = 2 + i * 12;
                let id = tp[base];
                if id != 0 {
                    thresholds.insert(id, tp[base + 1]);
                }
            }
        }
    }

    let mut rows = Vec::new();
    let mut any_bad = predict_failure;
    let mut any_warn = false;
    let mut life_pct: Option<u8> = None;

    for i in 0..30 {
        let base = 2 + i * 12;
        let id = attrs_page[base];
        if id == 0 {
            continue;
        }
        let flags = u16_le(attrs_page, base + 1);
        let pre_fail = (flags & 1) != 0;
        let cur = attrs_page[base + 3];
        let worst = attrs_page[base + 4];
        let mut raw_arr = [0u8; 8];
        raw_arr[..6].copy_from_slice(&attrs_page[base + 5..base + 11]);
        let raw = u64::from_le_bytes(raw_arr);
        let thr = thresholds.get(&id).copied().unwrap_or(0);

        let mut status = "OK";
        if pre_fail && thr > 0 && cur <= thr {
            status = "BAD";
            any_bad = true;
        }

        let raw_disp = match id {
            0x09 => {
                let hours = raw & 0xFFFF_FFFF;
                report.power_on_hours = Some(hours);
                format!("{} h", hours)
            }
            0x0C => {
                report.power_cycles = Some(raw);
                raw.to_string()
            }
            0xC2 | 0xBE => {
                let t = (raw & 0xFF) as i32;
                if (1..=120).contains(&t) {
                    if report.temp_c.is_none() || id == 0xC2 {
                        report.temp_c = Some(t);
                    }
                    if t >= 65 {
                        status = "WARN";
                        any_warn = true;
                    }
                    format!("{} °C", t)
                } else {
                    raw.to_string()
                }
            }
            0x05 | 0xC5 | 0xC6 => {
                if raw > 0 {
                    status = "WARN";
                    any_warn = true;
                    report.media_errors = Some(report.media_errors.unwrap_or(0) + raw);
                }
                raw.to_string()
            }
            0xE7 => {
                let p = cur.min(100);
                life_pct = Some(p);
                if p <= 10 {
                    status = "BAD";
                    any_bad = true;
                } else if p <= 20 {
                    status = "WARN";
                    any_warn = true;
                }
                format!("{}%", p)
            }
            0xF1 => {
                let bytes = (raw as u128) * 512;
                report.total_write_bytes = Some(bytes);
                format_decimal_tb(bytes)
            }
            0xF2 => {
                let bytes = (raw as u128) * 512;
                report.total_read_bytes = Some(bytes);
                format_decimal_tb(bytes)
            }
            _ => format!("{} (0x{:X})", raw, raw),
        };

        rows.push(SmartAttributeRow {
            id: format!("{:02X}", id),
            name: ata_attr_name(id, is_pl).to_string(),
            current: cur.to_string(),
            worst: worst.to_string(),
            threshold: thr.to_string(),
            raw_value: raw_disp,
            status,
        });
    }

    if rows.is_empty() {
        return false;
    }
    report.health_pct = life_pct;
    report.health = if any_bad {
        SmartHealth::Bad
    } else if any_warn {
        SmartHealth::Caution
    } else {
        SmartHealth::Good(life_pct)
    };
    report.attributes = rows;
    true
}

fn smart_rcv_drive_data(h: HANDLE, disk_number: u32, cmd: u8, feature: u8, cyl_low: u8, cyl_high: u8) -> Option<Vec<u8>> {
    let mut in_buf = [0u8; 33];
    in_buf[0..4].copy_from_slice(&512u32.to_le_bytes());
    in_buf[4] = feature;
    in_buf[5] = 1; // sector count
    in_buf[6] = 1; // sector number
    in_buf[7] = cyl_low;
    in_buf[8] = cyl_high;
    in_buf[9] = 0xA0 | (((disk_number & 1) as u8) << 4);
    in_buf[10] = cmd;
    in_buf[12] = disk_number as u8;

    let mut out_buf = vec![0u8; 528];
    let mut ret = 0u32;
    let ok = unsafe {
        DeviceIoControl(
            h,
            SMART_RCV_DRIVE_DATA,
            in_buf.as_ptr() as *const _,
            in_buf.len() as u32,
            out_buf.as_mut_ptr() as *mut _,
            out_buf.len() as u32,
            &mut ret,
            null_mut(),
        )
    };
    if ok != 0 && ret >= 528 {
        Some(out_buf[16..528].to_vec())
    } else {
        None
    }
}

fn query_volume_space(drive_letters: &[String]) -> (Option<u64>, Option<u64>) {
    let mut total = 0u64;
    let mut free = 0u64;
    let mut any = false;
    for dl in drive_letters {
        let root = format!(r"{}\", dl.trim_end_matches('\\'));
        let w = to_wide(&root);
        let mut f_avail = 0u64;
        let mut t_bytes = 0u64;
        let mut f_tot = 0u64;
        let ok = unsafe {
            GetDiskFreeSpaceExW(w.as_ptr(), &mut f_avail, &mut t_bytes, &mut f_tot)
        };
        if ok != 0 {
            any = true;
            total += t_bytes;
            free += f_avail;
        }
    }
    if any {
        (Some(free), Some(total))
    } else {
        (None, None)
    }
}

fn query_generic_temperature(h: HANDLE) -> (Option<i32>, Option<i32>, Option<i32>) {
    for pid in [PROP_DEVICE_TEMP, PROP_ADAPTER_TEMP] {
        if let Some(buf) = query_storage_property(h, pid, 512) {
            // STORAGE_TEMPERATURE_DATA_DESCRIPTOR:
            // Version(0..4), Size(4..8), CriticalTemp(8..10 i16), WarningTemp(10..12 i16),
            // InfoCount(12..14 u16), Reserved(14..16), Reserved0(16..24),
            // TemperatureInfo[0] starts at 24: Index(24..26), Temperature(26..28 i16)...
            if buf.len() >= 28 {
                let crit = i16::from_le_bytes([buf[8], buf[9]]) as i32;
                let warn = i16::from_le_bytes([buf[10], buf[11]]) as i32;
                let info_count = u16_le(&buf, 12);
                if info_count > 0 {
                    let temp = i16::from_le_bytes([buf[26], buf[27]]) as i32;
                    if (1..=125).contains(&temp) {
                        return (
                            Some(temp),
                            if warn > 0 && warn < 150 { Some(warn) } else { None },
                            if crit > 0 && crit < 150 { Some(crit) } else { None },
                        );
                    }
                }
            }
        }
    }
    (None, None, None)
}

pub fn query_disk_smart(disk: &DiskInfo, is_pl: bool) -> DiskSmartReport {
    let (free_bytes, total_volume_bytes) = query_volume_space(&disk.drive_letters);
    let mut report = DiskSmartReport {
        disk_number: disk.disk_number,
        device_path: disk.device_path.clone(),
        model: disk.friendly_name.clone(),
        serial: String::new(),
        firmware: String::new(),
        bus_type: disk.bus_type.clone(),
        interface_standard: disk.bus_type.clone(),
        media_type: if disk.bus_type == "NVMe" {
            "SSD (NVMe)".to_string()
        } else if disk.is_removable {
            if is_pl { "Nośnik wymienny".to_string() } else { "Removable Media".to_string() }
        } else {
            "SSD / HDD".to_string()
        },
        rotation_rate: None,
        size_bytes: disk.size_bytes,
        logical_sector: disk.bytes_per_sector,
        physical_sector: disk.bytes_per_sector,
        max_transfer_bytes: None,
        drive_letters: disk.drive_letters.clone(),
        filesystems: disk.filesystems.clone(),
        free_bytes,
        total_volume_bytes,
        partition_style: disk.partition_style.clone(),
        is_system: disk.is_system,
        health: SmartHealth::Unknown,
        health_pct: None,
        temp_c: None,
        temp_warn_c: None,
        temp_crit_c: None,
        temp_sensors_c: Vec::new(),
        power_on_hours: None,
        power_cycles: None,
        unsafe_shutdowns: None,
        total_read_bytes: None,
        total_write_bytes: None,
        host_read_cmds: None,
        host_write_cmds: None,
        media_errors: None,
        available_spare_pct: None,
        available_spare_thresh_pct: None,
        critical_warning: None,
        features: Vec::new(),
        smart_source: "Storage IOCTL".to_string(),
        attributes: Vec::new(),
        notes: Vec::new(),
    };

    let (h, is_rw) = match open_disk_best_access(disk.disk_number) {
        Ok(x) => x,
        Err(e) => {
            report.notes.push(e);
            return report;
        }
    };

    // 1. StorageDeviceProperty (firmware, serial, model)
    if let Some(buf) = query_storage_property(h, 0, 1024) {
        if buf.len() >= size_of::<STORAGE_DEVICE_DESCRIPTOR>() {
            let desc = unsafe { &*(buf.as_ptr() as *const STORAGE_DEVICE_DESCRIPTOR) };
            let fw = read_cstr(&buf, desc.ProductRevisionOffset);
            let sn = read_cstr(&buf, desc.SerialNumberOffset);
            let ven = read_cstr(&buf, desc.VendorIdOffset);
            let prod = read_cstr(&buf, desc.ProductIdOffset);
            if !fw.is_empty() {
                report.firmware = fw;
            }
            if !sn.is_empty() {
                report.serial = sn;
            }
            let combined = match (ven.is_empty(), prod.is_empty()) {
                (false, false) => format!("{} {}", ven, prod),
                (true, false) => prod,
                _ => String::new(),
            };
            if !combined.is_empty() {
                report.model = combined;
            }
            if desc.CommandQueueing != 0 {
                report.features.push("NCQ/Queueing".to_string());
            }
        }
    }

    // 2. StorageAdapterProperty (max transfer length)
    if let Some(buf) = query_storage_property(h, PROP_STORAGE_ADAPTER, 128) {
        if buf.len() >= 12 {
            let max_xfer = u32_le(&buf, 8);
            if max_xfer >= 4096 {
                report.max_transfer_bytes = Some(max_xfer);
            }
        }
    }

    // 3. Sector alignment
    if let Some(buf) = query_storage_property(h, PROP_ACCESS_ALIGNMENT, 64) {
        if buf.len() >= 24 {
            let log_s = u32_le(&buf, 16);
            let phys_s = u32_le(&buf, 20);
            if log_s >= 512 {
                report.logical_sector = log_s;
            }
            if phys_s >= 512 {
                report.physical_sector = phys_s;
            }
        }
    }

    // 4. Seek penalty (SSD vs HDD)
    if let Some(buf) = query_storage_property(h, PROP_SEEK_PENALTY, 32) {
        if buf.len() >= 9 {
            let incurs_seek = buf[8] != 0;
            report.media_type = if incurs_seek {
                "HDD".to_string()
            } else if disk.bus_type == "NVMe" {
                "SSD (NVMe)".to_string()
            } else {
                "SSD / Flash".to_string()
            };
        }
    }

    // 5. TRIM support
    if let Some(buf) = query_storage_property(h, PROP_TRIM, 32) {
        if buf.len() >= 9 && buf[8] != 0 && !report.features.iter().any(|f| f.starts_with("TRIM")) {
            report.features.push("TRIM".to_string());
        }
    }

    // 6. Geometry refresh (in case called with synthetic DiskInfo)
    if report.size_bytes == 0 {
        let mut geo_buf = vec![0u8; 256];
        let mut ret = 0u32;
        let ok = unsafe {
            DeviceIoControl(
                h,
                IOCTL_DISK_GET_DRIVE_GEOMETRY_EX,
                null(),
                0,
                geo_buf.as_mut_ptr() as *mut _,
                geo_buf.len() as u32,
                &mut ret,
                null_mut(),
            )
        };
        if ok != 0 && ret >= size_of::<DISK_GEOMETRY_EX>() as u32 {
            let geo = unsafe { &*(geo_buf.as_ptr() as *const DISK_GEOMETRY_EX) };
            report.size_bytes = geo.DiskSize as u64;
        }
    }

    // 7. Generic temperature fallback
    let (gt, gw, gc) = query_generic_temperature(h);
    if gt.is_some() {
        report.temp_c = gt;
        report.temp_warn_c = gw;
        report.temp_crit_c = gc;
    }

    // 8. NVMe Identify Controller + SMART/Health Info Log (Page 0x02)
    let mut got_smart = false;
    if disk.bus_type == "NVMe" || disk.bus_type == "SCSI" || disk.bus_type == "RAID" {
        for pid in [PROP_DEVICE_PROTOCOL, PROP_ADAPTER_PROTOCOL] {
            if let Some(id_raw) = query_protocol_specific(
                h,
                pid,
                PROTOCOL_TYPE_NVME,
                NVME_DATA_TYPE_IDENTIFY,
                1,
                0,
                4096,
            ) {
                if let Some(info) = parse_nvme_identify(&id_raw) {
                    if !info.model.is_empty() {
                        report.model = info.model;
                    }
                    if !info.serial.is_empty() {
                        report.serial = info.serial;
                    }
                    if !info.firmware.is_empty() {
                        report.firmware = info.firmware;
                    }
                    report.interface_standard = info.nvme_version;
                    if info.wctemp_c.is_some() {
                        report.temp_warn_c = info.wctemp_c;
                    }
                    if info.cctemp_c.is_some() {
                        report.temp_crit_c = info.cctemp_c;
                    }
                    for f in info.features {
                        if !report.features.contains(&f) {
                            report.features.push(f);
                        }
                    }
                    break;
                }
            }
        }

        for (pid, sub) in [
            (PROP_DEVICE_PROTOCOL, 0u32),
            (PROP_DEVICE_PROTOCOL, 0xFFFF_FFFFu32),
            (PROP_ADAPTER_PROTOCOL, 0xFFFF_FFFFu32),
            (PROP_ADAPTER_PROTOCOL, 0u32),
            (PROP_DEVICE_PROTOCOL, 1u32),
        ] {
            if let Some(log_raw) = query_protocol_specific(
                h,
                pid,
                PROTOCOL_TYPE_NVME,
                NVME_DATA_TYPE_LOG_PAGE,
                NVME_LOG_PAGE_HEALTH_INFO,
                sub,
                512,
            ) {
                if apply_nvme_health_log(&log_raw, &mut report, is_pl) {
                    report.smart_source = "NVMe Log 02h".to_string();
                    got_smart = true;
                    break;
                }
            }
        }
    }

    // 9. ATA / SATA SMART (privileged SMART_RCV_DRIVE_DATA -> unprivileged IOCTL_STORAGE_PREDICT_FAILURE)
    if !got_smart && is_rw {
        let mut ver_buf = [0u8; 24];
        let mut ret = 0u32;
        let has_smart_ver = unsafe {
            DeviceIoControl(
                h,
                SMART_GET_VERSION,
                null(),
                0,
                ver_buf.as_mut_ptr() as *mut _,
                ver_buf.len() as u32,
                &mut ret,
                null_mut(),
            ) != 0
        };
        if has_smart_ver {
            if let Some(id_page) = smart_rcv_drive_data(h, disk.disk_number, 0xEC, 0x00, 0x00, 0x00) {
                let model = read_ata_string(&id_page[54..94]);
                let sn = read_ata_string(&id_page[20..40]);
                let fw = read_ata_string(&id_page[46..54]);
                if !model.is_empty() {
                    report.model = model;
                }
                if !sn.is_empty() {
                    report.serial = sn;
                }
                if !fw.is_empty() {
                    report.firmware = fw;
                }
                let w76 = u16_le(&id_page, 76 * 2);
                let w77 = u16_le(&id_page, 77 * 2);
                let gen = if w76 & (1 << 3) != 0 {
                    "SATA/600"
                } else if w76 & (1 << 2) != 0 {
                    "SATA/300"
                } else if w76 & (1 << 1) != 0 {
                    "SATA/150"
                } else {
                    "ATA"
                };
                report.interface_standard = gen.to_string();
                if w76 & (1 << 8) != 0 && !report.features.contains(&"NCQ".to_string()) {
                    report.features.push("NCQ".to_string());
                }
                if ((w77 >> 1) & 0x07) >= 3 && !report.features.contains(&"SATA3".to_string()) {
                    // informational only
                }
                let w82 = u16_le(&id_page, 82 * 2);
                if w82 & 1 != 0 && !report.features.contains(&"S.M.A.R.T.".to_string()) {
                    report.features.push("S.M.A.R.T.".to_string());
                }
                if w82 & (1 << 3) != 0 && !report.features.contains(&"APM".to_string()) {
                    report.features.push("APM".to_string());
                }
                let w169 = u16_le(&id_page, 169 * 2);
                if w169 & 1 != 0 && !report.features.iter().any(|f| f.starts_with("TRIM")) {
                    report.features.push("TRIM".to_string());
                }
                let rpm = u16_le(&id_page, 217 * 2);
                if rpm == 1 {
                    report.media_type = "SSD (SATA)".to_string();
                } else if rpm > 100 && rpm < 30_000 {
                    report.rotation_rate = Some(rpm);
                    report.media_type = format!("HDD ({} RPM)", rpm);
                }
            }
            if let Some(attrs) = smart_rcv_drive_data(h, disk.disk_number, 0xB0, 0xD0, 0x4F, 0xC2) {
                let thresh = smart_rcv_drive_data(h, disk.disk_number, 0xB0, 0xD1, 0x4F, 0xC2);
                if parse_ata_smart_pages(&attrs, thresh.as_deref(), false, &mut report, is_pl) {
                    report.smart_source = "ATA SMART (RCV)".to_string();
                    got_smart = true;
                }
            }
        }
    }

    if !got_smart {
        let mut pred_buf = vec![0u8; 516];
        let mut ret = 0u32;
        let ok = unsafe {
            DeviceIoControl(
                h,
                IOCTL_STORAGE_PREDICT_FAILURE,
                null(),
                0,
                pred_buf.as_mut_ptr() as *mut _,
                pred_buf.len() as u32,
                &mut ret,
                null_mut(),
            )
        };
        if ok != 0 && ret >= 516 {
            let predict_fail = u32_le(&pred_buf, 0) != 0;
            if parse_ata_smart_pages(&pred_buf[4..516], None, predict_fail, &mut report, is_pl) {
                report.smart_source = "ATA PredictFailure".to_string();
                got_smart = true;
            } else if predict_fail {
                report.health = SmartHealth::Bad;
                report.smart_source = "PredictFailure".to_string();
                got_smart = true;
            }
        }
    }

    if !got_smart {
        if let Some(t) = report.temp_c {
            report.health = if t >= 70 {
                SmartHealth::Caution
            } else {
                SmartHealth::Good(None)
            };
        } else if !is_rw && disk.bus_type != "NVMe" {
            report.notes.push(
                if is_pl {
                    "Uruchom jako Administrator (UAC), aby odczytać pełne atrybuty ATA SMART / USB-SAT."
                } else {
                    "Run as Administrator (UAC) to unlock full ATA SMART / USB-SAT attributes."
                }
                .to_string(),
            );
        }
    }

    unsafe { CloseHandle(h) };
    report
}

pub fn query_all_disks_smart(is_pl: bool) -> Vec<DiskSmartReport> {
    enumerate_disks(true, true)
        .iter()
        .map(|d| query_disk_smart(d, is_pl))
        .collect()
}

pub fn query_disk_temperature_c(disk_number: u32) -> Option<i32> {
    let disks = enumerate_disks(true, true);
    let d = disks.iter().find(|x| x.disk_number == disk_number)?;
    query_disk_smart(d, false).temp_c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nvme_identify_and_health_log_parse_accurately() {
        let mut id = vec![0u8; 4096];
        id[4..24].copy_from_slice(b"SN1234567890        ");
        id[24..64].copy_from_slice(b"Test NVMe SSD 2TB                       ");
        id[64..72].copy_from_slice(b"FW1.2.3 ");
        id[80..84].copy_from_slice(&0x0001_0400u32.to_le_bytes()); // NVMe 1.4
        id[256..258].copy_from_slice(&(1u16 << 4).to_le_bytes()); // Self-Test
        id[266..268].copy_from_slice(&(355u16).to_le_bytes()); // 82 C
        id[268..270].copy_from_slice(&(358u16).to_le_bytes()); // 85 C
        id[520..522].copy_from_slice(&(1u16 << 2).to_le_bytes()); // TRIM/DSM
        id[525] = 1; // VWC

        let parsed = parse_nvme_identify(&id).expect("identify parsed");
        assert_eq!(parsed.serial, "SN1234567890");
        assert_eq!(parsed.model, "Test NVMe SSD 2TB");
        assert_eq!(parsed.firmware, "FW1.2.3");
        assert_eq!(parsed.nvme_version, "NVMe 1.4");
        assert_eq!(parsed.wctemp_c, Some(82));
        assert_eq!(parsed.cctemp_c, Some(85));
        assert!(parsed.features.contains(&"TRIM/DSM".to_string()));
        assert!(parsed.features.contains(&"Self-Test".to_string()));
        assert!(parsed.features.contains(&"VWC".to_string()));

        let mut log = vec![0u8; 512];
        log[0] = 0; // no critical warning
        log[1..3].copy_from_slice(&(315u16).to_le_bytes()); // 42 C
        log[3] = 100; // spare 100%
        log[4] = 10; // threshold 10%
        log[5] = 7; // 7% used -> 93% health
        log[32..48].copy_from_slice(&2_000_000u128.to_le_bytes()); // 1.024 TB read
        log[48..64].copy_from_slice(&1_000_000u128.to_le_bytes()); // 512 GB written
        log[128..144].copy_from_slice(&1234u128.to_le_bytes()); // 1234 POH
        log[200..202].copy_from_slice(&(318u16).to_le_bytes()); // Sensor 1 = 45 C

        let mut rep = DiskSmartReport {
            disk_number: 0,
            device_path: r"\\.\PhysicalDrive0".into(),
            model: String::new(),
            serial: String::new(),
            firmware: String::new(),
            bus_type: "NVMe".into(),
            interface_standard: "NVMe 1.4".into(),
            media_type: "SSD (NVMe)".into(),
            rotation_rate: None,
            size_bytes: 2_000_000_000_000,
            logical_sector: 512,
            physical_sector: 512,
            max_transfer_bytes: None,
            drive_letters: vec!["C:".into()],
            filesystems: vec!["NTFS".into()],
            free_bytes: None,
            total_volume_bytes: None,
            partition_style: "GPT".into(),
            is_system: true,
            health: SmartHealth::Unknown,
            health_pct: None,
            temp_c: None,
            temp_warn_c: None,
            temp_crit_c: None,
            temp_sensors_c: Vec::new(),
            power_on_hours: None,
            power_cycles: None,
            unsafe_shutdowns: None,
            total_read_bytes: None,
            total_write_bytes: None,
            host_read_cmds: None,
            host_write_cmds: None,
            media_errors: None,
            available_spare_pct: None,
            available_spare_thresh_pct: None,
            critical_warning: None,
            features: Vec::new(),
            smart_source: String::new(),
            attributes: Vec::new(),
            notes: Vec::new(),
        };
        assert!(apply_nvme_health_log(&log, &mut rep, true));
        assert_eq!(rep.health, SmartHealth::Good(Some(93)));
        assert_eq!(rep.temp_c, Some(42));
        assert_eq!(rep.power_on_hours, Some(1234));
        assert_eq!(rep.temp_sensors_c, vec![45]);
        assert_eq!(rep.total_write_bytes, Some(512_000_000_000));
    }

    #[test]
    fn ata_smart_parser_detects_caution_and_bad() {
        let mut attrs = vec![0u8; 512];
        // Attribute 05 (Reallocated Sectors): id=5, pre-fail flag=1, cur=100, worst=100, raw=2
        let a0 = 2;
        attrs[a0] = 0x05;
        attrs[a0 + 1] = 0x01;
        attrs[a0 + 3] = 100;
        attrs[a0 + 4] = 100;
        attrs[a0 + 5] = 2;
        // Attribute C2 (Temp): 38 C
        let a1 = 2 + 12;
        attrs[a1] = 0xC2;
        attrs[a1 + 3] = 62;
        attrs[a1 + 4] = 55;
        attrs[a1 + 5] = 38;

        let mut rep = DiskSmartReport {
            disk_number: 9,
            device_path: String::new(),
            model: "SATA Test".into(),
            serial: String::new(),
            firmware: String::new(),
            bus_type: "SATA".into(),
            interface_standard: "SATA/600".into(),
            media_type: "SSD".into(),
            rotation_rate: None,
            size_bytes: 0,
            logical_sector: 512,
            physical_sector: 512,
            max_transfer_bytes: None,
            drive_letters: vec![],
            filesystems: vec![],
            free_bytes: None,
            total_volume_bytes: None,
            partition_style: "GPT".into(),
            is_system: false,
            health: SmartHealth::Unknown,
            health_pct: None,
            temp_c: None,
            temp_warn_c: None,
            temp_crit_c: None,
            temp_sensors_c: Vec::new(),
            power_on_hours: None,
            power_cycles: None,
            unsafe_shutdowns: None,
            total_read_bytes: None,
            total_write_bytes: None,
            host_read_cmds: None,
            host_write_cmds: None,
            media_errors: None,
            available_spare_pct: None,
            available_spare_thresh_pct: None,
            critical_warning: None,
            features: Vec::new(),
            smart_source: String::new(),
            attributes: Vec::new(),
            notes: Vec::new(),
        };
        assert!(parse_ata_smart_pages(&attrs, None, false, &mut rep, false));
        assert_eq!(rep.health, SmartHealth::Caution);
        assert_eq!(rep.temp_c, Some(38));

        let mut thresh = vec![0u8; 512];
        thresh[2] = 0x05;
        thresh[3] = 100; // threshold >= cur -> BAD
        assert!(parse_ata_smart_pages(&attrs, Some(&thresh), false, &mut rep, false));
        assert_eq!(rep.health, SmartHealth::Bad);
    }

    #[test]
    fn live_host_disks_smart_query_succeeds() {
        let reports = query_all_disks_smart(true);
        assert!(!reports.is_empty(), "host should expose at least one physical disk");
        for r in &reports {
            assert!(r.size_bytes > 0);
            assert!(!r.model.is_empty());
        }
    }
}
