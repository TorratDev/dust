use std::fs::File;
use std::io::Read;
use std::path::Path;

/// Supported console targets across the emulator workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ConsoleKind {
    /// Nintendo DS / DSi.
    Ds,
    /// Nintendo 3DS (CTR).
    Ctr,
    /// Nintendo Switch (NX).
    Nx,
}

impl ConsoleKind {
    /// Short badge label used in UI pills.
    #[inline]
    pub const fn short_name(self) -> &'static str {
        match self {
            ConsoleKind::Ds => "DS",
            ConsoleKind::Ctr => "3DS",
            ConsoleKind::Nx => "Switch",
        }
    }

    /// Human-readable console name.
    #[inline]
    pub const fn display_name(self) -> &'static str {
        match self {
            ConsoleKind::Ds => "Nintendo DS",
            ConsoleKind::Ctr => "Nintendo 3DS",
            ConsoleKind::Nx => "Nintendo Switch",
        }
    }

    /// File extensions recognized for this console (lowercase, without leading dot).
    #[inline]
    pub const fn extensions(self) -> &'static [&'static str] {
        match self {
            ConsoleKind::Ds => &["nds", "bin"],
            ConsoleKind::Ctr => &["3dsx", "3ds", "cci", "cxi"],
            ConsoleKind::Nx => &["nro", "nsp", "xci"],
        }
    }

    /// Detects a console kind from a file extension (case-insensitive, with or without dot).
    pub fn from_extension(ext: &str) -> Option<Self> {
        let ext = ext.strip_prefix('.').unwrap_or(ext);
        if ext.eq_ignore_ascii_case("nds") || ext.eq_ignore_ascii_case("bin") {
            Some(ConsoleKind::Ds)
        } else if ext.eq_ignore_ascii_case("3dsx")
            || ext.eq_ignore_ascii_case("3ds")
            || ext.eq_ignore_ascii_case("cci")
            || ext.eq_ignore_ascii_case("cxi")
        {
            Some(ConsoleKind::Ctr)
        } else if ext.eq_ignore_ascii_case("nro")
            || ext.eq_ignore_ascii_case("nsp")
            || ext.eq_ignore_ascii_case("xci")
        {
            Some(ConsoleKind::Nx)
        } else {
            None
        }
    }

    /// Detects a console kind from the first bytes of a ROM/executable header.
    pub fn detect_from_header(header: &[u8]) -> Option<Self> {
        // 3DSX magic at 0x00
        if header.len() >= 4 && &header[0..4] == b"3DSX" {
            return Some(ConsoleKind::Ctr);
        }
        // Switch PFS0 (NSP) magic at 0x00
        if header.len() >= 4 && &header[0..4] == b"PFS0" {
            return Some(ConsoleKind::Nx);
        }
        // Switch NRO0 magic at 0x10
        if header.len() >= 0x14 && &header[0x10..0x14] == b"NRO0" {
            return Some(ConsoleKind::Nx);
        }
        // Switch XCI ("HEAD") magic at 0x100
        if header.len() >= 0x104 && &header[0x100..0x104] == b"HEAD" {
            return Some(ConsoleKind::Nx);
        }
        // 3DS NCSD / NCCH magic at 0x100
        if header.len() >= 0x104
            && (&header[0x100..0x104] == b"NCSD" || &header[0x100..0x104] == b"NCCH")
        {
            return Some(ConsoleKind::Ctr);
        }
        // NDS header: Nintendo logo CRC16 at 0x15C..0x15E is 0xCF56 (little-endian)
        if header.len() >= 0x15E && header[0x15C] == 0x56 && header[0x15D] == 0xCF {
            return Some(ConsoleKind::Ds);
        }
        None
    }

    /// Detects a console kind from a file path, checking header magic first and falling back to extension.
    pub fn detect_from_path(path: &Path) -> Option<Self> {
        if let Ok(mut file) = File::open(path) {
            let mut buf = [0u8; 0x200];
            if let Ok(n) = file.read(&mut buf) {
                if let Some(kind) = Self::detect_from_header(&buf[..n]) {
                    return Some(kind);
                }
            }
        }
        path.extension()
            .and_then(|e| e.to_str())
            .and_then(Self::from_extension)
    }
}
