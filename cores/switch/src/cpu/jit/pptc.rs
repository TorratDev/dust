//! Profiled Persistent Translation Cache (PPTC) for Switch AArch64 JIT.

use ahash::AHashMap;
use std::path::{Path, PathBuf};

const PPTC_MAGIC: &[u8; 4] = b"PPTC";
const PPTC_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PptcEntry {
    pub guest_pc: u64,
    pub hit_count: u64,
    pub insn_count: u32,
}

#[derive(Clone, Debug)]
pub struct PptcCache {
    pub title_id: u64,
    pub code_hash: u64,
    pub entries: AHashMap<u64, PptcEntry>,
    pub cache_path: Option<PathBuf>,
}

impl PptcCache {
    pub fn new(title_id: u64, code_hash: u64, dir: Option<&Path>) -> Self {
        let cache_path = dir.map(|d| d.join(format!("{title_id:016x}_{code_hash:016x}.pptc")));
        PptcCache {
            title_id,
            code_hash,
            entries: AHashMap::new(),
            cache_path,
        }
    }

    pub fn record_block(&mut self, guest_pc: u64, insn_count: u32) {
        let ent = self.entries.entry(guest_pc).or_insert(PptcEntry {
            guest_pc,
            hit_count: 0,
            insn_count,
        });
        ent.hit_count = ent.hit_count.saturating_add(1);
        ent.insn_count = insn_count;
    }

    pub fn hot_pcs(&self, min_hits: u64) -> Vec<u64> {
        let mut list: Vec<&PptcEntry> = self
            .entries
            .values()
            .filter(|e| e.hit_count >= min_hits)
            .collect();
        list.sort_by_key(|b| std::cmp::Reverse(b.hit_count));
        list.into_iter().map(|e| e.guest_pc).collect()
    }

    pub fn save_to_disk(&self) -> Result<(), String> {
        let Some(path) = &self.cache_path else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create PPTC dir: {e}"))?;
        }
        let bytes = self.serialize();
        std::fs::write(path, bytes).map_err(|e| format!("failed to write PPTC cache: {e}"))
    }

    pub fn load_from_disk(
        dir: &Path,
        title_id: u64,
        code_hash: u64,
    ) -> Result<Self, String> {
        let path = dir.join(format!("{title_id:016x}_{code_hash:016x}.pptc"));
        let bytes = std::fs::read(&path).map_err(|e| format!("failed to read PPTC cache: {e}"))?;
        let mut cache = Self::deserialize(&bytes)?;
        if cache.title_id != title_id || cache.code_hash != code_hash {
            return Err("PPTC cache title/code hash mismatch".to_string());
        }
        cache.cache_path = Some(path);
        Ok(cache)
    }

    pub fn serialize(&self) -> Vec<u8> {
        let mut body = Vec::with_capacity(32 + self.entries.len() * 20);
        body.extend_from_slice(PPTC_MAGIC);
        body.extend_from_slice(&PPTC_VERSION.to_le_bytes());
        body.extend_from_slice(&self.title_id.to_le_bytes());
        body.extend_from_slice(&self.code_hash.to_le_bytes());
        body.extend_from_slice(&(self.entries.len() as u32).to_le_bytes());
        for ent in self.entries.values() {
            body.extend_from_slice(&ent.guest_pc.to_le_bytes());
            body.extend_from_slice(&ent.hit_count.to_le_bytes());
            body.extend_from_slice(&ent.insn_count.to_le_bytes());
        }
        let csum = fnv1a_64(&body);
        body.extend_from_slice(&csum.to_le_bytes());
        body
    }

    pub fn deserialize(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < 36 || &bytes[0..4] != PPTC_MAGIC {
            return Err("invalid PPTC header".to_string());
        }
        let payload_len = bytes.len() - 8;
        let expected_csum = u64::from_le_bytes(bytes[payload_len..].try_into().unwrap());
        if fnv1a_64(&bytes[..payload_len]) != expected_csum {
            return Err("PPTC checksum mismatch".to_string());
        }
        let version = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
        if version != PPTC_VERSION {
            return Err(format!("unsupported PPTC version {version}"));
        }
        let title_id = u64::from_le_bytes(bytes[8..16].try_into().unwrap());
        let code_hash = u64::from_le_bytes(bytes[16..24].try_into().unwrap());
        let count = u32::from_le_bytes(bytes[24..28].try_into().unwrap()) as usize;

        let mut entries = AHashMap::with_capacity(count);
        let mut off = 28usize;
        for _ in 0..count {
            if off + 20 > payload_len {
                return Err("truncated PPTC entry".to_string());
            }
            let guest_pc = u64::from_le_bytes(bytes[off..off + 8].try_into().unwrap());
            let hit_count = u64::from_le_bytes(bytes[off + 8..off + 16].try_into().unwrap());
            let insn_count = u32::from_le_bytes(bytes[off + 16..off + 20].try_into().unwrap());
            entries.insert(
                guest_pc,
                PptcEntry {
                    guest_pc,
                    hit_count,
                    insn_count,
                },
            );
            off += 20;
        }

        Ok(PptcCache {
            title_id,
            code_hash,
            entries,
            cache_path: None,
        })
    }
}

pub fn fnv1a_64(data: &[u8]) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    for &b in data {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}
