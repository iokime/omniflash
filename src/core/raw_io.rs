use std::io::{Seek, SeekFrom, Write};
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::thread;
use std::time::Duration;

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FlushFileBuffers, ReadFile, SetFilePointerEx, WriteFile,
    FILE_BEGIN, FILE_FLAG_NO_BUFFERING, FILE_FLAG_WRITE_THROUGH, FILE_SHARE_READ,
    FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::Ioctl::{
    CREATE_DISK, DRIVE_LAYOUT_INFORMATION_EX, FSCTL_DISMOUNT_VOLUME, FSCTL_LOCK_VOLUME,
    FSCTL_UNLOCK_VOLUME, IOCTL_DISK_CREATE_DISK, IOCTL_DISK_SET_DRIVE_LAYOUT_EX,
    IOCTL_DISK_UPDATE_PROPERTIES, PARTITION_INFORMATION_EX, PARTITION_STYLE_GPT,
    PARTITION_STYLE_MBR,
};
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Memory::{
    VirtualAlloc, VirtualFree, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE,
};
use windows_sys::core::GUID;

use super::disks::{ensure_safe_target_disk, to_wide, volumes_on_disk};

pub const ALIGN_BYTES: usize = 4096;

/// Microsoft Basic Data Partition GUID (GPT)
pub const GUID_BASIC_DATA: GUID = GUID {
    data1: 0xEBD0_A0A2,
    data2: 0xB9E5,
    data3: 0x4433,
    data4: [0x87, 0xC0, 0x68, 0xB6, 0xB7, 0x26, 0x99, 0xC7],
};

/// EFI System Partition GUID (GPT)
pub const GUID_EFI_SYSTEM: GUID = GUID {
    data1: 0xC12A_7328,
    data2: 0xF81F,
    data3: 0x11D2,
    data4: [0xBA, 0x4B, 0x00, 0xA0, 0xC9, 0x3E, 0xC9, 0x3B],
};

/// Linux Filesystem Data GUID (GPT)
pub const GUID_LINUX_DATA: GUID = GUID {
    data1: 0x0FC6_3DAF,
    data2: 0x8483,
    data3: 0x4772,
    data4: [0x8E, 0x79, 0x3D, 0x69, 0xD8, 0x47, 0x7D, 0xE4],
};

/// 4096-byte page-aligned buffer allocated with `VirtualAlloc` for `FILE_FLAG_NO_BUFFERING`.
pub struct AlignedBuffer {
    ptr: *mut u8,
    len: usize,
}

unsafe impl Send for AlignedBuffer {}

impl AlignedBuffer {
    pub fn new(size: usize) -> Result<Self, String> {
        let aligned = size.div_ceil(ALIGN_BYTES).max(1) * ALIGN_BYTES;
        let ptr = unsafe {
            VirtualAlloc(null(), aligned, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) as *mut u8
        };
        if ptr.is_null() {
            return Err(format!("VirtualAlloc({}) failed", aligned));
        }
        Ok(Self { ptr, len: aligned })
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn as_slice(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }

    pub fn as_mut_slice(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.ptr, self.len) }
    }
}

impl Drop for AlignedBuffer {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe {
                VirtualFree(self.ptr as *mut _, 0, MEM_RELEASE);
            }
            self.ptr = null_mut();
        }
    }
}

/// Holds exclusive `FSCTL_LOCK_VOLUME` + `FSCTL_DISMOUNT_VOLUME` handles open for the entire
/// duration of raw `PhysicalDriveN` I/O so Windows cannot remount mid-write!
pub struct VolumeLockGuard {
    handles: Vec<HANDLE>,
}
unsafe impl Send for VolumeLockGuard {}
unsafe impl Sync for VolumeLockGuard {}

impl VolumeLockGuard {
    pub fn lock_and_dismount_disk(disk_number: u32) -> Result<Self, String> {
        ensure_safe_target_disk(disk_number)?;
        let vols = volumes_on_disk(disk_number);
        let mut handles = Vec::new();
        for v in vols {
            let target = if let Some(letter) = v.drive_letters.first() {
                format!(r"\\.\{}", letter.trim_end_matches('\\'))
            } else {
                v.volume_guid.trim_end_matches('\\').to_string()
            };
            let wide = to_wide(&target);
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
                    // Volume may already be offline/inaccessible after prior wipe; continue best-effort
                    continue;
                }
                let mut ret = 0u32;
                let mut locked = false;
                for _ in 0..8 {
                    if DeviceIoControl(
                        h,
                        FSCTL_LOCK_VOLUME,
                        null(),
                        0,
                        null_mut(),
                        0,
                        &mut ret,
                        null_mut(),
                    ) != 0
                    {
                        locked = true;
                        break;
                    }
                    thread::sleep(Duration::from_millis(120));
                }
                if !locked {
                    // Still dismount to invalidate handles best-effort
                    let _ = DeviceIoControl(
                        h,
                        FSCTL_DISMOUNT_VOLUME,
                        null(),
                        0,
                        null_mut(),
                        0,
                        &mut ret,
                        null_mut(),
                    );
                    CloseHandle(h);
                    return Err(format!(
                        "Could not lock volume {} (close Explorer/apps using this drive and retry).",
                        target
                    ));
                }
                let _ = DeviceIoControl(
                    h,
                    FSCTL_DISMOUNT_VOLUME,
                    null(),
                    0,
                    null_mut(),
                    0,
                    &mut ret,
                    null_mut(),
                );
                handles.push(h);
            }
        }
        Ok(Self { handles })
    }
}

impl Drop for VolumeLockGuard {
    fn drop(&mut self) {
        unsafe {
            for h in self.handles.drain(..) {
                let mut ret = 0u32;
                DeviceIoControl(
                    h,
                    FSCTL_UNLOCK_VOLUME,
                    null(),
                    0,
                    null_mut(),
                    0,
                    &mut ret,
                    null_mut(),
                );
                CloseHandle(h);
            }
        }
    }
}

/// Raw physical disk handle supporting aligned direct I/O (`FILE_FLAG_NO_BUFFERING | FILE_FLAG_WRITE_THROUGH`).
pub struct RawDisk {
    pub disk_number: u32,
    pub handle: HANDLE,
    _locks: Option<VolumeLockGuard>,
}
unsafe impl Send for RawDisk {}
unsafe impl Sync for RawDisk {}

impl RawDisk {
    pub fn open_write(disk_number: u32, lock_volumes: bool) -> Result<Self, String> {
        ensure_safe_target_disk(disk_number)?;
        let locks = if lock_volumes {
            Some(VolumeLockGuard::lock_and_dismount_disk(disk_number)?)
        } else {
            None
        };
        let path = format!(r"\\.\PhysicalDrive{}", disk_number);
        let wide = to_wide(&path);
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_NO_BUFFERING | FILE_FLAG_WRITE_THROUGH,
                null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            let err = unsafe { GetLastError() };
            return Err(format!(
                "Cannot open {} for raw write (Win32 error {}). Run as Administrator.",
                path, err
            ));
        }
        Ok(Self {
            disk_number,
            handle,
            _locks: locks,
        })
    }

    pub fn open_read(disk_number: u32) -> Result<Self, String> {
        let path = format!(r"\\.\PhysicalDrive{}", disk_number);
        let wide = to_wide(&path);
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                GENERIC_READ,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_NO_BUFFERING,
                null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            let err = unsafe { GetLastError() };
            return Err(format!(
                "Cannot open {} for raw read (Win32 error {}). Run as Administrator.",
                path, err
            ));
        }
        Ok(Self {
            disk_number,
            handle,
            _locks: None,
        })
    }

    pub fn seek(&self, offset: u64) -> Result<(), String> {
        let mut new_pos = 0i64;
        let ok = unsafe { SetFilePointerEx(self.handle, offset as i64, &mut new_pos, FILE_BEGIN) };
        if ok == 0 {
            return Err(format!(
                "SetFilePointerEx({}) failed on disk {}: Win32 {}",
                offset,
                self.disk_number,
                unsafe { GetLastError() }
            ));
        }
        Ok(())
    }

    pub fn write_aligned_at(&self, offset: u64, data: &[u8]) -> Result<(), String> {
        self.seek(offset)?;
        let mut written = 0u32;
        let ok = unsafe {
            WriteFile(
                self.handle,
                data.as_ptr(),
                data.len() as u32,
                &mut written,
                null_mut(),
            )
        };
        if ok == 0 || written as usize != data.len() {
            return Err(format!(
                "WriteFile failed on disk {} at offset {} (len={}, wrote={}, Win32={})",
                self.disk_number,
                offset,
                data.len(),
                written,
                unsafe { GetLastError() }
            ));
        }
        Ok(())
    }

    pub fn read_aligned_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, String> {
        self.seek(offset)?;
        let mut read = 0u32;
        let ok = unsafe {
            ReadFile(
                self.handle,
                buf.as_mut_ptr(),
                buf.len() as u32,
                &mut read,
                null_mut(),
            )
        };
        if ok == 0 {
            return Err(format!(
                "ReadFile failed on disk {} at offset {} (len={}, Win32={})",
                self.disk_number,
                offset,
                buf.len(),
                unsafe { GetLastError() }
            ));
        }
        Ok(read as usize)
    }

    pub fn flush(&self) -> Result<(), String> {
        let ok = unsafe { FlushFileBuffers(self.handle) };
        if ok == 0 {
            return Err(format!(
                "FlushFileBuffers failed on disk {}: Win32 {}",
                self.disk_number,
                unsafe { GetLastError() }
            ));
        }
        Ok(())
    }

    pub fn update_properties(&self) {
        unsafe {
            let mut ret = 0u32;
            DeviceIoControl(
                self.handle,
                IOCTL_DISK_UPDATE_PROPERTIES,
                null(),
                0,
                null_mut(),
                0,
                &mut ret,
                null_mut(),
            );
        }
    }

    /// Zero primary (first 1 MiB) and backup GPT (last 1 MiB) metadata areas.
    pub fn zero_partition_tables(&self, disk_size_bytes: u64) -> Result<(), String> {
        let mut buf = AlignedBuffer::new(1024 * 1024)?;
        buf.as_mut_slice().fill(0);
        self.write_aligned_at(0, buf.as_slice())?;
        if disk_size_bytes > 2 * 1024 * 1024 {
            let tail = (disk_size_bytes - 1024 * 1024) & !(ALIGN_BYTES as u64 - 1);
            let _ = self.write_aligned_at(tail, buf.as_slice());
        }
        self.flush()?;
        Ok(())
    }

    /// Create an MBR or GPT partition table with custom partition descriptors via Win32 IOCTL.
    pub fn create_mbr_layout(&self, parts: &[MbrPartSpec]) -> Result<(), String> {
        ensure_safe_target_disk(self.disk_number)?;
        let sig = random_u32();
        unsafe {
            let mut cd: CREATE_DISK = zeroed();
            cd.PartitionStyle = PARTITION_STYLE_MBR;
            cd.Anonymous.Mbr.Signature = sig;
            let mut ret = 0u32;
            let ok = DeviceIoControl(
                self.handle,
                IOCTL_DISK_CREATE_DISK,
                &cd as *const _ as *const _,
                size_of::<CREATE_DISK>() as u32,
                null_mut(),
                0,
                &mut ret,
                null_mut(),
            );
            if ok == 0 {
                return Err(format!(
                    "IOCTL_DISK_CREATE_DISK (MBR) failed: Win32 {}",
                    GetLastError()
                ));
            }

            let count = parts.len().max(1);
            let hdr_size = size_of::<DRIVE_LAYOUT_INFORMATION_EX>() - size_of::<PARTITION_INFORMATION_EX>();
            let total_size = hdr_size + count * size_of::<PARTITION_INFORMATION_EX>();
            let mut buf = vec![0u8; total_size];
            let layout = &mut *(buf.as_mut_ptr() as *mut DRIVE_LAYOUT_INFORMATION_EX);
            layout.PartitionStyle = PARTITION_STYLE_MBR as u32;
            layout.PartitionCount = parts.len() as u32;
            layout.Anonymous.Mbr.Signature = sig;

            let entries = std::slice::from_raw_parts_mut(
                layout.PartitionEntry.as_mut_ptr(),
                parts.len(),
            );
            for (i, p) in parts.iter().enumerate() {
                entries[i].PartitionStyle = PARTITION_STYLE_MBR;
                entries[i].StartingOffset = p.start_offset as i64;
                entries[i].PartitionLength = p.length as i64;
                entries[i].PartitionNumber = (i + 1) as u32;
                entries[i].RewritePartition = 1;
                entries[i].Anonymous.Mbr.PartitionType = p.part_type;
                entries[i].Anonymous.Mbr.BootIndicator = if p.bootable { 1 } else { 0 };
                entries[i].Anonymous.Mbr.RecognizedPartition = 1;
                entries[i].Anonymous.Mbr.HiddenSectors = (p.start_offset / 512) as u32;
            }

            let ok2 = DeviceIoControl(
                self.handle,
                IOCTL_DISK_SET_DRIVE_LAYOUT_EX,
                buf.as_ptr() as *const _,
                total_size as u32,
                null_mut(),
                0,
                &mut ret,
                null_mut(),
            );
            if ok2 == 0 {
                return Err(format!(
                    "IOCTL_DISK_SET_DRIVE_LAYOUT_EX (MBR) failed: Win32 {}",
                    GetLastError()
                ));
            }
        }
        self.flush()?;
        self.update_properties();
        Ok(())
    }

    pub fn create_gpt_layout(&self, disk_size_bytes: u64, parts: &[GptPartSpec]) -> Result<(), String> {
        ensure_safe_target_disk(self.disk_number)?;
        let disk_guid = random_guid();
        let usable_start = 1024 * 1024i64;
        let usable_end = ((disk_size_bytes.saturating_sub(1024 * 1024)) & !(512u64 - 1)) as i64;
        unsafe {
            let mut cd: CREATE_DISK = zeroed();
            cd.PartitionStyle = PARTITION_STYLE_GPT;
            cd.Anonymous.Gpt.DiskId = disk_guid;
            cd.Anonymous.Gpt.MaxPartitionCount = 128;
            let mut ret = 0u32;
            let ok = DeviceIoControl(
                self.handle,
                IOCTL_DISK_CREATE_DISK,
                &cd as *const _ as *const _,
                size_of::<CREATE_DISK>() as u32,
                null_mut(),
                0,
                &mut ret,
                null_mut(),
            );
            if ok == 0 {
                return Err(format!(
                    "IOCTL_DISK_CREATE_DISK (GPT) failed: Win32 {}",
                    GetLastError()
                ));
            }

            let count = parts.len().max(1);
            let hdr_size = size_of::<DRIVE_LAYOUT_INFORMATION_EX>() - size_of::<PARTITION_INFORMATION_EX>();
            let total_size = hdr_size + count * size_of::<PARTITION_INFORMATION_EX>();
            let mut buf = vec![0u8; total_size];
            let layout = &mut *(buf.as_mut_ptr() as *mut DRIVE_LAYOUT_INFORMATION_EX);
            layout.PartitionStyle = PARTITION_STYLE_GPT as u32;
            layout.PartitionCount = parts.len() as u32;
            layout.Anonymous.Gpt.DiskId = disk_guid;
            layout.Anonymous.Gpt.StartingUsableOffset = usable_start;
            layout.Anonymous.Gpt.UsableLength = usable_end - usable_start;
            layout.Anonymous.Gpt.MaxPartitionCount = 128;

            let entries = std::slice::from_raw_parts_mut(
                layout.PartitionEntry.as_mut_ptr(),
                parts.len(),
            );
            for (i, p) in parts.iter().enumerate() {
                entries[i].PartitionStyle = PARTITION_STYLE_GPT;
                entries[i].StartingOffset = p.start_offset as i64;
                entries[i].PartitionLength = p.length as i64;
                entries[i].PartitionNumber = (i + 1) as u32;
                entries[i].RewritePartition = 1;
                entries[i].Anonymous.Gpt.PartitionType = p.type_guid;
                entries[i].Anonymous.Gpt.PartitionId = random_guid();
                entries[i].Anonymous.Gpt.Attributes = p.attributes;
                let wname: Vec<u16> = p.name.encode_utf16().take(35).collect();
                entries[i].Anonymous.Gpt.Name[..wname.len()].copy_from_slice(&wname);
            }

            let ok2 = DeviceIoControl(
                self.handle,
                IOCTL_DISK_SET_DRIVE_LAYOUT_EX,
                buf.as_ptr() as *const _,
                total_size as u32,
                null_mut(),
                0,
                &mut ret,
                null_mut(),
            );
            if ok2 == 0 {
                return Err(format!(
                    "IOCTL_DISK_SET_DRIVE_LAYOUT_EX (GPT) failed: Win32 {}",
                    GetLastError()
                ));
            }
        }
        self.flush()?;
        self.update_properties();
        Ok(())
    }
}

impl Drop for RawDisk {
    fn drop(&mut self) {
        if self.handle != INVALID_HANDLE_VALUE && !self.handle.is_null() {
            unsafe {
                CloseHandle(self.handle);
            }
            self.handle = INVALID_HANDLE_VALUE;
        }
    }
}

/// Adapts a `RawDisk` (which requires 4096-byte aligned I/O) to `std::io::Write + Seek`
/// for our pure-Rust FAT32 and ext4 formatters using read-modify-write caching of 1 MiB or 4 KiB blocks.
pub struct AlignedDiskWriter<'a> {
    disk: &'a RawDisk,
    pos: u64,
    sector_buf: AlignedBuffer,
}

impl<'a> AlignedDiskWriter<'a> {
    pub fn new(disk: &'a RawDisk) -> Result<Self, String> {
        Ok(Self {
            disk,
            pos: 0,
            sector_buf: AlignedBuffer::new(ALIGN_BYTES)?,
        })
    }
}

impl<'a> Write for AlignedDiskWriter<'a> {
    fn write(&mut self, mut buf: &[u8]) -> std::io::Result<usize> {
        let total = buf.len();
        while !buf.is_empty() {
            let aligned_off = self.pos & !(ALIGN_BYTES as u64 - 1);
            let inner_off = (self.pos - aligned_off) as usize;
            let take = (ALIGN_BYTES - inner_off).min(buf.len());

            if inner_off != 0 || take < ALIGN_BYTES {
                self.disk
                    .read_aligned_at(aligned_off, self.sector_buf.as_mut_slice())
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
            }
            self.sector_buf.as_mut_slice()[inner_off..inner_off + take]
                .copy_from_slice(&buf[..take]);
            self.disk
                .write_aligned_at(aligned_off, self.sector_buf.as_slice())
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;

            self.pos += take as u64;
            buf = &buf[take..];
        }
        Ok(total)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.disk
            .flush()
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))
    }
}

impl<'a> Seek for AlignedDiskWriter<'a> {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        let next = match pos {
            SeekFrom::Start(n) => n as i128,
            SeekFrom::Current(d) => self.pos as i128 + d as i128,
            SeekFrom::End(_) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Unsupported,
                    "SeekFrom::End not supported on RawDisk",
                ));
            }
        };
        if next < 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "Negative seek",
            ));
        }
        self.pos = next as u64;
        Ok(self.pos)
    }
}

#[derive(Debug, Clone)]
pub struct MbrPartSpec {
    pub start_offset: u64,
    pub length: u64,
    pub part_type: u8,
    pub bootable: bool,
}

#[derive(Clone)]
pub struct GptPartSpec {
    pub start_offset: u64,
    pub length: u64,
    pub type_guid: GUID,
    pub attributes: u64,
    pub name: String,
}

/// Write raw MBR bootstrap bytes (first 440 bytes) while strictly preserving the existing
/// disk signature, partition table entries (offset 446..510), and `0x55AA` trailer.
pub fn write_mbr_boot_code(disk_number: u32, boot_code: &[u8]) -> Result<(), String> {
    let raw = RawDisk::open_write(disk_number, true)?;
    let mut sector = AlignedBuffer::new(ALIGN_BYTES)?;
    raw.read_aligned_at(0, sector.as_mut_slice())?;
    let copy_len = boot_code.len().min(440);
    sector.as_mut_slice()[..copy_len].copy_from_slice(&boot_code[..copy_len]);
    if copy_len < 440 {
        sector.as_mut_slice()[copy_len..440].fill(0);
    }
    sector.as_mut_slice()[510] = 0x55;
    sector.as_mut_slice()[511] = 0xAA;
    raw.write_aligned_at(0, sector.as_slice())?;
    raw.flush()?;
    Ok(())
}

/// Wait up to `timeout_ms` for Windows to mount a partition starting near `expected_offset`
/// and return its drive letter (`E:`) or volume GUID path.
pub fn wait_for_partition_letter(disk_number: u32, expected_offset: u64, timeout_ms: u64) -> Option<String> {
    let deadline = std::time::Instant::now() + Duration::from_millis(timeout_ms);
    while std::time::Instant::now() < deadline {
        for v in volumes_on_disk(disk_number) {
            if v.start_offset.abs_diff(expected_offset) < 2 * 1024 * 1024 {
                if let Some(letter) = v.drive_letters.first() {
                    return Some(letter.clone());
                }
            }
        }
        thread::sleep(Duration::from_millis(250));
    }
    // Fallback: assign first free drive letter via diskpart script
    None
}

fn random_u32() -> u32 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0xA5A5_1234);
    ((nanos ^ (nanos >> 32)) as u32).wrapping_mul(2654435761)
}

fn random_guid() -> GUID {
    let a = random_u32();
    let b = random_u32().rotate_left(13) ^ 0x5F37_59DF;
    let c = random_u32().rotate_left(7) ^ 0xDECA_FBAD;
    let d = random_u32().rotate_right(11) ^ 0x1337_BEEF;
    let c_b = c.to_le_bytes();
    let d_b = d.to_le_bytes();
    GUID {
        data1: a,
        data2: (b & 0xFFFF) as u16,
        data3: (((b >> 16) as u16) & 0x0FFF) | 0x4000,
        data4: [
            (c_b[0] & 0x3F) | 0x80,
            c_b[1],
            c_b[2],
            c_b[3],
            d_b[0],
            d_b[1],
            d_b[2],
            d_b[3],
        ],
    }
}
