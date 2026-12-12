use crate::{
    audio::{AndroidAudioBackend, AudioOutput, AudioRing},
    rom::FdRom,
    rtc::AndroidRtc,
    soft_renderer_3d,
    surface::SurfacePresenter,
    turbo_skip::{TurboSkipRenderer2d, TurboSkipRenderer3dTx},
};
use crossbeam_channel::{Receiver, Sender};
use dust_core::{
    audio::DEFAULT_OUTPUT_SAMPLE_CHUNK_SIZE,
    cpu::interpreter::Interpreter,
    ds_slot::{self, rom::Contents},
    emu::{self, input::Keys, Emu, RunOutput},
    flash::Flash,
    spi::firmware,
    utils::{
        BoxedByteSlice, PersistentReadSavestate, PersistentWriteSavestate, ReadSavestate,
        WriteSavestate,
    },
    Model, SaveContents, SaveReloadContents,
};
use serde::Deserialize;
use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering},
        Arc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[cfg(feature = "jit")]
use dust_core::cpu::jit::Jit;

const FRAME_DURATION_60HZ: Duration = Duration::from_nanos(1_000_000_000 / 60);
const SAVE_FLUSH_INTERVAL: Duration = Duration::from_secs(3);
const ANDROID_MAX_JIT_BLOCKS: usize = 4_096;

static GAME_DB_JSON: &str = include_str!("../../../../game_db.json");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum TurboMode {
    Normal = 0,
    X2 = 1,
    X3 = 2,
    X4 = 3,
    Uncapped = 4,
}

impl TurboMode {
    pub fn from_int(v: i32) -> Self {
        match v {
            1 => Self::X2,
            2 => Self::X3,
            3 => Self::X4,
            4 => Self::Uncapped,
            _ => Self::Normal,
        }
    }

    fn multiplier(self) -> Option<u32> {
        match self {
            Self::Normal => Some(1),
            Self::X2 => Some(2),
            Self::X3 => Some(3),
            Self::X4 => Some(4),
            Self::Uncapped => None,
        }
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct EngineConfig {
    pub use_jit: bool,
    pub direct_boot: bool,
    pub bios7_path: Option<String>,
    pub bios9_path: Option<String>,
    pub firmware_path: Option<String>,
    pub mute_in_turbo: bool,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum DbSaveType {
    None,
    #[serde(rename = "eeprom-4k")]
    Eeprom4k,
    #[serde(rename = "eeprom-fram-64k")]
    EepromFram64k,
    #[serde(rename = "eeprom-fram-512k")]
    EepromFram512k,
    #[serde(rename = "eeprom-fram-1m")]
    EepromFram1m,
    #[serde(rename = "flash-2m")]
    Flash2m,
    #[serde(rename = "flash-4m")]
    Flash4m,
    #[serde(rename = "flash-8m")]
    Flash8m,
    #[serde(rename = "nand-64m")]
    Nand64m,
    #[serde(rename = "nand-128m")]
    Nand128m,
    #[serde(rename = "nand-256m")]
    Nand256m,
}

impl DbSaveType {
    fn expected_len(self) -> Option<usize> {
        match self {
            Self::None => None,
            Self::Eeprom4k => Some(0x200),
            Self::EepromFram64k => Some(0x2000),
            Self::EepromFram512k => Some(0x1_0000),
            Self::EepromFram1m => Some(0x2_0000),
            Self::Flash2m => Some(0x4_0000),
            Self::Flash4m => Some(0x8_0000),
            Self::Flash8m => Some(0x10_0000),
            Self::Nand64m => Some(0x80_0000),
            Self::Nand128m => Some(0x100_0000),
            Self::Nand256m => Some(0x200_0000),
        }
    }

    fn from_len(len: usize) -> Option<Self> {
        match len {
            0x200 => Some(Self::Eeprom4k),
            0x2000 => Some(Self::EepromFram64k),
            0x1_0000 => Some(Self::EepromFram512k),
            0x2_0000 => Some(Self::EepromFram1m),
            0x4_0000 => Some(Self::Flash2m),
            0x8_0000 => Some(Self::Flash4m),
            0x10_0000 => Some(Self::Flash8m),
            _ => None,
        }
    }
}

#[derive(Deserialize)]
struct DbEntry {
    code: u32,
    #[serde(rename = "rom-size")]
    rom_size: u64,
    #[serde(rename = "save-type")]
    save_type: DbSaveType,
}

fn lookup_save_type(game_code: u32, rom_len: u64) -> Option<DbSaveType> {
    let entries: Vec<DbEntry> = serde_json::from_str(GAME_DB_JSON).ok()?;
    entries
        .iter()
        .find(|e| e.code == game_code && e.rom_size == rom_len)
        .or_else(|| entries.iter().find(|e| e.code == game_code))
        .map(|e| e.save_type)
}

fn build_ds_spi(save_type: DbSaveType, existing: Option<BoxedByteSlice>) -> ds_slot::spi::Spi {
    if matches!(
        save_type,
        DbSaveType::None | DbSaveType::Nand64m | DbSaveType::Nand128m | DbSaveType::Nand256m
    ) {
        return ds_slot::spi::Empty::new().into();
    }
    let expected_len = save_type.expected_len().unwrap();
    let save_contents = match existing {
        Some(bytes) if (&*bytes).len() == expected_len => SaveContents::Existing(bytes),
        Some(bytes) => {
            let mut resized = BoxedByteSlice::new_zeroed(expected_len);
            let copy_len = (&*bytes).len().min(expected_len);
            resized[..copy_len].copy_from_slice(&bytes[..copy_len]);
            SaveContents::Existing(resized)
        }
        None => SaveContents::New(expected_len),
    };
    match save_type {
        DbSaveType::Eeprom4k => ds_slot::spi::eeprom_4k::Eeprom4k::new(save_contents, None)
            .expect("eeprom 4k")
            .into(),
        DbSaveType::EepromFram64k | DbSaveType::EepromFram512k | DbSaveType::EepromFram1m => {
            ds_slot::spi::eeprom_fram::EepromFram::new(save_contents, None)
                .expect("eeprom fram")
                .into()
        }
        DbSaveType::Flash2m | DbSaveType::Flash4m | DbSaveType::Flash8m => {
            ds_slot::spi::flash::Flash::new(save_contents, [0; 20], false)
                .expect("flash")
                .into()
        }
        _ => ds_slot::spi::Empty::new().into(),
    }
}

pub struct SharedStats {
    pub emu_fps_bits: AtomicU32,
    pub display_fps_bits: AtomicU32,
    pub jit_active: AtomicBool,
}

impl SharedStats {
    fn new() -> Self {
        Self {
            emu_fps_bits: AtomicU32::new(0),
            display_fps_bits: AtomicU32::new(0),
            jit_active: AtomicBool::new(false),
        }
    }
}

pub enum EngineCommand {
    LoadRom {
        raw_fd: i32,
        save_path: PathBuf,
        reply: Sender<bool>,
    },
    SetPaused(bool),
    SaveState {
        path: PathBuf,
        reply: Sender<bool>,
    },
    LoadState {
        path: PathBuf,
        reply: Sender<bool>,
    },
    Stop,
}

enum EmuInstance {
    #[cfg(feature = "jit")]
    Jit(Box<Emu<Jit>>),
    Interp(Box<Emu<Interpreter>>),
}

impl EmuInstance {
    fn run_frame(&mut self) -> RunOutput {
        match self {
            #[cfg(feature = "jit")]
            Self::Jit(emu) => emu.run(),
            Self::Interp(emu) => emu.run(),
        }
    }

    fn apply_input(&mut self, key_mask: u32, touch_x: u16, touch_y: u16, touching: bool) {
        let keys = Keys::from_bits_truncate(key_mask);
        let release = Keys::all().difference(keys);
        match self {
            #[cfg(feature = "jit")]
            Self::Jit(emu) => {
                emu.press_keys(keys);
                emu.release_keys(release);
                if touching {
                    emu.set_touch_pos([touch_x, touch_y]);
                } else {
                    emu.end_touch();
                }
            }
            Self::Interp(emu) => {
                emu.press_keys(keys);
                emu.release_keys(release);
                if touching {
                    emu.set_touch_pos([touch_x, touch_y]);
                } else {
                    emu.end_touch();
                }
            }
        }
    }

    fn framebuffer(&self) -> &dust_core::gpu::Framebuffer {
        match self {
            #[cfg(feature = "jit")]
            Self::Jit(emu) => emu.gpu.renderer_2d().framebuffer(),
            Self::Interp(emu) => emu.gpu.renderer_2d().framebuffer(),
        }
    }

    fn flush_save(&mut self, save_path: &Path) {
        let (dirty, contents_bytes) = match self {
            #[cfg(feature = "jit")]
            Self::Jit(emu) => (
                emu.ds_slot.spi.contents_dirty(),
                emu.ds_slot.spi.contents().to_vec(),
            ),
            Self::Interp(emu) => (
                emu.ds_slot.spi.contents_dirty(),
                emu.ds_slot.spi.contents().to_vec(),
            ),
        };
        if !dirty || contents_bytes.is_empty() {
            return;
        }
        let tmp = save_path.with_extension("sav.tmp");
        if let Ok(mut f) = File::create(&tmp) {
            if f.write_all(&contents_bytes).is_ok() && f.sync_all().is_ok() {
                let _ = fs::rename(&tmp, save_path);
                match self {
                    #[cfg(feature = "jit")]
                    Self::Jit(emu) => emu.ds_slot.spi.mark_contents_flushed(),
                    Self::Interp(emu) => emu.ds_slot.spi.mark_contents_flushed(),
                }
            }
        }
    }

    fn save_state(&mut self, path: &Path) -> bool {
        let mut raw = Vec::new();
        let ok = match self {
            #[cfg(feature = "jit")]
            Self::Jit(emu) => PersistentWriteSavestate::new(&mut raw)
                .store(&mut **emu)
                .is_ok(),
            Self::Interp(emu) => PersistentWriteSavestate::new(&mut raw)
                .store(&mut **emu)
                .is_ok(),
        };
        if !ok {
            return false;
        }
        let save_bytes = match self {
            #[cfg(feature = "jit")]
            Self::Jit(emu) => emu.ds_slot.spi.contents().to_vec(),
            Self::Interp(emu) => emu.ds_slot.spi.contents().to_vec(),
        };
        let compressed = miniz_oxide::deflate::compress_to_vec(&raw, 4);
        let mut payload = Vec::with_capacity(8 + compressed.len() + save_bytes.len());
        payload.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
        payload.extend_from_slice(&(save_bytes.len() as u32).to_le_bytes());
        payload.extend_from_slice(&compressed);
        payload.extend_from_slice(&save_bytes);

        let tmp = path.with_extension("dsv.tmp");
        if let Ok(mut f) = File::create(&tmp) {
            if f.write_all(&payload).is_ok() && f.sync_all().is_ok() {
                return fs::rename(&tmp, path).is_ok();
            }
        }
        false
    }

    fn load_state(&mut self, path: &Path) -> bool {
        let Ok(payload) = fs::read(path) else {
            return false;
        };
        if payload.len() < 8 {
            return false;
        }
        let state_len = u32::from_le_bytes(payload[0..4].try_into().unwrap()) as usize;
        let save_len = u32::from_le_bytes(payload[4..8].try_into().unwrap()) as usize;
        if payload.len() < 8 + state_len + save_len {
            return false;
        }
        let Ok(decompressed) =
            miniz_oxide::inflate::decompress_to_vec(&payload[8..8 + state_len])
        else {
            return false;
        };
        let ok = match self {
            #[cfg(feature = "jit")]
            Self::Jit(emu) => PersistentReadSavestate::new(&decompressed)
                .and_then(|mut s| s.load_into(&mut **emu).map_err(drop))
                .is_ok(),
            Self::Interp(emu) => PersistentReadSavestate::new(&decompressed)
                .and_then(|mut s| s.load_into(&mut **emu).map_err(drop))
                .is_ok(),
        };
        if !ok {
            return false;
        }
        if save_len > 0 {
            let mut save_box = BoxedByteSlice::new_zeroed(save_len);
            save_box.copy_from_slice(&payload[8 + state_len..8 + state_len + save_len]);
            match self {
                #[cfg(feature = "jit")]
                Self::Jit(emu) => {
                    emu.ds_slot
                        .spi
                        .reload_contents(SaveReloadContents::Existing(save_box));
                }
                Self::Interp(emu) => {
                    emu.ds_slot
                        .spi
                        .reload_contents(SaveReloadContents::Existing(save_box));
                }
            }
        }
        true
    }
}

pub struct AndroidEngine {
    pub cmd_tx: Sender<EngineCommand>,
    pub surface: Arc<SurfacePresenter>,
    pub stats: Arc<SharedStats>,
    pub key_mask: Arc<AtomicU32>,
    pub touch_xy: Arc<AtomicU32>,
    pub touching: Arc<AtomicBool>,
    pub turbo_mode: Arc<AtomicU8>,
    pub thermal_status: Arc<AtomicU8>,
    worker: Option<JoinHandle<()>>,
}

impl AndroidEngine {
    pub fn new(config: EngineConfig) -> Self {
        let (cmd_tx, cmd_rx) = crossbeam_channel::unbounded();
        let surface = Arc::new(SurfacePresenter::new());
        let stats = Arc::new(SharedStats::new());
        let key_mask = Arc::new(AtomicU32::new(0));
        let touch_xy = Arc::new(AtomicU32::new(0));
        let touching = Arc::new(AtomicBool::new(false));
        let turbo_mode = Arc::new(AtomicU8::new(0));
        let thermal_status = Arc::new(AtomicU8::new(0));

        let worker_surface = Arc::clone(&surface);
        let worker_stats = Arc::clone(&stats);
        let worker_keys = Arc::clone(&key_mask);
        let worker_touch_xy = Arc::clone(&touch_xy);
        let worker_touching = Arc::clone(&touching);
        let worker_turbo = Arc::clone(&turbo_mode);
        let worker_thermal = Arc::clone(&thermal_status);

        let worker = thread::Builder::new()
            .name("dust-emu".to_owned())
            .spawn(move || {
                run_worker(
                    config,
                    cmd_rx,
                    worker_surface,
                    worker_stats,
                    worker_keys,
                    worker_touch_xy,
                    worker_touching,
                    worker_turbo,
                    worker_thermal,
                );
            })
            .expect("failed to spawn dust-emu thread");

        Self {
            cmd_tx,
            surface,
            stats,
            key_mask,
            touch_xy,
            touching,
            turbo_mode,
            thermal_status,
            worker: Some(worker),
        }
    }

    pub fn set_input(&self, mask: u32, x: u16, y: u16, is_touching: bool) {
        self.key_mask.store(mask, Ordering::Relaxed);
        let packed = ((x as u32) & 0xFFFF) | (((y as u32) & 0xFFFF) << 16);
        self.touch_xy.store(packed, Ordering::Relaxed);
        self.touching.store(is_touching, Ordering::Relaxed);
    }

    pub fn shutdown(&mut self) {
        let _ = self.cmd_tx.send(EngineCommand::Stop);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for AndroidEngine {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn build_emu_from_fd(
    config: &EngineConfig,
    raw_fd: i32,
    save_path: &Path,
    audio_ring: Arc<AudioRing>,
    skip_flag: Arc<AtomicBool>,
    stats: &SharedStats,
) -> Option<EmuInstance> {
    #[cfg(unix)]
    let fd_rom = match FdRom::from_raw_fd(raw_fd, Model::Ds) {
        Ok(r) => r,
        Err(err) => {
            log::error!("Failed to open ROM fd {raw_fd}: {err:?}");
            return None;
        }
    };
    #[cfg(not(unix))]
    let fd_rom: FdRom = {
        let _ = raw_fd;
        return None;
    };

    let existing_save = fs::read(save_path).ok().map(|v| {
        let mut b = BoxedByteSlice::new_zeroed(v.len());
        b.copy_from_slice(&v);
        b
    });

    let db_save = lookup_save_type(fd_rom.game_code(), fd_rom.len())
        .or_else(|| existing_save.as_ref().and_then(|s| DbSaveType::from_len((&**s).len())))
        .unwrap_or(DbSaveType::None);
    let ds_spi = build_ds_spi(db_save, existing_save);

    let fw_bytes = config
        .firmware_path
        .as_deref()
        .and_then(|p| fs::read(p).ok())
        .map(|v| {
            let mut b = BoxedByteSlice::new_zeroed(v.len());
            b.copy_from_slice(&v);
            b
        })
        .unwrap_or_else(|| firmware::default(Model::Ds));

    let firmware_flash = Flash::new(
        SaveContents::Existing(fw_bytes),
        firmware::id_for_model(Model::Ds),
    )
    .ok()?;

    let (tx_3d, rx_3d) = soft_renderer_3d::new();
    let soft_2d = dust_soft_2d::threaded::lockstep_scanlines::Renderer::new(Box::new(rx_3d));

    let renderer_2d = Box::new(TurboSkipRenderer2d::new(
        Box::new(soft_2d),
        Arc::clone(&skip_flag),
    ));
    let renderer_3d_tx = Box::new(TurboSkipRenderer3dTx::new(
        Box::new(tx_3d),
        Arc::clone(&skip_flag),
    ));

    let mut builder = emu::Builder::new(
        firmware_flash,
        Some(fd_rom.into()),
        ds_spi,
        Box::new(AndroidAudioBackend::new(audio_ring)),
        None,
        Box::new(AndroidRtc::new()),
        renderer_2d,
        renderer_3d_tx,
        None,
    );
    builder.model = Model::Ds;
    builder.direct_boot = config.direct_boot;
    builder.audio_sample_chunk_size = DEFAULT_OUTPUT_SAMPLE_CHUNK_SIZE;

    #[cfg(feature = "jit")]
    if config.use_jit {
        let mut probe_cache = dust_core::cpu::jit::cache::BlockCache::new(true);
        match probe_cache.try_init() {
            Ok(()) => {
                drop(probe_cache);
                if let Ok(mut emu) = builder.build(Jit) {
                    emu.arm9.engine_data.0.cache.set_max_cached_blocks(ANDROID_MAX_JIT_BLOCKS);
                    emu.arm7.engine_data.0.cache.set_max_cached_blocks(ANDROID_MAX_JIT_BLOCKS);
                    stats.jit_active.store(true, Ordering::Relaxed);
                    log::info!("Dust started with Cranelift JIT (max_blocks={ANDROID_MAX_JIT_BLOCKS})");
                    return Some(EmuInstance::Jit(Box::new(emu)));
                } else {
                    log::error!("Emu<Jit> build failed");
                    return None;
                }
            }
            Err(err) => {
                log::warn!("Cranelift JIT unavailable ({err}); falling back to Interpreter");
            }
        }
    }

    stats.jit_active.store(false, Ordering::Relaxed);
    match builder.build(Interpreter) {
        Ok(emu) => {
            log::info!("Dust started with Interpreter");
            Some(EmuInstance::Interp(Box::new(emu)))
        }
        Err(_) => {
            log::error!("Emu<Interpreter> build failed");
            None
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_worker(
    config: EngineConfig,
    cmd_rx: Receiver<EngineCommand>,
    surface: Arc<SurfacePresenter>,
    stats: Arc<SharedStats>,
    key_mask: Arc<AtomicU32>,
    touch_xy: Arc<AtomicU32>,
    touching: Arc<AtomicBool>,
    turbo_mode: Arc<AtomicU8>,
    thermal_status: Arc<AtomicU8>,
) {
    let audio_ring = AudioRing::new();
    let audio_output = AudioOutput::start(Arc::clone(&audio_ring));
    let skip_flag = Arc::new(AtomicBool::new(false));

    let mut emu: Option<EmuInstance> = None;
    let mut save_path = PathBuf::new();
    let mut paused = false;

    let mut last_present = Instant::now();
    let mut next_frame_deadline = Instant::now();
    let mut last_save_flush = Instant::now();
    let mut fps_timer = Instant::now();
    let mut emu_frames_count: u32 = 0;
    let mut display_frames_count: u32 = 0;

    loop {
        // Drain pending commands without blocking if actively running.
        let cmd_opt = if emu.is_none() || paused {
            match cmd_rx.recv() {
                Ok(c) => Some(c),
                Err(_) => break,
            }
        } else {
            cmd_rx.try_recv().ok()
        };

        if let Some(cmd) = cmd_opt {
            match cmd {
                EngineCommand::LoadRom {
                    raw_fd,
                    save_path: sp,
                    reply,
                } => {
                    if let Some(ref mut prev) = emu {
                        prev.flush_save(&save_path);
                    }
                    save_path = sp;
                    emu = build_emu_from_fd(
                        &config,
                        raw_fd,
                        &save_path,
                        Arc::clone(&audio_ring),
                        Arc::clone(&skip_flag),
                        &stats,
                    );
                    paused = false;
                    audio_output.set_paused(false);
                    next_frame_deadline = Instant::now();
                    last_present = Instant::now();
                    let _ = reply.send(emu.is_some());
                }
                EngineCommand::SetPaused(p) => {
                    paused = p;
                    audio_output.set_paused(p);
                    if p {
                        if let Some(ref mut e) = emu {
                            e.flush_save(&save_path);
                        }
                    } else {
                        next_frame_deadline = Instant::now();
                    }
                }
                EngineCommand::SaveState { path, reply } => {
                    let ok = emu.as_mut().is_some_and(|e| e.save_state(&path));
                    let _ = reply.send(ok);
                }
                EngineCommand::LoadState { path, reply } => {
                    let ok = emu.as_mut().is_some_and(|e| e.load_state(&path));
                    let _ = reply.send(ok);
                }
                EngineCommand::Stop => {
                    if let Some(ref mut e) = emu {
                        e.flush_save(&save_path);
                    }
                    break;
                }
            }
            continue;
        }

        let Some(ref mut active_emu) = emu else {
            continue;
        };
        if paused {
            continue;
        }

        // Apply latest input state lock-free.
        let mask = key_mask.load(Ordering::Relaxed);
        let packed_xy = touch_xy.load(Ordering::Relaxed);
        let tx = (packed_xy & 0xFFFF) as u16;
        let ty = ((packed_xy >> 16) & 0xFFFF) as u16;
        let is_touch = touching.load(Ordering::Relaxed);
        active_emu.apply_input(mask, tx, ty, is_touch);

        // Compute effective turbo multiplier with thermal guard.
        let requested_turbo = TurboMode::from_int(turbo_mode.load(Ordering::Relaxed) as i32);
        let thermal = thermal_status.load(Ordering::Relaxed);
        let effective_turbo = if thermal >= 4 {
            TurboMode::Normal
        } else if thermal >= 3 && matches!(requested_turbo, TurboMode::X3 | TurboMode::X4 | TurboMode::Uncapped) {
            TurboMode::X2
        } else {
            requested_turbo
        };
        let is_turbo = effective_turbo != TurboMode::Normal;
        audio_ring.set_turbo(is_turbo);
        audio_ring.set_muted(is_turbo && config.mute_in_turbo);

        // Decide whether this frame should be rendered & presented (cap display at 60 Hz).
        let should_present = !is_turbo || last_present.elapsed() >= FRAME_DURATION_60HZ;
        skip_flag.store(!should_present, Ordering::Relaxed);

        match active_emu.run_frame() {
            RunOutput::FrameFinished => {
                emu_frames_count += 1;
                if should_present {
                    surface.present(active_emu.framebuffer());
                    last_present = Instant::now();
                    display_frames_count += 1;
                }
            }
            RunOutput::Shutdown => {
                active_emu.flush_save(&save_path);
                paused = true;
                audio_output.set_paused(true);
            }
            #[allow(unreachable_patterns)]
            _ => {}
        }

        // Periodic dirty-tracked save flush.
        if last_save_flush.elapsed() >= SAVE_FLUSH_INTERVAL {
            active_emu.flush_save(&save_path);
            last_save_flush = Instant::now();
        }

        // Update FPS stats every 1s.
        let fps_elapsed = fps_timer.elapsed();
        if fps_elapsed >= Duration::from_secs(1) {
            let secs = fps_elapsed.as_secs_f32();
            stats
                .emu_fps_bits
                .store((emu_frames_count as f32 / secs).to_bits(), Ordering::Relaxed);
            stats
                .display_fps_bits
                .store((display_frames_count as f32 / secs).to_bits(), Ordering::Relaxed);
            emu_frames_count = 0;
            display_frames_count = 0;
            fps_timer = Instant::now();
        }

        // Pace frame execution for Normal / 2x / 3x / 4x (Uncapped runs at max speed).
        if let Some(mult) = effective_turbo.multiplier() {
            let target_interval = FRAME_DURATION_60HZ / mult;
            next_frame_deadline += target_interval;
            let now = Instant::now();
            if next_frame_deadline > now {
                thread::sleep(next_frame_deadline - now);
            } else if now - next_frame_deadline > Duration::from_millis(100) {
                next_frame_deadline = now;
            }
        } else {
            next_frame_deadline = Instant::now();
        }
    }
}
