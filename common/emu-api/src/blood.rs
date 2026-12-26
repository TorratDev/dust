//! Optional dynamic C11 ABI bridge to Blood's `libdust_blood_core.so`.
//!
//! Enabled solely via the non-default `blood-core` Cargo feature with zero
//! new external crate dependencies (POSIX `dlopen`/`dlsym`/`dlclose` on Unix).

use crate::{
    parse_3dsx_metadata, parse_nro_metadata, Buttons, ConsoleCore, ConsoleKind, CoreError,
    CoreResult, FrameBuffer, FrameOutcome, InputState, RomMetadata, ScreenLayout,
};
#[cfg(unix)]
use std::collections::HashMap;
#[cfg(unix)]
use std::ffi::{CStr, CString};
#[cfg(unix)]
use std::os::raw::{c_char, c_int, c_void};
use std::path::Path;
use std::sync::Arc;
#[cfg(unix)]
use std::sync::{Mutex, OnceLock};

pub const DUST_CORE_ABI_VERSION: u32 = 1;

#[cfg(unix)]
type AbiVersionFn = unsafe extern "C" fn() -> u32;
type CreateFn = unsafe extern "C" fn(u32, *const u8, usize) -> u64;
type DestroyFn = unsafe extern "C" fn(u64) -> i32;
type ScreenLayoutFn = unsafe extern "C" fn(u64, *mut u32, usize) -> i32;
type SetInputFn = unsafe extern "C" fn(u64, u32, i32, i32, i32, i32, u32, u32, u32) -> i32;
type RunFrameFn = unsafe extern "C" fn(u64, *mut u32, usize, *mut i16, usize) -> i32;
type GpuCmdCountFn = unsafe extern "C" fn(u64) -> u64;
type ReadGpuCmdsFn = unsafe extern "C" fn(u64, *mut u8, usize, *mut u64, usize) -> i32;
type ResetFn = unsafe extern "C" fn(u64) -> i32;
type SaveStateFn = unsafe extern "C" fn(u64, *mut u8, usize, *mut u64, usize) -> i32;
type LoadStateFn = unsafe extern "C" fn(u64, *const u8, usize) -> i32;
type ReadMemoryFn = unsafe extern "C" fn(u64, u64, *mut u8, usize) -> i32;
type WriteMemoryFn = unsafe extern "C" fn(u64, u64, *const u8, usize) -> i32;

#[cfg(unix)]
extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
    fn dlerror() -> *const c_char;
}

#[cfg(unix)]
const RTLD_NOW: c_int = 2;

struct BloodSymbols {
    #[cfg(unix)]
    _dl_handle: *mut c_void,
    create: CreateFn,
    destroy: DestroyFn,
    screen_layout: ScreenLayoutFn,
    set_input: SetInputFn,
    run_frame: RunFrameFn,
    gpu_cmd_count: GpuCmdCountFn,
    read_gpu_cmds: ReadGpuCmdsFn,
    reset: ResetFn,
    save_state: SaveStateFn,
    load_state: LoadStateFn,
    read_memory: ReadMemoryFn,
    write_memory: WriteMemoryFn,
}

// Blood's cdylib uses thread-safe `std.hot` generational handle tables.
unsafe impl Send for BloodSymbols {}
unsafe impl Sync for BloodSymbols {}

// NOTE: Intentionally do NOT call `dlclose` on `BloodSymbols`.
// Blood's runtime registers pthread TLS destructors (`__nptl_deallocate_tsd`)
// inside the loaded cdylib; unmapping the library before worker threads exit
// causes SIGSEGV during thread teardown. Loaded libraries are deduplicated by
// path in a process-lifetime cache inside `BloodLib::load`.

/// Dynamically loaded handle to `libdust_blood_core.so`.
#[derive(Clone)]
pub struct BloodLib {
    syms: Arc<BloodSymbols>,
}

impl BloodLib {
    /// Load `libdust_blood_core.so` from the path specified by `DUST_BLOOD_CORE_LIB`.
    pub fn from_env() -> CoreResult<Self> {
        let path = std::env::var("DUST_BLOOD_CORE_LIB").map_err(|_| {
            CoreError::Unsupported(
                "DUST_BLOOD_CORE_LIB is not set; build experiments/blood-dust/packages/cabi first"
                    .to_string(),
            )
        })?;
        Self::load(Path::new(&path))
    }

    /// Load `libdust_blood_core.so` from an explicit filesystem path.
    ///
    /// Libraries are cached for the lifetime of the process so Blood's pthread
    /// TLS destructors always remain mapped when worker threads exit.
    #[cfg(unix)]
    pub fn load(path: &Path) -> CoreResult<Self> {
        static CACHE: OnceLock<Mutex<HashMap<String, Arc<BloodSymbols>>>> = OnceLock::new();
        let key = std::fs::canonicalize(path)
            .unwrap_or_else(|_| path.to_path_buf())
            .to_string_lossy()
            .into_owned();
        let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        if let Ok(guard) = cache.lock() {
            if let Some(syms) = guard.get(&key) {
                return Ok(Self {
                    syms: Arc::clone(syms),
                });
            }
        }

        let c_path = CString::new(path.to_string_lossy().as_bytes())
            .map_err(|_| CoreError::InvalidState("library path contains NUL byte".into()))?;
        let handle = unsafe { dlopen(c_path.as_ptr(), RTLD_NOW) };
        if handle.is_null() {
            let err = unsafe {
                let p = dlerror();
                if p.is_null() {
                    "dlopen failed".to_string()
                } else {
                    CStr::from_ptr(p).to_string_lossy().into_owned()
                }
            };
            return Err(CoreError::Unsupported(format!(
                "failed to load Blood core library '{}': {err}",
                path.display()
            )));
        }

        unsafe fn load_sym<T: Copy>(handle: *mut c_void, name: &str) -> CoreResult<T> {
            let c_name = CString::new(name)
                .map_err(|_| CoreError::InvalidState("symbol contains NUL".into()))?;
            let ptr = dlsym(handle, c_name.as_ptr());
            if ptr.is_null() {
                return Err(CoreError::Unsupported(format!(
                    "missing symbol '{name}' in Blood core library"
                )));
            }
            Ok(std::mem::transmute_copy::<*mut c_void, T>(&ptr))
        }

        let syms = unsafe {
            let abi_version: AbiVersionFn = match load_sym(handle, "dust_core_abi_version") {
                Ok(f) => f,
                Err(e) => {
                    dlclose(handle);
                    return Err(e);
                }
            };
            let ver = abi_version();
            if ver != DUST_CORE_ABI_VERSION {
                dlclose(handle);
                return Err(CoreError::InvalidState(format!(
                    "Blood core ABI mismatch: expected {DUST_CORE_ABI_VERSION}, got {ver}"
                )));
            }

            let res: CoreResult<BloodSymbols> = (|| {
                Ok(BloodSymbols {
                    _dl_handle: handle,
                    create: load_sym(handle, "dust_core_create")?,
                    destroy: load_sym(handle, "dust_core_destroy")?,
                    screen_layout: load_sym(handle, "dust_core_screen_layout")?,
                    set_input: load_sym(handle, "dust_core_set_input")?,
                    run_frame: load_sym(handle, "dust_core_run_frame")?,
                    gpu_cmd_count: load_sym(handle, "dust_core_gpu_cmd_count")?,
                    read_gpu_cmds: load_sym(handle, "dust_core_read_gpu_cmds")?,
                    reset: load_sym(handle, "dust_core_reset")?,
                    save_state: load_sym(handle, "dust_core_save_state")?,
                    load_state: load_sym(handle, "dust_core_load_state")?,
                    read_memory: load_sym(handle, "dust_core_read_memory")?,
                    write_memory: load_sym(handle, "dust_core_write_memory")?,
                })
            })();
            match res {
                Ok(syms) => Arc::new(syms),
                Err(e) => {
                    dlclose(handle);
                    return Err(e);
                }
            }
        };

        if let Ok(mut guard) = cache.lock() {
            let entry = guard.entry(key).or_insert_with(|| Arc::clone(&syms));
            return Ok(Self {
                syms: Arc::clone(entry),
            });
        }
        Ok(Self { syms })
    }

    #[cfg(not(unix))]
    pub fn load(_path: &Path) -> CoreResult<Self> {
        Err(CoreError::Unsupported(
            "Blood dynamic cdylib loading is only implemented on Unix hosts".into(),
        ))
    }
}

fn console_to_u32(kind: ConsoleKind) -> u32 {
    match kind {
        ConsoleKind::Ds => 0,
        ConsoleKind::Ctr => 1,
        ConsoleKind::Nx => 2,
    }
}

fn buttons_to_blood_mask(b: Buttons) -> u32 {
    let mut m = 0u32;
    if b.contains(Buttons::A) { m |= 1 << 0; }
    if b.contains(Buttons::B) { m |= 1 << 1; }
    if b.contains(Buttons::X) { m |= 1 << 2; }
    if b.contains(Buttons::Y) { m |= 1 << 3; }
    if b.contains(Buttons::L) { m |= 1 << 4; }
    if b.contains(Buttons::R) { m |= 1 << 5; }
    if b.contains(Buttons::ZL) { m |= 1 << 6; }
    if b.contains(Buttons::ZR) { m |= 1 << 7; }
    if b.contains(Buttons::UP) { m |= 1 << 8; }
    if b.contains(Buttons::DOWN) { m |= 1 << 9; }
    if b.contains(Buttons::LEFT) { m |= 1 << 10; }
    if b.contains(Buttons::RIGHT) { m |= 1 << 11; }
    if b.contains(Buttons::START) { m |= 1 << 12; }
    if b.contains(Buttons::SELECT) { m |= 1 << 13; }
    if b.contains(Buttons::L3) { m |= 1 << 14; }
    if b.contains(Buttons::R3) { m |= 1 << 15; }
    if b.contains(Buttons::HOME) { m |= 1 << 16; }
    if b.contains(Buttons::CAPTURE) { m |= 1 << 17; }
    if b.contains(Buttons::DEBUG) { m |= 1 << 18; }
    m
}

/// [`ConsoleCore`] implementation backed by Blood's `libdust_blood_core.so`.
pub struct BloodConsoleCore {
    lib: BloodLib,
    handle: u64,
    kind: ConsoleKind,
    layout: ScreenLayout,
    metadata: Option<RomMetadata>,
    audio_scratch: Vec<i16>,
}

unsafe impl Send for BloodConsoleCore {}

impl Drop for BloodConsoleCore {
    fn drop(&mut self) {
        if self.handle != 0 {
            unsafe {
                (self.lib.syms.destroy)(self.handle);
            }
            self.handle = 0;
        }
    }
}

impl BloodConsoleCore {
    /// Instantiate a Blood-backed core from raw ROM bytes using `DUST_BLOOD_CORE_LIB`.
    pub fn from_env(kind: ConsoleKind, rom_bytes: &[u8]) -> CoreResult<Self> {
        let lib = BloodLib::from_env()?;
        Self::new(lib, kind, rom_bytes)
    }

    /// Instantiate a Blood-backed core using an already loaded [`BloodLib`].
    pub fn new(lib: BloodLib, kind: ConsoleKind, rom_bytes: &[u8]) -> CoreResult<Self> {
        let handle = unsafe {
            (lib.syms.create)(console_to_u32(kind), rom_bytes.as_ptr(), rom_bytes.len())
        };
        if handle == 0 {
            return Err(CoreError::InvalidState(format!(
                "Blood core rejected {kind:?} ROM ({} bytes)",
                rom_bytes.len()
            )));
        }
        let mut raw_layout = [0u32; 5];
        let rc = unsafe { (lib.syms.screen_layout)(handle, raw_layout.as_mut_ptr(), 5) };
        if rc != 0 {
            unsafe { (lib.syms.destroy)(handle) };
            return Err(CoreError::InvalidState(
                "failed to query screen layout from Blood core".into(),
            ));
        }
        let layout = ScreenLayout::for_console(kind);
        let metadata = match kind {
            ConsoleKind::Ctr => parse_3dsx_metadata(rom_bytes),
            ConsoleKind::Nx => parse_nro_metadata(rom_bytes),
            ConsoleKind::Ds => {
                if rom_bytes.len() >= 12 {
                    let end = rom_bytes[..12].iter().position(|&b| b == 0).unwrap_or(12);
                    let title = String::from_utf8_lossy(&rom_bytes[..end]).into_owned();
                    Some(RomMetadata {
                        console: ConsoleKind::Ds,
                        title,
                        subtitle: None,
                        publisher: None,
                        icon: None,
                    })
                } else {
                    None
                }
            }
        };
        Ok(Self {
            lib,
            handle,
            kind,
            layout,
            metadata,
            audio_scratch: vec![0i16; 2048],
        })
    }

    /// Number of recorded GPU commands in the last frame (3DS / Switch).
    pub fn gpu_cmd_count(&self) -> u64 {
        unsafe { (self.lib.syms.gpu_cmd_count)(self.handle) }
    }

    /// Read the serialized `"DGPU"` v1 command buffer from the last frame for zero-readback replay.
    pub fn read_gpu_cmd_frame(&mut self) -> Option<Vec<u8>> {
        let mut needed = 0u64;
        let _ = unsafe {
            (self.lib.syms.read_gpu_cmds)(self.handle, std::ptr::null_mut(), 0, &mut needed, 1)
        };
        if needed == 0 {
            return None;
        }
        let mut buf = vec![0u8; needed as usize];
        let rc = unsafe {
            (self.lib.syms.read_gpu_cmds)(
                self.handle,
                buf.as_mut_ptr(),
                buf.len(),
                &mut needed,
                1,
            )
        };
        if rc == 0 {
            Some(buf)
        } else {
            None
        }
    }
}

impl ConsoleCore for BloodConsoleCore {
    fn console_kind(&self) -> ConsoleKind {
        self.kind
    }

    fn screen_layout(&self) -> ScreenLayout {
        self.layout
    }

    fn set_input(&mut self, input: &InputState) {
        let mask = buttons_to_blood_mask(input.buttons);
        let (td, tx, ty) = match input.touch {
            Some(pt) => (1u32, pt.x as u32, pt.y as u32),
            None => (0u32, 0u32, 0u32),
        };
        unsafe {
            (self.lib.syms.set_input)(
                self.handle,
                mask,
                input.left_stick.x as i32,
                input.left_stick.y as i32,
                input.right_stick.x as i32,
                input.right_stick.y as i32,
                td,
                tx,
                ty,
            );
        }
    }

    fn run_frame(&mut self, fb: &mut FrameBuffer) -> CoreResult<FrameOutcome> {
        let rc = unsafe {
            (self.lib.syms.run_frame)(
                self.handle,
                fb.pixels.as_mut_ptr(),
                fb.pixels.len(),
                self.audio_scratch.as_mut_ptr(),
                self.audio_scratch.len(),
            )
        };
        match rc {
            0 => Ok(FrameOutcome::Finished),
            1 => Ok(FrameOutcome::Shutdown),
            _ => Err(CoreError::InvalidState(format!(
                "Blood core run_frame failed with code {rc}"
            ))),
        }
    }

    fn reset(&mut self) -> CoreResult<()> {
        let rc = unsafe { (self.lib.syms.reset)(self.handle) };
        if rc == 0 {
            Ok(())
        } else {
            Err(CoreError::InvalidState(format!(
                "Blood core reset failed with code {rc}"
            )))
        }
    }

    fn save_state(&mut self) -> CoreResult<Vec<u8>> {
        let mut needed = 0u64;
        let rc1 = unsafe {
            (self.lib.syms.save_state)(self.handle, std::ptr::null_mut(), 0, &mut needed, 1)
        };
        if rc1 != -2 || needed == 0 {
            return Err(CoreError::SavestateFailed(format!(
                "failed to query Blood savestate size (rc={rc1}, needed={needed})"
            )));
        }
        let mut buf = vec![0u8; needed as usize];
        let rc2 = unsafe {
            (self.lib.syms.save_state)(self.handle, buf.as_mut_ptr(), buf.len(), &mut needed, 1)
        };
        if rc2 == 0 {
            Ok(buf)
        } else {
            Err(CoreError::SavestateFailed(format!(
                "Blood save_state failed with code {rc2}"
            )))
        }
    }

    fn load_state(&mut self, data: &[u8]) -> CoreResult<()> {
        let rc = unsafe { (self.lib.syms.load_state)(self.handle, data.as_ptr(), data.len()) };
        if rc == 0 {
            Ok(())
        } else {
            Err(CoreError::SavestateFailed(format!(
                "Blood load_state failed with code {rc}"
            )))
        }
    }

    fn rom_metadata(&self) -> Option<&RomMetadata> {
        self.metadata.as_ref()
    }

    fn read_memory(&self, addr: u64, len: usize) -> CoreResult<Vec<u8>> {
        let mut buf = vec![0u8; len];
        let rc = unsafe { (self.lib.syms.read_memory)(self.handle, addr, buf.as_mut_ptr(), len) };
        if rc == 0 {
            Ok(buf)
        } else {
            Err(CoreError::InvalidState(format!(
                "Blood read_memory failed at {addr:#x} ({len}B)"
            )))
        }
    }

    fn write_memory(&mut self, addr: u64, data: &[u8]) -> CoreResult<()> {
        let rc =
            unsafe { (self.lib.syms.write_memory)(self.handle, addr, data.as_ptr(), data.len()) };
        if rc == 0 {
            Ok(())
        } else {
            Err(CoreError::InvalidState(format!(
                "Blood write_memory failed at {addr:#x} ({}B)",
                data.len()
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_missing_library_returns_clean_error() {
        let err = BloodLib::load(Path::new("/nonexistent/libdust_blood_core.so"));
        assert!(err.is_err());
    }

    #[test]
    fn roundtrip_all_consoles_when_lib_configured() {
        let Ok(path) = std::env::var("DUST_BLOOD_CORE_LIB") else {
            return;
        };
        let lib = BloodLib::load(Path::new(&path)).expect("load Blood cdylib");

        // 1. Minimal NDS
        let mut nds = vec![0u8; 0x20000];
        nds[0..8].copy_from_slice(b"DUSTTEST");
        nds[0x20..0x24].copy_from_slice(&0x200u32.to_le_bytes());
        nds[0x24..0x28].copy_from_slice(&0x0200_0000u32.to_le_bytes());
        nds[0x28..0x2C].copy_from_slice(&0x0200_0000u32.to_le_bytes());
        nds[0x2C..0x30].copy_from_slice(&4u32.to_le_bytes());
        nds[0x30..0x34].copy_from_slice(&0x280u32.to_le_bytes());
        nds[0x34..0x38].copy_from_slice(&0x0238_0000u32.to_le_bytes());
        nds[0x38..0x3C].copy_from_slice(&0x0238_0000u32.to_le_bytes());
        nds[0x3C..0x40].copy_from_slice(&4u32.to_le_bytes());
        nds[0x200..0x204].copy_from_slice(&0xEAFF_FFFEu32.to_le_bytes());
        nds[0x280..0x284].copy_from_slice(&0xEAFF_FFFEu32.to_le_bytes());

        // 2. Minimal 3DSX
        let mut ctr = vec![0u8; 0x1044];
        ctr[0..4].copy_from_slice(b"3DSX");
        ctr[4..6].copy_from_slice(&0x20u16.to_le_bytes());
        ctr[6..8].copy_from_slice(&0x0Cu16.to_le_bytes());
        ctr[0x10..0x14].copy_from_slice(&0x1000u32.to_le_bytes());
        ctr[0x44..0x48].copy_from_slice(&0xEF00_000Au32.to_le_bytes());
        ctr[0x48..0x4C].copy_from_slice(&0xEAFF_FFFDu32.to_le_bytes());

        // 3. Minimal NRO
        let mut nx = vec![0u8; 0x1080];
        nx[0x10..0x14].copy_from_slice(b"NRO0");
        nx[0x18..0x1C].copy_from_slice(&0x1080u32.to_le_bytes());
        nx[0x20..0x24].copy_from_slice(&0x80u32.to_le_bytes());
        nx[0x24..0x28].copy_from_slice(&0x1000u32.to_le_bytes());
        nx[0x80..0x84].copy_from_slice(&0xD503_201Fu32.to_le_bytes());
        nx[0x84..0x88].copy_from_slice(&0xD400_0141u32.to_le_bytes());
        nx[0x88..0x8C].copy_from_slice(&0x17FF_FFFFu32.to_le_bytes());

        for (kind, rom, addr) in [
            (ConsoleKind::Ds, nds, 0x0200_1000u64),
            (ConsoleKind::Ctr, ctr, 0x0FFF_8000u64),
            (ConsoleKind::Nx, nx, 0x0EFF_F000u64),
        ] {
            let mut core = BloodConsoleCore::new(lib.clone(), kind, &rom).expect("create");
            let mut fb = FrameBuffer::for_console(kind);
            core.set_input(&InputState {
                buttons: Buttons::A,
                ..Default::default()
            });
            assert_eq!(core.run_frame(&mut fb).unwrap(), FrameOutcome::Finished);
            core.write_memory(addr, &[1, 2, 3, 4]).unwrap();
            assert_eq!(core.read_memory(addr, 4).unwrap(), vec![1, 2, 3, 4]);
            let saved = core.save_state().unwrap();
            assert!(!saved.is_empty());
            core.load_state(&saved).unwrap();
            if kind != ConsoleKind::Ds {
                let cmds = core.read_gpu_cmd_frame();
                assert!(cmds.as_deref().is_some_and(|b| b.starts_with(b"DGPU")));
            }
            core.reset().unwrap();
        }
    }
}
