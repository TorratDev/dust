pub mod agent_host;
#[cfg(feature = "dldi")]
mod dldi;
pub mod ds_slot_rom;
#[cfg(feature = "gdb-server")]
pub(crate) mod gdb_server;
mod rtc;
pub mod soft_renderer_3d;

#[cfg(feature = "debug-views")]
use super::debug_views;
use crate::{audio, config::SysFiles, game_db::SaveType, input, FrameData};
use agent_host::Host;
use ds_slot_rom::DsSlotRom;
#[cfg(feature = "xq-audio")]
use dust_core::audio::{Audio, ChannelInterpMethod as AudioChannelInterpMethod};
use dust_core::{
    audio::DummyBackend as DummyAudioBackend,
    cpu::{self, interpreter::Interpreter},
    ds_slot,
    emu::{self, RunOutput},
    flash::Flash,
    gpu::{engine_2d, engine_3d, Framebuffer},
    spi::{self, firmware},
    utils::{
        BoxedByteSlice, PersistentReadSavestate, PersistentWriteSavestate, ReadSavestate,
        WriteSavestate,
    },
    Model, SaveContents, SaveReloadContents,
};
use emu_utils::triple_buffer;
#[cfg(feature = "gdb-server")]
use std::net::SocketAddr;
#[cfg(feature = "xq-audio")]
use std::num::NonZeroU32;
use std::{
    cell::RefCell,
    collections::VecDeque,
    fs::{self, File},
    hint,
    io::{self, Read},
    path::PathBuf,
    rc::Rc,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

const FRAME_BASE_INTERVAL: Duration = Duration::from_nanos(1_000_000_000 / 60);
const FPS_CALC_INTERVAL: Duration = Duration::from_secs(1);

/// Where emulated frames go: the UI's triple buffer, paced to the framerate limit. The emulation
/// loop and agent steps (which show their frames as they run, see `agent_host`) share it.
pub struct Output {
    frame_tx: Option<triple_buffer::Sender<FrameData>>,
    pub renderer_2d_is_accel: bool,
    /// Time between frames while playing; `None` without a framerate limit.
    pub frame_interval: Option<Duration>,
    last_frame_time: Instant,
    last_present_time: Instant,
    frames_since_last_fps_calc: u32,
    last_fps_calc_time: Instant,
    fps: f32,
    /// Frames sent to the UI so far.
    pub presented: u64,
    /// Benchmark mode: present every emulated frame regardless of the 60 Hz limiter.
    pub bench_uncapped: bool,
}

impl Output {
    pub fn new(
        frame_tx: triple_buffer::Sender<FrameData>,
        renderer_2d_is_accel: bool,
        frame_interval: Option<Duration>,
        bench_uncapped: bool,
    ) -> Self {
        let now = Instant::now();
        Output {
            frame_tx: Some(frame_tx),
            renderer_2d_is_accel,
            frame_interval,
            last_frame_time: now,
            last_present_time: now,
            frames_since_last_fps_calc: 0,
            last_fps_calc_time: now,
            fps: 0.0,
            presented: 0,
            bench_uncapped,
        }
    }

    /// The frame being filled in, to send with [`Output::finish_frame`].
    pub fn frame(&mut self) -> &mut FrameData {
        self.frame_tx.as_mut().unwrap().current()
    }

    /// Fills in a frame with `framebuffer` (unless the 2D renderer draws to the window itself) and
    /// sends it.
    #[cfg(feature = "agent-server")]
    pub fn present(&mut self, framebuffer: &Framebuffer) {
        if !self.renderer_2d_is_accel {
            self.frame().copy_from_ds_framebuffer(framebuffer);
        }
        self.finish_frame();
    }

    pub fn should_present(&self) -> bool {
        self.bench_uncapped
            || self.frame_interval
                .is_some_and(|interval| interval >= FRAME_BASE_INTERVAL)
            || self.last_present_time.elapsed() >= FRAME_BASE_INTERVAL
    }

    pub fn record_skipped_frame(&mut self) {
        self.frames_since_last_fps_calc += 1;
        let now = Instant::now();
        let elapsed = now - self.last_fps_calc_time;
        if elapsed >= FPS_CALC_INTERVAL {
            self.fps = (self.frames_since_last_fps_calc as f64 / elapsed.as_secs_f64()) as f32;
            self.last_fps_calc_time = now;
            self.frames_since_last_fps_calc = 0;
        }
    }

    pub fn finish_frame(&mut self) {
        self.presented += 1;
        self.frames_since_last_fps_calc += 1;
        let now = Instant::now();
        self.last_present_time = now;
        let elapsed = now - self.last_fps_calc_time;
        if elapsed >= FPS_CALC_INTERVAL {
            self.fps = (self.frames_since_last_fps_calc as f64 / elapsed.as_secs_f64()) as f32;
            self.last_fps_calc_time = now;
            self.frames_since_last_fps_calc = 0;
        }
        let fps = self.fps;
        let frame_tx = self.frame_tx.as_mut().unwrap();
        frame_tx.current().fps = fps;
        frame_tx.current().presented = self.presented;
        frame_tx.finish();
    }

    /// Waits until the next frame is due, `interval` after the last one (`None`: right away).
    /// `wait` does the bulk of the waiting, without `output` borrowed (it may run agent steps,
    /// which present frames); if it returns `true` (it had something to do), the wait ends early
    /// and this returns `true`.
    pub fn pace(
        output: &RefCell<Self>,
        interval: Option<Duration>,
        wait: impl FnOnce(Duration) -> bool,
    ) -> bool {
        let Some(interval) = interval else {
            return false;
        };
        let wait_interval = {
            let mut output = output.borrow_mut();
            let now = Instant::now();
            let elapsed = now - output.last_frame_time;
            if elapsed >= interval {
                output.last_frame_time = now;
                return false;
            }
            output.last_frame_time += interval;
            (interval - elapsed).saturating_sub(Duration::from_millis(1))
        };
        if wait(wait_interval) {
            output.borrow_mut().last_frame_time = Instant::now();
            return true;
        }
        let deadline = output.borrow().last_frame_time;
        while Instant::now() < deadline {
            hint::spin_loop();
        }
        false
    }

    fn take_frame_tx(&mut self) -> triple_buffer::Sender<FrameData> {
        self.frame_tx.take().unwrap()
    }
}

/// Sleeps for the given time; never has anything else to do.
pub fn sleep(interval: Duration) -> bool {
    if !interval.is_zero() {
        std::thread::sleep(interval);
    }
    false
}

pub struct SharedState {
    // UI to emu
    pub playing: AtomicBool,

    // Emu to UI
    #[cfg(feature = "gdb-server")]
    pub gdb_server_active: AtomicBool,
}

pub struct SavePathUpdate {
    pub new: Option<PathBuf>,
    pub new_prev: Option<Option<PathBuf>>,
    pub reload: bool,
    pub reset: bool,
}

pub struct Savestate {
    pub contents: Vec<u8>,
    pub save: Option<BoxedByteSlice>,
    pub framebuffer: Box<Framebuffer>,
}

pub enum Message {
    UpdateInput(input::Changes),
    #[cfg(feature = "debug-views")]
    DebugViews(debug_views::Message),
    Reset,
    Stop,

    CreateSavestate {
        name: String,
        include_save: bool,
    },
    ApplySavestate(Savestate),

    UpdateSavePath(SavePathUpdate),
    UpdateSaveIntervalMs(f32),

    UpdateRtcTimeOffsetSeconds(i64),

    UpdateRenderers {
        renderer_2d_is_accel: bool,
        renderer_2d: Box<dyn engine_2d::Renderer + Send>,
        renderer_3d_tx: Box<dyn engine_3d::RendererTx + Send>,
    },

    UpdateFramerateLimit(Option<f32>),
    UpdatePausedFramerateLimit(f32),

    UpdateSyncToAudio(bool),
    UpdateAudioMuted(bool),
    UpdateAudioSampleChunkSize(u16),
    #[cfg(feature = "xq-audio")]
    UpdateAudioCustomSampleRate(Option<NonZeroU32>),
    #[cfg(feature = "xq-audio")]
    UpdateAudioChannelInterpMethod(AudioChannelInterpMethod),

    ToggleAudioInput(Option<audio::input::Receiver>),

    #[cfg(feature = "logging")]
    UpdateLogger(slog::Logger),

    #[cfg(feature = "gdb-server")]
    ToggleGdbServer(Option<SocketAddr>),

    #[cfg(feature = "agent-server")]
    UpdateAgentControl(agent_host::Control),
    /// Ends the agent's help request, if any.
    #[cfg(feature = "agent-server")]
    ReturnControlToAgent,
    /// The agent server was started (with the link to serve) or stopped while the game runs.
    #[cfg(feature = "agent-server")]
    LinkAgent(Option<agent_host::Link>),
}

pub enum Notification {
    Stopped,
    #[cfg(feature = "debug-views")]
    DebugViews(debug_views::Notification),

    RtcTimeOffsetSecondsUpdated(i64),
    SavestateCreated(String, Savestate),
    SavestateFailed(String),

    /// The agent asked for help (the reason); the human has control until they hand it back.
    #[cfg(feature = "agent-server")]
    AgentHelpRequested(String),
    /// Control was handed back to the agent.
    #[cfg(feature = "agent-server")]
    AgentControlReturned,
    /// The control mode changed through the agent API or a hand-back.
    #[cfg(feature = "agent-server")]
    AgentControlChanged(agent_host::Control),
    /// An agent reads or changes the settings; the UI handles it and calls the reply.
    #[cfg(feature = "agent-server")]
    AgentConfig(agent_host::ConfigRequest, agent_host::ConfigReply),
    /// The agent saved state files or loaded states (for the savestate editor).
    #[cfg(feature = "agent-server")]
    AgentStates(Vec<agent_host::StateEvent>),
}

#[cfg(feature = "debug-views")]
impl debug_views::Messages for &crossbeam_channel::Sender<Message> {
    fn push(&mut self, notif: debug_views::Message) {
        self.send(Message::DebugViews(notif))
            .expect("couldn't send message to emulation thread");
    }
}

#[cfg(feature = "debug-views")]
impl debug_views::Notifications for &crossbeam_channel::Sender<Notification> {
    fn push(&mut self, notif: debug_views::Notification) {
        self.send(Notification::DebugViews(notif))
            .expect("couldn't send notification to UI thread");
    }
}

pub struct DsSlot {
    pub rom: DsSlotRom,
    pub save_type: Option<SaveType>,
    pub has_ir: bool,
}

#[cfg(feature = "dldi")]
pub struct Dldi {
    pub root_path: PathBuf,
    pub skip_path: PathBuf,
}

fn read_save_file_contents(save_path: &PathBuf) -> io::Result<Option<BoxedByteSlice>> {
    let mut save_file = match File::open(save_path) {
        Ok(save_file) => save_file,
        Err(err) => match err.kind() {
            io::ErrorKind::NotFound => return Ok(None),
            _ => return Err(err),
        },
    };
    let save_len = save_file.metadata()?.len() as usize;
    let mut save_contents = BoxedByteSlice::new_zeroed(save_len.next_power_of_two());
    save_file.read_exact(&mut save_contents[..save_len])?;
    Ok(Some(save_contents))
}

fn setup_ds_slot(
    ds_slot: Option<DsSlot>,
    save_path: &Option<PathBuf>,
    #[cfg(core_log)] logger: &slog::Logger,
) -> (Option<Box<dyn ds_slot::rom::Contents>>, ds_slot::spi::Spi) {
    if let Some(ds_slot) = ds_slot {
        let rom: Box<dyn ds_slot::rom::Contents> = ds_slot.rom.into();

        let save_contents = if let Some(save_path) = save_path {
            read_save_file_contents(save_path).unwrap_or_else(|err| {
                error!("Save file error", "Couldn't read save file: {err}");
                None
            })
        } else {
            None
        };

        let save_type = if let Some(save_contents) = &save_contents {
            if let Some(save_type) = ds_slot.save_type {
                let expected_len = save_type.expected_len();
                if expected_len != Some(save_contents.len()) {
                    let (chosen_save_type, chosen) = if let Some(detected_save_type) =
                        SaveType::from_save_len(save_contents.len())
                    {
                        (detected_save_type, "existing save file")
                    } else {
                        (save_type, "database entry")
                    };
                    warning!(
                        "Save file size mismatch",
                        "Unexpected save file size: expected {}, got {} B; respecting {chosen}.",
                        if let Some(expected_len) = expected_len {
                            format!("{expected_len} B")
                        } else {
                            "no file".to_owned()
                        },
                        save_contents.len(),
                    );
                    chosen_save_type
                } else {
                    save_type
                }
            } else {
                SaveType::from_save_len(save_contents.len()).unwrap_or_else(|| {
                    error!(
                        "Unrecognized save type",
                        "Unrecognized save file size ({} B) and no database entry found, \
                         defaulting to an empty save.",
                        save_contents.len()
                    );
                    SaveType::None
                })
            }
        } else {
            ds_slot.save_type.unwrap_or_else(|| {
                error!(
                    "Unknown save type",
                    "No existing save file present and no database entry found, defaulting to an \
                     empty save.",
                );
                SaveType::None
            })
        };

        let spi = if save_type == SaveType::None {
            ds_slot::spi::Empty::new(
                #[cfg(core_log)]
                logger.new(slog::o!("ds_spi" => "empty")),
            )
            .into()
        } else {
            let expected_len = save_type.expected_len().unwrap();
            let save_contents = match save_contents {
                Some(save_contents) => {
                    SaveContents::Existing(if save_contents.len() != expected_len {
                        let mut new_contents = BoxedByteSlice::new_zeroed(expected_len);
                        let copy_len = save_contents.len().min(expected_len);
                        new_contents[..copy_len].copy_from_slice(&save_contents[..copy_len]);
                        new_contents
                    } else {
                        save_contents
                    })
                }
                None => SaveContents::New(expected_len),
            };
            match save_type {
                SaveType::None => unreachable!(),
                SaveType::Eeprom4k => ds_slot::spi::eeprom_4k::Eeprom4k::new(
                    save_contents,
                    None,
                    #[cfg(core_log)]
                    logger.new(slog::o!("ds_spi" => "eeprom_4k")),
                )
                // NOTE: The save contents' size is ensured beforehand, this should never occur.
                .expect("couldn't create 4 Kib EEPROM DS slot SPI device")
                .into(),
                SaveType::EepromFram64k | SaveType::EepromFram512k | SaveType::EepromFram1m => {
                    ds_slot::spi::eeprom_fram::EepromFram::new(
                        save_contents,
                        None,
                        #[cfg(core_log)]
                        logger.new(slog::o!("ds_spi" => "eeprom_fram")),
                    )
                    // NOTE: The save contents' size is ensured beforehand, this should never occur.
                    .expect("couldn't create EEPROM/FRAM DS slot SPI device")
                    .into()
                }
                SaveType::Flash2m | SaveType::Flash4m | SaveType::Flash8m => {
                    ds_slot::spi::flash::Flash::new(
                        save_contents,
                        [0; 20],
                        ds_slot.has_ir,
                        #[cfg(core_log)]
                        logger.new(
                            slog::o!("ds_spi" => if ds_slot.has_ir { "flash" } else { "flash_ir" }),
                        ),
                    )
                    // NOTE: The save contents' size is ensured beforehand, this should never occur.
                    .expect("couldn't create FLASH DS slot SPI device")
                    .into()
                }
                SaveType::Nand64m | SaveType::Nand128m | SaveType::Nand256m => {
                    error!(
                        "Save file unsupported",
                        "TODO: NAND saves are currently unsupported, falling back to no save file.",
                    );
                    ds_slot::spi::Empty::new(
                        #[cfg(core_log)]
                        logger.new(slog::o!("ds_spi" => "nand_todo")),
                    )
                    .into()
                }
            }
        };

        (Some(rom), spi)
    } else {
        (
            None,
            ds_slot::spi::Empty::new(
                #[cfg(core_log)]
                logger.new(slog::o!("ds_spi" => "empty")),
            )
            .into(),
        )
    }
}

fn build_emu<E: cpu::Engine>(emu_builder: emu::Builder, engine: E) -> Option<emu::Emu<E>> {
    match emu_builder.build(engine) {
        Ok(emu) => Some(emu),
        Err(err) => match err {
            emu::BuildError::MissingRom => unreachable!("Missing DS slot ROM"),
            emu::BuildError::MissingSysFiles => unreachable!("Missing emulator system files"),
            emu::BuildError::RomCreation(err) => match err {
                ds_slot::rom::normal::CreationError::InvalidSize => {
                    unreachable!("Invalid DS slot ROM file size")
                }
            },
            emu::BuildError::RomNeedsDecryptionButNoBiosProvided => {
                error!(
                    "Emulator error",
                    "Couldn't start emulator: ROM needs decryption but no BIOS provided."
                );
                None
            }
        },
    }
}

#[allow(dead_code)]
pub enum ConsoleBackend {
    Ds(Host),
    #[cfg(feature = "3ds")]
    Ctr(Box<dyn emu_api::ConsoleCore + Send>),
    #[cfg(feature = "switch")]
    Nx(Box<dyn emu_api::ConsoleCore + Send>),
}

#[allow(dead_code)]
impl ConsoleBackend {
    pub fn console_kind(&self) -> emu_api::ConsoleKind {
        match self {
            ConsoleBackend::Ds(_) => emu_api::ConsoleKind::Ds,
            #[cfg(feature = "3ds")]
            ConsoleBackend::Ctr(_) => emu_api::ConsoleKind::Ctr,
            #[cfg(feature = "switch")]
            ConsoleBackend::Nx(_) => emu_api::ConsoleKind::Nx,
        }
    }

    pub fn as_ds(&self) -> Option<&Host> {
        match self {
            ConsoleBackend::Ds(host) => Some(host),
            #[cfg(any(feature = "3ds", feature = "switch"))]
            _ => None,
        }
    }

    pub fn as_ds_mut(&mut self) -> Option<&mut Host> {
        match self {
            ConsoleBackend::Ds(host) => Some(host),
            #[cfg(any(feature = "3ds", feature = "switch"))]
            _ => None,
        }
    }
}

#[cfg(any(feature = "3ds", feature = "switch"))]
pub struct StubConsoleCore {
    kind: emu_api::ConsoleKind,
    layout: emu_api::ScreenLayout,
    metadata: Option<emu_api::RomMetadata>,
}

#[cfg(any(feature = "3ds", feature = "switch"))]
impl StubConsoleCore {
    pub fn new(kind: emu_api::ConsoleKind, metadata: Option<emu_api::RomMetadata>) -> Self {
        StubConsoleCore {
            kind,
            layout: emu_api::ScreenLayout::for_console(kind),
            metadata,
        }
    }
}

#[cfg(any(feature = "3ds", feature = "switch"))]
impl emu_api::ConsoleCore for StubConsoleCore {
    fn console_kind(&self) -> emu_api::ConsoleKind {
        self.kind
    }

    fn screen_layout(&self) -> emu_api::ScreenLayout {
        self.layout
    }

    fn set_input(&mut self, _input: &emu_api::InputState) {}

    fn run_frame(&mut self, fb: &mut emu_api::FrameBuffer) -> emu_api::CoreResult<emu_api::FrameOutcome> {
        if fb.layout != self.layout {
            fb.resize(self.layout);
        }
        fb.clear();
        Ok(emu_api::FrameOutcome::Finished)
    }

    fn reset(&mut self) -> emu_api::CoreResult<()> {
        Ok(())
    }

    fn save_state(&mut self) -> emu_api::CoreResult<Vec<u8>> {
        Err(emu_api::CoreError::Unsupported(format!(
            "{} savestates are not implemented yet",
            self.kind.display_name()
        )))
    }

    fn load_state(&mut self, _data: &[u8]) -> emu_api::CoreResult<()> {
        Err(emu_api::CoreError::Unsupported(format!(
            "{} savestates are not implemented yet",
            self.kind.display_name()
        )))
    }

    fn rom_metadata(&self) -> Option<&emu_api::RomMetadata> {
        self.metadata.as_ref()
    }
}

pub struct LaunchData {
    pub sys_files: SysFiles,
    pub ds_slot: Option<DsSlot>,
    #[cfg(any(feature = "3ds", feature = "switch"))]
    pub non_ds_rom: Option<(emu_api::ConsoleKind, PathBuf)>,
    #[cfg(feature = "dldi")]
    pub dldi: Option<Dldi>,

    pub model: Model,
    pub skip_firmware: bool,
    #[cfg(feature = "jit")]
    pub use_jit: bool,
    #[cfg(feature = "blood-core")]
    pub use_blood_core: bool,
    #[cfg(feature = "blood-core")]
    pub ds_slot_rom_path: Option<PathBuf>,

    pub save_path: Option<PathBuf>,
    pub save_interval_ms: f32,

    pub shared_state: Arc<SharedState>,
    pub from_ui: crossbeam_channel::Receiver<Message>,
    pub to_ui: crossbeam_channel::Sender<Notification>,

    pub audio_tx_data: Option<audio::output::SenderData>,
    pub mic_rx: Option<audio::input::Receiver>,
    pub frame_tx: triple_buffer::Sender<FrameData>,

    pub framerate_ratio_limit: Option<f32>,
    pub paused_framerate_limit: f32,
    pub bench_uncapped: bool,

    pub sync_to_audio: bool,
    pub audio_muted: bool,
    pub audio_sample_chunk_size: u16,
    #[cfg(feature = "xq-audio")]
    pub audio_custom_sample_rate: Option<NonZeroU32>,
    #[cfg(feature = "xq-audio")]
    pub audio_channel_interp_method: AudioChannelInterpMethod,

    pub rtc_time_offset_seconds: i64,

    pub renderer_2d_is_accel: bool,
    pub renderer_2d: Box<dyn engine_2d::Renderer + Send>,
    pub renderer_3d_tx: Box<dyn engine_3d::RendererTx + Send>,

    /// Exposes the emulator to the GUI's agent server, when it's on.
    #[cfg(feature = "agent-server")]
    pub agent: Option<agent_host::Link>,
    /// The game's title (the ROM's file name), for the agent session when the ROM header has none.
    #[cfg(feature = "agent-server")]
    pub game_title: String,

    #[cfg(feature = "logging")]
    pub logger: slog::Logger,
}

fn bench_input_changes(frame: u64) -> input::Changes {
    use dust_core::emu::input::Keys;
    let key = |f: u64| match f % 8 {
        0 => Keys::A,
        1 => Keys::B,
        2 => Keys::SELECT,
        3 => Keys::START,
        4 => Keys::RIGHT,
        5 => Keys::LEFT,
        6 => Keys::UP,
        _ => Keys::DOWN,
    };
    input::Changes {
        pressed: key(frame),
        released: if frame == 0 { Keys::empty() } else { key(frame - 1) },
        touch_pos: None,
    }
}

fn make_audio_backend(
    audio_tx_data: &Option<audio::output::SenderData>,
    muted: bool,
    sync: bool,
) -> Box<dyn dust_core::audio::Backend> {
    if !muted {
        if let Some(data) = audio_tx_data {
            return Box::new(audio::output::Sender::new(data, sync));
        }
    }
    Box::new(DummyAudioBackend)
}

trait DsHost: std::ops::DerefMut<Target = emu::Emu<Self::Engine>> + Sized {
    type Engine: cpu::Engine;

    fn new_engine() -> Self::Engine;
    fn update_input(&mut self, changes: input::Changes);
    fn poll_agent(&mut self) -> bool;
    fn wait_for_agent(&mut self, timeout: Duration) -> bool;
    fn framebuffer(&self) -> &Framebuffer;
    fn agent_paused(&self) -> bool;
    #[cfg(feature = "gdb-server")]
    fn restore_agent_hooks(&mut self);
    #[cfg(all(feature = "agent-server", feature = "gdb-server"))]
    fn take_foreign_stops(&mut self) -> Vec<agent_host::ForeignStop>;
    #[cfg(feature = "agent-server")]
    fn take_state_events(&mut self) -> Vec<agent_host::StateEvent>;
    #[cfg(feature = "agent-server")]
    fn set_control(&mut self, control: agent_host::Control);
    #[cfg(feature = "agent-server")]
    fn take_control_change(&mut self) -> Option<agent_host::Control>;
    #[cfg(feature = "agent-server")]
    fn take_help_request(&mut self) -> Option<String>;
    #[cfg(feature = "agent-server")]
    fn return_control(&mut self) -> bool;
    #[cfg(feature = "agent-server")]
    fn set_link(&mut self, link: Option<agent_host::Link>);
    #[cfg(not(feature = "gdb-server"))]
    fn run_frame(&mut self) -> RunOutput;
    #[cfg(feature = "gdb-server")]
    fn run_frame_with(
        &mut self,
        run: impl FnMut(&mut emu::Emu<Self::Engine>) -> RunOutput,
    ) -> RunOutput;
    fn rebuild(
        self,
        rebuild: impl FnOnce(emu::Emu<Self::Engine>) -> Option<emu::Emu<Self::Engine>>,
    ) -> Option<Self>;
}

impl DsHost for Host {
    type Engine = Interpreter;

    fn new_engine() -> Self::Engine {
        Interpreter
    }

    fn update_input(&mut self, changes: input::Changes) {
        Host::update_input(self, changes);
    }

    fn poll_agent(&mut self) -> bool {
        Host::poll_agent(self)
    }

    fn wait_for_agent(&mut self, timeout: Duration) -> bool {
        Host::wait_for_agent(self, timeout)
    }

    fn framebuffer(&self) -> &Framebuffer {
        Host::framebuffer(self)
    }

    fn agent_paused(&self) -> bool {
        Host::agent_paused(self)
    }

    #[cfg(feature = "gdb-server")]
    fn restore_agent_hooks(&mut self) {
        Host::restore_agent_hooks(self);
    }

    #[cfg(all(feature = "agent-server", feature = "gdb-server"))]
    fn take_foreign_stops(&mut self) -> Vec<agent_host::ForeignStop> {
        Host::take_foreign_stops(self)
    }

    #[cfg(feature = "agent-server")]
    fn take_state_events(&mut self) -> Vec<agent_host::StateEvent> {
        Host::take_state_events(self)
    }

    #[cfg(feature = "agent-server")]
    fn set_control(&mut self, control: agent_host::Control) {
        Host::set_control(self, control);
    }

    #[cfg(feature = "agent-server")]
    fn take_control_change(&mut self) -> Option<agent_host::Control> {
        Host::take_control_change(self)
    }

    #[cfg(feature = "agent-server")]
    fn take_help_request(&mut self) -> Option<String> {
        Host::take_help_request(self)
    }

    #[cfg(feature = "agent-server")]
    fn return_control(&mut self) -> bool {
        Host::return_control(self)
    }

    #[cfg(feature = "agent-server")]
    fn set_link(&mut self, link: Option<agent_host::Link>) {
        Host::set_link(self, link);
    }

    #[cfg(not(feature = "gdb-server"))]
    fn run_frame(&mut self) -> RunOutput {
        Host::run_frame(self)
    }

    #[cfg(feature = "gdb-server")]
    fn run_frame_with(
        &mut self,
        run: impl FnMut(&mut emu::Emu<Self::Engine>) -> RunOutput,
    ) -> RunOutput {
        Host::run_frame_with(self, run)
    }

    fn rebuild(
        self,
        rebuild: impl FnOnce(emu::Emu<Self::Engine>) -> Option<emu::Emu<Self::Engine>>,
    ) -> Option<Self> {
        Host::rebuild(self, rebuild)
    }
}

#[cfg(feature = "jit")]
struct JitHost(emu::Emu<cpu::jit::Jit>);

#[cfg(feature = "jit")]
impl std::ops::Deref for JitHost {
    type Target = emu::Emu<cpu::jit::Jit>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

#[cfg(feature = "jit")]
impl std::ops::DerefMut for JitHost {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

#[cfg(feature = "jit")]
impl DsHost for JitHost {
    type Engine = cpu::jit::Jit;

    fn new_engine() -> Self::Engine {
        cpu::jit::Jit
    }

    fn update_input(&mut self, changes: input::Changes) {
        let lid = input::LID_CLOSED;
        self.0.press_keys(changes.pressed - lid);
        self.0.release_keys(changes.released - lid);
        // The lid's bit is set while it's closed: "releasing" it closes the lid.
        if changes.pressed.contains(lid) {
            self.0.release_keys(lid);
        } else if changes.released.contains(lid) {
            self.0.press_keys(lid);
        }
        if let Some(new_touch_pos) = changes.touch_pos {
            if let Some(touch_pos) = new_touch_pos {
                self.0.set_touch_pos(touch_pos);
            } else {
                self.0.end_touch();
            }
        }
    }

    fn poll_agent(&mut self) -> bool {
        false
    }

    fn wait_for_agent(&mut self, timeout: Duration) -> bool {
        sleep(timeout)
    }

    fn framebuffer(&self) -> &Framebuffer {
        self.0.gpu.renderer_2d().framebuffer()
    }

    fn agent_paused(&self) -> bool {
        false
    }

    #[cfg(feature = "gdb-server")]
    fn restore_agent_hooks(&mut self) {}

    #[cfg(all(feature = "agent-server", feature = "gdb-server"))]
    fn take_foreign_stops(&mut self) -> Vec<agent_host::ForeignStop> {
        Vec::new()
    }

    #[cfg(feature = "agent-server")]
    fn take_state_events(&mut self) -> Vec<agent_host::StateEvent> {
        Vec::new()
    }

    #[cfg(feature = "agent-server")]
    fn set_control(&mut self, _control: agent_host::Control) {}

    #[cfg(feature = "agent-server")]
    fn take_control_change(&mut self) -> Option<agent_host::Control> {
        None
    }

    #[cfg(feature = "agent-server")]
    fn take_help_request(&mut self) -> Option<String> {
        None
    }

    #[cfg(feature = "agent-server")]
    fn return_control(&mut self) -> bool {
        false
    }

    #[cfg(feature = "agent-server")]
    fn set_link(&mut self, link: Option<agent_host::Link>) {
        if link.is_some() {
            warning!(
                "Agent server unavailable",
                "The agent server requires the interpreter CPU engine; ignoring link request \
                 while JIT is enabled."
            );
        }
    }

    #[cfg(not(feature = "gdb-server"))]
    fn run_frame(&mut self) -> RunOutput {
        self.0.run()
    }

    #[cfg(feature = "gdb-server")]
    fn run_frame_with(
        &mut self,
        mut run: impl FnMut(&mut emu::Emu<Self::Engine>) -> RunOutput,
    ) -> RunOutput {
        run(&mut self.0)
    }

    fn rebuild(
        self,
        rebuild: impl FnOnce(emu::Emu<Self::Engine>) -> Option<emu::Emu<Self::Engine>>,
    ) -> Option<Self> {
        rebuild(self.0).map(JitHost)
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn run(
    LaunchData {
        mut sys_files,
        ds_slot,
        #[cfg(any(feature = "3ds", feature = "switch"))]
        non_ds_rom,
        #[cfg(feature = "dldi")]
        dldi,

        model,
        skip_firmware,
        #[cfg(feature = "jit")]
        use_jit,
        #[cfg(feature = "blood-core")]
        use_blood_core,
        #[cfg(feature = "blood-core")]
        ds_slot_rom_path,

        save_path,
        save_interval_ms,

        shared_state,
        from_ui,
        to_ui,

        audio_tx_data,
        mic_rx,
        frame_tx,

        framerate_ratio_limit,
        paused_framerate_limit,
        bench_uncapped,

        sync_to_audio,
        audio_muted,
        audio_sample_chunk_size,
        #[cfg(feature = "xq-audio")]
        audio_custom_sample_rate,
        #[cfg(feature = "xq-audio")]
        audio_channel_interp_method,

        rtc_time_offset_seconds,

        renderer_2d_is_accel,
        renderer_2d,
        renderer_3d_tx,

        #[cfg(feature = "agent-server")]
        agent,
        #[cfg(feature = "agent-server")]
        game_title,

        #[cfg(feature = "logging")]
        logger,
    }: LaunchData,
) -> triple_buffer::Sender<FrameData> {
    // dust-core can have logging enabled by another crate in the same build (such as dust-agent)
    // while this one doesn't log; its diagnostics are discarded then.
    #[cfg(all(core_log, not(feature = "logging")))]
    let logger = slog::Logger::root(slog::Discard, slog::o!());

    #[cfg(any(feature = "3ds", feature = "switch"))]
    if let Some((kind, rom_path)) = non_ds_rom {
        return run_non_ds(
            kind,
            rom_path,
            #[cfg(feature = "blood-core")]
            use_blood_core,
            shared_state,
            from_ui,
            to_ui,
            frame_tx,
            framerate_ratio_limit,
            paused_framerate_limit,
            bench_uncapped,
            #[cfg(all(feature = "blood-core", feature = "logging"))]
            logger,
        );
    }

    #[cfg(feature = "blood-core")]
    if blood_core_requested(use_blood_core) {
        if let Some(rom_path) = ds_slot_rom_path.as_deref() {
            if let Some(core) = try_load_blood_core(emu_api::ConsoleKind::Ds, rom_path) {
                return run_blood_core(
                    core,
                    shared_state,
                    from_ui,
                    to_ui,
                    frame_tx,
                    framerate_ratio_limit,
                    paused_framerate_limit,
                    bench_uncapped,
                    #[cfg(feature = "logging")]
                    logger,
                );
            }
        }
    }

    let firmware_flash = Flash::new(
        SaveContents::Existing(
            sys_files
                .firmware
                .take()
                .unwrap_or_else(|| firmware::default(model)),
        ),
        firmware::id_for_model(model),
        #[cfg(core_log)]
        logger.new(slog::o!("fw" => "")),
    )
    // NOTE: The firmware's size is checked before launch, this should never occur.
    .expect("couldn't build firmware");

    let (ds_slot_rom, ds_slot_spi) = setup_ds_slot(
        ds_slot,
        &save_path,
        #[cfg(core_log)]
        &logger,
    );

    let mut emu_builder = emu::Builder::new(
        firmware_flash,
        ds_slot_rom,
        ds_slot_spi,
        make_audio_backend(&audio_tx_data, audio_muted, sync_to_audio),
        mic_rx.map(|mic_rx| Box::new(mic_rx) as Box<dyn spi::tsc::MicBackend>),
        Box::new(rtc::Backend::new(rtc_time_offset_seconds)),
        renderer_2d,
        renderer_3d_tx,
        #[cfg(feature = "dldi")]
        dldi.map(|dldi| {
            Box::new(dldi::FsProvider::new(dldi.root_path, dldi.skip_path))
                as Box<dyn dust_core::dldi::Provider>
        }),
        #[cfg(not(feature = "dldi"))]
        None,
        #[cfg(core_log)]
        logger.clone(),
    );

    emu_builder.arm7_bios.clone_from(&sys_files.arm7_bios);
    emu_builder.arm9_bios.clone_from(&sys_files.arm9_bios);

    emu_builder.model = model;
    emu_builder.direct_boot = skip_firmware;
    // TODO: Set batch_duration and first_launch?
    emu_builder.audio_sample_chunk_size = audio_sample_chunk_size;
    #[cfg(feature = "xq-audio")]
    {
        emu_builder.audio_custom_sample_rate = audio_custom_sample_rate;
        emu_builder.audio_channel_interp_method = audio_channel_interp_method;
    }

    let output = Rc::new(RefCell::new(Output::new(
        frame_tx,
        renderer_2d_is_accel,
        framerate_ratio_limit.map(|value| FRAME_BASE_INTERVAL.div_f32(value)),
        bench_uncapped,
    )));
    // Messages an agent step took from the channel to look for input and stops; handled first.
    let deferred_messages = Rc::new(RefCell::new(VecDeque::new()));
    #[cfg(feature = "gdb-server")]
    let gdb_server: Rc<RefCell<Option<gdb_server::GdbServer>>> = Rc::new(RefCell::new(None));

    #[cfg(feature = "jit")]
    let use_jit = {
        #[cfg(feature = "agent-server")]
        if use_jit && agent.is_some() {
            warning!(
                "JIT disabled",
                "The agent server requires the interpreter CPU engine; falling back to the \
                 interpreter."
            );
            false
        } else {
            use_jit
        }
        #[cfg(not(feature = "agent-server"))]
        use_jit
    };

    #[cfg(feature = "jit")]
    if use_jit {
        let Some(emu) = build_emu(emu_builder, cpu::jit::Jit) else {
            return output.borrow_mut().take_frame_tx();
        };
        return run_ds_loop(
            JitHost(emu),
            sys_files,
            model,
            skip_firmware,
            save_path,
            save_interval_ms,
            shared_state,
            from_ui,
            to_ui,
            output,
            deferred_messages,
            #[cfg(feature = "gdb-server")]
            gdb_server,
            audio_tx_data,
            paused_framerate_limit,
            sync_to_audio,
            audio_muted,
            rtc_time_offset_seconds,
            #[cfg(any(feature = "logging", core_log))]
            logger,
        );
    }

    let Some(emu) = build_emu(emu_builder, Interpreter) else {
        return output.borrow_mut().take_frame_tx();
    };
    let emu = Host::new(
        emu,
        #[cfg(feature = "agent-server")]
        game_title,
        #[cfg(feature = "agent-server")]
        agent,
        #[cfg(feature = "agent-server")]
        to_ui.clone(),
        #[cfg(feature = "agent-server")]
        agent_host::GuiStepHost {
            output: Rc::clone(&output),
            from_ui: from_ui.clone(),
            deferred_messages: Rc::clone(&deferred_messages),
            stopping: false,
            #[cfg(feature = "gdb-server")]
            gdb_server: Rc::clone(&gdb_server),
        },
    );

    run_ds_loop(
        emu,
        sys_files,
        model,
        skip_firmware,
        save_path,
        save_interval_ms,
        shared_state,
        from_ui,
        to_ui,
        output,
        deferred_messages,
        #[cfg(feature = "gdb-server")]
        gdb_server,
        audio_tx_data,
        paused_framerate_limit,
        sync_to_audio,
        audio_muted,
        rtc_time_offset_seconds,
        #[cfg(any(feature = "logging", core_log))]
        logger,
    )
}

#[allow(clippy::too_many_arguments)]
fn run_ds_loop<H: DsHost>(
    mut emu: H,
    sys_files: SysFiles,
    model: Model,
    skip_firmware: bool,
    mut save_path: Option<PathBuf>,
    save_interval_ms: f32,
    shared_state: Arc<SharedState>,
    from_ui: crossbeam_channel::Receiver<Message>,
    to_ui: crossbeam_channel::Sender<Notification>,
    output: Rc<RefCell<Output>>,
    deferred_messages: Rc<RefCell<VecDeque<Message>>>,
    #[cfg(feature = "gdb-server")] gdb_server: Rc<RefCell<Option<gdb_server::GdbServer>>>,
    audio_tx_data: Option<audio::output::SenderData>,
    paused_framerate_limit: f32,
    mut sync_to_audio: bool,
    mut audio_muted: bool,
    mut rtc_time_offset_seconds: i64,
    #[cfg(any(feature = "logging", core_log))] logger: slog::Logger,
) -> triple_buffer::Sender<FrameData> {
    macro_rules! notif {
        ($value: expr) => {
            to_ui
                .send($value)
                .expect("couldn't send notification to UI thread");
        };
    }

    let mut paused_frame_interval = Duration::from_secs(1).div_f32(paused_framerate_limit);
    let mut bench_frame: u64 = 0u64;

    let mut save_interval = Duration::from_secs_f32(save_interval_ms);
    let mut last_save_flush_time = Instant::now();

    #[cfg(feature = "debug-views")]
    let mut debug_views = debug_views::EmuState::new();

    macro_rules! save {
        () => {
            if let Some(save_path) = &save_path {
                if emu.ds_slot.spi.contents_dirty()
                    && save_path
                        .parent()
                        .map(|parent| fs::create_dir_all(parent).is_ok())
                        .unwrap_or(true)
                    && fs::write(save_path, emu.ds_slot.spi.contents()).is_ok()
                {
                    emu.ds_slot.spi.mark_contents_flushed();
                }
            }
        };
    }

    'run_loop: loop {
        let mut reset_triggered = false;

        let deferred: Vec<_> = deferred_messages.borrow_mut().drain(..).collect();
        for message in deferred.into_iter().chain(from_ui.try_iter()) {
            match message {
                Message::UpdateInput(changes) => {
                    emu.update_input(changes);
                }

                #[cfg(feature = "debug-views")]
                Message::DebugViews(message) => {
                    debug_views.handle_message(&mut *emu, message, &to_ui);
                }

                Message::Reset => {
                    reset_triggered = true;
                }

                Message::Stop => {
                    break 'run_loop;
                }

                Message::CreateSavestate { name, include_save } => {
                    let mut contents = Vec::new();
                    if PersistentWriteSavestate::new(&mut contents)
                        .store(&mut *emu)
                        .is_ok()
                    {
                        notif!(Notification::SavestateCreated(
                            name,
                            Savestate {
                                contents,
                                save: if include_save {
                                    let spi_contents = emu.ds_slot.spi.contents();
                                    let mut save = BoxedByteSlice::new_zeroed(spi_contents.len());
                                    save.copy_from_slice(spi_contents);
                                    Some(save)
                                } else {
                                    None
                                },
                                framebuffer: unsafe {
                                    if output.borrow().renderer_2d_is_accel {
                                        // TODO: Capture the framebuffer on the UI thread
                                        Box::new_zeroed().assume_init()
                                    } else {
                                        let mut framebuffer = Box::<Framebuffer>::new_uninit();
                                        framebuffer.as_mut_ptr().copy_from_nonoverlapping(
                                            emu.gpu.renderer_2d().framebuffer(),
                                            1,
                                        );
                                        framebuffer.assume_init()
                                    }
                                },
                            }
                        ));
                    } else {
                        notif!(Notification::SavestateFailed(name));
                    }
                }

                Message::ApplySavestate(savestate) => {
                    if PersistentReadSavestate::new(&savestate.contents)
                        .and_then(|mut savestate| savestate.load_into(&mut *emu).map_err(drop))
                        .is_ok()
                    {
                        if let Some(save) = savestate.save {
                            emu.ds_slot
                                .spi
                                .reload_contents(SaveReloadContents::Existing(save));
                        }
                    } else {
                        warning!(
                            "Savestate error",
                            "Couldn't apply savestate (it may be incompatible with the current configuration or emulator version)."
                        );
                    }
                }

                Message::UpdateSavePath(SavePathUpdate {
                    new,
                    new_prev,
                    reload,
                    reset,
                }) => {
                    save!();
                    last_save_flush_time = Instant::now();

                    if let Some((prev, new_prev)) = save_path.as_ref().zip(new_prev) {
                        if let Some(new_prev) = new_prev {
                            if new_prev != *prev {
                                let _ = fs::rename(prev, new_prev);
                            }
                        } else {
                            let _ = fs::remove_file(prev);
                        }
                    }
                    save_path = new;

                    if reload {
                        if let Some(save_path) = save_path.as_ref() {
                            let save_contents = match read_save_file_contents(save_path) {
                                Ok(contents) => match contents {
                                    Some(contents) => SaveReloadContents::Existing(contents),
                                    None => SaveReloadContents::New,
                                },
                                Err(err) => {
                                    error!("Save file error", "Couldn't read save file: {err}");
                                    SaveReloadContents::New
                                }
                            };
                            emu.ds_slot.spi.reload_contents(save_contents);
                        }
                    }

                    if reset {
                        reset_triggered = true;
                    }
                }

                Message::UpdateSaveIntervalMs(value) => {
                    save_interval = Duration::from_secs_f32(value);
                }

                Message::UpdateRtcTimeOffsetSeconds(value) => {
                    rtc_time_offset_seconds = value;
                    emu.rtc
                        .backend
                        .as_any_mut()
                        .downcast_mut::<rtc::Backend>()
                        .unwrap()
                        .set_time_offset_seconds(value);
                }

                Message::UpdateRenderers {
                    renderer_2d_is_accel: new_renderer_2d_is_accel,
                    renderer_2d,
                    renderer_3d_tx,
                } => {
                    output.borrow_mut().renderer_2d_is_accel = new_renderer_2d_is_accel;
                    let emu = &mut *emu;
                    emu.gpu.engine_3d.set_renderer_tx(renderer_3d_tx);
                    emu.gpu.set_renderer_2d(renderer_2d, &mut emu.arm9);
                }

                Message::UpdateFramerateLimit(value) => {
                    output.borrow_mut().frame_interval =
                        value.map(|value| FRAME_BASE_INTERVAL.div_f32(value));
                }

                Message::UpdatePausedFramerateLimit(value) => {
                    paused_frame_interval = Duration::from_secs(1).div_f32(value);
                }

                Message::UpdateSyncToAudio(value) => {
                    sync_to_audio = value;
                    emu.audio.backend =
                        make_audio_backend(&audio_tx_data, audio_muted, sync_to_audio);
                }

                Message::UpdateAudioMuted(value) => {
                    audio_muted = value;
                    emu.audio.backend =
                        make_audio_backend(&audio_tx_data, audio_muted, sync_to_audio);
                }

                Message::UpdateAudioSampleChunkSize(value) => {
                    emu.audio.sample_chunk_size = value;
                }

                #[cfg(feature = "xq-audio")]
                Message::UpdateAudioCustomSampleRate(value) => {
                    Audio::set_custom_sample_rate(&mut *emu, value);
                }

                #[cfg(feature = "xq-audio")]
                Message::UpdateAudioChannelInterpMethod(value) => {
                    emu.audio.set_channel_interp_method(value);
                }

                Message::ToggleAudioInput(mic_rx) => {
                    emu.spi.tsc.mic_data =
                        mic_rx.map(|mic_rx| spi::tsc::MicData::new(Box::new(mic_rx)));
                }

                #[cfg(feature = "logging")]
                Message::UpdateLogger(_logger) => {
                    // TODO
                }

                #[cfg(feature = "agent-server")]
                Message::UpdateAgentControl(control) => {
                    emu.set_control(control);
                }

                #[cfg(feature = "agent-server")]
                Message::ReturnControlToAgent => {
                    if emu.return_control() {
                        notif!(Notification::AgentControlReturned);
                    }
                }

                #[cfg(feature = "agent-server")]
                Message::LinkAgent(link) => {
                    emu.set_link(link);
                }

                #[cfg(feature = "gdb-server")]
                Message::ToggleGdbServer(addr) => {
                    let mut gdb_server = gdb_server.borrow_mut();
                    let mut enabled = addr.is_some();
                    if gdb_server.is_some() != enabled {
                        if let Some(addr) = addr {
                            match gdb_server::GdbServer::new(
                                addr,
                                #[cfg(feature = "logging")]
                                logger.new(slog::o!("gdb" => "")),
                            ) {
                                Ok(server) => {
                                    *gdb_server = Some(server);
                                }
                                Err(err) => {
                                    error!(
                                        "GDB server not started",
                                        "Couldn't start GDB server: {err}"
                                    );
                                    enabled = false;
                                }
                            }
                        } else {
                            gdb_server.take().unwrap().detach(&mut *emu);
                            emu.restore_agent_hooks();
                        }
                        shared_state
                            .gdb_server_active
                            .store(enabled, Ordering::Relaxed);
                    }
                }
            }
        }

        let mut playing = true;

        #[cfg(feature = "gdb-server")]
        if let Some(gdb_server) = &mut *gdb_server.borrow_mut() {
            reset_triggered |= gdb_server.poll(&mut *emu) == gdb_server::EmuControlFlow::Reset;
            playing &= gdb_server.is_running();
            if std::mem::take(&mut gdb_server.detached) {
                emu.restore_agent_hooks();
            }
        }

        // Agent calls run here, between frames; one that resets stops the polling until the
        // emulator is rebuilt below.
        reset_triggered |= emu.poll_agent();
        playing &= !emu.agent_paused();
        #[cfg(feature = "agent-server")]
        {
            if let Some(reason) = emu.take_help_request() {
                notif!(Notification::AgentHelpRequested(reason));
            }
            if let Some(control) = emu.take_control_change() {
                notif!(Notification::AgentControlChanged(control));
            }
            let state_events = emu.take_state_events();
            if !state_events.is_empty() {
                notif!(Notification::AgentStates(state_events));
            }
        }

        if reset_triggered {
            let rebuilt = emu.rebuild(|emu| {
                #[cfg(feature = "xq-audio")]
                let audio_custom_sample_rate = emu.audio.custom_sample_rate();
                #[cfg(feature = "xq-audio")]
                let audio_channel_interp_method = emu.audio.channel_interp_method();

                let (renderer_2d, renderer_3d_tx) = emu.gpu.into_renderers();

                let mut emu_builder = emu::Builder::new(
                    emu.spi.firmware.reset(),
                    emu.ds_slot.rom.into_contents(),
                    emu.ds_slot.spi.reset(),
                    emu.audio.backend,
                    emu.spi.tsc.mic_data.map(|mic_data| mic_data.backend),
                    emu.rtc.backend,
                    renderer_2d,
                    renderer_3d_tx,
                    emu.dldi.map(|dldi| dldi.into_provider()),
                    #[cfg(core_log)]
                    logger.clone(),
                );

                emu_builder.arm7_bios.clone_from(&sys_files.arm7_bios);
                emu_builder.arm9_bios.clone_from(&sys_files.arm9_bios);

                emu_builder.model = model;
                emu_builder.direct_boot = skip_firmware;
                // TODO: Set batch_duration and first_launch?
                emu_builder.audio_sample_chunk_size = emu.audio.sample_chunk_size;
                #[cfg(feature = "xq-audio")]
                {
                    emu_builder.audio_custom_sample_rate = audio_custom_sample_rate;
                    emu_builder.audio_channel_interp_method = audio_channel_interp_method;
                }

                build_emu(emu_builder, H::new_engine())
            });
            if let Some(rebuilt) = rebuilt {
                emu = rebuilt;
            } else {
                return output.borrow_mut().take_frame_tx();
            };
        }

        playing &= shared_state.playing.load(Ordering::Relaxed);

        if playing {
            if output.borrow().bench_uncapped {
                emu.update_input(bench_input_changes(bench_frame));
                bench_frame += 1;
            }
            #[cfg(not(feature = "gdb-server"))]
            let run_output = emu.run_frame();
            #[cfg(feature = "gdb-server")]
            let run_output = emu.run_frame_with(|emu| {
                let mut run_forever = [0; 2];
                emu.run_with_cycles(if let Some(gdb_server) = &mut *gdb_server.borrow_mut() {
                    &mut gdb_server.remaining_step_cycles
                } else {
                    &mut run_forever
                })
            });
            // Hits at the GDB server's breakpoints and watchpoints, which the agent session's
            // hooks catch.
            #[cfg(all(feature = "gdb-server", feature = "agent-server"))]
            for stop in emu.take_foreign_stops() {
                if let Some(gdb_server) = &mut *gdb_server.borrow_mut() {
                    gdb_server.foreign_stop(&mut *emu, stop);
                }
            }
            match run_output {
                RunOutput::FrameFinished => {}
                RunOutput::Shutdown => {
                    notif!(Notification::Stopped);
                    playing = false;
                    #[cfg(feature = "gdb-server")]
                    if let Some(gdb_server) = &mut *gdb_server.borrow_mut() {
                        gdb_server.emu_shutdown();
                    }
                }
                // Debugger hooks can be on from the GDB server, the agent server or another crate in
                // the same build (see build.rs); only the GDB server needs to act on them.
                #[cfg(core_debugger_hooks)]
                RunOutput::StoppedByDebugHook => {}
                #[cfg(core_debugger_hooks)]
                #[allow(unused_variables)]
                RunOutput::CyclesOver(core_mask) => {
                    #[cfg(feature = "gdb-server")]
                    if let Some(gdb_server) = &mut *gdb_server.borrow_mut() {
                        gdb_server.cycles_over(&mut *emu, core_mask);
                    }
                }
            }
        }

        {
            let mut output = output.borrow_mut();
            if !playing || output.should_present() {
                let renderer_2d_is_accel = output.renderer_2d_is_accel;
                let frame = output.frame();
                if !renderer_2d_is_accel {
                    frame.copy_from_ds_framebuffer(emu.framebuffer());
                }
                #[cfg(feature = "debug-views")]
                debug_views.update(&mut *emu, &mut frame.debug, &to_ui);
                output.finish_frame();
            } else {
                output.record_skipped_frame();
            }
        }

        let now = Instant::now();
        if now - last_save_flush_time >= save_interval {
            last_save_flush_time = now;
            save!();
        }

        let new_rtc_time_offset_seconds = emu
            .rtc
            .backend
            .as_any()
            .downcast_ref::<rtc::Backend>()
            .unwrap()
            .time_offset_seconds();
        if new_rtc_time_offset_seconds != rtc_time_offset_seconds {
            rtc_time_offset_seconds = new_rtc_time_offset_seconds;
            notif!(Notification::RtcTimeOffsetSecondsUpdated(
                new_rtc_time_offset_seconds,
            ));
        }

        let interval = if playing {
            output.borrow().frame_interval
        } else {
            Some(paused_frame_interval)
        };
        let woke = Output::pace(&output, interval, |wait| {
            if playing {
                sleep(wait)
            } else {
                // While paused, agent calls are answered as they arrive; after one, the loop runs
                // again right away to show its effects (and run any reset it asked for).
                emu.wait_for_agent(wait)
            }
        });
        if woke {
            continue 'run_loop;
        }
    }

    save!();

    let frame_tx = output.borrow_mut().take_frame_tx();
    frame_tx
}

#[cfg(any(feature = "3ds", feature = "switch", feature = "blood-core"))]
fn apply_input_changes(
    kind: emu_api::ConsoleKind,
    input_state: &mut emu_api::InputState,
    changes: input::Changes,
) {
    use dust_core::emu::input::Keys;
    use emu_api::{Buttons, TouchPoint};
    let map_keys = |k: Keys, buttons: &mut Buttons, set: bool| {
        let pairs = [
            (Keys::A, Buttons::A),
            (Keys::B, Buttons::B),
            (Keys::X, Buttons::X),
            (Keys::Y, Buttons::Y),
            (Keys::L, Buttons::L),
            (Keys::R, Buttons::R),
            (Keys::UP, Buttons::UP),
            (Keys::DOWN, Buttons::DOWN),
            (Keys::LEFT, Buttons::LEFT),
            (Keys::RIGHT, Buttons::RIGHT),
            (Keys::START, Buttons::START),
            (Keys::SELECT, Buttons::SELECT),
        ];
        for (dk, bk) in pairs {
            if k.contains(dk) {
                buttons.set(bk, set);
            }
        }
    };
    map_keys(changes.pressed, &mut input_state.buttons, true);
    map_keys(changes.released, &mut input_state.buttons, false);
    if let Some(tp) = changes.touch_pos {
        let (touch_w, touch_h) = match kind {
            emu_api::ConsoleKind::Ds => (256u32, 192u32),
            _ => (320u32, 240u32),
        };
        input_state.touch = tp.map(|[x, y]| TouchPoint {
            x: ((x as u32 * touch_w) / 4096).min(touch_w - 1) as u16,
            y: ((y as u32 * touch_h) / 3072).min(touch_h - 1) as u16,
        });
    }
}

#[cfg(feature = "blood-core")]
fn blood_core_requested(use_blood_core: bool) -> bool {
    use_blood_core || std::env::var("DUST_BACKEND").as_deref() == Ok("blood")
}

#[cfg(feature = "blood-core")]
fn try_load_blood_core(
    kind: emu_api::ConsoleKind,
    rom_path: &std::path::Path,
) -> Option<emu_api::BloodConsoleCore> {
    let rom_bytes = match fs::read(rom_path) {
        Ok(bytes) => bytes,
        Err(err) => {
            warning!(
                "Blood core fallback",
                "Couldn't read {} ROM `{}` for Blood core ({err}); falling back to Rust core.",
                kind.display_name(),
                rom_path.display()
            );
            return None;
        }
    };
    match emu_api::BloodConsoleCore::from_env(kind, &rom_bytes) {
        Ok(core) => Some(core),
        Err(err) => {
            warning!(
                "Blood core fallback",
                "Couldn't load Blood core for {} ({err}); falling back to Rust core.",
                kind.display_name()
            );
            None
        }
    }
}

#[cfg(feature = "blood-core")]
#[allow(clippy::too_many_arguments)]
fn run_blood_core(
    mut core: emu_api::BloodConsoleCore,
    shared_state: Arc<SharedState>,
    from_ui: crossbeam_channel::Receiver<Message>,
    to_ui: crossbeam_channel::Sender<Notification>,
    frame_tx: triple_buffer::Sender<FrameData>,
    framerate_ratio_limit: Option<f32>,
    paused_framerate_limit: f32,
    bench_uncapped: bool,
    #[cfg(feature = "logging")] logger: slog::Logger,
) -> triple_buffer::Sender<FrameData> {
    use emu_api::ConsoleCore;

    let kind = core.console_kind();
    let mut input_state = emu_api::InputState::default();
    let output = Rc::new(RefCell::new(Output::new(
        frame_tx,
        false,
        framerate_ratio_limit.map(|value| FRAME_BASE_INTERVAL.div_f32(value)),
        bench_uncapped,
    )));
    let mut paused_frame_interval = Duration::from_secs(1).div_f32(paused_framerate_limit);
    let mut bench_frame: u64 = 0u64;
    let mut last_gpu_replay: Option<crate::blood_gpu::BloodGpuReplayPass> = None;

    'run_loop: loop {
        for message in from_ui.try_iter() {
            match message {
                Message::Stop => break 'run_loop,
                Message::UpdateInput(changes) => {
                    apply_input_changes(kind, &mut input_state, changes);
                    core.set_input(&input_state);
                }
                Message::Reset => {
                    if let Err(err) = core.reset() {
                        warning!(
                            "Blood core reset error",
                            "Failed to reset {} Blood core: {err}",
                            kind.display_name()
                        );
                    }
                    last_gpu_replay = None;
                }
                Message::UpdateFramerateLimit(value) => {
                    output.borrow_mut().frame_interval =
                        value.map(|value| FRAME_BASE_INTERVAL.div_f32(value));
                }
                Message::UpdatePausedFramerateLimit(value) => {
                    paused_frame_interval = Duration::from_secs(1).div_f32(value);
                }
                _ => {}
            }
        }

        let mut playing = shared_state.playing.load(Ordering::Relaxed);
        let mut output_ref = output.borrow_mut();
        if playing {
            if output_ref.bench_uncapped {
                let changes = bench_input_changes(bench_frame);
                apply_input_changes(kind, &mut input_state, changes);
                core.set_input(&input_state);
                bench_frame += 1;
            }
            let layout = core.screen_layout();
            let frame = output_ref.frame();
            if frame.fb.layout != layout {
                frame.fb.resize(layout);
            }
            let outcome = core.run_frame(&mut frame.fb);
            if let Some(gpu_bytes) = core.read_gpu_cmd_frame() {
                if let Some(summary) = crate::blood_gpu::replay_frame_summary(&gpu_bytes) {
                    let is_new_interval_frame = summary.frame_index % 60 == 0
                        && last_gpu_replay
                            .as_ref()
                            .map_or(true, |prev| prev.frame_index != summary.frame_index);
                    if is_new_interval_frame {
                        #[cfg(feature = "logging")]
                        slog::debug!(
                            logger,
                            "Blood GPU replay frame";
                            "console" => kind.display_name(),
                            "frame" => summary.frame_index,
                            "width" => summary.width,
                            "height" => summary.height,
                            "draws" => summary.draw_calls.len(),
                            "vertices" => summary.total_vertices,
                            "shader_switches" => summary.shader_switches,
                            "presents" => summary.present_count,
                        );
                    }
                    last_gpu_replay = Some(summary);
                }
            }
            match outcome {
                Ok(emu_api::FrameOutcome::Shutdown) => {
                    let _ = to_ui.send(Notification::Stopped);
                    playing = false;
                }
                Ok(emu_api::FrameOutcome::Finished) => {}
                Err(err) => {
                    error!(
                        "Blood core runtime error",
                        "{} Blood core failed during run_frame: {err}",
                        kind.display_name()
                    );
                    let _ = to_ui.send(Notification::Stopped);
                    playing = false;
                }
            }
            output_ref.finish_frame();
        } else {
            output_ref.finish_frame();
        }
        drop(output_ref);

        let interval = if playing {
            output.borrow().frame_interval
        } else {
            Some(paused_frame_interval)
        };
        Output::pace(&output, interval, sleep);
    }

    let frame_tx = output.borrow_mut().take_frame_tx();
    frame_tx
}

#[cfg(any(feature = "3ds", feature = "switch"))]
#[allow(clippy::too_many_arguments)]
fn run_non_ds(
    kind: emu_api::ConsoleKind,
    rom_path: PathBuf,
    #[cfg(feature = "blood-core")] use_blood_core: bool,
    shared_state: Arc<SharedState>,
    from_ui: crossbeam_channel::Receiver<Message>,
    to_ui: crossbeam_channel::Sender<Notification>,
    frame_tx: triple_buffer::Sender<FrameData>,
    framerate_ratio_limit: Option<f32>,
    paused_framerate_limit: f32,
    bench_uncapped: bool,
    #[cfg(all(feature = "blood-core", feature = "logging"))] logger: slog::Logger,
) -> triple_buffer::Sender<FrameData> {
    #[cfg(feature = "blood-core")]
    if blood_core_requested(use_blood_core) {
        if let Some(core) = try_load_blood_core(kind, &rom_path) {
            return run_blood_core(
                core,
                shared_state,
                from_ui,
                to_ui,
                frame_tx,
                framerate_ratio_limit,
                paused_framerate_limit,
                #[cfg(feature = "logging")]
                logger,
            );
        }
    }

    let metadata = emu_api::parse_rom_metadata(&rom_path);
    let mut backend = match kind {
        #[cfg(feature = "3ds")]
        emu_api::ConsoleKind::Ctr => {
            match dust_3ds::CtrCore::from_path(&rom_path, dust_3ds::CtrConfig::default()) {
                Ok(core) => ConsoleBackend::Ctr(Box::new(core)),
                Err(err) => {
                    error!("3DS ROM load error", "Failed to load 3DS ROM: {err}");
                    let _ = to_ui.send(Notification::Stopped);
                    ConsoleBackend::Ctr(Box::new(StubConsoleCore::new(kind, metadata)))
                }
            }
        }
        #[cfg(feature = "switch")]
        emu_api::ConsoleKind::Nx => {
            match dust_switch::NxCore::from_path(&rom_path, dust_switch::NxConfig::default()) {
                Ok(core) => ConsoleBackend::Nx(Box::new(core)),
                Err(err) => {
                    error!("Switch ROM load error", "Failed to load Switch ROM: {err}");
                    let _ = to_ui.send(Notification::Stopped);
                    ConsoleBackend::Nx(Box::new(StubConsoleCore::new(kind, metadata)))
                }
            }
        }
        _ => unreachable!("run_non_ds called for disabled or DS console"),
    };
    let mut input_state = emu_api::InputState::default();
    let output = Rc::new(RefCell::new(Output::new(
        frame_tx,
        false,
        framerate_ratio_limit.map(|value| FRAME_BASE_INTERVAL.div_f32(value)),
        bench_uncapped,
    )));
    let mut paused_frame_interval = Duration::from_secs(1).div_f32(paused_framerate_limit);

    'run_loop: loop {
        for message in from_ui.try_iter() {
            match message {
                Message::Stop => break 'run_loop,
                Message::UpdateInput(changes) => {
                    apply_input_changes(kind, &mut input_state, changes);
                    match &mut backend {
                        #[cfg(feature = "3ds")]
                        ConsoleBackend::Ctr(core) => core.set_input(&input_state),
                        #[cfg(feature = "switch")]
                        ConsoleBackend::Nx(core) => core.set_input(&input_state),
                        ConsoleBackend::Ds(_) => {}
                    }
                }
                Message::Reset => match &mut backend {
                    #[cfg(feature = "3ds")]
                    ConsoleBackend::Ctr(core) => {
                        let _ = core.reset();
                    }
                    #[cfg(feature = "switch")]
                    ConsoleBackend::Nx(core) => {
                        let _ = core.reset();
                    }
                    ConsoleBackend::Ds(_) => {}
                },
                Message::UpdateFramerateLimit(value) => {
                    output.borrow_mut().frame_interval =
                        value.map(|value| FRAME_BASE_INTERVAL.div_f32(value));
                }
                Message::UpdatePausedFramerateLimit(value) => {
                    paused_frame_interval = Duration::from_secs(1).div_f32(value);
                }
                _ => {}
            }
        }

        let mut playing = shared_state.playing.load(Ordering::Relaxed);
        let mut output_ref = output.borrow_mut();
        if playing {
            let frame = output_ref.frame();
            let outcome = match &mut backend {
                #[cfg(feature = "3ds")]
                ConsoleBackend::Ctr(core) => core.run_frame(&mut frame.fb),
                #[cfg(feature = "switch")]
                ConsoleBackend::Nx(core) => core.run_frame(&mut frame.fb),
                ConsoleBackend::Ds(_) => Ok(emu_api::FrameOutcome::Finished),
            };
            if matches!(outcome, Ok(emu_api::FrameOutcome::Shutdown)) {
                let _ = to_ui.send(Notification::Stopped);
                playing = false;
            }
            output_ref.finish_frame();
        } else {
            output_ref.finish_frame();
        }
        drop(output_ref);

        let interval = if playing {
            output.borrow().frame_interval
        } else {
            Some(paused_frame_interval)
        };
        Output::pace(&output, interval, sleep);
    }

    let frame_tx = output.borrow_mut().take_frame_tx();
    frame_tx
}
