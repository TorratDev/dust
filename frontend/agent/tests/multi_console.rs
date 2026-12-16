use dust_agent::{ConsoleButtons, ConsoleKind, Cpu, ImageFormat, Keys, Session, SessionOptions};
use std::{fs, path::PathBuf};

fn temp_rom(name: &str, bytes: &[u8]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("dust_agent_multi_{}", std::process::id()));
    let _ = fs::create_dir_all(&dir);
    let path = dir.join(name);
    fs::write(&path, bytes).expect("write temp rom");
    path
}

fn make_test_3dsx() -> Vec<u8> {
    let code_words = [0xEAFF_FFFEu32]; // ARM11: B .
    let header_size = 0x2Cu16;
    let reloc_hdr_size = 0x08u16;
    let code_bytes: Vec<u8> = code_words.iter().flat_map(|w| w.to_le_bytes()).collect();
    let smdh_offset = header_size as usize + 3 * reloc_hdr_size as usize + code_bytes.len();
    let smdh_size = 0x300usize;
    let mut out = vec![0u8; smdh_offset + smdh_size];
    out[0..4].copy_from_slice(b"3DSX");
    out[4..6].copy_from_slice(&header_size.to_le_bytes());
    out[6..8].copy_from_slice(&reloc_hdr_size.to_le_bytes());
    out[0x10..0x14].copy_from_slice(&(code_bytes.len() as u32).to_le_bytes());
    out[0x20..0x24].copy_from_slice(&(smdh_offset as u32).to_le_bytes());
    out[0x24..0x28].copy_from_slice(&(smdh_size as u32).to_le_bytes());

    let seg_start = header_size as usize + 3 * reloc_hdr_size as usize;
    out[seg_start..seg_start + code_bytes.len()].copy_from_slice(&code_bytes);

    let smdh = &mut out[smdh_offset..];
    smdh[0..4].copy_from_slice(b"SMDH");
    for (i, u) in "Homebrew3DS".encode_utf16().enumerate() {
        smdh[0x208 + i * 2..0x208 + i * 2 + 2].copy_from_slice(&u.to_le_bytes());
    }
    out
}

fn make_test_nro() -> Vec<u8> {
    let code_words = [0x1400_0000u32]; // AArch64: B .
    let header_size = 0x80usize;
    let text_size = 0x1000usize;
    let nro_size = header_size + text_size;
    let mut rom = vec![0u8; nro_size];
    rom[0x10..0x14].copy_from_slice(b"NRO0");
    rom[0x18..0x1C].copy_from_slice(&(nro_size as u32).to_le_bytes());
    rom[0x20..0x24].copy_from_slice(&(header_size as u32).to_le_bytes());
    rom[0x24..0x28].copy_from_slice(&(text_size as u32).to_le_bytes());
    for (i, &w) in code_words.iter().enumerate() {
        let off = header_size + i * 4;
        rom[off..off + 4].copy_from_slice(&w.to_le_bytes());
    }
    rom
}

#[test]
fn session_3ds_lifecycle_and_observation() {
    let rom = temp_rom("test_homebrew.3dsx", &make_test_3dsx());
    let mut session = Session::new(&rom, &SessionOptions::default()).expect("boot 3DSX");

    let status = session.status();
    assert_eq!(status.console, ConsoleKind::Ctr);
    assert_eq!(status.screen_width, 400);
    assert_eq!(status.screen_height, 480);
    assert_eq!(status.frame, 0);

    let res = session.step(3).expect("step 3ds");
    assert_eq!(res.status.frame, 3);

    session.set_sticks(Some([0.5, -0.5]), Some([-0.25, 0.25]));
    let res = session
        .press_all(Keys::A, ConsoleButtons::ZL | ConsoleButtons::HOME, 2)
        .expect("press_all 3ds");
    assert_eq!(res.status.frame, 5);

    let res = session.touch(300, 200, 1).expect("touch 3ds");
    assert_eq!(res.status.frame, 6);

    let png = session
        .screenshot(ImageFormat::Png)
        .expect("screenshot 3ds");
    assert_eq!(png.width, 400);
    assert_eq!(png.height, 480);
    assert_eq!(&png.data[..8], b"\x89PNG\r\n\x1a\n");

    let obs = session.observe_screen(true, 4).expect("observe 3ds");
    assert_eq!(obs.width, 100);
    assert_eq!(obs.height, 120);
    assert_eq!(obs.data.len(), 100 * 120);

    let state = session.save_state_bytes(false).expect("save_state_bytes 3ds");
    session.step(2).expect("step after save");
    assert_eq!(session.status().frame, 8);
    session
        .load_state_bytes(&state.state, None)
        .expect("load_state_bytes 3ds");
    assert_eq!(session.status().frame, 6);

    let _mem = session.read(Cpu::Arm9, 0x0010_0000, 16).expect("read 3ds");
    session.reset().expect("reset 3ds");
    assert_eq!(session.status().frame, 0);

    let _ = fs::remove_file(rom);
}

#[test]
fn session_switch_lifecycle_and_observation() {
    let rom = temp_rom("test_homebrew.nro", &make_test_nro());
    let mut session = Session::new(&rom, &SessionOptions::default()).expect("boot NRO");

    let status = session.status();
    assert_eq!(status.console, ConsoleKind::Nx);
    assert_eq!(status.screen_width, 1280);
    assert_eq!(status.screen_height, 720);
    assert_eq!(status.frame, 0);

    let res = session.step(3).expect("step switch");
    assert_eq!(res.status.frame, 3);

    session.set_sticks(Some([1.0, -1.0]), Some([0.25, 0.75]));
    let res = session
        .press_all(Keys::A, ConsoleButtons::ZL | ConsoleButtons::ZR, 2)
        .expect("press_all switch");
    assert_eq!(res.status.frame, 5);

    let res = session.touch(1000, 600, 1).expect("touch switch");
    assert_eq!(res.status.frame, 6);

    let png = session
        .screenshot(ImageFormat::Png)
        .expect("screenshot switch");
    assert_eq!(png.width, 1280);
    assert_eq!(png.height, 720);
    assert_eq!(&png.data[..8], b"\x89PNG\r\n\x1a\n");

    let obs = session.observe_screen(true, 4).expect("observe switch");
    assert_eq!(obs.width, 320);
    assert_eq!(obs.height, 180);
    assert_eq!(obs.data.len(), 320 * 180);

    let state = session
        .save_state_bytes(false)
        .expect("save_state_bytes switch");
    session.step(2).expect("step after save");
    assert_eq!(session.status().frame, 8);
    session
        .load_state_bytes(&state.state, None)
        .expect("load_state_bytes switch");
    assert_eq!(session.status().frame, 6);

    session
        .write(Cpu::Arm9, 0x0EFF_F000, &[0x12, 0x34, 0x56, 0x78])
        .expect("write switch");
    let mem = session.read(Cpu::Arm9, 0x0EFF_F000, 4).expect("read switch");
    assert_eq!(mem, vec![0x12, 0x34, 0x56, 0x78]);

    session.reset().expect("reset switch");
    assert_eq!(session.status().frame, 0);

    let _ = fs::remove_file(rom);
}
