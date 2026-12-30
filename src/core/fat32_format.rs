use std::io::{Seek, SeekFrom, Write};

pub const SECTOR_SIZE: u64 = 512;
const RESERVED_SECTORS: u32 = 32;
const NUM_FATS: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fat32BootCode<'a> {
    None,
    /// Raw boot code copied into offset 0x52 (e.g. ms-sys br_fat32fd_0x52 or br_fat32nt_0x52)
    AtOffset52(&'a [u8]),
}

#[derive(Debug, Clone)]
pub struct Fat32FormatSummary {
    pub total_sectors: u64,
    pub sectors_per_cluster: u8,
    pub fat_size_sectors: u32,
    pub total_clusters: u32,
    pub volume_label: String,
    pub serial_number: u32,
}

/// Choose optimal sectors-per-cluster following Microsoft FAT32 specification
/// supporting partitions from 32 MiB up to 2 TiB (bypasses Windows 32 GB limit).
pub fn choose_sectors_per_cluster(partition_bytes: u64) -> u8 {
    const MIB: u64 = 1024 * 1024;
    const GIB: u64 = 1024 * MIB;
    if partition_bytes <= 260 * MIB {
        1
    } else if partition_bytes <= 8 * GIB {
        8
    } else if partition_bytes <= 16 * GIB {
        16
    } else if partition_bytes <= 32 * GIB {
        32
    } else if partition_bytes <= 512 * GIB {
        64
    } else {
        128
    }
}

/// Encode an 11-byte uppercase FAT volume label padded with ASCII spaces.
pub fn encode_fat_label(label: &str) -> [u8; 11] {
    let mut out = [b' '; 11];
    let mut pos = 0usize;
    for ch in label.chars() {
        if pos >= 11 {
            break;
        }
        let u = ch.to_ascii_uppercase();
        let valid = u.is_ascii_alphanumeric() || matches!(u, '_' | '-' | ' ' | '$');
        out[pos] = if valid { u as u8 } else { b'_' };
        pos += 1;
    }
    if label.trim().is_empty() {
        out.copy_from_slice(b"OMNIFLASH  ");
    }
    out
}

fn compute_fat_size_sectors(total_sectors: u32, reserved: u32, num_fats: u32, spc: u32) -> u32 {
    let tmp1 = total_sectors.saturating_sub(reserved) as u64;
    let tmp2 = (256u64 * spc as u64 + num_fats as u64) / 2;
    let mut fat_sz = ((tmp1 + tmp2 - 1) / tmp2) as u32;
    // Refine downwards if slightly overestimated
    while fat_sz > 1 {
        let data_sectors = total_sectors
            .saturating_sub(reserved)
            .saturating_sub(num_fats * (fat_sz - 1));
        let clusters = data_sectors / spc;
        let needed_bytes = (clusters as u64 + 2) * 4;
        let needed_sectors = needed_bytes.div_ceil(SECTOR_SIZE) as u32;
        if needed_sectors <= fat_sz - 1 {
            fat_sz -= 1;
        } else {
            break;
        }
    }
    fat_sz
}

/// Format a stream/partition starting at `base_offset` with length `partition_bytes`.
/// Supports up to 2 TiB (512-byte sectors). Works identically on files and locked raw disk handles.
pub fn format_fat32<W: Write + Seek>(
    writer: &mut W,
    base_offset: u64,
    partition_bytes: u64,
    partition_lba_start: u32,
    label: &str,
    boot_code: Fat32BootCode<'_>,
) -> Result<Fat32FormatSummary, String> {
    if partition_bytes < 33 * 1024 * 1024 {
        return Err(format!(
            "Partition too small for FAT32: {} bytes (minimum ~33 MiB)",
            partition_bytes
        ));
    }
    let total_sectors_u64 = partition_bytes / SECTOR_SIZE;
    if total_sectors_u64 > u32::MAX as u64 {
        return Err(format!(
            "Partition exceeds FAT32 2 TiB limit: {} sectors",
            total_sectors_u64
        ));
    }
    let total_sectors = total_sectors_u64 as u32;
    let mut spc = choose_sectors_per_cluster(partition_bytes) as u32;

    // Ensure cluster count is at least 65525 (FAT32 spec minimum)
    let mut fat_size = compute_fat_size_sectors(total_sectors, RESERVED_SECTORS, NUM_FATS, spc);
    let mut data_sectors = total_sectors
        .saturating_sub(RESERVED_SECTORS)
        .saturating_sub(NUM_FATS * fat_size);
    let mut total_clusters = data_sectors / spc;

    while total_clusters < 65_525 && spc > 1 {
        spc /= 2;
        fat_size = compute_fat_size_sectors(total_sectors, RESERVED_SECTORS, NUM_FATS, spc);
        data_sectors = total_sectors
            .saturating_sub(RESERVED_SECTORS)
            .saturating_sub(NUM_FATS * fat_size);
        total_clusters = data_sectors / spc;
    }
    if total_clusters < 65_525 {
        return Err(format!(
            "Volume has only {} clusters (< 65525 required for FAT32)",
            total_clusters
        ));
    }

    let label_bytes = encode_fat_label(label);
    let label_clean = String::from_utf8_lossy(&label_bytes).trim().to_string();
    let serial_number: u32 = {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x2026_1230);
        ((nanos ^ (nanos >> 32)) as u32).wrapping_mul(2654435761)
    };

    // 1. Build Boot Sector (VBR)
    let mut boot = [0u8; 512];
    boot[0] = 0xEB;
    boot[1] = 0x58;
    boot[2] = 0x90;
    boot[3..11].copy_from_slice(b"MSWIN4.1");
    boot[11..13].copy_from_slice(&(SECTOR_SIZE as u16).to_le_bytes()); // BPB_BytsPerSec
    boot[13] = spc as u8; // BPB_SecPerClus
    boot[14..16].copy_from_slice(&(RESERVED_SECTORS as u16).to_le_bytes()); // BPB_RsvdSecCnt
    boot[16] = NUM_FATS as u8; // BPB_NumFATs
    // BPB_RootEntCnt = 0, BPB_TotSec16 = 0
    boot[21] = 0xF8; // BPB_Media (fixed/HDD style)
    // BPB_FATSz16 = 0
    boot[24..26].copy_from_slice(&63u16.to_le_bytes()); // BPB_SecPerTrk
    boot[26..28].copy_from_slice(&255u16.to_le_bytes()); // BPB_NumHeads
    boot[28..32].copy_from_slice(&partition_lba_start.to_le_bytes()); // BPB_HiddSec
    boot[32..36].copy_from_slice(&total_sectors.to_le_bytes()); // BPB_TotSec32
    boot[36..40].copy_from_slice(&fat_size.to_le_bytes()); // BPB_FATSz32
    // BPB_ExtFlags = 0, BPB_FSVer = 0
    boot[44..48].copy_from_slice(&2u32.to_le_bytes()); // BPB_RootClus
    boot[48..50].copy_from_slice(&1u16.to_le_bytes()); // BPB_FSInfo
    boot[50..52].copy_from_slice(&6u16.to_le_bytes()); // BPB_BkBootSec
    boot[64] = 0x80; // BS_DrvNum
    boot[66] = 0x29; // BS_BootSig
    boot[67..71].copy_from_slice(&serial_number.to_le_bytes()); // BS_VolID
    boot[71..82].copy_from_slice(&label_bytes); // BS_VolLab
    boot[82..90].copy_from_slice(b"FAT32   "); // BS_FilSysType

    // Inject custom boot code if supplied (e.g. FreeDOS or NT60)
    match boot_code {
        Fat32BootCode::None => {}
        Fat32BootCode::AtOffset52(code) => {
            // Preserve BPB fields up to 0x5A when copying ms-sys br_fat32*_0x52
            let dst_start = 0x52usize;
            let max_len = 510usize.saturating_sub(dst_start);
            let copy_len = code.len().min(max_len);
            // If code begins with FAT32 string ("FAT32   " at 0x52..0x5A), copy cleanly
            boot[dst_start..dst_start + copy_len].copy_from_slice(&code[..copy_len]);
            boot[82..90].copy_from_slice(b"FAT32   ");
        }
    }
    boot[510] = 0x55;
    boot[511] = 0xAA;

    // 2. Build FSInfo sector (LBA 1)
    let mut fsinfo = [0u8; 512];
    fsinfo[0..4].copy_from_slice(&0x4161_5252u32.to_le_bytes()); // FSI_LeadSig
    fsinfo[484..488].copy_from_slice(&0x6141_7272u32.to_le_bytes()); // FSI_StrucSig
    let free_clusters = total_clusters.saturating_sub(1); // cluster 2 is root dir
    fsinfo[488..492].copy_from_slice(&free_clusters.to_le_bytes());
    fsinfo[492..496].copy_from_slice(&3u32.to_le_bytes()); // FSI_Nxt_Free
    fsinfo[510] = 0x55;
    fsinfo[511] = 0xAA;

    // 3. Write reserved area (32 sectors = 16 KiB)
    let mut reserved = vec![0u8; (RESERVED_SECTORS as usize) * 512];
    reserved[0..512].copy_from_slice(&boot);
    reserved[512..1024].copy_from_slice(&fsinfo);
    // Backup boot sector at LBA 6 and backup FSInfo at LBA 7
    reserved[6 * 512..7 * 512].copy_from_slice(&boot);
    reserved[7 * 512..8 * 512].copy_from_slice(&fsinfo);

    writer
        .seek(SeekFrom::Start(base_offset))
        .map_err(|e| format!("FAT32 seek reserved: {}", e))?;
    writer
        .write_all(&reserved)
        .map_err(|e| format!("FAT32 write reserved: {}", e))?;

    // 4. Write FAT1 and FAT2 zeroed in 1 MiB chunks, with first 3 entries initialized
    let fat_bytes = (fat_size as u64) * SECTOR_SIZE;
    let zero_buf = vec![0u8; 1024 * 1024];
    let mut first_chunk = vec![0u8; (1024 * 1024).min(fat_bytes as usize)];
    first_chunk[0..4].copy_from_slice(&0x0FFF_FFF8u32.to_le_bytes()); // Entry 0: media
    first_chunk[4..8].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes()); // Entry 1: clean EOC
    first_chunk[8..12].copy_from_slice(&0x0FFF_FFFFu32.to_le_bytes()); // Entry 2: root dir EOC

    for fat_idx in 0..NUM_FATS {
        let fat_off = base_offset
            + (RESERVED_SECTORS as u64) * SECTOR_SIZE
            + (fat_idx as u64) * fat_bytes;
        writer
            .seek(SeekFrom::Start(fat_off))
            .map_err(|e| format!("FAT32 seek FAT{}: {}", fat_idx + 1, e))?;
        writer
            .write_all(&first_chunk)
            .map_err(|e| format!("FAT32 write FAT{} head: {}", fat_idx + 1, e))?;
        let mut remaining = fat_bytes - first_chunk.len() as u64;
        while remaining > 0 {
            let chunk = (remaining as usize).min(zero_buf.len());
            writer
                .write_all(&zero_buf[..chunk])
                .map_err(|e| format!("FAT32 zero FAT{}: {}", fat_idx + 1, e))?;
            remaining -= chunk as u64;
        }
    }

    // 5. Write Root Directory Cluster (cluster 2) containing volume label entry
    let root_off = base_offset + ((RESERVED_SECTORS + NUM_FATS * fat_size) as u64) * SECTOR_SIZE;
    let cluster_bytes = (spc as usize) * 512;
    let mut root = vec![0u8; cluster_bytes];
    root[0..11].copy_from_slice(&label_bytes);
    root[11] = 0x08; // ATTR_VOLUME_ID
    writer
        .seek(SeekFrom::Start(root_off))
        .map_err(|e| format!("FAT32 seek root: {}", e))?;
    writer
        .write_all(&root)
        .map_err(|e| format!("FAT32 write root: {}", e))?;
    writer.flush().map_err(|e| format!("FAT32 flush: {}", e))?;

    Ok(Fat32FormatSummary {
        total_sectors: total_sectors as u64,
        sectors_per_cluster: spc as u8,
        fat_size_sectors: fat_size,
        total_clusters,
        volume_label: label_clean,
        serial_number,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn fat32_large_volume_layout_valid() {
        // Test 64 MiB volume (small valid FAT32)
        let size = 64 * 1024 * 1024u64;
        let mut buf = vec![0u8; size as usize];
        let mut cur = Cursor::new(&mut buf[..]);
        let summary = format_fat32(
            &mut cur,
            0,
            size,
            2048,
            "OMNI TEST",
            Fat32BootCode::None,
        )
        .expect("fat32 format failed");

        assert!(summary.total_clusters >= 65_525);
        assert_eq!(&buf[510..512], &[0x55, 0xAA]);
        assert_eq!(&buf[82..90], b"FAT32   ");
        assert_eq!(&buf[71..82], b"OMNI TEST  ");
        // FSInfo signatures
        assert_eq!(&buf[512..516], &0x4161_5252u32.to_le_bytes());
        assert_eq!(&buf[512 + 484..512 + 488], &0x6141_7272u32.to_le_bytes());
        // Backup boot sector at LBA 6
        assert_eq!(&buf[6 * 512..7 * 512], &buf[0..512]);
        // FAT1 entries 0..2
        let fat1 = 32 * 512;
        assert_eq!(&buf[fat1..fat1 + 4], &0x0FFF_FFF8u32.to_le_bytes());
        assert_eq!(&buf[fat1 + 8..fat1 + 12], &0x0FFF_FFFFu32.to_le_bytes());
        // Cluster sizing for 64 GiB (> 32 GiB Windows limit)
        assert_eq!(choose_sectors_per_cluster(64 * 1024 * 1024 * 1024), 64);
    }
}
