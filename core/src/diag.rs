//! Deterministic, bounded diagnostics for guest-triggered anomalies.
//!
//! Diagnostics are kept separate from `slog`: counters and deduplication work even when the
//! `log` feature is disabled, so headless validation and tests can assert on them. Text logging
//! is still emitted by callers only when a record is selected for emission.

use core::fmt::{self, Write as _};

pub const MAX_ENTRIES: usize = 256;
pub const RING_CAPACITY: usize = 128;
pub const MAX_EMITS_PER_FRAME: u32 = 32;

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiagCategory {
    GuestMisuse = 0,
    InvalidMem = 1,
    Unimplemented = 2,
    InvalidState = 3,
    Performance = 4,
}

impl DiagCategory {
    pub const COUNT: usize = 5;
    pub const ALL: [Self; Self::COUNT] = [
        Self::GuestMisuse,
        Self::InvalidMem,
        Self::Unimplemented,
        Self::InvalidState,
        Self::Performance,
    ];

    #[must_use]
    pub const fn index(self) -> usize {
        self as usize
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::GuestMisuse => "guest_misuse",
            Self::InvalidMem => "invalid_mem",
            Self::Unimplemented => "unimplemented",
            Self::InvalidState => "invalid_state",
            Self::Performance => "performance",
        }
    }
}

#[repr(u16)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiagId {
    IoUnknownRead = 0,
    IoUnknownWrite = 1,
    BusUnmappedRead = 2,
    BusUnmappedWrite = 3,
    VramInvalidMst = 4,
    CpuUndefInstr = 5,
    CpuUnpredictable = 6,
    CpuHint = 7,
    Cp15InvalidConfig = 8,
    HleBiosInvalidSwi = 9,
    HaltGbaMode = 10,
    HaltSleepMode = 11,
    Gpu3dUnknownCmd = 12,
    AudioInvalidFmt = 13,
    SpiInvalidAccess = 14,
    RtcProtocolAnomaly = 15,
    DsSlotInvalidCmd = 16,
    CaptureFifoUnimp = 17,
}

impl DiagId {
    pub const COUNT: usize = 18;
    pub const ALL: [Self; Self::COUNT] = [
        Self::IoUnknownRead,
        Self::IoUnknownWrite,
        Self::BusUnmappedRead,
        Self::BusUnmappedWrite,
        Self::VramInvalidMst,
        Self::CpuUndefInstr,
        Self::CpuUnpredictable,
        Self::CpuHint,
        Self::Cp15InvalidConfig,
        Self::HleBiosInvalidSwi,
        Self::HaltGbaMode,
        Self::HaltSleepMode,
        Self::Gpu3dUnknownCmd,
        Self::AudioInvalidFmt,
        Self::SpiInvalidAccess,
        Self::RtcProtocolAnomaly,
        Self::DsSlotInvalidCmd,
        Self::CaptureFifoUnimp,
    ];

    #[must_use]
    pub const fn index(self) -> usize {
        self as usize
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::IoUnknownRead => "dust.io.unknown_read",
            Self::IoUnknownWrite => "dust.io.unknown_write",
            Self::BusUnmappedRead => "dust.bus.unmapped_read",
            Self::BusUnmappedWrite => "dust.bus.unmapped_write",
            Self::VramInvalidMst => "dust.vram.invalid_mst",
            Self::CpuUndefInstr => "dust.cpu.undef_instr",
            Self::CpuUnpredictable => "dust.cpu.unpredictable",
            Self::CpuHint => "dust.cpu.hint",
            Self::Cp15InvalidConfig => "dust.cp15.invalid_config",
            Self::HleBiosInvalidSwi => "dust.bios.invalid_swi",
            Self::HaltGbaMode => "dust.power.gba_mode",
            Self::HaltSleepMode => "dust.power.sleep_mode",
            Self::Gpu3dUnknownCmd => "dust.gpu3d.unknown_cmd",
            Self::AudioInvalidFmt => "dust.audio.invalid_format",
            Self::SpiInvalidAccess => "dust.spi.invalid_access",
            Self::RtcProtocolAnomaly => "dust.rtc.protocol_anomaly",
            Self::DsSlotInvalidCmd => "dust.dsslot.invalid_cmd",
            Self::CaptureFifoUnimp => "dust.gpu2d.capture_fifo",
        }
    }

    #[must_use]
    pub const fn category(self) -> DiagCategory {
        match self {
            Self::IoUnknownRead
            | Self::IoUnknownWrite
            | Self::VramInvalidMst
            | Self::CpuUndefInstr
            | Self::CpuUnpredictable
            | Self::Cp15InvalidConfig
            | Self::HleBiosInvalidSwi
            | Self::Gpu3dUnknownCmd
            | Self::AudioInvalidFmt
            | Self::SpiInvalidAccess
            | Self::RtcProtocolAnomaly
            | Self::DsSlotInvalidCmd => DiagCategory::GuestMisuse,
            Self::BusUnmappedRead | Self::BusUnmappedWrite => DiagCategory::InvalidMem,
            Self::HaltGbaMode | Self::HaltSleepMode | Self::CaptureFifoUnimp => {
                DiagCategory::Unimplemented
            }
            Self::CpuHint => DiagCategory::Performance,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiagKey {
    pub id: DiagId,
    pub core: u8,
    pub bucket: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct DiagEntry {
    pub key: DiagKey,
    pub count: u64,
    pub emitted: u32,
    pub first_frame: u32,
    pub first_pc: u32,
    pub first_value: u32,
    pub last_frame: u32,
    pub last_pc: u32,
    pub last_value: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct DiagRecord {
    pub key: DiagKey,
    pub count: u64,
    pub frame: u32,
    pub pc: u32,
    pub value: u32,
}

#[derive(Clone)]
pub struct Diagnostics {
    totals: [u64; DiagId::COUNT],
    entries: [Option<DiagEntry>; MAX_ENTRIES],
    ring: [Option<DiagRecord>; RING_CAPACITY],
    ring_head: usize,
    ring_len: usize,
    frame: u32,
    emit_frame: u32,
    emitted_this_frame: u32,
    total_emitted: u64,
    dropped_keys: u64,
}

impl Default for Diagnostics {
    fn default() -> Self {
        Self {
            totals: [0; DiagId::COUNT],
            entries: [None; MAX_ENTRIES],
            ring: [None; RING_CAPACITY],
            ring_head: 0,
            ring_len: 0,
            frame: 0,
            emit_frame: 0,
            emitted_this_frame: 0,
            total_emitted: 0,
            dropped_keys: 0,
        }
    }
}

impl Diagnostics {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub const fn frame(&self) -> u32 {
        self.frame
    }

    pub fn advance_frame(&mut self) {
        self.frame = self.frame.wrapping_add(1);
    }

    #[must_use]
    pub fn total(&self, id: DiagId) -> u64 {
        self.totals[id.index()]
    }

    #[must_use]
    pub fn total_all(&self) -> u64 {
        self.totals.iter().sum()
    }

    #[must_use]
    pub fn category_total(&self, category: DiagCategory) -> u64 {
        DiagId::ALL
            .iter()
            .filter(|&&id| id.category() == category)
            .map(|&id| self.totals[id.index()])
            .sum()
    }

    #[must_use]
    pub fn distinct_keys(&self) -> usize {
        self.entries.iter().filter(|e| e.is_some()).count()
    }

    #[must_use]
    pub fn total_emitted(&self) -> u64 {
        self.total_emitted
    }

    #[must_use]
    pub fn dropped_keys(&self) -> u64 {
        self.dropped_keys
    }

    #[must_use]
    pub fn entry(&self, id: DiagId, core: u8, bucket: u32) -> Option<DiagEntry> {
        let key = DiagKey { id, core, bucket };
        let mut slot = Self::hash_key(key);
        for _ in 0..MAX_ENTRIES {
            match self.entries[slot] {
                Some(entry) if entry.key == key => return Some(entry),
                Some(_) => slot = (slot + 1) & (MAX_ENTRIES - 1),
                None => return None,
            }
        }
        None
    }

    pub fn recent(&self) -> impl Iterator<Item = DiagRecord> + '_ {
        (0..self.ring_len)
            .filter_map(move |i| self.ring[(self.ring_head + i) & (RING_CAPACITY - 1)])
    }

    fn hash_key(key: DiagKey) -> usize {
        let mut hash = (key.id as u64) | ((key.core as u64) << 16) | (u64::from(key.bucket) << 32);
        hash ^= hash >> 33;
        hash = hash.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
        hash ^= hash >> 33;
        (hash as usize) & (MAX_ENTRIES - 1)
    }

    fn push_ring(&mut self, record: DiagRecord) {
        let tail = (self.ring_head + self.ring_len) & (RING_CAPACITY - 1);
        if self.ring_len == RING_CAPACITY {
            self.ring[self.ring_head] = Some(record);
            self.ring_head = (self.ring_head + 1) & (RING_CAPACITY - 1);
        } else {
            self.ring[tail] = Some(record);
            self.ring_len += 1;
        }
    }

    /// Records an occurrence and returns a record only if it should be emitted to text logging.
    ///
    /// Emissions are deterministic: first occurrence, then powers of two, capped per frame.
    pub fn record(
        &mut self,
        id: DiagId,
        core: u8,
        bucket: u32,
        pc: u32,
        value: u32,
    ) -> Option<DiagRecord> {
        self.totals[id.index()] = self.totals[id.index()].saturating_add(1);

        let key = DiagKey { id, core, bucket };
        let mut slot = Self::hash_key(key);
        let mut found = None;
        for _ in 0..MAX_ENTRIES {
            match self.entries[slot] {
                Some(entry) if entry.key == key => {
                    found = Some(entry);
                    break;
                }
                Some(_) => slot = (slot + 1) & (MAX_ENTRIES - 1),
                None => break,
            }
        }

        let (slot, count) = if let Some(mut entry) = found {
            entry.count = entry.count.saturating_add(1);
            entry.last_frame = self.frame;
            entry.last_pc = pc;
            entry.last_value = value;
            let count = entry.count;
            self.entries[slot] = Some(entry);
            (slot, count)
        } else {
            // Find the first free slot, if the table is not full.
            let mut insert_slot = None;
            let mut probe = slot;
            for _ in 0..MAX_ENTRIES {
                if self.entries[probe].is_none() {
                    insert_slot = Some(probe);
                    break;
                }
                probe = (probe + 1) & (MAX_ENTRIES - 1);
            }
            let Some(insert_slot) = insert_slot else {
                self.dropped_keys = self.dropped_keys.saturating_add(1);
                return None;
            };
            self.entries[insert_slot] = Some(DiagEntry {
                key,
                count: 1,
                emitted: 0,
                first_frame: self.frame,
                first_pc: pc,
                first_value: value,
                last_frame: self.frame,
                last_pc: pc,
                last_value: value,
            });
            (insert_slot, 1)
        };

        if !Self::should_emit(count) {
            return None;
        }
        if self.emit_frame != self.frame {
            self.emit_frame = self.frame;
            self.emitted_this_frame = 0;
        }
        if self.emitted_this_frame >= MAX_EMITS_PER_FRAME {
            return None;
        }
        self.emitted_this_frame += 1;
        self.total_emitted = self.total_emitted.saturating_add(1);
        if let Some(entry) = &mut self.entries[slot] {
            entry.emitted = entry.emitted.saturating_add(1);
        }
        let record = DiagRecord {
            key,
            count,
            frame: self.frame,
            pc,
            value,
        };
        self.push_ring(record);
        Some(record)
    }

    const fn should_emit(count: u64) -> bool {
        count == 1 || count.is_power_of_two()
    }

    #[must_use]
    pub fn summary_line(&self) -> String {
        let mut out = String::new();
        let _ = write!(
            out,
            "diag_total={} distinct={} emitted={} dropped_keys={}",
            self.total_all(),
            self.distinct_keys(),
            self.total_emitted(),
            self.dropped_keys(),
        );
        for category in DiagCategory::ALL {
            let _ = write!(
                out,
                " {}+{}",
                category.as_str(),
                self.category_total(category)
            );
        }
        out
    }

    pub fn write_json_summary(&self, out: &mut impl fmt::Write) -> fmt::Result {
        write!(
            out,
            "{{\"schema\":1,\"frame\":{},\"total\":{},\"distinct\":{},\"emitted\":{},\"dropped_keys\":{},\"categories\":{{",
            self.frame,
            self.total_all(),
            self.distinct_keys(),
            self.total_emitted(),
            self.dropped_keys(),
        )?;
        for (i, category) in DiagCategory::ALL.iter().enumerate() {
            if i != 0 {
                out.write_str(",")?;
            }
            write!(
                out,
                "\"{}\":{}",
                category.as_str(),
                self.category_total(*category)
            )?;
        }
        out.write_str("},\"entries\":[")?;
        let mut first = true;
        for entry in self.entries.iter().flatten() {
            if !first {
                out.write_str(",")?;
            }
            first = false;
            let cat = entry.key.id.category();
            write!(
                out,
                "{{\"id\":\"{}\",\"category\":\"{}\",\"core\":{},\"bucket\":{},\"count\":{},\"emitted\":{},\"first_frame\":{},\"first_pc\":{},\"first_value\":{},\"last_frame\":{},\"last_pc\":{},\"last_value\":{}}}",
                entry.key.id.as_str(),
                cat.as_str(),
                entry.key.core,
                entry.key.bucket,
                entry.count,
                entry.emitted,
                entry.first_frame,
                entry.first_pc,
                entry.first_value,
                entry.last_frame,
                entry.last_pc,
                entry.last_value,
            )?;
        }
        out.write_str("]}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_events_are_counted_and_sparsely_emitted() {
        let mut diag = Diagnostics::new();
        let mut emitted = 0u32;
        for _ in 0..10_000 {
            diag.advance_frame();
            if diag
                .record(DiagId::IoUnknownRead, 9, 0x0400_0000, 0x0200_0000, 0)
                .is_some()
            {
                emitted += 1;
            }
        }
        assert_eq!(diag.total(DiagId::IoUnknownRead), 10_000);
        assert_eq!(diag.distinct_keys(), 1);
        assert!(emitted <= 14, "emitted {emitted} records");
        let entry = diag.entry(DiagId::IoUnknownRead, 9, 0x0400_0000).unwrap();
        assert_eq!(entry.count, 10_000);
        assert_eq!(entry.first_frame, 1);
        assert_eq!(entry.last_frame, 10_000);
        assert_eq!(diag.recent().count(), emitted as usize);
    }

    #[test]
    fn table_saturation_preserves_totals() {
        let mut diag = Diagnostics::new();
        for bucket in 0..300 {
            diag.record(DiagId::IoUnknownWrite, 7, bucket, 0, bucket);
        }
        assert_eq!(diag.total(DiagId::IoUnknownWrite), 300);
        assert_eq!(diag.distinct_keys(), MAX_ENTRIES);
        assert_eq!(diag.dropped_keys(), 300 - MAX_ENTRIES as u64);
    }

    #[test]
    fn multiple_events_per_frame_are_capped() {
        let mut diag = Diagnostics::new();
        let mut emitted = 0;
        for bucket in 0..100 {
            if diag
                .record(DiagId::Gpu3dUnknownCmd, 9, bucket, 0, bucket)
                .is_some()
            {
                emitted += 1;
            }
        }
        assert_eq!(emitted, MAX_EMITS_PER_FRAME as usize);
        assert_eq!(diag.total(DiagId::Gpu3dUnknownCmd), 100);
        assert_eq!(diag.total_emitted(), MAX_EMITS_PER_FRAME as u64);
    }

    #[test]
    fn json_summary_is_deterministic_and_compact() {
        let mut diag = Diagnostics::new();
        diag.advance_frame();
        diag.record(DiagId::CpuUnpredictable, 9, 1, 0x0200_0010, 0x20);
        diag.record(DiagId::CpuUnpredictable, 9, 1, 0x0200_0020, 0x20);
        let mut json = String::new();
        diag.write_json_summary(&mut json).unwrap();
        assert!(json.contains("\"dust.cpu.unpredictable\""));
        assert!(json.contains("\"count\":2"));
        assert!(json.contains("\"category\":\"guest_misuse\""));
        assert!(json.ends_with("]}"));
    }
}
