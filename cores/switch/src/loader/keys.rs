//! Clean-room `prod.keys` parser. Never bundles any keys or decryption material.

use std::collections::HashMap;
use std::path::Path;

#[derive(Clone, Debug, Default)]
pub struct KeySet {
    keys: HashMap<String, Vec<u8>>,
}

impl KeySet {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn parse_str(contents: &str) -> Result<Self, String> {
        let mut keys = HashMap::new();
        for (line_no, raw) in contents.lines().enumerate() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let Some((name, hex_val)) = line.split_once('=') else {
                return Err(format!("prod.keys line {}: missing '='", line_no + 1));
            };
            let name = name.trim().to_ascii_lowercase();
            let hex_val = hex_val.trim();
            if hex_val.len() % 2 != 0 {
                return Err(format!("prod.keys line {}: odd hex length", line_no + 1));
            }
            let mut bytes = Vec::with_capacity(hex_val.len() / 2);
            for i in (0..hex_val.len()).step_by(2) {
                let b = u8::from_str_radix(&hex_val[i..i + 2], 16)
                    .map_err(|_| format!("prod.keys line {}: invalid hex", line_no + 1))?;
                bytes.push(b);
            }
            keys.insert(name, bytes);
        }
        Ok(KeySet { keys })
    }

    pub fn from_path(path: &Path) -> Result<Self, String> {
        let text =
            std::fs::read_to_string(path).map_err(|e| format!("failed to read keys: {e}"))?;
        Self::parse_str(&text)
    }

    /// Checks `DUST_SWITCH_KEYS` env var if set; returns empty `KeySet` otherwise.
    pub fn load_default() -> Self {
        if let Ok(p) = std::env::var("DUST_SWITCH_KEYS") {
            if let Ok(ks) = Self::from_path(Path::new(&p)) {
                return ks;
            }
        }
        Self::new()
    }

    pub fn get(&self, name: &str) -> Option<&[u8]> {
        self.keys.get(&name.to_ascii_lowercase()).map(|v| v.as_slice())
    }

    pub fn get_16(&self, name: &str) -> Option<[u8; 16]> {
        self.get(name).and_then(|s| s.try_into().ok())
    }

    pub fn get_32(&self, name: &str) -> Option<[u8; 32]> {
        self.get(name).and_then(|s| s.try_into().ok())
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }
}
