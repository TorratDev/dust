//! Memory map, disassembly, stats and logs. Uses the ROM from `tools/fetch_test_rom.sh`
//! (generated if missing) or `$DUST_TEST_ROM`.

use dust_agent::{memory, Cpu, LogLevel, Session, SessionOptions};
use dust_core::cpu::disasm::disassemble_range;
use std::{
    path::{Path, PathBuf},
    process::Command,
};

fn test_rom() -> PathBuf {
    if let Some(rom) = std::env::var_os("DUST_TEST_ROM") {
        return rom.into();
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let rom = root.join("tests/roms/test.nds");
    if !rom.exists() {
        let status = Command::new("bash")
            .arg(root.join("tools/fetch_test_rom.sh"))
            .status()
            .expect("couldn't run tools/fetch_test_rom.sh");
        assert!(status.success(), "tools/fetch_test_rom.sh failed");
    }
    rom
}

fn session() -> Session {
    Session::new(
        test_rom(),
        &SessionOptions {
            rtc_unix_time: Some(0),
            ..Default::default()
        },
    )
    .unwrap()
}

fn arm9_entry() -> u32 {
    let rom = std::fs::read(test_rom()).unwrap();
    u32::from_le_bytes(rom[0x24..0x28].try_into().unwrap())
}

/// Makes the ARM9 run `str r1, [0x0400_0FF0]` (an unmapped I/O port), then spin.
fn store_to_unmapped_io(session: &mut Session) {
    const CODE_ADDR: u32 = 0x0230_0000;
    let code: [u32; 4] = [
        0xE3A0_0301, // mov r0, #0x0400_0000
        0xE380_0EFF, // orr r0, r0, #0xFF0
        0xE580_1000, // str r1, [r0]
        0xEAFF_FFFE, // b .
    ];
    let bytes = code
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .collect::<Vec<_>>();
    session.write(Cpu::Arm9, CODE_ADDR, &bytes).unwrap();
    // System mode, ARM state, IRQs and FIQs disabled.
    session.set_reg(Cpu::Arm9, memory::REG_CPSR, 0xDF).unwrap();
    session.set_reg(Cpu::Arm9, 1, 0x1234_5678).unwrap();
    session
        .set_reg(Cpu::Arm9, memory::REG_PC, CODE_ADDR)
        .unwrap();
}

#[test]
fn memory_map_and_dump() {
    let mut session = session();
    session.write(Cpu::Arm9, 0x0210_0000, &[9, 8, 7]).unwrap();
    let map = session.memory_map();
    for name in [
        "main_ram",
        "shared_wram",
        "arm7_wram",
        "vram_a",
        "vram_i",
        "palettes",
        "oam",
        "arm9_io",
        "arm7_io",
    ] {
        let region = map.iter().find(|region| region.name == name).unwrap();
        assert_eq!(
            session.dump(name).unwrap().len(),
            region.size as usize,
            "{name}"
        );
    }
    let main_ram = session.dump("main_ram").unwrap();
    assert_eq!(main_ram.len(), 4 << 20);
    assert_eq!(main_ram[0x10_0000..0x10_0003], [9, 8, 7]);

    // I/O dumps match bus reads: KEYINPUT reads as all released.
    let io = session.dump("arm9_io").unwrap();
    assert_eq!(io[0x130..0x132], [0xFF, 0x03]);

    assert!(matches!(
        session.dump("nope"),
        Err(dust_agent::Error::InvalidArgument(_))
    ));
}

#[test]
fn disasm_matches_gui_view() {
    let mut session = session();
    let entry = arm9_entry();
    let instrs = session.disasm(Cpu::Arm9, entry, 16, false).unwrap();
    assert_eq!(instrs.len(), 16);

    // What the desktop GUI's disassembly view shows for the same range.
    let mut gui = Vec::new();
    disassemble_range::<_, true>(session.emu(), (entry, entry + 15 * 4), false, &mut gui);
    for (i, (instr, gui)) in instrs.iter().zip(&gui).enumerate() {
        assert_eq!(instr.addr, entry + i as u32 * 4);
        assert_eq!(instr.addr, gui.addr);
        assert_eq!(instr.raw, gui.raw);
        let gui_text = if gui.comment.is_empty() {
            gui.opcode.clone()
        } else {
            format!("{} ; {}", gui.opcode, gui.comment)
        };
        assert_eq!(instr.text, gui_text);
        assert!(!instr.text.is_empty());
    }
    let word = session.read(Cpu::Arm9, entry, 4).unwrap();
    assert_eq!(instrs[0].raw, u32::from_le_bytes(word.try_into().unwrap()));

    let thumb = session.disasm(Cpu::Arm9, entry + 1, 3, true).unwrap();
    assert_eq!(
        thumb.iter().map(|instr| instr.addr).collect::<Vec<_>>(),
        [entry, entry + 2, entry + 4]
    );
    assert!(session
        .disasm(Cpu::Arm7, entry, 0, false)
        .unwrap()
        .is_empty());
    assert!(session.disasm(Cpu::Arm9, entry, 1 << 20, false).is_err());
}

#[test]
fn stats_while_running() {
    let mut session = session();
    assert_eq!(session.stats(0).fps, 0.0);
    session.step(30).unwrap();
    let stats = session.stats(0);
    assert!(stats.fps > 0.0, "{stats:?}");
    assert!(stats.speed_percent > 0.0);
    assert!(stats.frame_time_avg_us > 0.0);
    assert!(stats.frame_time_max_us >= stats.frame_time_avg_us);
    assert_eq!(stats.total_frames, 30);
    assert!(stats.late_frames <= 30);
    // The test ROM draws no 3D.
    assert_eq!((stats.polygons, stats.vertices), (0, 0));

    session.reset().unwrap();
    session.step(1).unwrap();
    assert_eq!(session.stats(0).total_frames, 31);
}

#[test]
fn unmapped_io_write_is_logged() {
    let mut session = session();
    session.step(2).unwrap();
    // Debug accesses (the agent's own reads and writes) aren't logged.
    session.write_value(Cpu::Arm9, 0x0400_0FF0, 1, 4).unwrap();
    assert!(session
        .logs(0, LogLevel::Trace)
        .iter()
        .all(|entry| !entry.message.contains("Unknown IO write32 @ 0xFF0")));

    store_to_unmapped_io(&mut session);
    session.step(1).unwrap();
    let logs = session.logs(0, LogLevel::Warning);
    let entry = logs
        .iter()
        .find(|entry| entry.message == "Unknown IO write32 @ 0xFF0: 0x12345678")
        .unwrap_or_else(|| panic!("not logged: {logs:#?}"));
    assert_eq!(entry.level, LogLevel::Warning);
    assert_eq!(entry.frame, 2);
    let field = |key: &str| entry.fields.get(key).map(String::as_str);
    assert_eq!(field("cpu"), Some("arm9"));
    assert_eq!(field("addr"), Some("0x04000FF0"));
    assert_eq!(field("size"), Some("4"));
    assert_eq!(field("access"), Some("write"));
    assert_eq!(field("value"), Some("0x12345678"));

    // `since` and `min_level` filter.
    assert!(session
        .logs(entry.seq, LogLevel::Trace)
        .iter()
        .all(|later| later.seq > entry.seq));
    assert!(session.logs(0, LogLevel::Error).is_empty());
}

// --- 3D stats ---------------------------------------------------------------------------------

const POWCNT1: u32 = 0x0400_0304;
const MTX_MODE: u32 = 0x0400_0440;
const MTX_IDENTITY: u32 = 0x0400_0454;
const COLOR: u32 = 0x0400_0480;
const VTX_16: u32 = 0x0400_048C;
const POLYGON_ATTR: u32 = 0x0400_04A4;
const BEGIN_VTXS: u32 = 0x0400_0500;
const END_VTXS: u32 = 0x0400_0504;
const SWAP_BUFFERS: u32 = 0x0400_0540;
const VIEWPORT: u32 = 0x0400_0580;

/// Geometry commands as (port, value) writes, ending with SWAP_BUFFERS.
struct Geometry(Vec<(u32, u32)>);

impl Geometry {
    fn new() -> Self {
        Geometry(vec![
            // 2D engine A, 3D rendering and geometry engines on.
            (POWCNT1, 0x820F),
            (VIEWPORT, 0xBFFF_0000),
            (MTX_MODE, 0),
            (MTX_IDENTITY, 0),
            // Position and vector matrices.
            (MTX_MODE, 2),
            (MTX_IDENTITY, 0),
            // Opaque, front and back faces drawn (nothing culled).
            (POLYGON_ATTR, 0x001F_00C0),
            (COLOR, 0x7FFF),
        ])
    }

    /// Clip coordinates in 4.12 fixed point, z = 0, w = 1 (identity matrices).
    fn vertex(&mut self, x: i16, y: i16) {
        self.0
            .push((VTX_16, (y as u16 as u32) << 16 | x as u16 as u32));
        self.0.push((VTX_16, 0));
    }

    fn triangles(&mut self, count: u32) {
        self.0.push((BEGIN_VTXS, 0));
        for _ in 0..count {
            self.vertex(-0x800, -0x800);
            self.vertex(0x800, -0x800);
            self.vertex(0, 0x800);
        }
        self.0.push((END_VTXS, 0));
    }

    fn quads(&mut self, count: u32) {
        self.0.push((BEGIN_VTXS, 1));
        for _ in 0..count {
            self.vertex(-0x800, -0x800);
            self.vertex(0x800, -0x800);
            self.vertex(0x800, 0x800);
            self.vertex(-0x800, 0x800);
        }
        self.0.push((END_VTXS, 0));
    }

    /// Makes the ARM9 perform the writes (as the emulated CPU, unlike the agent's debug writes),
    /// then SWAP_BUFFERS, then spin.
    fn submit(mut self, session: &mut Session) {
        const CODE_ADDR: u32 = 0x0230_0000;
        const TABLE_ADDR: u32 = 0x0231_0000;
        let code: [u32; 5] = [
            0xE8B2_0003, // loop: ldmia r2!, {r0, r1}
            0xE350_0000, // cmp r0, #0
            0x1580_1000, // strne r1, [r0]
            0x1AFF_FFFB, // bne loop
            0xEAFF_FFFE, // b .
        ];
        self.0.push((SWAP_BUFFERS, 0));
        self.0.push((0, 0));
        let words = |words: &mut dyn Iterator<Item = u32>| {
            words.flat_map(u32::to_le_bytes).collect::<Vec<_>>()
        };
        session
            .write(Cpu::Arm9, CODE_ADDR, &words(&mut code.into_iter()))
            .unwrap();
        let table = words(&mut self.0.iter().flat_map(|&(port, value)| [port, value]));
        session.write(Cpu::Arm9, TABLE_ADDR, &table).unwrap();
        // System mode, ARM state, IRQs and FIQs disabled.
        session.set_reg(Cpu::Arm9, memory::REG_CPSR, 0xDF).unwrap();
        session.set_reg(Cpu::Arm9, 2, TABLE_ADDR).unwrap();
        session
            .set_reg(Cpu::Arm9, memory::REG_PC, CODE_ADDR)
            .unwrap();
    }
}

fn session_with_geometry(build: impl FnOnce(&mut Geometry)) -> Session {
    let mut session = session();
    session.step(2).unwrap();
    let mut geometry = Geometry::new();
    build(&mut geometry);
    geometry.submit(&mut session);
    // Enough for the largest command list to drain and the swap to happen at VBlank.
    session.step(4).unwrap();
    session
}

#[test]
fn stats_count_3d_geometry() {
    let mut session = session_with_geometry(|geometry| {
        geometry.triangles(2);
        geometry.quads(3);
    });
    let stats = session.stats(0);
    assert_eq!(
        (stats.polygons, stats.vertices),
        (5, 2 * 3 + 3 * 4),
        "{stats:?}"
    );
    assert!(!stats.polygon_ram_overflow && !stats.vertex_ram_overflow);
    assert_eq!(stats.geometry_fifo_level, 0);

    // The game stops swapping: every later frame repeats the last 3D frame.
    let dropped = stats.dropped_frames;
    session.step(10).unwrap();
    let stats = session.stats(0);
    assert_eq!(stats.dropped_frames, dropped + 10, "{stats:?}");
    // The counts stay those of the last swapped frame.
    assert_eq!((stats.polygons, stats.vertices), (5, 18));
}

#[test]
fn stats_report_polygon_ram_overflow() {
    // 2048 triangles fill polygon RAM (and exactly fill vertex RAM); the next one is dropped
    // because polygon RAM is full.
    let session = session_with_geometry(|geometry| geometry.triangles(2049));
    let stats = session.stats(0);
    assert_eq!((stats.polygons, stats.vertices), (2048, 6144), "{stats:?}");
    assert!(
        stats.polygon_ram_overflow && !stats.vertex_ram_overflow,
        "{stats:?}"
    );
}

#[test]
fn stats_report_vertex_ram_overflow() {
    // 1536 quads fill vertex RAM long before polygon RAM.
    let mut session = session_with_geometry(|geometry| geometry.quads(1537));
    let stats = session.stats(0);
    assert_eq!((stats.polygons, stats.vertices), (1536, 6144), "{stats:?}");
    assert!(
        !stats.polygon_ram_overflow && stats.vertex_ram_overflow,
        "{stats:?}"
    );

    // Per frame, unlike the hardware's flag (still set: the game didn't acknowledge it).
    let mut geometry = Geometry::new();
    geometry.triangles(1);
    geometry.submit(&mut session);
    session.step(2).unwrap();
    assert!(session
        .emu()
        .gpu
        .engine_3d
        .rendering_state()
        .control
        .poly_vert_ram_overflow());
    let stats = session.stats(0);
    assert_eq!((stats.polygons, stats.vertices), (1, 3), "{stats:?}");
    assert!(
        !stats.polygon_ram_overflow && !stats.vertex_ram_overflow,
        "{stats:?}"
    );
}

#[test]
fn arm9_dtcm_reads_and_writes_bypass_main_ram_mirror() {
    let mut session = session();
    // Put a distinct sentinel in main RAM at the 0x027E_0000 mirror (0x023E_0000).
    let main_sentinel = 0xDEAD_BEEFu32.to_le_bytes();
    session.write(Cpu::Arm9, 0x023E_0000, &main_sentinel).unwrap();
    session.write(Cpu::Arm9, 0x023E_0004, &main_sentinel).unwrap();

    // Configure ARM9 DTCM at 0x027E_0000 (16 KiB, size_shift=5 -> 0x027E_000A), enable DTCM
    // (cp15 c1 bit 16), store r1 to [0x027E_0000], then loop loading [0x027E_0004] into r2.
    const CODE_ADDR: u32 = 0x0230_0000;
    let code: [u32; 9] = [
        0xE59F_001C, // ldr r0, [pc, #28]  -> 0x027E_000A
        0xEE09_0F11, // mcr p15, 0, r0, c9, c1, 0 (DTCM region)
        0xEE11_0F10, // mrc p15, 0, r0, c1, c0, 0 (control)
        0xE380_0801, // orr r0, r0, #0x10000 (DTCM enable)
        0xE3C0_0802, // bic r0, r0, #0x20000 (clear DTCM load mode)
        0xEE01_0F10, // mcr p15, 0, r0, c1, c0, 0
        0xE583_1000, // str r1, [r3]       -> [0x027E_0000] = r1
        0xE593_2004, // ldr r2, [r3, #4]   -> r2 = [0x027E_0004]
        0xEAFF_FFFD, // b -1 (loop on ldr r2)
    ];
    let mut bytes = code
        .iter()
        .flat_map(|w| w.to_le_bytes())
        .collect::<Vec<_>>();
    bytes.extend_from_slice(&0x027E_000Au32.to_le_bytes());
    session.write(Cpu::Arm9, CODE_ADDR, &bytes).unwrap();
    session.set_reg(Cpu::Arm9, memory::REG_CPSR, 0xDF).unwrap();
    session.set_reg(Cpu::Arm9, 1, 0x1357_9BDF).unwrap();
    session.set_reg(Cpu::Arm9, 3, 0x027E_0000).unwrap();
    session
        .set_reg(Cpu::Arm9, memory::REG_PC, CODE_ADDR)
        .unwrap();
    session.step(1).unwrap();

    // ARM9 debug read at 0x027E_0000 must see DTCM, not the main-RAM mirror.
    assert_eq!(
        session.read(Cpu::Arm9, 0x027E_0000, 4).unwrap(),
        0x1357_9BDFu32.to_le_bytes()
    );
    // Main RAM mirror at 0x023E_0000 is untouched, and ARM7 still sees main RAM at 0x027E_0000.
    assert_eq!(
        session.read(Cpu::Arm9, 0x023E_0000, 4).unwrap(),
        main_sentinel
    );
    assert_eq!(
        session.read(Cpu::Arm7, 0x027E_0000, 4).unwrap(),
        main_sentinel
    );

    // ARM9 debug write at 0x027E_0004 must land in DTCM so ARM9 reads it into r2, without
    // modifying the main-RAM mirror.
    session
        .write(Cpu::Arm9, 0x027E_0004, &0xCAFE_BABEu32.to_le_bytes())
        .unwrap();
    session.step(1).unwrap();
    assert_eq!(session.regs(Cpu::Arm9).gprs[2], 0xCAFE_BABE);
    assert_eq!(
        session.read(Cpu::Arm9, 0x023E_0004, 4).unwrap(),
        main_sentinel
    );
}
