//! XCI (`HEAD` at +0x100, HFS0 root & `secure` partition) container parser.

pub struct Hfs0Entry {
    pub name: String,
    pub offset: usize,
    pub size: usize,
}

pub struct Hfs0<'a> {
    data: &'a [u8],
    data_start: usize,
    pub entries: Vec<Hfs0Entry>,
}

impl<'a> Hfs0<'a> {
    pub fn parse(data: &'a [u8]) -> Result<Self, String> {
        if data.len() < 0x10 || &data[0..4] != b"HFS0" {
            return Err("not a valid HFS0 archive".to_string());
        }
        let num_files = u32::from_le_bytes(data[4..8].try_into().unwrap()) as usize;
        let str_table_size = u32::from_le_bytes(data[8..12].try_into().unwrap()) as usize;
        let entry_table_start = 0x10usize;
        let str_table_start = entry_table_start + num_files * 0x40;
        let data_start = str_table_start + str_table_size;
        if data.len() < data_start {
            return Err("HFS0 header truncated".to_string());
        }

        let str_table = &data[str_table_start..data_start];
        let mut entries = Vec::with_capacity(num_files);
        for i in 0..num_files {
            let e = entry_table_start + i * 0x40;
            let offset = u64::from_le_bytes(data[e..e + 8].try_into().unwrap()) as usize;
            let size = u64::from_le_bytes(data[e + 8..e + 16].try_into().unwrap()) as usize;
            let str_off = u32::from_le_bytes(data[e + 16..e + 20].try_into().unwrap()) as usize;
            let name = if str_off < str_table.len() {
                let end = str_table[str_off..]
                    .iter()
                    .position(|&b| b == 0)
                    .map(|p| str_off + p)
                    .unwrap_or(str_table.len());
                String::from_utf8_lossy(&str_table[str_off..end]).into_owned()
            } else {
                String::new()
            };
            entries.push(Hfs0Entry { name, offset, size });
        }

        Ok(Hfs0 {
            data,
            data_start,
            entries,
        })
    }

    pub fn file_bytes(&self, entry: &Hfs0Entry) -> Option<&'a [u8]> {
        let start = self.data_start.checked_add(entry.offset)?;
        let end = start.checked_add(entry.size)?;
        self.data.get(start..end)
    }

    pub fn get(&self, name: &str) -> Option<&'a [u8]> {
        self.entries
            .iter()
            .find(|e| e.name == name)
            .and_then(|e| self.file_bytes(e))
    }
}

/// Extracts the `secure` HFS0 partition from an `.xci` image (magic `HEAD` at `0x100`).
pub fn extract_xci_secure_partition(data: &[u8]) -> Result<&[u8], String> {
    if data.len() < 0x200 || &data[0x100..0x104] != b"HEAD" {
        return Err("not a valid XCI image".to_string());
    }
    let root_hfs0_off = u64::from_le_bytes(data[0x130..0x138].try_into().unwrap()) as usize;
    let root_hfs0_size = u64::from_le_bytes(data[0x138..0x140].try_into().unwrap()) as usize;
    let root_slice = data
        .get(root_hfs0_off..root_hfs0_off.saturating_add(root_hfs0_size))
        .ok_or_else(|| "XCI root HFS0 out of bounds".to_string())?;
    let root = Hfs0::parse(root_slice)?;
    root.get("secure")
        .ok_or_else(|| "XCI missing secure partition".to_string())
}
