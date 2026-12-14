//! Decrypted-only NCSD (`.3ds`/`.cci`) & NCCH (`.cxi`) loader.
//!
//! Clean-room policy: no keys, bootroms, or decryption algorithms are bundled.
//! Encrypted images are rejected with a clear diagnostic error.

use crate::loader::romfs::RomFs;
use crate::loader::LoadedProgram;
use emu_api::{parse_smdh, ConsoleKind, RomMetadata};
use horizon_hle::{MemoryRegionKind, PagePerms, VirtualMemory, PAGE_SIZE};

#[inline]
fn read_u32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

#[inline]
fn read_u64(b: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        b[off],
        b[off + 1],
        b[off + 2],
        b[off + 3],
        b[off + 4],
        b[off + 5],
        b[off + 6],
        b[off + 7],
    ])
}

#[inline]
fn align_up(v: usize, align: usize) -> usize {
    (v + align - 1) & !(align - 1)
}

pub fn load_ncsd_or_ncch(bytes: &[u8], mem: &mut VirtualMemory) -> Result<LoadedProgram, String> {
    let ncch_offset = if bytes.get(0x100..0x104) == Some(b"NCSD") {
        // Partition 0 in NCSD partition table at 0x120 (offset in media units = 0x200 bytes)
        let part0_off = read_u32(bytes, 0x120) as usize * 0x200;
        if part0_off == 0 || part0_off + 0x200 > bytes.len() {
            return Err("NCSD partition 0 out of bounds".to_string());
        }
        part0_off
    } else if bytes.get(0x100..0x104) == Some(b"NCCH") {
        0
    } else {
        return Err("not an NCSD or NCCH image".to_string());
    };

    let ncch = &bytes[ncch_offset..];
    if ncch.len() < 0x200 || &ncch[0x100..0x104] != b"NCCH" {
        return Err("invalid NCCH header".to_string());
    }

    // NCCH flags[7] bit 2 (0x04) = NoCrypto (decrypted).
    let flags7 = ncch[0x188 + 7];
    if (flags7 & 0x04) == 0 {
        return Err(
            "encrypted NCCH/NCSD is not supported; please provide a decrypted .3ds/.cci/.cxi dump"
                .to_string(),
        );
    }

    let title_id = read_u64(ncch, 0x108);
    let exheader_size = read_u32(ncch, 0x180) as usize;
    let exefs_offset = read_u32(ncch, 0x1A0) as usize * 0x200;
    let exefs_size = read_u32(ncch, 0x1A4) as usize * 0x200;
    let romfs_offset = read_u32(ncch, 0x1B0) as usize * 0x200;
    let romfs_size = read_u32(ncch, 0x1B4) as usize * 0x200;

    if exheader_size < 0x200 || 0x200 + 0x200 > ncch.len() {
        return Err("missing or truncated NCCH ExHeader".to_string());
    }
    let exheader = &ncch[0x200..0x400];
    let is_compressed = (exheader[0x0D] & 1) != 0;

    let text_addr = read_u32(exheader, 0x10);
    let text_pages = read_u32(exheader, 0x14) as usize;
    let text_size = read_u32(exheader, 0x18) as usize;

    let ro_addr = read_u32(exheader, 0x20);
    let ro_pages = read_u32(exheader, 0x24) as usize;
    let ro_size = read_u32(exheader, 0x28) as usize;

    let data_addr = read_u32(exheader, 0x30);
    let data_pages = read_u32(exheader, 0x34) as usize;
    let data_size = read_u32(exheader, 0x38) as usize;
    let bss_size = read_u32(exheader, 0x3C) as usize;

    let exefs = ncch
        .get(exefs_offset..exefs_offset + exefs_size)
        .ok_or_else(|| "NCCH ExeFS out of bounds".to_string())?;
    if exefs.len() < 0x200 {
        return Err("ExeFS header truncated".to_string());
    }

    let mut code_raw: Option<&[u8]> = None;
    let mut icon_raw: Option<&[u8]> = None;
    for i in 0..10 {
        let entry = &exefs[i * 16..(i + 1) * 16];
        let name_end = entry[0..8].iter().position(|&b| b == 0).unwrap_or(8);
        let name = std::str::from_utf8(&entry[0..name_end]).unwrap_or("");
        let off = 0x200 + read_u32(entry, 8) as usize;
        let size = read_u32(entry, 12) as usize;
        if size == 0 || off + size > exefs.len() {
            continue;
        }
        match name {
            ".code" => code_raw = Some(&exefs[off..off + size]),
            "icon" => icon_raw = Some(&exefs[off..off + size]),
            _ => {}
        }
    }

    let code_slice = code_raw.ok_or_else(|| "ExeFS missing .code".to_string())?;
    let code_image = if is_compressed {
        decompress_blz(code_slice)?
    } else {
        code_slice.to_vec()
    };

    let text_len = align_up((text_pages * PAGE_SIZE).max(text_size), PAGE_SIZE);
    let ro_len = align_up((ro_pages * PAGE_SIZE).max(ro_size), PAGE_SIZE);
    let data_len = align_up((data_pages * PAGE_SIZE).max(data_size + bss_size), PAGE_SIZE);

    let mut cursor = 0usize;
    if text_len > 0 {
        mem.map(text_addr as u64, text_len, PagePerms::RX, MemoryRegionKind::Code)
            .map_err(|e| format!("failed to map NCCH .text: {e:?}"))?;
        let copy_len = text_size.min(code_image.len().saturating_sub(cursor));
        if copy_len > 0 {
            mem.write_kernel(text_addr as u64, &code_image[cursor..cursor + copy_len])
                .map_err(|e| format!("failed to write NCCH .text: {e:?}"))?;
        }
        cursor += text_pages * PAGE_SIZE;
    }

    if ro_len > 0 {
        mem.map(ro_addr as u64, ro_len, PagePerms::READ, MemoryRegionKind::Code)
            .map_err(|e| format!("failed to map NCCH .rodata: {e:?}"))?;
        let copy_len = ro_size.min(code_image.len().saturating_sub(cursor));
        if copy_len > 0 {
            mem.write_kernel(ro_addr as u64, &code_image[cursor..cursor + copy_len])
                .map_err(|e| format!("failed to write NCCH .rodata: {e:?}"))?;
        }
        cursor += ro_pages * PAGE_SIZE;
    }

    if data_len > 0 {
        mem.map(data_addr as u64, data_len, PagePerms::RW, MemoryRegionKind::Heap)
            .map_err(|e| format!("failed to map NCCH .data: {e:?}"))?;
        let copy_len = data_size.min(code_image.len().saturating_sub(cursor));
        if copy_len > 0 {
            mem.write_kernel(data_addr as u64, &code_image[cursor..cursor + copy_len])
                .map_err(|e| format!("failed to write NCCH .data: {e:?}"))?;
        }
    }

    let metadata = icon_raw.and_then(parse_smdh).or_else(|| {
        Some(RomMetadata {
            console: ConsoleKind::Ctr,
            title: format!("CTR-{title_id:016X}"),
            subtitle: None,
            publisher: None,
            icon: None,
        })
    });

    let romfs = if romfs_size > 0 && romfs_offset + romfs_size <= ncch.len() {
        RomFs::parse(&ncch[romfs_offset..romfs_offset + romfs_size]).ok()
    } else {
        None
    };

    Ok(LoadedProgram {
        entry_point: text_addr,
        title_id,
        romfs,
        metadata,
    })
}

/// Decompresses 3DS ExeFS `.code` reverse-LZSS (BLZ) format.
pub fn decompress_blz(compressed: &[u8]) -> Result<Vec<u8>, String> {
    if compressed.len() < 8 {
        return Err("BLZ stream too short".to_string());
    }
    let len = compressed.len();
    let extra_size = read_u32(compressed, len - 4) as usize;
    let size_and_top = read_u32(compressed, len - 8);
    let header_len = ((size_and_top >> 24) & 0xFF) as usize;
    let compressed_sub = (size_and_top & 0x00FF_FFFF) as usize;
    if header_len > len || compressed_sub > len {
        return Err("invalid BLZ footer".to_string());
    }

    let out_len = len + extra_size;
    let mut out = vec![0u8; out_len];
    let prefix_len = len - compressed_sub;
    out[..prefix_len].copy_from_slice(&compressed[..prefix_len]);

    let mut in_pos = len - header_len;
    let mut out_pos = out_len;

    while out_pos > prefix_len && in_pos > prefix_len {
        in_pos -= 1;
        let flags = compressed[in_pos];
        for bit in 0..8 {
            if out_pos <= prefix_len || in_pos <= prefix_len {
                break;
            }
            if ((flags >> (7 - bit)) & 1) == 0 {
                in_pos -= 1;
                out_pos -= 1;
                out[out_pos] = compressed[in_pos];
            } else {
                if in_pos < 2 {
                    return Err("BLZ backreference truncated".to_string());
                }
                in_pos -= 2;
                let b1 = compressed[in_pos + 1] as usize;
                let b0 = compressed[in_pos] as usize;
                let copy_len = ((b1 >> 4) & 0xF) + 3;
                let disp = (((b1 & 0xF) << 8) | b0) + 3;
                for _ in 0..copy_len {
                    if out_pos <= prefix_len {
                        break;
                    }
                    let src_idx = out_pos + disp - 1;
                    let byte = out.get(src_idx).copied().unwrap_or(0);
                    out_pos -= 1;
                    out[out_pos] = byte;
                }
            }
        }
    }

    Ok(out)
}
