//! PFS0 (Partition File System, used in `.nsp` and ExeFS) parser.

pub struct Pfs0Entry {
    pub name: String,
    pub offset: usize,
    pub size: usize,
}

pub struct Pfs0<'a> {
    data: &'a [u8],
    data_start: usize,
    pub entries: Vec<Pfs0Entry>,
}

impl<'a> Pfs0<'a> {
    pub fn parse(data: &'a [u8]) -> Result<Self, String> {
        if data.len() < 0x10 || &data[0..4] != b"PFS0" {
            return Err("not a valid PFS0 archive".to_string());
        }
        let num_files = u32::from_le_bytes(data[4..8].try_into().unwrap()) as usize;
        let str_table_size = u32::from_le_bytes(data[8..12].try_into().unwrap()) as usize;
        let entry_table_start = 0x10usize;
        let str_table_start = entry_table_start + num_files * 0x18;
        let data_start = str_table_start + str_table_size;
        if data.len() < data_start {
            return Err("PFS0 header truncated".to_string());
        }

        let str_table = &data[str_table_start..data_start];
        let mut entries = Vec::with_capacity(num_files);
        for i in 0..num_files {
            let e = entry_table_start + i * 0x18;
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
            entries.push(Pfs0Entry { name, offset, size });
        }

        Ok(Pfs0 {
            data,
            data_start,
            entries,
        })
    }

    pub fn file_bytes(&self, entry: &Pfs0Entry) -> Option<&'a [u8]> {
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
