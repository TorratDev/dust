//! 3DS RomFS (IVFC + Level 3) parser.

use std::collections::HashMap;

#[derive(Clone, Debug)]
pub struct RomFsEntry {
    pub name: String,
    pub is_dir: bool,
    pub offset: u64,
    pub size: u64,
}

#[derive(Clone, Debug)]
pub struct RomFs {
    data: Vec<u8>,
    data_offset: usize,
    files: HashMap<String, (u64, u64)>,
    dirs: HashMap<String, Vec<RomFsEntry>>,
}

impl RomFs {
    /// Parses a RomFS image (either starting with an `IVFC` header or a raw Level 3 RomFS header).
    pub fn parse(raw: &[u8]) -> Result<Self, String> {
        let base = if raw.get(0..4) == Some(b"IVFC") {
            Self::find_ivfc_level3_offset(raw).ok_or_else(|| "invalid IVFC RomFS header".to_string())?
        } else {
            0
        };

        let rfs = raw
            .get(base..)
            .ok_or_else(|| "RomFS offset out of bounds".to_string())?;
        if rfs.len() < 0x28 {
            return Err("RomFS header too small".to_string());
        }

        let header_len = read_u32(rfs, 0x00) as usize;
        if header_len < 0x28 {
            return Err("invalid RomFS header size".to_string());
        }
        let dir_meta_off = read_u32(rfs, 0x0C) as usize;
        let dir_meta_len = read_u32(rfs, 0x10) as usize;
        let file_meta_off = read_u32(rfs, 0x1C) as usize;
        let file_meta_len = read_u32(rfs, 0x20) as usize;
        let file_data_off = read_u32(rfs, 0x24) as usize;

        let dir_meta = rfs
            .get(dir_meta_off..dir_meta_off + dir_meta_len)
            .ok_or_else(|| "RomFS dir metadata out of bounds".to_string())?;
        let file_meta = rfs
            .get(file_meta_off..file_meta_off + file_meta_len)
            .ok_or_else(|| "RomFS file metadata out of bounds".to_string())?;

        let mut files = HashMap::new();
        let mut dirs = HashMap::new();
        if !dir_meta.is_empty() {
            Self::walk_dir(dir_meta, file_meta, 0, "", &mut files, &mut dirs);
        }

        Ok(RomFs {
            data: raw.to_vec(),
            data_offset: base + file_data_off,
            files,
            dirs,
        })
    }

    fn find_ivfc_level3_offset(raw: &[u8]) -> Option<usize> {
        // Search for RomFS header (`0x00000028` followed by hash table metadata) aligned to 0x1000
        // after IVFC header (0x60 bytes), or use Level 3 logical offset at 0x48 if within bounds.
        if raw.len() >= 0x58 {
            let l1_size = read_u64(raw, 0x18) as usize;
            let l2_size = read_u64(raw, 0x30) as usize;
            let l3_block = 1usize << (read_u32(raw, 0x50).min(20));
            let _ = (l1_size, l2_size, l3_block);
        }
        // Standard CTR IVFC Level 3 starts at an aligned page with `0x28` little-endian header size.
        let mut off = 0x1000usize;
        while off + 0x28 <= raw.len() {
            if read_u32(raw, off) == 0x28
                && read_u32(raw, off + 0x04) == 0x28
                && read_u32(raw, off + 0x24) >= 0x28
            {
                return Some(off);
            }
            off += 0x1000;
        }
        None
    }

    fn walk_dir(
        dir_meta: &[u8],
        file_meta: &[u8],
        dir_off: u32,
        cur_path: &str,
        files: &mut HashMap<String, (u64, u64)>,
        dirs: &mut HashMap<String, Vec<RomFsEntry>>,
    ) {
        const INVALID: u32 = 0xFFFF_FFFF;
        let off = dir_off as usize;
        if off + 0x18 > dir_meta.len() {
            return;
        }
        let first_child_dir = read_u32(dir_meta, off + 0x08);
        let first_file = read_u32(dir_meta, off + 0x0C);

        let mut entries = Vec::new();

        // Walk child files
        let mut f_off = first_file;
        while f_off != INVALID {
            let fo = f_off as usize;
            if fo + 0x20 > file_meta.len() {
                break;
            }
            let sibling = read_u32(file_meta, fo + 0x04);
            let data_off = read_u64(file_meta, fo + 0x08);
            let data_size = read_u64(file_meta, fo + 0x10);
            let name_len = read_u32(file_meta, fo + 0x1C) as usize;
            let name = decode_utf16(file_meta.get(fo + 0x20..fo + 0x20 + name_len).unwrap_or(&[]));
            let full = join_path(cur_path, &name);
            files.insert(full, (data_off, data_size));
            entries.push(RomFsEntry {
                name,
                is_dir: false,
                offset: data_off,
                size: data_size,
            });
            f_off = sibling;
        }

        // Walk child directories
        let mut d_off = first_child_dir;
        while d_off != INVALID {
            let doff = d_off as usize;
            if doff + 0x18 > dir_meta.len() {
                break;
            }
            let sibling = read_u32(dir_meta, doff + 0x04);
            let name_len = read_u32(dir_meta, doff + 0x14) as usize;
            let name = decode_utf16(dir_meta.get(doff + 0x18..doff + 0x18 + name_len).unwrap_or(&[]));
            let full = join_path(cur_path, &name);
            entries.push(RomFsEntry {
                name,
                is_dir: true,
                offset: 0,
                size: 0,
            });
            Self::walk_dir(dir_meta, file_meta, d_off, &full, files, dirs);
            d_off = sibling;
        }

        let dir_key = if cur_path.is_empty() { "/".to_string() } else { cur_path.to_string() };
        dirs.insert(dir_key, entries);
    }

    pub fn file_size(&self, path: &str) -> Option<u64> {
        let norm = normalize_path(path);
        self.files.get(&norm).map(|&(_, size)| size)
    }

    pub fn read_file(&self, path: &str) -> Option<Vec<u8>> {
        let size = self.file_size(path)? as usize;
        self.read_range(path, 0, size)
    }

    pub fn read_range(&self, path: &str, offset: u64, len: usize) -> Option<Vec<u8>> {
        let norm = normalize_path(path);
        let &(file_off, file_size) = self.files.get(&norm)?;
        if offset >= file_size {
            return Some(Vec::new());
        }
        let avail = (file_size - offset) as usize;
        let to_read = len.min(avail);
        let start = self.data_offset + (file_off + offset) as usize;
        let end = start + to_read;
        self.data.get(start..end).map(|s| s.to_vec())
    }

    pub fn list_dir(&self, path: &str) -> Option<Vec<RomFsEntry>> {
        let norm = normalize_path(path);
        self.dirs.get(&norm).cloned()
    }
}

fn normalize_path(path: &str) -> String {
    let trimmed = path.trim();
    if trimmed.is_empty() || trimmed == "/" {
        "/".to_string()
    } else if trimmed.starts_with('/') {
        trimmed.to_string()
    } else {
        format!("/{trimmed}")
    }
}

fn join_path(parent: &str, name: &str) -> String {
    if parent.is_empty() || parent == "/" {
        format!("/{name}")
    } else {
        format!("{parent}/{name}")
    }
}

fn decode_utf16(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    String::from_utf16_lossy(&units)
}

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
