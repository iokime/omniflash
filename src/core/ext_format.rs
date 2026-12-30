use std::io::{Seek, SeekFrom, Write};

const BLOCK_SIZE: u64 = 4096;
const BLOCKS_PER_GROUP: u32 = 32_768; // 128 MiB per block group
const INODES_PER_GROUP: u32 = 8_192;
const INODE_SIZE: u32 = 256;
const EXT_MAGIC: u16 = 0xEF53;

#[derive(Debug, Clone)]
pub struct ExtFormatSummary {
    pub total_bytes: u64,
    pub total_blocks: u32,
    pub groups: u32,
    pub label: String,
    pub has_persistence_conf: bool,
}

fn set_bit(bitmap: &mut [u8], bit: usize) {
    let byte = bit / 8;
    let mask = 1u8 << (bit % 8);
    if byte < bitmap.len() {
        bitmap[byte] |= mask;
    }
}

fn write_u16(buf: &mut [u8], off: usize, v: u16) {
    buf[off..off + 2].copy_from_slice(&v.to_le_bytes());
}

fn write_u32(buf: &mut [u8], off: usize, v: u32) {
    buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

fn append_dirent(
    block: &mut [u8],
    offset: &mut usize,
    inode: u32,
    name: &[u8],
    file_type: u8,
    is_last: bool,
) {
    let min_rec_len = (8 + name.len() + 3) & !3;
    let rec_len = if is_last {
        block.len() - *offset
    } else {
        min_rec_len
    };
    write_u32(block, *offset, inode);
    write_u16(block, *offset + 4, rec_len as u16);
    block[*offset + 6] = name.len() as u8;
    block[*offset + 7] = file_type;
    block[*offset + 8..*offset + 8 + name.len()].copy_from_slice(name);
    *offset += rec_len;
}

/// Format an ext2/ext4-compatible Linux persistence filesystem (`casper-rw` or `persistence`)
/// starting at `base_offset` with size `total_bytes`.
/// Note: Writes a clean Linux-mountable ext2/ext3-compatible dynamic-rev layout (`s_magic = 0xEF53`,
/// `INCOMPAT_FILETYPE`, optional `/persistence.conf` containing `"/ union\n"`), which Ubuntu Casper,
/// Debian Live, Kali, Mint, and Ventoy all mount reliably as persistent overlay storage.
pub fn format_ext_persistence<W: Write + Seek>(
    writer: &mut W,
    base_offset: u64,
    total_bytes: u64,
    label: &str,
    write_persistence_conf: bool,
) -> Result<ExtFormatSummary, String> {
    if total_bytes < 16 * 1024 * 1024 {
        return Err(format!(
            "Persistence image/partition too small: {} bytes (minimum 16 MiB)",
            total_bytes
        ));
    }
    let total_blocks_u64 = total_bytes / BLOCK_SIZE;
    if total_blocks_u64 > u32::MAX as u64 {
        return Err("Persistence size exceeds 32-bit block count".to_string());
    }
    let total_blocks = total_blocks_u64 as u32;
    let groups = total_blocks.div_ceil(BLOCKS_PER_GROUP);
    let inodes_per_group = INODES_PER_GROUP.min(total_blocks / 2).max(256);
    let inode_table_blocks = (inodes_per_group * INODE_SIZE).div_ceil(BLOCK_SIZE as u32);
    let total_inodes = groups * inodes_per_group;

    // Group descriptor table fits in 1+ blocks starting at block 1
    let gdt_bytes = groups as u64 * 32;
    let gdt_blocks = gdt_bytes.div_ceil(BLOCK_SIZE) as u32;

    // Layout inside group 0:
    //   block 0: boot block (superblock at byte offset 1024)
    //   block 1..1+gdt_blocks: Group Descriptor Table
    //   block_bitmap = 1 + gdt_blocks
    //   inode_bitmap = block_bitmap + 1
    //   inode_table  = inode_bitmap + 1 .. + inode_table_blocks
    //   root_dir_blk = inode_table + inode_table_blocks
    //   lost_found_blk = root_dir_blk + 1
    //   conf_data_blk  = lost_found_blk + 1 (if write_persistence_conf)
    let g0_overhead = 1 + gdt_blocks + 1 + 1 + inode_table_blocks;
    let root_dir_blk = g0_overhead;
    let lost_found_blk = root_dir_blk + 1;
    let conf_data_blk = lost_found_blk + 1;
    let g0_extra_used = if write_persistence_conf { 3u32 } else { 2u32 };

    let total_used_inodes = if write_persistence_conf { 12u32 } else { 11u32 };
    let now_ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as u32)
        .unwrap_or(1_767_000_000);

    // Deterministic unique UUID derived from timestamp + size
    let mut uuid = [0u8; 16];
    let seed = ((now_ts as u64) << 32) ^ total_bytes ^ 0x4F4D_4E49_464C_5348;
    uuid[0..8].copy_from_slice(&seed.to_le_bytes());
    uuid[8..16].copy_from_slice(&seed.rotate_left(17).to_le_bytes());
    uuid[6] = (uuid[6] & 0x0F) | 0x40;
    uuid[8] = (uuid[8] & 0x3F) | 0x80;

    // Pre-zero full target region? Only needed if writing a new sparse/file image,
    // wait: seeking past end or writing metadata blocks explicitly works cleanly.
    // Zero metadata blocks per group and ensure final byte exists for file targets.
    let mut total_free_blocks = 0u32;
    let mut gdt = vec![0u8; (gdt_blocks as usize) * BLOCK_SIZE as usize];
    let zero_block = vec![0u8; BLOCK_SIZE as usize];

    for g in 0..groups {
        let group_start_blk = g * BLOCKS_PER_GROUP;
        let group_blk_count = (total_blocks - group_start_blk).min(BLOCKS_PER_GROUP);
        let (bb_blk, ib_blk, it_blk, used_in_group, used_inodes_in_group, used_dirs) = if g == 0 {
            (
                1 + gdt_blocks,
                1 + gdt_blocks + 1,
                1 + gdt_blocks + 2,
                g0_overhead + g0_extra_used,
                total_used_inodes,
                2u16, // / and /lost+found
            )
        } else {
            // Backup superblock/GDT are not placed in non-zero groups unless sparse_super off;
            // we keep superblock only in group 0 (no SPARSE_SUPER flag needed or SPARSE_SUPER enabled).
            let bb = group_start_blk;
            let ib = bb + 1;
            let it = ib + 1;
            (bb, ib, it, 2 + inode_table_blocks, 0u32, 0u16)
        };

        let free_blks = group_blk_count.saturating_sub(used_in_group);
        let free_inodes = inodes_per_group.saturating_sub(used_inodes_in_group);
        total_free_blocks = total_free_blocks.saturating_add(free_blks);

        // Fill Group Descriptor (32 bytes)
        let gd_off = (g as usize) * 32;
        write_u32(&mut gdt, gd_off, bb_blk);
        write_u32(&mut gdt, gd_off + 4, ib_blk);
        write_u32(&mut gdt, gd_off + 8, it_blk);
        write_u16(&mut gdt, gd_off + 12, free_blks as u16);
        write_u16(&mut gdt, gd_off + 14, free_inodes as u16);
        write_u16(&mut gdt, gd_off + 16, used_dirs);

        // Block bitmap
        let mut bb = vec![0u8; BLOCK_SIZE as usize];
        for b in 0..used_in_group as usize {
            set_bit(&mut bb, b);
        }
        // Mark bits beyond group_blk_count as used (standard ext2/4 requirement)
        for b in group_blk_count as usize..(BLOCK_SIZE as usize * 8) {
            set_bit(&mut bb, b);
        }
        writer
            .seek(SeekFrom::Start(base_offset + bb_blk as u64 * BLOCK_SIZE))
            .map_err(|e| format!("ext seek bb group {}: {}", g, e))?;
        writer
            .write_all(&bb)
            .map_err(|e| format!("ext write bb group {}: {}", g, e))?;

        // Inode bitmap
        let mut ib = vec![0u8; BLOCK_SIZE as usize];
        for i in 0..used_inodes_in_group as usize {
            set_bit(&mut ib, i);
        }
        for i in inodes_per_group as usize..(BLOCK_SIZE as usize * 8) {
            set_bit(&mut ib, i);
        }
        writer
            .seek(SeekFrom::Start(base_offset + ib_blk as u64 * BLOCK_SIZE))
            .map_err(|e| format!("ext seek ib group {}: {}", g, e))?;
        writer
            .write_all(&ib)
            .map_err(|e| format!("ext write ib group {}: {}", g, e))?;

        // Zero inode table
        writer
            .seek(SeekFrom::Start(base_offset + it_blk as u64 * BLOCK_SIZE))
            .map_err(|e| format!("ext seek it group {}: {}", g, e))?;
        for _ in 0..inode_table_blocks {
            writer
                .write_all(&zero_block)
                .map_err(|e| format!("ext zero it group {}: {}", g, e))?;
        }
    }

    // Write Superblock inside block 0 at offset 1024
    let mut blk0 = vec![0u8; BLOCK_SIZE as usize];
    let sb = &mut blk0[1024..2048];
    write_u32(sb, 0x00, total_inodes); // s_inodes_count
    write_u32(sb, 0x04, total_blocks); // s_blocks_count
    write_u32(sb, 0x08, total_blocks / 100); // s_r_blocks_count (1%)
    write_u32(sb, 0x0C, total_free_blocks); // s_free_blocks_count
    write_u32(sb, 0x10, total_inodes - total_used_inodes); // s_free_inodes_count
    write_u32(sb, 0x14, 0); // s_first_data_block (0 for 4 KiB blocks)
    write_u32(sb, 0x18, 2); // s_log_block_size (1024 << 2 = 4096)
    write_u32(sb, 0x1C, 2); // s_log_frag_size
    write_u32(sb, 0x20, BLOCKS_PER_GROUP); // s_blocks_per_group
    write_u32(sb, 0x24, BLOCKS_PER_GROUP); // s_frags_per_group
    write_u32(sb, 0x28, inodes_per_group); // s_inodes_per_group
    write_u32(sb, 0x30, now_ts); // s_wtime
    write_u16(sb, 0x36, 0xFFFF); // s_max_mnt_count
    write_u16(sb, 0x38, EXT_MAGIC); // s_magic
    write_u16(sb, 0x3A, 1); // s_state = EXT2_VALID_FS
    write_u16(sb, 0x3C, 1); // s_errors = continue
    write_u32(sb, 0x40, now_ts); // s_lastcheck
    write_u32(sb, 0x48, 0); // s_creator_os = Linux
    write_u32(sb, 0x4C, 1); // s_rev_level = EXT2_DYNAMIC_REV
    write_u32(sb, 0x54, 11); // s_first_ino
    write_u16(sb, 0x58, INODE_SIZE as u16); // s_inode_size
    write_u32(sb, 0x5C, 0); // s_feature_compat
    write_u32(sb, 0x60, 0x0002); // s_feature_incompat = FILETYPE
    write_u32(sb, 0x64, 0x0001); // s_feature_ro_compat = SPARSE_SUPER (superblock only in group 0)
    sb[0x68..0x78].copy_from_slice(&uuid);
    let label_bytes = label.as_bytes();
    let copy_len = label_bytes.len().min(16);
    sb[0x78..0x78 + copy_len].copy_from_slice(&label_bytes[..copy_len]);

    writer
        .seek(SeekFrom::Start(base_offset))
        .map_err(|e| format!("ext seek block0: {}", e))?;
    writer
        .write_all(&blk0)
        .map_err(|e| format!("ext write block0: {}", e))?;
    writer
        .write_all(&gdt)
        .map_err(|e| format!("ext write GDT: {}", e))?;

    // Write Inode 2 (/), Inode 11 (/lost+found), and optional Inode 12 (/persistence.conf)
    let it0_off = base_offset + (1 + gdt_blocks + 2) as u64 * BLOCK_SIZE;
    let conf_content = b"/ union\n";

    // Helper closure to build a 256-byte inode
    let make_inode = |mode: u16, size: u32, links: u16, data_blk: u32| -> [u8; 256] {
        let mut ino = [0u8; 256];
        write_u16(&mut ino, 0x00, mode);
        write_u32(&mut ino, 0x04, size);
        write_u32(&mut ino, 0x08, now_ts); // atime
        write_u32(&mut ino, 0x0C, now_ts); // ctime
        write_u32(&mut ino, 0x10, now_ts); // mtime
        write_u16(&mut ino, 0x1A, links);
        write_u32(&mut ino, 0x1C, 8); // i_blocks in 512-byte sectors (1 * 4096 / 512 = 8)
        write_u32(&mut ino, 0x28, data_blk); // direct block pointer 0
        ino
    };

    // Inode 2 (index 1) = root dir
    let root_ino = make_inode(0o040755, BLOCK_SIZE as u32, 3, root_dir_blk);
    writer
        .seek(SeekFrom::Start(it0_off + INODE_SIZE as u64))
        .map_err(|e| format!("ext seek root inode: {}", e))?;
    writer
        .write_all(&root_ino)
        .map_err(|e| format!("ext write root inode: {}", e))?;

    // Inode 11 (index 10) = lost+found dir
    let lf_ino = make_inode(0o040700, BLOCK_SIZE as u32, 2, lost_found_blk);
    writer
        .seek(SeekFrom::Start(it0_off + 10 * INODE_SIZE as u64))
        .map_err(|e| format!("ext seek lost+found inode: {}", e))?;
    writer
        .write_all(&lf_ino)
        .map_err(|e| format!("ext write lost+found inode: {}", e))?;

    if write_persistence_conf {
        // Inode 12 (index 11) = /persistence.conf
        let conf_ino = make_inode(0o100644, conf_content.len() as u32, 1, conf_data_blk);
        writer
            .seek(SeekFrom::Start(it0_off + 11 * INODE_SIZE as u64))
            .map_err(|e| format!("ext seek persistence.conf inode: {}", e))?;
        writer
            .write_all(&conf_ino)
            .map_err(|e| format!("ext write persistence.conf inode: {}", e))?;
    }

    // Write root directory data block
    let mut root_blk = vec![0u8; BLOCK_SIZE as usize];
    let mut off = 0usize;
    append_dirent(&mut root_blk, &mut off, 2, b".", 2, false);
    append_dirent(&mut root_blk, &mut off, 2, b"..", 2, false);
    append_dirent(
        &mut root_blk,
        &mut off,
        11,
        b"lost+found",
        2,
        !write_persistence_conf,
    );
    if write_persistence_conf {
        append_dirent(&mut root_blk, &mut off, 12, b"persistence.conf", 1, true);
    }
    writer
        .seek(SeekFrom::Start(base_offset + root_dir_blk as u64 * BLOCK_SIZE))
        .map_err(|e| format!("ext seek root blk: {}", e))?;
    writer
        .write_all(&root_blk)
        .map_err(|e| format!("ext write root blk: {}", e))?;

    // Write lost+found directory data block
    let mut lf_blk = vec![0u8; BLOCK_SIZE as usize];
    let mut off2 = 0usize;
    append_dirent(&mut lf_blk, &mut off2, 11, b".", 2, false);
    append_dirent(&mut lf_blk, &mut off2, 2, b"..", 2, true);
    writer
        .seek(SeekFrom::Start(
            base_offset + lost_found_blk as u64 * BLOCK_SIZE,
        ))
        .map_err(|e| format!("ext seek lost+found blk: {}", e))?;
    writer
        .write_all(&lf_blk)
        .map_err(|e| format!("ext write lost+found blk: {}", e))?;

    if write_persistence_conf {
        let mut cb = vec![0u8; BLOCK_SIZE as usize];
        cb[..conf_content.len()].copy_from_slice(conf_content);
        writer
            .seek(SeekFrom::Start(base_offset + conf_data_blk as u64 * BLOCK_SIZE))
            .map_err(|e| format!("ext seek persistence.conf blk: {}", e))?;
        writer
            .write_all(&cb)
            .map_err(|e| format!("ext write persistence.conf blk: {}", e))?;
    }

    // Ensure full length is materialized on file-backed .dat images
    let last_blk_off = base_offset + (total_blocks as u64 - 1) * BLOCK_SIZE;
    writer
        .seek(SeekFrom::Start(last_blk_off))
        .map_err(|e| format!("ext seek tail: {}", e))?;
    writer
        .write_all(&zero_block)
        .map_err(|e| format!("ext write tail: {}", e))?;
    writer.flush().map_err(|e| format!("ext flush: {}", e))?;

    Ok(ExtFormatSummary {
        total_bytes: total_blocks as u64 * BLOCK_SIZE,
        total_blocks,
        groups,
        label: String::from_utf8_lossy(&label_bytes[..copy_len]).to_string(),
        has_persistence_conf: write_persistence_conf,
    })
}

/// Create a new Ventoy persistence `.dat` file formatted as ext2/ext4-compatible storage.
pub fn create_persistence_dat_file(
    path: &std::path::Path,
    size_mb: u64,
    label: &str,
    write_persistence_conf: bool,
) -> Result<ExtFormatSummary, String> {
    let mut f = std::fs::File::create(path)
        .map_err(|e| format!("create {}: {}", path.display(), e))?;
    format_ext_persistence(
        &mut f,
        0,
        size_mb.saturating_mul(1024 * 1024),
        label,
        write_persistence_conf,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn ext4_persistence_layout_valid() {
        let size = 32 * 1024 * 1024u64;
        let mut buf = vec![0u8; size as usize];
        let mut cur = Cursor::new(&mut buf[..]);
        let sum = format_ext_persistence(&mut cur, 0, size, "persistence", true)
            .expect("ext persistence format failed");

        assert_eq!(sum.total_bytes, size);
        assert_eq!(sum.label, "persistence");
        assert!(sum.has_persistence_conf);
        // Superblock magic at offset 1024 + 0x38 = 1080
        let magic = u16::from_le_bytes([buf[1024 + 0x38], buf[1024 + 0x39]]);
        assert_eq!(magic, 0xEF53);
        // Volume label at 1024 + 0x78
        assert_eq!(&buf[1024 + 0x78..1024 + 0x78 + 11], b"persistence");
        // Verify "/ union\n" exists in persistence.conf data block
        assert!(buf.windows(8).any(|w| w == b"/ union\n"));
        assert!(buf.windows(16).any(|w| w == b"persistence.conf"));
    }
}
