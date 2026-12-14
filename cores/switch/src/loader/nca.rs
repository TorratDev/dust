//! NCA container parser (plaintext or AES-128-XTS/CTR decrypted using user-supplied `KeySet`).

use crate::loader::aes::{aes128_ctr, aes128_xts_decrypt, Aes128};
use crate::loader::keys::KeySet;
use crate::loader::nso::load_nso;
use crate::loader::pfs0::Pfs0;
use crate::loader::romfs::RomFs;
use crate::loader::LoadedSwitchImage;
use horizon_hle::VirtualMemory;

const NCA_HEADER_SIZE: usize = 0xC00;
const MEDIA_UNIT: usize = 0x200;

pub fn load_nca(
    raw: &[u8],
    mem: &mut VirtualMemory,
    keys: Option<&KeySet>,
) -> Result<LoadedSwitchImage, String> {
    if raw.len() < NCA_HEADER_SIZE {
        return Err("NCA image too small".to_string());
    }

    let mut hdr = raw[..NCA_HEADER_SIZE].to_vec();
    let is_plain = matches!(&hdr[0x200..0x204], b"NCA3" | b"NCA2");
    if !is_plain {
        let ks = keys.ok_or_else(|| {
            "encrypted NCA requires user-supplied prod.keys (DUST_SWITCH_KEYS)".to_string()
        })?;
        let header_key = ks
            .get_32("header_key")
            .ok_or_else(|| "prod.keys missing header_key".to_string())?;
        aes128_xts_decrypt(&header_key, 0x200, 0, &mut hdr);
    }

    if &hdr[0x200..0x204] != b"NCA3" && &hdr[0x200..0x204] != b"NCA2" {
        return Err("invalid or undecryptable NCA header".to_string());
    }

    let title_id = u64::from_le_bytes(hdr[0x210..0x218].try_into().unwrap());
    let key_gen = hdr[0x220].max(hdr[0x206]);

    // Decrypt body key if encrypted
    let mut section_key = [0u8; 16];
    let mut has_section_key = false;
    if !is_plain {
        if let Some(ks) = keys {
            let gen_idx = key_gen.saturating_sub(1);
            let kak_name = format!("key_area_key_application_{gen_idx:02x}");
            if let Some(kak) = ks.get_16(&kak_name) {
                let mut enc_key = [0u8; 16];
                enc_key.copy_from_slice(&hdr[0x320..0x330]);
                Aes128::new(&kak).decrypt_block(&mut enc_key);
                section_key = enc_key;
                has_section_key = true;
            }
        }
    }

    let mut exefs_bytes: Option<Vec<u8>> = None;
    let mut romfs: Option<RomFs> = None;

    for sec_idx in 0..4usize {
        let ent = 0x240 + sec_idx * 0x10;
        let start_unit = u32::from_le_bytes(hdr[ent..ent + 4].try_into().unwrap()) as usize;
        let end_unit = u32::from_le_bytes(hdr[ent + 4..ent + 8].try_into().unwrap()) as usize;
        if start_unit == 0 && end_unit == 0 {
            continue;
        }
        let fs_hdr_off = 0x400 + sec_idx * 0x200;
        let fs_type = hdr[fs_hdr_off + 2];
        let enc_type = hdr[fs_hdr_off + 3];
        let start_byte = start_unit * MEDIA_UNIT;
        let end_byte = (end_unit * MEDIA_UNIT).min(raw.len());
        if start_byte >= end_byte {
            continue;
        }

        let mut sec_data = raw[start_byte..end_byte].to_vec();
        if enc_type == 3 && !is_plain && has_section_key {
            let mut ctr = [0u8; 16];
            ctr[0..8].copy_from_slice(&hdr[fs_hdr_off + 0x140..fs_hdr_off + 0x148]);
            ctr[8..16].copy_from_slice(&((start_byte as u64) >> 4).to_be_bytes());
            aes128_ctr(&section_key, ctr, &mut sec_data);
        }

        if fs_type == 1 {
            // PFS0 (ExeFS)
            exefs_bytes = Some(sec_data);
        } else if fs_type == 0 {
            // RomFS
            romfs = RomFs::parse(&sec_data).ok();
        }
    }

    let exefs = exefs_bytes.ok_or_else(|| "NCA missing ExeFS section".to_string())?;
    let pfs = Pfs0::parse(&exefs)?;
    let main_nso = pfs
        .get("main")
        .ok_or_else(|| "ExeFS missing 'main' NSO".to_string())?;
    let mut loaded = load_nso(main_nso, mem, None)?;
    loaded.title_id = title_id;
    loaded.romfs = romfs;
    Ok(loaded)
}
