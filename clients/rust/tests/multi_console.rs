mod common;

use dust_client::{Button, ConsoleKind, ImageFormat, LaunchOptions, SessionOptions};
use std::{fs, path::PathBuf};

fn temp_rom(name: &str, bytes: &[u8]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("dust_client_multi_{}", std::process::id()));
    let _ = fs::create_dir_all(&dir);
    let path = dir.join(name);
    fs::write(&path, bytes).expect("write temp rom");
    path
}

fn make_test_3dsx() -> Vec<u8> {
    let code_words = [0xEAFF_FFFEu32];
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
    out
}

fn make_test_nro() -> Vec<u8> {
    let code_words = [0x1400_0000u32];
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

#[tokio::test]
async fn grpc_3ds_and_switch_sessions() {
    let rom_3ds = temp_rom("grpc_test.3dsx", &make_test_3dsx());
    let session = dust_client::launch(
        &rom_3ds,
        &LaunchOptions {
            headless_bin: Some(common::headless_bin()),
            session: SessionOptions::default(),
        },
    )
    .await
    .expect("launch 3DS session");

    let status = session.status().await.expect("status 3ds");
    assert_eq!(status.console, ConsoleKind::Console3ds);
    assert_eq!(status.screen_width, 400);
    assert_eq!(status.screen_height, 480);

    let status = session.cycle(2).await.expect("cycle 3ds");
    assert_eq!(status.frame, 2);
    let status = session
        .press(&[Button::A, Button::Zl], 2)
        .await
        .expect("press 3ds");
    assert_eq!(status.frame, 4);
    session
        .set_sticks(Some((0.5, -0.5)), Some((-0.25, 0.25)))
        .await
        .expect("set_sticks 3ds");

    let png = session
        .screenshot(ImageFormat::Png)
        .await
        .expect("screenshot 3ds");
    assert_eq!(png.width, 400);
    assert_eq!(png.height, 480);
    assert_eq!(&png.data[..8], b"\x89PNG\r\n\x1a\n");
    drop(session);

    let rom_nx = temp_rom("grpc_test.nro", &make_test_nro());
    let session = dust_client::launch(
        &rom_nx,
        &LaunchOptions {
            headless_bin: Some(common::headless_bin()),
            session: SessionOptions::default(),
        },
    )
    .await
    .expect("launch Switch session");

    let status = session.status().await.expect("status switch");
    assert_eq!(status.console, ConsoleKind::ConsoleSwitch);
    assert_eq!(status.screen_width, 1280);
    assert_eq!(status.screen_height, 720);

    let status = session.cycle(2).await.expect("cycle switch");
    assert_eq!(status.frame, 2);
    let status = session
        .press(&[Button::A, Button::Zr], 2)
        .await
        .expect("press switch");
    assert_eq!(status.frame, 4);
    session
        .set_sticks(Some((0.75, 0.25)), Some((-0.5, 0.5)))
        .await
        .expect("set_sticks switch");

    let png = session
        .screenshot(ImageFormat::Png)
        .await
        .expect("screenshot switch");
    assert_eq!(png.width, 1280);
    assert_eq!(png.height, 720);
    assert_eq!(&png.data[..8], b"\x89PNG\r\n\x1a\n");

    let _ = fs::remove_file(rom_3ds);
    let _ = fs::remove_file(rom_nx);
}
