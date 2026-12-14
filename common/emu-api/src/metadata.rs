use crate::ConsoleKind;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Decoded RGBA8 ROM icon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconRgba {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// Extracted ROM title, subtitle, publisher, and optional icon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RomMetadata {
    pub console: ConsoleKind,
    pub title: String,
    pub subtitle: Option<String>,
    pub publisher: Option<String>,
    pub icon: Option<IconRgba>,
}

/// Parses `.3dsx` ROM metadata from an in-memory buffer.
pub fn parse_3dsx_metadata(data: &[u8]) -> Option<RomMetadata> {
    if data.len() < 0x2C || &data[0..4] != b"3DSX" {
        return None;
    }
    let header_size = u16::from_le_bytes([data[4], data[5]]) as usize;
    if header_size < 0x2C {
        return None;
    }
    let smdh_offset = u32::from_le_bytes(data[0x20..0x24].try_into().ok()?) as usize;
    let smdh_size = u32::from_le_bytes(data[0x24..0x28].try_into().ok()?) as usize;
    if smdh_size < 0x36C0 {
        return None;
    }
    let smdh = data.get(smdh_offset..smdh_offset.checked_add(smdh_size)?)?;
    parse_smdh(smdh)
}

/// Parses a raw SMDH (`0x36C0` bytes) block into [`RomMetadata`].
pub fn parse_smdh(smdh: &[u8]) -> Option<RomMetadata> {
    if smdh.len() < 0x36C0 || &smdh[0..4] != b"SMDH" {
        return None;
    }

    // Prefer English (index 1), fall back to Japanese (index 0).
    let read_entry = |index: usize| -> (String, String, String) {
        let base = 0x08 + index * 0x200;
        let short = decode_utf16le_z(&smdh[base..base + 0x80]);
        let long = decode_utf16le_z(&smdh[base + 0x80..base + 0x180]);
        let publisher = decode_utf16le_z(&smdh[base + 0x180..base + 0x200]);
        (short, long, publisher)
    };

    let (en_short, en_long, en_pub) = read_entry(1);
    let (jp_short, jp_long, jp_pub) = read_entry(0);

    let title = if !en_short.is_empty() {
        en_short
    } else if !en_long.is_empty() {
        en_long.clone()
    } else if !jp_short.is_empty() {
        jp_short
    } else {
        jp_long.clone()
    };

    let publisher_str = if !en_pub.is_empty() {
        en_pub
    } else {
        jp_pub
    };
    let publisher = (!publisher_str.is_empty()).then_some(publisher_str);

    let subtitle = if !en_long.is_empty() && en_long != title {
        Some(en_long)
    } else {
        publisher.clone()
    };

    let icon = smdh
        .get(0x24C0..0x24C0 + 48 * 48 * 2)
        .map(decode_smdh_large_icon);

    Some(RomMetadata {
        console: ConsoleKind::Ctr,
        title,
        subtitle,
        publisher,
        icon,
    })
}

fn decode_utf16le_z(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&u| u != 0)
        .collect();
    String::from_utf16_lossy(&units).trim().to_owned()
}

/// Decodes a 48×48 Morton-tiled RGB565 SMDH icon into RGBA8.
fn decode_smdh_large_icon(src: &[u8]) -> IconRgba {
    const W: usize = 48;
    const H: usize = 48;
    let mut pixels = vec![0u8; W * H * 4];

    for ty in 0..(H / 8) {
        for tx in 0..(W / 8) {
            let tile_base = (ty * (W / 8) + tx) * 64;
            for y in 0..8 {
                for x in 0..8 {
                    let morton = (x & 1)
                        | ((y & 1) << 1)
                        | ((x & 2) << 1)
                        | ((y & 2) << 2)
                        | ((x & 4) << 2)
                        | ((y & 4) << 3);
                    let src_idx = (tile_base + morton) * 2;
                    let rgb565 = u16::from_le_bytes([src[src_idx], src[src_idx + 1]]);
                    let r = (((rgb565 >> 11) & 0x1F) * 255 / 31) as u8;
                    let g = (((rgb565 >> 5) & 0x3F) * 255 / 63) as u8;
                    let b = ((rgb565 & 0x1F) * 255 / 31) as u8;

                    let dst_x = tx * 8 + x;
                    let dst_y = ty * 8 + y;
                    let dst_idx = (dst_y * W + dst_x) * 4;
                    pixels[dst_idx] = r;
                    pixels[dst_idx + 1] = g;
                    pixels[dst_idx + 2] = b;
                    pixels[dst_idx + 3] = 0xFF;
                }
            }
        }
    }

    IconRgba {
        width: W as u32,
        height: H as u32,
        pixels,
    }
}

/// Parses `.nro` ASET/NACP metadata from an in-memory buffer.
pub fn parse_nro_metadata(data: &[u8]) -> Option<RomMetadata> {
    if data.len() < 0x20 || &data[0x10..0x14] != b"NRO0" {
        return None;
    }
    let nro_size = u32::from_le_bytes(data[0x18..0x1C].try_into().ok()?) as usize;
    let aset = data.get(nro_size..)?;
    if aset.len() < 0x38 || &aset[0..4] != b"ASET" {
        return None;
    }

    let nacp_offset = u64::from_le_bytes(aset[0x18..0x20].try_into().ok()?) as usize;
    let nacp_size = u64::from_le_bytes(aset[0x20..0x28].try_into().ok()?) as usize;
    if nacp_size < 0x300 {
        return None;
    }
    let nacp = aset.get(nacp_offset..nacp_offset.checked_add(nacp_size)?)?;
    parse_nacp(nacp)
}

fn parse_nacp(nacp: &[u8]) -> Option<RomMetadata> {
    if nacp.len() < 0x300 {
        return None;
    }
    let title = decode_utf8_z(&nacp[0x000..0x200]);
    let publisher_str = decode_utf8_z(&nacp[0x200..0x300]);
    if title.is_empty() && publisher_str.is_empty() {
        return None;
    }
    let publisher = (!publisher_str.is_empty()).then_some(publisher_str);

    Some(RomMetadata {
        console: ConsoleKind::Nx,
        title,
        subtitle: publisher.clone(),
        publisher,
        icon: None,
    })
}

fn decode_utf8_z(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).trim().to_owned()
}

/// Reads metadata from a `.3dsx` or `.nro` file on disk without loading the full file into RAM.
pub fn parse_rom_metadata(path: &Path) -> Option<RomMetadata> {
    let kind = ConsoleKind::detect_from_path(path)?;
    match kind {
        ConsoleKind::Ctr => {
            let mut file = File::open(path).ok()?;
            let mut hdr = [0u8; 0x2C];
            file.read_exact(&mut hdr).ok()?;
            if &hdr[0..4] != b"3DSX" {
                return None;
            }
            let header_size = u16::from_le_bytes([hdr[4], hdr[5]]);
            if header_size < 0x2C {
                return None;
            }
            let smdh_offset = u32::from_le_bytes(hdr[0x20..0x24].try_into().ok()?) as u64;
            let smdh_size = u32::from_le_bytes(hdr[0x24..0x28].try_into().ok()?) as usize;
            if smdh_size < 0x36C0 {
                return None;
            }
            file.seek(SeekFrom::Start(smdh_offset)).ok()?;
            let mut smdh = vec![0u8; 0x36C0];
            file.read_exact(&mut smdh).ok()?;
            parse_smdh(&smdh)
        }
        ConsoleKind::Nx => {
            let mut file = File::open(path).ok()?;
            let mut hdr = [0u8; 0x20];
            file.read_exact(&mut hdr).ok()?;
            if &hdr[0x10..0x14] != b"NRO0" {
                return None;
            }
            let nro_size = u32::from_le_bytes(hdr[0x18..0x1C].try_into().ok()?) as u64;
            file.seek(SeekFrom::Start(nro_size)).ok()?;
            let mut aset = [0u8; 0x38];
            file.read_exact(&mut aset).ok()?;
            if &aset[0..4] != b"ASET" {
                return None;
            }
            let nacp_offset = u64::from_le_bytes(aset[0x18..0x20].try_into().ok()?);
            let nacp_size = u64::from_le_bytes(aset[0x20..0x28].try_into().ok()?);
            if nacp_size < 0x300 {
                return None;
            }
            file.seek(SeekFrom::Start(nro_size.checked_add(nacp_offset)?))
                .ok()?;
            let mut nacp = vec![0u8; 0x300];
            file.read_exact(&mut nacp).ok()?;
            parse_nacp(&nacp)
        }
        ConsoleKind::Ds => None,
    }
}
