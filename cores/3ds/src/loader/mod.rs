pub mod elf;
pub mod ncch;
pub mod romfs;
pub mod threedsx;

use emu_api::RomMetadata;
use horizon_hle::VirtualMemory;
pub use romfs::{RomFs, RomFsEntry};

#[derive(Clone, Debug)]
pub struct LoadedProgram {
    pub entry_point: u32,
    pub title_id: u64,
    pub romfs: Option<RomFs>,
    pub metadata: Option<RomMetadata>,
}

/// Auto-detects and loads a `.3dsx`, `.elf`, `.3ds`/`.cci` (NCSD), or `.cxi` (NCCH) image.
pub fn load_rom_bytes(bytes: &[u8], mem: &mut VirtualMemory) -> Result<LoadedProgram, String> {
    if bytes.get(0..4) == Some(b"3DSX") {
        threedsx::load_3dsx(bytes, mem)
    } else if bytes.get(0..4) == Some(b"\x7fELF") {
        elf::load_elf(bytes, mem)
    } else if bytes.get(0x100..0x104) == Some(b"NCSD")
        || bytes.get(0x100..0x104) == Some(b"NCCH")
    {
        ncch::load_ncsd_or_ncch(bytes, mem)
    } else {
        Err("unrecognized 3DS ROM format (expected 3DSX, ELF, NCSD, or NCCH)".to_string())
    }
}
