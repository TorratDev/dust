//! Nintendo Switch `.nro` (`NRO0`) homebrew executable loader.

use crate::loader::romfs::RomFs;
use crate::loader::LoadedSwitchImage;
use emu_api::parse_nro_metadata;
use horizon_hle::{MemoryRegionKind, PagePerms, VirtualMemory, PAGE_SIZE};

pub const CODE_BASE: u64 = 0x0000_0000_0800_0000;

fn align_up(v: usize, align: usize) -> usize {
    (v + align - 1) & !(align - 1)
}

pub fn load_nro(data: &[u8], mem: &mut VirtualMemory) -> Result<LoadedSwitchImage, String> {
    if data.len() < 0x80 || &data[0x10..0x14] != b"NRO0" {
        return Err("not a valid NRO0 binary".to_string());
    }

    let rd_u32 = |off: usize| -> u32 {
        u32::from_le_bytes(data[off..off + 4].try_into().unwrap_or([0; 4]))
    };

    let nro_size = rd_u32(0x18) as usize;
    let text_off = rd_u32(0x20) as usize;
    let text_size = rd_u32(0x24) as usize;
    let ro_off = rd_u32(0x28) as usize;
    let ro_size = rd_u32(0x2C) as usize;
    let data_off = rd_u32(0x30) as usize;
    let data_size = rd_u32(0x34) as usize;
    let bss_size = rd_u32(0x38) as usize;

    let total_size = align_up(
        data_off
            .saturating_add(data_size)
            .saturating_add(bss_size)
            .max(nro_size)
            .max(PAGE_SIZE),
        PAGE_SIZE,
    );

    mem.map(CODE_BASE, total_size, PagePerms::RW, MemoryRegionKind::Code)
        .map_err(|e| format!("NRO map failed: {e:?}"))?;

    if text_size > 0 {
        let end = text_off.saturating_add(text_size).min(data.len());
        if text_off < end {
            mem.write(CODE_BASE + text_off as u64, &data[text_off..end])
                .map_err(|e| format!("NRO .text write failed: {e:?}"))?;
        }
        mem.reprotect(
            CODE_BASE + (text_off as u64 & !(PAGE_SIZE as u64 - 1)),
            align_up(text_size, PAGE_SIZE),
            PagePerms::RX,
        )
        .map_err(|e| format!("NRO .text reprotect failed: {e:?}"))?;
    }

    if ro_size > 0 {
        let end = ro_off.saturating_add(ro_size).min(data.len());
        if ro_off < end {
            mem.write(CODE_BASE + ro_off as u64, &data[ro_off..end])
                .map_err(|e| format!("NRO .rodata write failed: {e:?}"))?;
        }
        mem.reprotect(
            CODE_BASE + (ro_off as u64 & !(PAGE_SIZE as u64 - 1)),
            align_up(ro_size, PAGE_SIZE),
            PagePerms::READ,
        )
        .map_err(|e| format!("NRO .rodata reprotect failed: {e:?}"))?;
    }

    if data_size > 0 {
        let end = data_off.saturating_add(data_size).min(data.len());
        if data_off < end {
            mem.write(CODE_BASE + data_off as u64, &data[data_off..end])
                .map_err(|e| format!("NRO .data write failed: {e:?}"))?;
        }
    }

    // Parse embedded ASET asset section if present after nro_size
    let mut romfs = None;
    if nro_size > 0 {
        if let Some(aset) = data.get(nro_size..) {
            if aset.len() >= 0x38 && &aset[0..4] == b"ASET" {
                let romfs_rel_off = usize::try_from(u64::from_le_bytes(
                    aset[0x28..0x30].try_into().unwrap_or([0; 8]),
                ))
                .ok();
                let romfs_size = usize::try_from(u64::from_le_bytes(
                    aset[0x30..0x38].try_into().unwrap_or([0; 8]),
                ))
                .ok();
                if let (Some(rel_off), Some(size)) = (romfs_rel_off, romfs_size) {
                    if size > 0 {
                        if let Some(end) = rel_off.checked_add(size) {
                            if let Some(slice) = aset.get(rel_off..end) {
                                romfs = RomFs::parse(slice).ok();
                            }
                        }
                    }
                }
            }
        }
    }

    let metadata = parse_nro_metadata(data);

    Ok(LoadedSwitchImage {
        entry_point: CODE_BASE + text_off as u64,
        code_base: CODE_BASE,
        code_size: total_size as u64,
        title_id: 0x0100_0000_0000_0001,
        romfs,
        metadata,
    })
}
