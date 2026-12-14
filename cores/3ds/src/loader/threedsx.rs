//! `.3dsx` homebrew loader (segments, relocations, SMDH metadata, embedded RomFS).

use crate::loader::romfs::RomFs;
use crate::loader::LoadedProgram;
use horizon_hle::{MemoryRegionKind, PagePerms, VirtualMemory, PAGE_SIZE};

const BASE_ADDR: u32 = 0x0010_0000;

#[inline]
fn align_up(v: usize, align: usize) -> usize {
    (v + align - 1) & !(align - 1)
}

#[inline]
fn read_u16(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}

#[inline]
fn read_u32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

pub fn load_3dsx(bytes: &[u8], mem: &mut VirtualMemory) -> Result<LoadedProgram, String> {
    if bytes.len() < 0x20 || &bytes[0..4] != b"3DSX" {
        return Err("invalid 3DSX magic".to_string());
    }
    let header_size = read_u16(bytes, 0x04) as usize;
    let reloc_hdr_size = read_u16(bytes, 0x06) as usize;
    let code_seg_size = read_u32(bytes, 0x10) as usize;
    let rodata_seg_size = read_u32(bytes, 0x14) as usize;
    let data_seg_size = read_u32(bytes, 0x18) as usize;
    let bss_size = read_u32(bytes, 0x1C) as usize;

    if header_size < 0x20 || header_size > bytes.len() {
        return Err("invalid 3DSX header size".to_string());
    }

    let (romfs_offset, _romfs_size) = if header_size >= 0x2C {
        let fs_off = read_u32(bytes, 0x28) as usize;
        let fs_len = bytes.len().saturating_sub(fs_off);
        (fs_off, fs_len)
    } else {
        (0, 0)
    };

    let code_addr = BASE_ADDR;
    let rodata_addr = code_addr + align_up(code_seg_size.max(PAGE_SIZE), PAGE_SIZE) as u32;
    let data_addr = rodata_addr + align_up(rodata_seg_size.max(PAGE_SIZE), PAGE_SIZE) as u32;
    let data_total = data_seg_size + bss_size;

    let mut pos = header_size;
    let mut seg_relocs = [[0usize; 2]; 3];
    for sr in &mut seg_relocs {
        if pos + reloc_hdr_size > bytes.len() || reloc_hdr_size < 8 {
            return Err("3DSX relocation header out of bounds".to_string());
        }
        sr[0] = read_u32(bytes, pos) as usize; // abs relocs
        sr[1] = read_u32(bytes, pos + 4) as usize; // rel relocs
        pos += reloc_hdr_size;
    }

    let data_file_size = data_seg_size.saturating_sub(bss_size);
    let code_bytes = bytes
        .get(pos..pos + code_seg_size)
        .ok_or_else(|| "3DSX code segment out of bounds".to_string())?;
    pos += code_seg_size;
    let rodata_bytes = bytes
        .get(pos..pos + rodata_seg_size)
        .ok_or_else(|| "3DSX rodata segment out of bounds".to_string())?;
    pos += rodata_seg_size;
    let data_bytes = bytes
        .get(pos..pos + data_file_size)
        .ok_or_else(|| "3DSX data segment out of bounds".to_string())?;
    pos += data_file_size;

    let mut code_buf = vec![0u8; align_up(code_seg_size.max(PAGE_SIZE), PAGE_SIZE)];
    code_buf[..code_bytes.len()].copy_from_slice(code_bytes);
    let mut rodata_buf = vec![0u8; align_up(rodata_seg_size.max(PAGE_SIZE), PAGE_SIZE)];
    rodata_buf[..rodata_bytes.len()].copy_from_slice(rodata_bytes);
    let mut data_buf = vec![0u8; align_up(data_total.max(PAGE_SIZE), PAGE_SIZE)];
    data_buf[..data_bytes.len()].copy_from_slice(data_bytes);

    let seg_addrs = [code_addr, rodata_addr, data_addr];
    let seg_bufs = [&mut code_buf, &mut rodata_buf, &mut data_buf];

    let translate_addr = |offset: u32| -> u32 {
        let mut off = offset as usize;
        if off < code_seg_size {
            return code_addr + off as u32;
        }
        off -= code_seg_size;
        if off < rodata_seg_size {
            return rodata_addr + off as u32;
        }
        off -= rodata_seg_size;
        data_addr + off as u32
    };

    for (seg_idx, &[n_abs, n_rel]) in seg_relocs.iter().enumerate() {
        for is_rel in [false, true] {
            let count = if is_rel { n_rel } else { n_abs };
            let mut cursor = 0usize; // in 32-bit words
            for _ in 0..count {
                if pos + 4 > bytes.len() {
                    break;
                }
                let skip = read_u16(bytes, pos) as usize;
                let patch = read_u16(bytes, pos + 2) as usize;
                pos += 4;
                cursor += skip;
                for _ in 0..patch {
                    let byte_off = cursor * 4;
                    if byte_off + 4 <= seg_bufs[seg_idx].len() {
                        let orig = read_u32(seg_bufs[seg_idx], byte_off);
                        let sub = orig >> 28;
                        let target = translate_addr(orig & 0x0FFF_FFFF);
                        let patched = if is_rel {
                            let patch_vaddr = seg_addrs[seg_idx] + byte_off as u32;
                            target.wrapping_sub(patch_vaddr)
                        } else {
                            target
                        };
                        let _ = sub;
                        seg_bufs[seg_idx][byte_off..byte_off + 4]
                            .copy_from_slice(&patched.to_le_bytes());
                    }
                    cursor += 1;
                }
            }
        }
    }

    // Map segments into VirtualMemory
    mem.map(code_addr as u64, code_buf.len(), PagePerms::RX, MemoryRegionKind::Code)
        .map_err(|e| format!("failed to map 3DSX code: {e:?}"))?;
    mem.write_kernel(code_addr as u64, &code_buf)
        .map_err(|e| format!("failed to write 3DSX code: {e:?}"))?;

    mem.map(
        rodata_addr as u64,
        rodata_buf.len(),
        PagePerms::READ,
        MemoryRegionKind::Code,
    )
    .map_err(|e| format!("failed to map 3DSX rodata: {e:?}"))?;
    mem.write_kernel(rodata_addr as u64, &rodata_buf)
        .map_err(|e| format!("failed to write 3DSX rodata: {e:?}"))?;

    mem.map(
        data_addr as u64,
        data_buf.len(),
        PagePerms::RW,
        MemoryRegionKind::Heap,
    )
    .map_err(|e| format!("failed to map 3DSX data: {e:?}"))?;
    mem.write_kernel(data_addr as u64, &data_buf)
        .map_err(|e| format!("failed to write 3DSX data: {e:?}"))?;

    let romfs = if romfs_offset > 0 && romfs_offset < bytes.len() {
        RomFs::parse(&bytes[romfs_offset..]).ok()
    } else {
        None
    };

    Ok(LoadedProgram {
        entry_point: code_addr,
        title_id: 0x0004_0000_0FF0_0000,
        romfs,
        metadata: emu_api::parse_3dsx_metadata(bytes),
    })
}
