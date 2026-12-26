#[cfg(feature = "blood-core")]
pub mod blood;
pub mod console;
#[cfg(feature = "ds")]
pub mod ds;
pub mod framebuffer;
pub mod input;
pub mod metadata;
pub mod traits;

#[cfg(feature = "blood-core")]
pub use blood::{BloodConsoleCore, BloodLib};
pub use console::ConsoleKind;
#[cfg(feature = "ds")]
pub use ds::DsCoreAdapter;
pub use framebuffer::{FrameBuffer, ScreenDimensions, ScreenLayout};
pub use input::{Buttons, InputState, Stick, TouchPoint};
pub use metadata::{
    parse_3dsx_metadata, parse_nro_metadata, parse_rom_metadata, parse_smdh, IconRgba, RomMetadata,
};
pub use traits::{AudioSink, ConsoleCore, CoreError, CoreResult, FrameOutcome, NullAudioSink};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn console_detection_from_extension_and_header() {
        assert_eq!(ConsoleKind::from_extension("nds"), Some(ConsoleKind::Ds));
        assert_eq!(ConsoleKind::from_extension(".3DSX"), Some(ConsoleKind::Ctr));
        assert_eq!(ConsoleKind::from_extension("nro"), Some(ConsoleKind::Nx));
        assert_eq!(ConsoleKind::from_extension("txt"), None);

        let mut nds_hdr = vec![0u8; 0x200];
        nds_hdr[0x15C] = 0x56;
        nds_hdr[0x15D] = 0xCF;
        assert_eq!(ConsoleKind::detect_from_header(&nds_hdr), Some(ConsoleKind::Ds));

        assert_eq!(
            ConsoleKind::detect_from_header(b"3DSX\x2c\x00\x00\x00"),
            Some(ConsoleKind::Ctr)
        );

        let mut ncsd = vec![0u8; 0x110];
        ncsd[0x100..0x104].copy_from_slice(b"NCSD");
        assert_eq!(ConsoleKind::detect_from_header(&ncsd), Some(ConsoleKind::Ctr));

        let mut nro = vec![0u8; 0x20];
        nro[0x10..0x14].copy_from_slice(b"NRO0");
        assert_eq!(ConsoleKind::detect_from_header(&nro), Some(ConsoleKind::Nx));

        assert_eq!(
            ConsoleKind::detect_from_header(b"PFS0\x00\x00\x00\x00"),
            Some(ConsoleKind::Nx)
        );
    }

    #[test]
    fn framebuffer_layouts_and_rgba_canvas() {
        let mut ds_fb = FrameBuffer::for_console(ConsoleKind::Ds);
        assert_eq!(ds_fb.layout.canvas_size(), (256, 384));
        assert_eq!(ds_fb.pixels.len(), 256 * 192 * 2);
        ds_fb.screen_pixels_mut(0).unwrap()[0] = 0xFF11_2233;
        let mut rgba = Vec::new();
        let (w, h) = ds_fb.write_to_rgba_canvas(&mut rgba);
        assert_eq!((w, h), (256, 384));
        assert_eq!(&rgba[0..4], &0xFF11_2233u32.to_le_bytes());

        // 3DS asymmetric screens: 400x240 top + 320x240 bottom
        let mut ctr_fb = FrameBuffer::for_console(ConsoleKind::Ctr);
        assert_eq!(ctr_fb.layout.canvas_size(), (400, 480));
        ctr_fb.screen_pixels_mut(1).unwrap()[0] = 0xFF44_5566;
        let (cw, ch) = ctr_fb.write_to_rgba_canvas(&mut rgba);
        assert_eq!((cw, ch), (400, 480));
        // Bottom screen starts at row 240, horizontally centered at x = (400 - 320) / 2 = 40
        let border_idx = (240 * 400) * 4;
        assert_eq!(&rgba[border_idx..border_idx + 4], &[0, 0, 0, 0xFF]);
        let bottom_first_px = (240 * 400 + 40) * 4;
        assert_eq!(
            &rgba[bottom_first_px..bottom_first_px + 4],
            &0xFF44_5566u32.to_le_bytes()
        );

        #[cfg(target_endian = "little")]
        {
            let ds_bytes = ds_fb.as_rgba_bytes().expect("DS shares screen width");
            assert_eq!(ds_bytes.len(), 256 * 192 * 2 * 4);
            assert_eq!(&ds_bytes[0..4], &0xFF11_2233u32.to_le_bytes());
            assert!(ctr_fb.as_rgba_bytes().is_none());
            let nx_fb = FrameBuffer::for_console(ConsoleKind::Nx);
            assert_eq!(
                nx_fb.as_rgba_bytes().expect("single screen").len(),
                1280 * 720 * 4
            );
        }
        #[cfg(not(target_endian = "little"))]
        {
            assert!(ds_fb.as_rgba_bytes().is_none());
            assert!(ctr_fb.as_rgba_bytes().is_none());
        }
    }

    #[test]
    fn parse_3dsx_smdh_title_and_icon() {
        let smdh_offset = 0x40usize;
        let smdh_size = 0x36C0usize;
        let mut rom = vec![0u8; smdh_offset + smdh_size];
        rom[0..4].copy_from_slice(b"3DSX");
        rom[4..6].copy_from_slice(&0x2Cu16.to_le_bytes());
        rom[0x20..0x24].copy_from_slice(&(smdh_offset as u32).to_le_bytes());
        rom[0x24..0x28].copy_from_slice(&(smdh_size as u32).to_le_bytes());

        let smdh = &mut rom[smdh_offset..];
        smdh[0..4].copy_from_slice(b"SMDH");
        let en_base = 0x08 + 0x200;
        for (i, unit) in "3DS Homebrew".encode_utf16().enumerate() {
            smdh[en_base + i * 2..en_base + i * 2 + 2].copy_from_slice(&unit.to_le_bytes());
        }
        for (i, unit) in "DevTeam".encode_utf16().enumerate() {
            let off = en_base + 0x180 + i * 2;
            smdh[off..off + 2].copy_from_slice(&unit.to_le_bytes());
        }
        // First pixel (0, 0) in Morton order is index 0 -> pure red RGB565 (0xF800)
        smdh[0x24C0..0x24C2].copy_from_slice(&0xF800u16.to_le_bytes());

        let meta = parse_3dsx_metadata(&rom).expect("valid 3dsx metadata");
        assert_eq!(meta.console, ConsoleKind::Ctr);
        assert_eq!(meta.title, "3DS Homebrew");
        assert_eq!(meta.publisher.as_deref(), Some("DevTeam"));
        let icon = meta.icon.expect("48x48 icon");
        assert_eq!((icon.width, icon.height), (48, 48));
        assert_eq!(&icon.pixels[0..4], &[255, 0, 0, 255]);
    }

    #[test]
    fn parse_nro_aset_nacp_metadata() {
        let nro_size = 0x100usize;
        let nacp_offset = 0x38usize;
        let nacp_size = 0x300usize;
        let mut rom = vec![0u8; nro_size + nacp_offset + nacp_size];
        rom[0x10..0x14].copy_from_slice(b"NRO0");
        rom[0x18..0x1C].copy_from_slice(&(nro_size as u32).to_le_bytes());

        let aset = &mut rom[nro_size..];
        aset[0..4].copy_from_slice(b"ASET");
        aset[0x18..0x20].copy_from_slice(&(nacp_offset as u64).to_le_bytes());
        aset[0x20..0x28].copy_from_slice(&(nacp_size as u64).to_le_bytes());

        let nacp = &mut aset[nacp_offset..];
        nacp[0..15].copy_from_slice(b"Switch Homebrew");
        nacp[0x200..0x209].copy_from_slice(b"NX Author");

        let meta = parse_nro_metadata(&rom).expect("valid nro metadata");
        assert_eq!(meta.console, ConsoleKind::Nx);
        assert_eq!(meta.title, "Switch Homebrew");
        assert_eq!(meta.publisher.as_deref(), Some("NX Author"));
    }
}
