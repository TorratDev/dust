//! Nintendo Switch ROM/executable loaders (`.nro`, `.nso`, `.nsp`, `.xci`, NCA).

pub mod aes;
pub mod keys;
pub mod lz4;
pub mod nca;
pub mod nro;
pub mod nso;
pub mod pfs0;
pub mod romfs;
pub mod xci;

use emu_api::RomMetadata;
use horizon_hle::VirtualMemory;
use keys::KeySet;
use pfs0::Pfs0;
use romfs::RomFs;

/// Result of loading a Switch executable or container into [`VirtualMemory`].
pub struct LoadedSwitchImage {
    pub entry_point: u64,
    pub code_base: u64,
    pub code_size: u64,
    pub title_id: u64,
    pub romfs: Option<RomFs>,
    pub metadata: Option<RomMetadata>,
}

pub fn load_rom_bytes(
    bytes: &[u8],
    mem: &mut VirtualMemory,
    keys: Option<&KeySet>,
) -> Result<LoadedSwitchImage, String> {
    if bytes.len() >= 0x14 && &bytes[0x10..0x14] == b"NRO0" {
        return nro::load_nro(bytes, mem);
    }
    if bytes.len() >= 4 && &bytes[0..4] == b"NSO0" {
        return nso::load_nso(bytes, mem, None);
    }
    if bytes.len() >= 4 && &bytes[0..4] == b"PFS0" {
        let pfs = Pfs0::parse(bytes)?;
        for entry in &pfs.entries {
            if entry.name.ends_with(".nca") {
                if let Some(nca_bytes) = pfs.file_bytes(entry) {
                    if let Ok(loaded) = nca::load_nca(nca_bytes, mem, keys) {
                        return Ok(loaded);
                    }
                }
            }
        }
        return Err("NSP contains no bootable NCA".to_string());
    }
    if bytes.len() >= 0x200 && &bytes[0x100..0x104] == b"HEAD" {
        let sec_bytes = xci::extract_xci_secure_partition(bytes)?;
        let secure = xci::Hfs0::parse(sec_bytes)?;
        for entry in &secure.entries {
            if entry.name.ends_with(".nca") {
                if let Some(nca_bytes) = secure.file_bytes(entry) {
                    if let Ok(loaded) = nca::load_nca(nca_bytes, mem, keys) {
                        return Ok(loaded);
                    }
                }
            }
        }
        return Err("XCI contains no bootable NCA".to_string());
    }
    if bytes.len() >= 0xC00 {
        return nca::load_nca(bytes, mem, keys);
    }
    Err("unrecognized Switch ROM/executable format".to_string())
}
