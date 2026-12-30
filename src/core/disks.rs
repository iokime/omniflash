use std::collections::HashSet;
use std::ffi::OsStr;
use std::iter::once;
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FindFirstVolumeW, FindNextVolumeW, FindVolumeClose, GetDriveTypeW,
    GetVolumeInformationW, GetVolumePathNamesForVolumeNameW, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING,
};
use windows_sys::Win32::System::Ioctl::{
    DISK_GEOMETRY_EX, DRIVE_LAYOUT_INFORMATION_EX, FSCTL_DISMOUNT_VOLUME, FSCTL_LOCK_VOLUME,
    IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, IOCTL_DISK_GET_DRIVE_LAYOUT_EX,
    IOCTL_STORAGE_EJECT_MEDIA, IOCTL_STORAGE_QUERY_PROPERTY,
    PARTITION_STYLE_GPT, PARTITION_STYLE_MBR,
    PropertyStandardQuery, StorageDeviceProperty, STORAGE_DEVICE_DESCRIPTOR,
    STORAGE_PROPERTY_QUERY, VOLUME_DISK_EXTENTS,
};
const IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS: u32 = 0x0056_0000;
use windows_sys::Win32::System::IO::DeviceIoControl;

pub const DRIVE_REMOVABLE_TYPE: u32 = 2;

#[derive(Debug, Clone)]
pub struct DiskInfo {
    pub disk_number: u32,
    pub device_path: String,
    pub friendly_name: String,
    pub bus_type: String,
    pub size_bytes: u64,
    pub bytes_per_sector: u32,
    pub is_removable: bool,
    pub is_usb: bool,
    pub is_system: bool,
    pub is_boot_or_app_disk: bool,
    pub partition_style: String,
    pub drive_letters: Vec<String>,
    pub volume_labels: Vec<String>,
    pub filesystems: Vec<String>,
    pub ventoy_version: Option<String>,
    pub ventoy_partition_letter: Option<String>,
}

impl DiskInfo {
    pub fn size_human(&self) -> String {
        format_bytes(self.size_bytes)
    }

    pub fn display_line(&self, polish: bool) -> String {
        let letters = if self.drive_letters.is_empty() {
            if polish {
                "brak litery".to_string()
            } else {
                "no letter".to_string()
            }
        } else {
            self.drive_letters.join(", ")
        };
        let mut tags = Vec::new();
        if !self.bus_type.is_empty() && self.bus_type != "Unknown" {
            tags.push(self.bus_type.clone());
        }
        if self.is_system || self.is_boot_or_app_disk {
            tags.push(if polish {
                "SYSTEM!".to_string()
            } else {
                "SYSTEM!".to_string()
            });
        }
        if let Some(ref v) = self.ventoy_version {
            tags.push(format!("Ventoy {}", v));
        }
        format!(
            "Disk {} [{}] — {} ({}) [{}]",
            self.disk_number,
            letters,
            self.friendly_name,
            self.size_human(),
            tags.join(" · ")
        )
    }
}

#[derive(Debug, Clone)]
pub struct VolumeEntry {
    pub volume_guid: String,
    pub disk_number: u32,
    pub start_offset: u64,
    pub extent_length: u64,
    pub drive_letters: Vec<String>,
    pub label: String,
    pub filesystem: String,
}

pub fn format_bytes(bytes: u64) -> String {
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

pub fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(once(0)).collect()
}

pub fn from_wide_nul(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

fn bus_type_name(bus: i32) -> (&'static str, bool) {
    // STORAGE_BUS_TYPE enum values
    match bus {
        1 => ("SCSI", false),
        2 => ("ATAPI", false),
        3 => ("ATA", false),
        4 => ("1394", false),
        7 => ("USB", true),
        8 => ("RAID", false),
        11 => ("SATA", false),
        12 => ("SD", true),
        13 => ("MMC", true),
        14 => ("Virtual", false),
        15 => ("FileBacked", false),
        17 => ("NVMe", false),
        _ => ("Unknown", false),
    }
}

fn read_cstr_at(buf: &[u8], offset: u32) -> String {
    let idx = offset as usize;
    if idx == 0 || idx >= buf.len() {
        return String::new();
    }
    let slice = &buf[idx..];
    let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    String::from_utf8_lossy(&slice[..end]).trim().to_string()
}

pub fn query_volume_disk_numbers(letter_colon: &str) -> Vec<u32> {
    let path = format!(r"\\.\{}", letter_colon.trim_end_matches('\\'));
    let wide = to_wide(&path);
    unsafe {
        let h = CreateFileW(
            wide.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            null(),
            OPEN_EXISTING,
            0,
            null_mut(),
        );
        if h == INVALID_HANDLE_VALUE {
            return Vec::new();
        }
        let mut buf = vec![0u8; 512];
        let mut returned = 0u32;
        let ok = DeviceIoControl(
            h,
            IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS,
            null(),
            0,
            buf.as_mut_ptr() as *mut _,
            buf.len() as u32,
            &mut returned,
            null_mut(),
        );
        CloseHandle(h);
        if ok == 0 || returned < 8 {
            return Vec::new();
        }
        let extents = &*(buf.as_ptr() as *const VOLUME_DISK_EXTENTS);
        let count = extents.NumberOfDiskExtents as usize;
        let mut disks = Vec::with_capacity(count);
        for i in 0..count {
            let ext_ptr = extents.Extents.as_ptr().add(i);
            disks.push((*ext_ptr).DiskNumber);
        }
        disks
    }
}

/// Hard safety check: returns all physical disk numbers backing `%SystemDrive%`,
/// `%SystemRoot%`, `C:`, and (when on a non-removable fixed drive) the current executable.
pub fn get_system_disk_numbers() -> HashSet<u32> {
    let mut protected = HashSet::new();
    let mut check_letters = Vec::new();

    if let Ok(sd) = std::env::var("SystemDrive") {
        let t = sd.trim();
        if t.len() >= 2 && t.as_bytes()[1] == b':' {
            check_letters.push(t[..2].to_string());
        }
    }
    if let Ok(sr) = std::env::var("SystemRoot") {
        let t = sr.trim();
        if t.len() >= 2 && t.as_bytes()[1] == b':' {
            check_letters.push(t[..2].to_string());
        }
    }
    check_letters.push("C:".to_string());

    if let Ok(exe) = std::env::current_exe() {
        let s = exe.to_string_lossy();
        if s.len() >= 2 && s.as_bytes()[1] == b':' {
            let drv = s[..2].to_string();
            let root = format!(r"{}\", drv);
            let wide = to_wide(&root);
            let dtype = unsafe { GetDriveTypeW(wide.as_ptr()) };
            // Protect current exe's drive unless it is explicitly a removable flash drive
            if dtype != DRIVE_REMOVABLE_TYPE {
                check_letters.push(drv);
            }
        }
    }

    for letter in check_letters {
        for dn in query_volume_disk_numbers(&letter) {
            protected.insert(dn);
        }
    }
    // Fail-safe fallback: always inspect Disk 0 if Windows couldn't resolve any system disk
    if protected.is_empty() {
        protected.insert(0);
    }
    protected
}

/// Mandatory guard called before ANY destructive raw write, format, or Ventoy install.
pub fn ensure_safe_target_disk(disk_number: u32) -> Result<(), String> {
    let protected = get_system_disk_numbers();
    if protected.contains(&disk_number) {
        return Err(format!(
            "SAFETY BLOCK: PhysicalDrive{} is a protected system/boot drive and cannot be modified or overwritten.",
            disk_number
        ));
    }
    Ok(())
}

pub fn enumerate_volumes() -> Vec<VolumeEntry> {
    let mut out = Vec::new();
    let mut vol_name = vec![0u16; 1024];

    unsafe {
        let find = FindFirstVolumeW(vol_name.as_mut_ptr(), vol_name.len() as u32);
        if find == INVALID_HANDLE_VALUE {
            return out;
        }
        loop {
            let guid = from_wide_nul(&vol_name);
            let trimmed = guid.trim_end_matches('\\').to_string();

            // Query disk extent(s)
            let w_trimmed = to_wide(&trimmed);
            let h = CreateFileW(
                w_trimmed.as_ptr(),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null(),
                OPEN_EXISTING,
                0,
                null_mut(),
            );
            let mut extent_info = None;
            if h != INVALID_HANDLE_VALUE {
                let mut buf = vec![0u8; 512];
                let mut ret = 0u32;
                let ok = DeviceIoControl(
                    h,
                    IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS,
                    null(),
                    0,
                    buf.as_mut_ptr() as *mut _,
                    buf.len() as u32,
                    &mut ret,
                    null_mut(),
                );
                CloseHandle(h);
                if ok != 0 && ret >= 32 {
                    let ext = &*(buf.as_ptr() as *const VOLUME_DISK_EXTENTS);
                    if ext.NumberOfDiskExtents >= 1 {
                        let e0 = &ext.Extents[0];
                        extent_info = Some((
                            e0.DiskNumber,
                            e0.StartingOffset as u64,
                            e0.ExtentLength as u64,
                        ));
                    }
                }
            }

            if let Some((disk_number, start_offset, extent_length)) = extent_info {
                // Drive letters / mount paths
                let mut paths_buf = vec![0u16; 1024];
                let mut ret_len = 0u32;
                let mut letters = Vec::new();
                if GetVolumePathNamesForVolumeNameW(
                    vol_name.as_ptr(),
                    paths_buf.as_mut_ptr(),
                    paths_buf.len() as u32,
                    &mut ret_len,
                ) != 0
                {
                    let mut idx = 0usize;
                    while idx < paths_buf.len() && paths_buf[idx] != 0 {
                        let s = from_wide_nul(&paths_buf[idx..]);
                        if !s.is_empty() {
                            letters.push(s.trim_end_matches('\\').to_string());
                        }
                        idx += s.encode_utf16().count() + 1;
                    }
                }

                // Label + filesystem
                let mut lbl_buf = vec![0u16; 260];
                let mut fs_buf = vec![0u16; 64];
                let mut label = String::new();
                let mut filesystem = String::new();
                if GetVolumeInformationW(
                    vol_name.as_ptr(),
                    lbl_buf.as_mut_ptr(),
                    lbl_buf.len() as u32,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    fs_buf.as_mut_ptr(),
                    fs_buf.len() as u32,
                ) != 0
                {
                    label = from_wide_nul(&lbl_buf);
                    filesystem = from_wide_nul(&fs_buf);
                }

                out.push(VolumeEntry {
                    volume_guid: guid,
                    disk_number,
                    start_offset,
                    extent_length,
                    drive_letters: letters,
                    label,
                    filesystem,
                });
            }

            if FindNextVolumeW(find, vol_name.as_mut_ptr(), vol_name.len() as u32) == 0 {
                break;
            }
        }
        FindVolumeClose(find);
    }
    out
}

pub fn volumes_on_disk(disk_number: u32) -> Vec<VolumeEntry> {
    enumerate_volumes()
        .into_iter()
        .filter(|v| v.disk_number == disk_number)
        .collect()
}

fn detect_ventoy_on_volumes(vols: &[VolumeEntry]) -> (Option<String>, Option<String>) {
    let has_vtoyefi = vols.iter().any(|v| {
        v.label.eq_ignore_ascii_case("VTOYEFI")
            || (v.extent_length >= 30 * 1024 * 1024
                && v.extent_length <= 36 * 1024 * 1024
                && v.filesystem.eq_ignore_ascii_case("FAT"))
    });
    if !has_vtoyefi {
        return (None, None);
    }
    let data_letter = vols
        .iter()
        .filter(|v| !v.label.eq_ignore_ascii_case("VTOYEFI"))
        .max_by_key(|v| v.extent_length)
        .and_then(|v| v.drive_letters.first().cloned());

    // Try reading ventoy/version if VTOYEFI happens to be mounted
    let mut version = None;
    for v in vols {
        if v.label.eq_ignore_ascii_case("VTOYEFI") {
            let candidates: Vec<String> = if !v.drive_letters.is_empty() {
                v.drive_letters.iter().map(|l| format!(r"{}\", l)).collect()
            } else {
                vec![v.volume_guid.clone()]
            };
            for root in candidates {
                let p1 = Path::new(&root).join("grub").join("grub.cfg");
                if let Ok(text) = std::fs::read_to_string(&p1) {
                    if let Some(line) = text
                        .lines()
                        .find(|l| l.contains("VENTOY_VERSION="))
                    {
                        let val = line
                            .split("VENTOY_VERSION=")
                            .nth(1)
                            .unwrap_or("")
                            .trim()
                            .trim_matches('"')
                            .trim_matches('\'');
                        if !val.is_empty() {
                            version = Some(val.to_string());
                            break;
                        }
                    }
                }
            }
        }
    }
    if version.is_none() {
        version = Some("installed".to_string());
    }
    (version, data_letter)
}

pub fn enumerate_disks(include_non_removable_usb: bool, include_all_disks: bool) -> Vec<DiskInfo> {
    let protected = get_system_disk_numbers();
    let all_vols = enumerate_volumes();
    let mut disks = Vec::new();

    for disk_num in 0u32..32 {
        let path = format!(r"\\.\PhysicalDrive{}", disk_num);
        let wide = to_wide(&path);

        unsafe {
            // Try metadata-only open first (works WITHOUT admin privileges!)
            let h = CreateFileW(
                wide.as_ptr(),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null(),
                OPEN_EXISTING,
                0,
                null_mut(),
            );
            if h == INVALID_HANDLE_VALUE {
                continue;
            }

            // 1. Storage device descriptor
            let mut query: STORAGE_PROPERTY_QUERY = zeroed();
            query.PropertyId = StorageDeviceProperty;
            query.QueryType = PropertyStandardQuery;
            let mut desc_buf = vec![0u8; 1024];
            let mut ret = 0u32;
            let mut vendor = String::new();
            let mut product = String::new();
            let mut bus_name = "Unknown".to_string();
            let mut is_usb_bus = false;
            let mut is_removable = false;

            if DeviceIoControl(
                h,
                IOCTL_STORAGE_QUERY_PROPERTY,
                &query as *const _ as *const _,
                size_of::<STORAGE_PROPERTY_QUERY>() as u32,
                desc_buf.as_mut_ptr() as *mut _,
                desc_buf.len() as u32,
                &mut ret,
                null_mut(),
            ) != 0
                && ret >= size_of::<STORAGE_DEVICE_DESCRIPTOR>() as u32
            {
                let desc = &*(desc_buf.as_ptr() as *const STORAGE_DEVICE_DESCRIPTOR);
                vendor = read_cstr_at(&desc_buf, desc.VendorIdOffset);
                product = read_cstr_at(&desc_buf, desc.ProductIdOffset);
                is_removable = desc.RemovableMedia != 0;
                let (bn, usb) = bus_type_name(desc.BusType);
                bus_name = bn.to_string();
                is_usb_bus = usb;
            }

            // 2. Drive geometry (size & sector size)
            let mut geo_buf = vec![0u8; 256];
            let mut size_bytes = 0u64;
            let mut bytes_per_sector = 512u32;
            if DeviceIoControl(
                h,
                IOCTL_DISK_GET_DRIVE_GEOMETRY_EX,
                null(),
                0,
                geo_buf.as_mut_ptr() as *mut _,
                geo_buf.len() as u32,
                &mut ret,
                null_mut(),
            ) != 0
                && ret >= size_of::<DISK_GEOMETRY_EX>() as u32
            {
                let geo = &*(geo_buf.as_ptr() as *const DISK_GEOMETRY_EX);
                size_bytes = geo.DiskSize as u64;
                if geo.Geometry.BytesPerSector >= 512 {
                    bytes_per_sector = geo.Geometry.BytesPerSector;
                }
            }

            // 3. Partition style
            let mut layout_buf = vec![0u8; 4096];
            let mut partition_style = "RAW".to_string();
            if DeviceIoControl(
                h,
                IOCTL_DISK_GET_DRIVE_LAYOUT_EX,
                null(),
                0,
                layout_buf.as_mut_ptr() as *mut _,
                layout_buf.len() as u32,
                &mut ret,
                null_mut(),
            ) != 0
                && ret >= 16
            {
                let layout = &*(layout_buf.as_ptr() as *const DRIVE_LAYOUT_INFORMATION_EX);
                partition_style = match layout.PartitionStyle as i32 {
                    x if x == PARTITION_STYLE_MBR => "MBR".to_string(),
                    x if x == PARTITION_STYLE_GPT => "GPT".to_string(),
                    _ => "RAW".to_string(),
                };
            }

            CloseHandle(h);

            // Fallback: if size_bytes==0, try summing volumes or skip empty card reader slot
            let disk_vols: Vec<VolumeEntry> = all_vols
                .iter()
                .filter(|v| v.disk_number == disk_num)
                .cloned()
                .collect();

            if size_bytes == 0 {
                continue;
            }

            let is_system = protected.contains(&disk_num);
            let show = if include_all_disks {
                true
            } else if include_non_removable_usb {
                (is_removable || is_usb_bus) && !is_system
            } else {
                is_removable && !is_system
            };
            if !show {
                continue;
            }

            let friendly_name = match (vendor.is_empty(), product.is_empty()) {
                (false, false) => format!("{} {}", vendor, product),
                (true, false) => product,
                (false, true) => vendor,
                (true, true) => format!("Disk {}", disk_num),
            };

            let mut drive_letters = Vec::new();
            let mut volume_labels = Vec::new();
            let mut filesystems = Vec::new();
            for v in &disk_vols {
                for l in &v.drive_letters {
                    if !drive_letters.contains(l) {
                        drive_letters.push(l.clone());
                    }
                }
                if !v.label.is_empty() {
                    volume_labels.push(v.label.clone());
                }
                if !v.filesystem.is_empty() && !filesystems.contains(&v.filesystem) {
                    filesystems.push(v.filesystem.clone());
                }
            }
            drive_letters.sort();

            let (ventoy_version, ventoy_partition_letter) = detect_ventoy_on_volumes(&disk_vols);

            disks.push(DiskInfo {
                disk_number: disk_num,
                device_path: path,
                friendly_name,
                bus_type: bus_name,
                size_bytes,
                bytes_per_sector,
                is_removable,
                is_usb: is_usb_bus,
                is_system,
                is_boot_or_app_disk: is_system,
                partition_style,
                drive_letters,
                volume_labels,
                filesystems,
                ventoy_version,
                ventoy_partition_letter,
            });
        }
    }

    disks
}

/// Safely dismount and eject a removable USB/SD drive.
pub fn eject_disk(disk_number: u32) -> Result<(), String> {
    ensure_safe_target_disk(disk_number)?;
    // Dismount any mounted volumes first
    for v in volumes_on_disk(disk_number) {
        let p = v.volume_guid.trim_end_matches('\\').to_string();
        let wide = to_wide(&p);
        unsafe {
            let h = CreateFileW(
                wide.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null(),
                OPEN_EXISTING,
                0,
                null_mut(),
            );
            if h != INVALID_HANDLE_VALUE {
                let mut ret = 0u32;
                DeviceIoControl(h, FSCTL_LOCK_VOLUME, null(), 0, null_mut(), 0, &mut ret, null_mut());
                DeviceIoControl(h, FSCTL_DISMOUNT_VOLUME, null(), 0, null_mut(), 0, &mut ret, null_mut());
                CloseHandle(h);
            }
        }
    }

    let path = format!(r"\\.\PhysicalDrive{}", disk_number);
    let wide = to_wide(&path);
    unsafe {
        let h = CreateFileW(
            wide.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            null(),
            OPEN_EXISTING,
            0,
            null_mut(),
        );
        if h == INVALID_HANDLE_VALUE {
            return Err(format!("Cannot open {} for eject: Win32 {}", path, GetLastError()));
        }
        let mut ret = 0u32;
        let ok = DeviceIoControl(
            h,
            IOCTL_STORAGE_EJECT_MEDIA,
            null(),
            0,
            null_mut(),
            0,
            &mut ret,
            null_mut(),
        );
        let err = GetLastError();
        CloseHandle(h);
        if ok == 0 {
            return Err(format!("Eject IOCTL failed on {}: Win32 {}", path, err));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_disk_guard_blocks_system_drive() {
        let protected = get_system_disk_numbers();
        assert!(
            !protected.is_empty(),
            "at least one system disk must be protected"
        );
        for &d in &protected {
            assert!(
                ensure_safe_target_disk(d).is_err(),
                "Disk {} must be blocked by system_disk_guard",
                d
            );
        }
    }

    #[test]
    fn byte_formatter_scales_cleanly() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2.0 KiB");
        assert_eq!(format_bytes(16 * 1024 * 1024 * 1024), "16.0 GiB");
    }
}
