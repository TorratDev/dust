use dust_agent::{Session, SessionOptions};
use std::path::PathBuf;
use std::thread;
use std::time::Instant;

fn make_nds_rom() -> Vec<u8> {
    let mut rom = vec![0u8; 0x20000];
    rom[0..8].copy_from_slice(b"DUSTTEST");
    rom[0x20..0x24].copy_from_slice(&0x200u32.to_le_bytes());
    rom[0x24..0x28].copy_from_slice(&0x0200_0000u32.to_le_bytes());
    rom[0x28..0x2C].copy_from_slice(&0x0200_0000u32.to_le_bytes());
    rom[0x2C..0x30].copy_from_slice(&4u32.to_le_bytes());
    rom[0x30..0x34].copy_from_slice(&0x280u32.to_le_bytes());
    rom[0x34..0x38].copy_from_slice(&0x0238_0000u32.to_le_bytes());
    rom[0x38..0x3C].copy_from_slice(&0x0238_0000u32.to_le_bytes());
    rom[0x3C..0x40].copy_from_slice(&4u32.to_le_bytes());
    rom[0x200..0x204].copy_from_slice(&0xEAFF_FFFEu32.to_le_bytes());
    rom[0x280..0x284].copy_from_slice(&0xEAFF_FFFEu32.to_le_bytes());
    let mut crc = 0xFFFFu16;
    for &b in &rom[..0x15E] {
        crc ^= b as u16;
        for _ in 0..8 {
            crc = if (crc & 1) != 0 { (crc >> 1) ^ 0xA001 } else { crc >> 1 };
        }
    }
    rom[0x15E..0x160].copy_from_slice(&crc.to_le_bytes());
    rom
}

fn make_3dsx_rom() -> Vec<u8> {
    let mut rom = vec![0u8; 0x1044];
    rom[0..4].copy_from_slice(b"3DSX");
    rom[4..6].copy_from_slice(&0x20u16.to_le_bytes());
    rom[6..8].copy_from_slice(&0x0Cu16.to_le_bytes());
    rom[0x10..0x14].copy_from_slice(&0x1000u32.to_le_bytes());
    rom[0x44..0x48].copy_from_slice(&0xE280_0001u32.to_le_bytes()); // ADD r0, r0, #1
    rom[0x48..0x4C].copy_from_slice(&0xEAFF_FFFDu32.to_le_bytes()); // B -4 (0x0010_0000)
    rom
}

fn make_nro_rom() -> Vec<u8> {
    let mut rom = vec![0u8; 0x1080];
    rom[0x10..0x14].copy_from_slice(b"NRO0");
    rom[0x18..0x1C].copy_from_slice(&0x1080u32.to_le_bytes());
    rom[0x20..0x24].copy_from_slice(&0x80u32.to_le_bytes());
    rom[0x24..0x28].copy_from_slice(&0x1000u32.to_le_bytes());
    // Loop over JIT-emittable AArch64 instructions (NOP; ADD X0, X0, #1; B -8) so the
    // Rust baseline measures steady-state RSS rather than the upstream empty-block
    // Cranelift compile leak triggered when looping directly on SVC 0x0A
    // (`cores/switch/src/cpu/jit/mod.rs:114-185`).
    rom[0x80..0x84].copy_from_slice(&0xD503_201Fu32.to_le_bytes());
    rom[0x84..0x88].copy_from_slice(&0x9100_0400u32.to_le_bytes());
    rom[0x88..0x8C].copy_from_slice(&0x17FF_FFFEu32.to_le_bytes());
    rom
}

fn read_proc_status_kb(key: &str) -> u64 {
    let Ok(txt) = std::fs::read_to_string("/proc/self/status") else {
        return 0;
    };
    for line in txt.lines() {
        if let Some(rest) = line.strip_prefix(key) {
            if let Some(tok) = rest.split_whitespace().next() {
                return tok.parse::<u64>().unwrap_or(0);
            }
        }
    }
    0
}

fn main() {
    let backend = std::env::var("DUST_BACKEND").unwrap_or_else(|_| "rust".to_string());
    let dir = std::env::temp_dir().join(format!("dust_rss_cmp_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");

    let nds_path = dir.join("bench.nds");
    let ctr_path = dir.join("bench.3dsx");
    let nro_path = dir.join("bench.nro");
    std::fs::write(&nds_path, make_nds_rom()).expect("write nds");
    std::fs::write(&ctr_path, make_3dsx_rom()).expect("write 3dsx");
    std::fs::write(&nro_path, make_nro_rom()).expect("write nro");

    let jobs: Vec<PathBuf> = vec![
        nds_path.clone(),
        nds_path.clone(),
        ctr_path.clone(),
        ctr_path.clone(),
        ctr_path.clone(),
        nro_path.clone(),
        nro_path.clone(),
        nro_path.clone(),
    ];
    let frames_each = 30u32;
    let ready = std::sync::Arc::new(std::sync::Barrier::new(jobs.len() + 1));
    let release = std::sync::Arc::new(std::sync::Barrier::new(jobs.len() + 1));

    let t0 = Instant::now();
    let handles: Vec<_> = jobs
        .into_iter()
        .map(|rom_path| {
            let ready = std::sync::Arc::clone(&ready);
            let release = std::sync::Arc::clone(&release);
            thread::spawn(move || {
                let mut sess =
                    Session::new(rom_path, &SessionOptions::default()).expect("create session");
                let _ = sess.step(frames_each).expect("step frames");
                // Keep all 8 sessions alive simultaneously while main reads /proc/self/status.
                ready.wait();
                release.wait();
                std::hint::black_box(&sess);
            })
        })
        .collect();

    ready.wait();
    let wall_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let vm_rss_kb = read_proc_status_kb("VmRSS:");
    let vm_hwm_kb = read_proc_status_kb("VmHWM:");
    release.wait();

    for h in handles {
        h.join().expect("thread join");
    }
    let _ = std::fs::remove_dir_all(&dir);

    println!(
        "RSS_COMPARE backend={backend} sessions=8 mix=2ds+3ctr+3nx frames_each={frames_each} wall_ms={wall_ms:.2} vm_rss_kb={vm_rss_kb} vm_hwm_kb={vm_hwm_kb}"
    );
}
