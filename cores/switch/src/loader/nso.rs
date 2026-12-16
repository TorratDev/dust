//! Nintendo Switch `.nso` (`NSO0`) executable loader with LZ4 decompression.

use crate::loader::lz4;
use crate::loader::nro::CODE_BASE;
use crate::loader::LoadedSwitchImage;
use horizon_hle::{MemoryRegionKind, PagePerms, VirtualMemory, PAGE_SIZE};

fn align_up(v: usize, align: usize) -> usize {
    (v + align - 1) & !(align - 1)
}

pub fn load_nso(
    data: &[u8],
    mem: &mut VirtualMemory,
    base_addr: Option<u64>,
) -> Result<LoadedSwitchImage, String> {
    if data.len() < 0x100 || &data[0..4] != b"NSO0" {
        return Err("not a valid NSO0 binary".to_string());
    }

    let rd_u32 = |off: usize| -> u32 {
        u32::from_le_bytes(data[off..off + 4].try_into().unwrap_or([0; 4]))
    };

    let flags = rd_u32(0x0C);
    let text_file_off = rd_u32(0x10) as usize;
    let text_mem_off = rd_u32(0x14) as usize;
    let text_size = rd_u32(0x18) as usize;

    let ro_file_off = rd_u32(0x20) as usize;
    let ro_mem_off = rd_u32(0x24) as usize;
    let ro_size = rd_u32(0x28) as usize;

    let data_file_off = rd_u32(0x30) as usize;
    let data_mem_off = rd_u32(0x34) as usize;
    let data_size = rd_u32(0x38) as usize;
    let bss_size = rd_u32(0x3C) as usize;

    let text_comp_size = rd_u32(0x60) as usize;
    let ro_comp_size = rd_u32(0x64) as usize;
    let data_comp_size = rd_u32(0x68) as usize;

    let base = base_addr.unwrap_or(CODE_BASE);
    let total_size = align_up(
        data_mem_off
            .saturating_add(data_size)
            .saturating_add(bss_size)
            .max(text_mem_off.saturating_add(text_size))
            .max(PAGE_SIZE),
        PAGE_SIZE,
    );

    mem.map(base, total_size, PagePerms::RW, MemoryRegionKind::Code)
        .map_err(|e| format!("NSO map failed: {e:?}"))?;

    let load_seg = |file_off: usize,
                    comp_size: usize,
                    mem_off: usize,
                    decomp_size: usize,
                    compressed: bool,
                    mem: &mut VirtualMemory|
     -> Result<(), String> {
        if decomp_size == 0 {
            return Ok(());
        }
        let bytes = if compressed {
            let src_len = if comp_size > 0 { comp_size } else { decomp_size };
            let end = file_off.saturating_add(src_len).min(data.len());
            lz4::decompress_block(&data[file_off..end], decomp_size)?
        } else {
            let end = file_off.saturating_add(decomp_size).min(data.len());
            data[file_off..end].to_vec()
        };
        mem.write(base + mem_off as u64, &bytes)
            .map_err(|e| format!("NSO segment write failed: {e:?}"))
    };

    load_seg(
        text_file_off,
        text_comp_size,
        text_mem_off,
        text_size,
        (flags & 1) != 0,
        mem,
    )?;
    if text_size > 0 {
        mem.reprotect(
            base + (text_mem_off as u64 & !(PAGE_SIZE as u64 - 1)),
            align_up(text_size, PAGE_SIZE),
            PagePerms::RX,
        )
        .map_err(|e| format!("NSO .text reprotect failed: {e:?}"))?;
    }

    load_seg(
        ro_file_off,
        ro_comp_size,
        ro_mem_off,
        ro_size,
        (flags & 2) != 0,
        mem,
    )?;
    if ro_size > 0 {
        mem.reprotect(
            base + (ro_mem_off as u64 & !(PAGE_SIZE as u64 - 1)),
            align_up(ro_size, PAGE_SIZE),
            PagePerms::READ,
        )
        .map_err(|e| format!("NSO .rodata reprotect failed: {e:?}"))?;
    }

    load_seg(
        data_file_off,
        data_comp_size,
        data_mem_off,
        data_size,
        (flags & 4) != 0,
        mem,
    )?;

    Ok(LoadedSwitchImage {
        entry_point: base + text_mem_off as u64,
        code_base: base,
        code_size: total_size as u64,
        title_id: 0x0100_0000_0000_0002,
        romfs: None,
        metadata: None,
    })
}
