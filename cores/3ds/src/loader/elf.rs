//! 32-bit little-endian ARM ELF loader.

use crate::loader::LoadedProgram;
use horizon_hle::{MemoryRegionKind, PagePerms, VirtualMemory, PAGE_SIZE};

#[inline]
fn read_u16(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}

#[inline]
fn read_u32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

pub fn load_elf(bytes: &[u8], mem: &mut VirtualMemory) -> Result<LoadedProgram, String> {
    if bytes.len() < 0x34 || &bytes[0..4] != b"\x7fELF" {
        return Err("invalid ELF magic".to_string());
    }
    if bytes[4] != 1 || bytes[5] != 1 {
        return Err("only 32-bit little-endian ELF is supported".to_string());
    }
    let machine = read_u16(bytes, 0x12);
    if machine != 40 {
        return Err(format!("expected ARM ELF (EM_ARM=40), got {machine}"));
    }

    let entry = read_u32(bytes, 0x18);
    let phoff = read_u32(bytes, 0x1C) as usize;
    let phentsize = read_u16(bytes, 0x2A) as usize;
    let phnum = read_u16(bytes, 0x2C) as usize;

    for i in 0..phnum {
        let off = phoff + i * phentsize;
        if off + 0x20 > bytes.len() {
            break;
        }
        let p_type = read_u32(bytes, off);
        if p_type != 1 {
            // PT_LOAD = 1
            continue;
        }
        let p_offset = read_u32(bytes, off + 0x04) as usize;
        let p_vaddr = read_u32(bytes, off + 0x08);
        let p_filesz = read_u32(bytes, off + 0x10) as usize;
        let p_memsz = read_u32(bytes, off + 0x14) as usize;
        let p_flags = read_u32(bytes, off + 0x18);
        if p_memsz == 0 {
            continue;
        }

        let mut perms = PagePerms::empty();
        if (p_flags & 4) != 0 {
            perms |= PagePerms::READ;
        }
        if (p_flags & 2) != 0 {
            perms |= PagePerms::WRITE;
        }
        if (p_flags & 1) != 0 {
            perms |= PagePerms::EXEC;
        }
        if perms.is_empty() {
            perms = PagePerms::READ;
        }

        let aligned_start = p_vaddr & !(PAGE_SIZE as u32 - 1);
        let aligned_end =
            ((p_vaddr as usize + p_memsz) + PAGE_SIZE - 1) & !(PAGE_SIZE - 1);
        let total_len = aligned_end - aligned_start as usize;

        for page_off in (0..total_len).step_by(PAGE_SIZE) {
            let page_addr = (aligned_start as u64) + page_off as u64;
            if mem.query(page_addr).is_none() {
                let kind = if perms.contains(PagePerms::EXEC) {
                    MemoryRegionKind::Code
                } else {
                    MemoryRegionKind::Heap
                };
                mem.map(page_addr, PAGE_SIZE, perms, kind)
                    .map_err(|e| format!("failed to map ELF page {page_addr:#x}: {e:?}"))?;
            } else {
                let _ = mem.reprotect(page_addr, PAGE_SIZE, perms | PagePerms::RW);
            }
        }

        if p_filesz > 0 {
            let seg_data = bytes
                .get(p_offset..p_offset + p_filesz)
                .ok_or_else(|| "ELF PT_LOAD file range out of bounds".to_string())?;
            mem.write_kernel(p_vaddr as u64, seg_data)
                .map_err(|e| format!("failed to write ELF segment: {e:?}"))?;
        }
    }

    Ok(LoadedProgram {
        entry_point: entry,
        title_id: 0x0004_0000_0FFF_0000,
        romfs: None,
        metadata: None,
    })
}
