//! Switch RomFS reader (embedded in `.nro` ASET or NCA sections).

use std::collections::BTreeMap;

/// Parsed Switch RomFS archive.
#[derive(Clone, Debug, Default)]
pub struct RomFs {
    files: BTreeMap<String, Vec<u8>>,
}

impl RomFs {
    /// Parses a Switch RomFS image (header size 0x50 at offset 0).
    pub fn parse(data: &[u8]) -> Result<Self, String> {
        if data.len() < 0x50 {
            return Err("RomFS image too small".to_string());
        }
        let rd_u64 = |off: usize| -> u64 {
            u64::from_le_bytes(data[off..off + 8].try_into().unwrap_or([0; 8]))
        };
        let rd_u32 = |off: usize| -> u32 {
            u32::from_le_bytes(data[off..off + 4].try_into().unwrap_or([0; 4]))
        };

        let header_size = rd_u64(0x00);
        if header_size < 0x50 {
            return Err(format!("invalid RomFS header size: 0x{header_size:x}"));
        }
        let dir_meta_off = rd_u64(0x18) as usize;
        let dir_meta_size = rd_u64(0x20) as usize;
        let file_meta_off = rd_u64(0x38) as usize;
        let file_meta_size = rd_u64(0x40) as usize;
        let data_off = rd_u64(0x48) as usize;

        let dir_meta = data
            .get(dir_meta_off..dir_meta_off.saturating_add(dir_meta_size))
            .unwrap_or(&[]);
        let file_meta = data
            .get(file_meta_off..file_meta_off.saturating_add(file_meta_size))
            .unwrap_or(&[]);

        let mut files = BTreeMap::new();
        if !dir_meta.is_empty() {
            Self::walk_dir(
                data,
                dir_meta,
                file_meta,
                data_off,
                0,
                "",
                &mut files,
                &rd_u32,
                &rd_u64,
            );
        }

        Ok(RomFs { files })
    }

    #[allow(clippy::too_many_arguments)]
    fn walk_dir(
        data: &[u8],
        dir_meta: &[u8],
        file_meta: &[u8],
        data_off: usize,
        dir_off: u32,
        prefix: &str,
        files: &mut BTreeMap<String, Vec<u8>>,
        _rd_u32: &dyn Fn(usize) -> u32,
        _rd_u64: &dyn Fn(usize) -> u64,
    ) {
        let off = dir_off as usize;
        if off == u32::MAX as usize || off + 0x18 > dir_meta.len() {
            return;
        }
        let u32_at = |buf: &[u8], o: usize| -> u32 {
            u32::from_le_bytes(buf[o..o + 4].try_into().unwrap_or([0; 4]))
        };
        let u64_at = |buf: &[u8], o: usize| -> u64 {
            u64::from_le_bytes(buf[o..o + 8].try_into().unwrap_or([0; 8]))
        };

        let sibling_off = u32_at(dir_meta, off + 0x04);
        let child_dir_off = u32_at(dir_meta, off + 0x08);
        let child_file_off = u32_at(dir_meta, off + 0x0C);
        let name_len = u32_at(dir_meta, off + 0x14) as usize;

        let name = if name_len > 0 && off + 0x18 + name_len <= dir_meta.len() {
            String::from_utf8_lossy(&dir_meta[off + 0x18..off + 0x18 + name_len]).into_owned()
        } else {
            String::new()
        };
        let cur_prefix = if name.is_empty() {
            prefix.to_string()
        } else if prefix.is_empty() {
            format!("/{name}")
        } else {
            format!("{prefix}/{name}")
        };

        let mut f_off = child_file_off;
        while f_off != u32::MAX && (f_off as usize) + 0x20 <= file_meta.len() {
            let fo = f_off as usize;
            let next_file = u32_at(file_meta, fo + 0x04);
            let f_data_off = u64_at(file_meta, fo + 0x08) as usize;
            let f_data_size = u64_at(file_meta, fo + 0x10) as usize;
            let f_name_len = u32_at(file_meta, fo + 0x1C) as usize;
            if fo + 0x20 + f_name_len <= file_meta.len() {
                let fname =
                    String::from_utf8_lossy(&file_meta[fo + 0x20..fo + 0x20 + f_name_len])
                        .into_owned();
                let full_path = if cur_prefix.is_empty() {
                    format!("/{fname}")
                } else {
                    format!("{cur_prefix}/{fname}")
                };
                let abs_off = data_off.saturating_add(f_data_off);
                let end = abs_off.saturating_add(f_data_size).min(data.len());
                if abs_off <= end {
                    files.insert(full_path, data[abs_off..end].to_vec());
                }
            }
            f_off = next_file;
        }

        if child_dir_off != u32::MAX {
            Self::walk_dir(
                data,
                dir_meta,
                file_meta,
                data_off,
                child_dir_off,
                &cur_prefix,
                files,
                _rd_u32,
                _rd_u64,
            );
        }
        if sibling_off != u32::MAX && dir_off != 0 {
            Self::walk_dir(
                data,
                dir_meta,
                file_meta,
                data_off,
                sibling_off,
                prefix,
                files,
                _rd_u32,
                _rd_u64,
            );
        }
    }

    pub fn from_map(files: BTreeMap<String, Vec<u8>>) -> Self {
        RomFs { files }
    }

    pub fn get(&self, path: &str) -> Option<&[u8]> {
        let norm = if path.starts_with('/') {
            path.to_string()
        } else {
            format!("/{path}")
        };
        self.files.get(&norm).map(|v| v.as_slice())
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }
}
