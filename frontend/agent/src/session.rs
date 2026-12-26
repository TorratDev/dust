use crate::{
    breakpoints::Hooks,
    handoff::Handoff,
    memory::{self, Cpu, Regs, WatchChange, Watches},
    observe::{
        self, Instruction, LogCapture, LogEntry, LogLevel, LogSubscriber, MemoryRegion, Stats,
        StatsTracker, StatsTx,
    },
    rtc,
    scenario::ScenarioState,
    soft_renderer_3d, states, Keys,
};
use chrono::{DateTime, NaiveDateTime};
use dust_core::{
    audio::DummyBackend as DummyAudioBackend,
    cpu::{arm7, arm9, interpreter::Interpreter},
    ds_slot::{self, rom::header::Header},
    emu::{self, RunOutput},
    flash::Flash,
    gpu::{engine_2d, engine_3d, Framebuffer},
    spi::firmware,
    utils::{zeroed_box, BoxedByteSlice, Bytes},
    Model, SaveContents,
};
use emu_api::{Buttons as ConsoleButtons, ConsoleCore, ConsoleKind, FrameBuffer, ScreenLayout, Stick};
use std::{
    fmt, fs, io,
    path::PathBuf,
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

/// Options for [`Session::new`].
#[derive(Clone, Debug, Default)]
pub struct SessionOptions {
    /// Target console; `None` auto-detects from the ROM header and file extension.
    pub console: Option<ConsoleKind>,
    /// Firmware dump. Without one, dust's built-in default firmware is used. The boot seed of many
    /// games comes from the firmware MAC, so pass the same dump as other emulators to match them.
    pub firmware: Option<PathBuf>,
    /// ARM7 BIOS dump. Booting through the firmware needs both BIOS files; without them the ROM is
    /// booted directly.
    pub arm7_bios: Option<PathBuf>,
    /// ARM9 BIOS dump, see `arm7_bios`.
    pub arm9_bios: Option<PathBuf>,
    /// Fixed RTC time (Unix seconds, read as UTC wall-clock time). The clock does not advance, so
    /// runs are reproducible. `None` follows the host's local clock.
    pub rtc_unix_time: Option<i64>,
    /// Cartridge save (raw `.sav` or DeSmuME `.dsv`); its size sets the save type. Without one the
    /// cartridge has no save memory until [`Session::import_save`].
    pub save: Option<PathBuf>,
}

/// Who controls the emulator's input: agent input comes from [`Session::hold`] and friends, human
/// input from a host's [`Session::set_human_input`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Control {
    /// Only agent input.
    #[default]
    Agent,
    /// Only human input.
    Human,
    /// Both: held buttons are merged, and an agent touch wins over a human one.
    Shared,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    /// Frames emulated since the session was created or last reset.
    pub frame: u64,
    pub game_title: String,
    pub paused: bool,
    pub control: Control,
    pub console: ConsoleKind,
    pub screen_width: u32,
    pub screen_height: u32,
}

/// Result of [`Session::step`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepResult {
    pub status: Status,
    /// Watched ranges that changed since the previous step (writes made in between included).
    pub changes: Vec<WatchChange>,
}

#[derive(Debug)]
pub enum Error {
    Io {
        path: PathBuf,
        err: io::Error,
    },
    InvalidFirmware(String),
    InvalidBios(String),
    InvalidRtcTime(i64),
    InvalidRom(String),
    /// A touch position outside the 256x192 bottom screen.
    InvalidTouch {
        x: u16,
        y: u16,
    },
    /// The emulated system powered off; reset the session to continue.
    Shutdown,
    /// A bad memory/register request (size, register index, watch id).
    InvalidArgument(String),
    /// No breakpoint or watchpoint with this id.
    NoSuchHook(u32),
    InvalidHook(String),
    /// Emulation can't be advanced or reset from a hook hit's handler; continue first.
    StoppedAtHook,
    /// Continue was requested while not stopped at a hook hit.
    NotStopped,
    /// Continue named a hit that isn't the current one.
    NotCurrentHit {
        requested: u64,
        current: u64,
    },
    /// The hit handler aborted the step; the emulator is left mid-frame.
    Interrupted,
    /// The host cancelled the step (see [`crate::StepHost`]), e.g. because its game was stopped.
    Cancelled,
    /// A save state that can't be loaded.
    InvalidState(String),
    /// A cartridge save that can't be used (size, missing save).
    InvalidSave(String),
    /// The cartridge has no save memory to export.
    NoSave,
    /// Human handoff and host settings need a host with a human, such as the desktop GUI.
    NoHost,
    /// A human has control after a help request; emulation can't be advanced by the agent until
    /// they hand it back.
    HumanHasControl,
    /// Control can only be handed back after a help request.
    NoHelpRequest,
    /// A scenario file that can't be used.
    InvalidScenario(String),
    /// Needs a loaded scenario (see [`Session::load_scenario`]).
    NoScenario,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io { path, err } => write!(f, "couldn't access {}: {err}", path.display()),
            Error::InvalidFirmware(msg) => write!(f, "invalid firmware: {msg}"),
            Error::InvalidBios(msg) => write!(f, "invalid BIOS: {msg}"),
            Error::InvalidRtcTime(time) => write!(f, "invalid RTC time: {time}"),
            Error::InvalidRom(msg) => write!(f, "invalid ROM: {msg}"),
            Error::InvalidTouch { x, y } => {
                write!(f, "touch position ({x}, {y}) is outside the 256x192 screen")
            }
            Error::Shutdown => f.write_str("the emulated system shut down"),
            Error::InvalidArgument(msg) => f.write_str(msg),
            Error::NoSuchHook(id) => write!(f, "no breakpoint or watchpoint with id {id}"),
            Error::InvalidHook(msg) => write!(f, "invalid hook: {msg}"),
            Error::StoppedAtHook => {
                f.write_str("stopped at a breakpoint or watchpoint; continue first")
            }
            Error::NotStopped => f.write_str("not stopped at a breakpoint or watchpoint"),
            Error::NotCurrentHit { requested, current } => write!(
                f,
                "hit {requested} isn't the current one (stopped at hit {current})"
            ),
            Error::Interrupted => f.write_str("the step was interrupted at a hook hit"),
            Error::Cancelled => f.write_str("the host cancelled the step"),
            Error::InvalidState(msg) => write!(f, "invalid state: {msg}"),
            Error::InvalidSave(msg) => write!(f, "invalid save: {msg}"),
            Error::NoSave => f.write_str(
                "the session has no cartridge save (create it with a save file or import one)",
            ),
            Error::NoHost => {
                f.write_str("needs a host with a human at the keyboard (the desktop GUI's session)")
            }
            Error::HumanHasControl => f.write_str(
                "a human has control after a help request; wait for them to hand it back",
            ),
            Error::NoHelpRequest => f.write_str("no help was requested"),
            Error::InvalidScenario(msg) => write!(f, "invalid scenario: {msg}"),
            Error::NoScenario => f.write_str("needs a loaded scenario (LoadScenario)"),
        }
    }
}

impl std::error::Error for Error {}

fn read(path: &PathBuf) -> Result<Vec<u8>, Error> {
    fs::read(path).map_err(|err| Error::Io {
        path: path.clone(),
        err,
    })
}

fn read_bios<const LEN: usize>(path: &Option<PathBuf>) -> Result<Option<Vec<u8>>, Error> {
    let Some(path) = path else {
        return Ok(None);
    };
    let bytes = read(path)?;
    if bytes.len() != LEN {
        return Err(Error::InvalidBios(format!(
            "{} is {} B, expected {LEN} B",
            path.display(),
            bytes.len()
        )));
    }
    Ok(Some(bytes))
}

fn boxed_bios<const LEN: usize>(bytes: &Option<Vec<u8>>) -> Option<Box<Bytes<LEN>>> {
    bytes.as_ref().map(|bytes| {
        let mut bios = zeroed_box::<Bytes<LEN>>();
        bios.copy_from_slice(bytes);
        bios
    })
}

fn boxed_slice(bytes: &[u8], len: usize) -> BoxedByteSlice {
    let mut slice = BoxedByteSlice::new_zeroed(len);
    slice[..bytes.len()].copy_from_slice(bytes);
    slice
}

/// Everything needed to (re)build the emulator, loaded once from disk.
pub(crate) struct Inputs {
    rom: Vec<u8>,
    firmware: Option<Vec<u8>>,
    arm7_bios: Option<Vec<u8>>,
    arm9_bios: Option<Vec<u8>>,
    model: Model,
    rtc_base: Option<NaiveDateTime>,
    /// Cartridge save the emulator is (re)built with.
    pub(crate) save: Option<BoxedByteSlice>,
}

impl Inputs {
    fn load(rom: &PathBuf, opts: &SessionOptions) -> Result<Self, Error> {
        let rom = read(rom)?;
        if rom.len() < 0x200 {
            return Err(Error::InvalidRom(format!(
                "{} B is too small for a DS ROM",
                rom.len()
            )));
        }

        let firmware = opts.firmware.as_ref().map(read).transpose()?;
        let model = match &firmware {
            Some(firmware_bytes) => {
                if !firmware::is_valid_size(firmware_bytes.len()) {
                    return Err(Error::InvalidFirmware(format!(
                        "unexpected size: {} B",
                        firmware_bytes.len()
                    )));
                }
                firmware::detect_model(firmware_bytes)
                    .map_err(|err| Error::InvalidFirmware(format!("{err:?}")))?
                    .unwrap_or_default()
            }
            None => Model::default(),
        };

        let rtc_base = opts
            .rtc_unix_time
            .map(|time| {
                DateTime::from_timestamp(time, 0)
                    .map(|date_time| date_time.naive_utc())
                    .ok_or(Error::InvalidRtcTime(time))
            })
            .transpose()?;

        Ok(Inputs {
            rom,
            firmware,
            arm7_bios: read_bios::<{ arm7::BIOS_SIZE }>(&opts.arm7_bios)?,
            arm9_bios: read_bios::<{ arm9::BIOS_SIZE }>(&opts.arm9_bios)?,
            model,
            rtc_base,
            save: opts
                .save
                .as_deref()
                .map(states::read_save_file)
                .transpose()?,
        })
    }

    fn game_title(&self) -> String {
        let header: &[u8; 0x170] = self.rom[..0x170].try_into().unwrap();
        Header::new(header)
            .game_title()
            .unwrap_or_default()
            .trim()
            .to_owned()
    }

    fn build_emu(
        &self,
        logs: &LogCapture,
        stats: &StatsTracker,
    ) -> Result<emu::Emu<Interpreter>, Error> {
        let logger = logs.logger();
        let firmware = match &self.firmware {
            Some(firmware) => boxed_slice(firmware, firmware.len()),
            None => firmware::default(self.model),
        };
        let firmware = Flash::new(
            SaveContents::Existing(firmware),
            firmware::id_for_model(self.model),
            logger.new(slog::o!("fw" => "")),
        )
        .map_err(|err| Error::InvalidFirmware(format!("{err:?}")))?;

        let rom: Box<dyn ds_slot::rom::Contents> =
            Box::new(boxed_slice(&self.rom, self.rom.len().next_power_of_two()));

        let (renderer_3d_tx, renderer_3d_rx) = soft_renderer_3d::init();
        let renderer_2d = dust_soft_2d::sync::Renderer::new(Box::new(renderer_3d_rx));

        let spi = match &self.save {
            Some(save) => states::spi_for_save(SaveContents::Existing(save.clone()), &logger)?,
            None => ds_slot::spi::Empty::new(logger.new(slog::o!("ds_spi" => "empty"))).into(),
        };

        let mut builder = emu::Builder::new(
            firmware,
            Some(rom),
            spi,
            Box::new(DummyAudioBackend),
            None,
            Box::new(rtc::Backend::new(self.rtc_base)),
            Box::new(renderer_2d) as Box<dyn engine_2d::Renderer>,
            Box::new(StatsTx::new(
                Box::new(renderer_3d_tx),
                stats.shared_3d.clone(),
            )) as Box<dyn engine_3d::RendererTx>,
            None,
            logger,
        );
        builder.arm7_bios = boxed_bios(&self.arm7_bios);
        builder.arm9_bios = boxed_bios(&self.arm9_bios);
        builder.model = self.model;
        // Booting through the firmware needs both BIOS files.
        builder.direct_boot = self.arm7_bios.is_none() || self.arm9_bios.is_none();

        builder.build(Interpreter).map_err(|err| match err {
            emu::BuildError::MissingRom => Error::InvalidRom("missing ROM".to_owned()),
            emu::BuildError::MissingSysFiles => {
                Error::InvalidBios("both BIOS files are needed to boot the firmware".to_owned())
            }
            emu::BuildError::RomCreation(ds_slot::rom::normal::CreationError::InvalidSize) => {
                Error::InvalidRom("invalid size".to_owned())
            }
            emu::BuildError::RomNeedsDecryptionButNoBiosProvided => {
                Error::InvalidRom("the ROM needs decryption, which needs the BIOS".to_owned())
            }
        })
    }
}

/// Where the emulator comes from, and so how [`Session::reset`] rebuilds it.
pub(crate) enum Source {
    /// Built by the session from files loaded once.
    Owned(Inputs),
    /// Built by the session for 3DS/Switch from ROM bytes.
    ConsoleOwned,
    /// Built and run by a host such as the desktop GUI (see [`Session::hosted`]); resets are done
    /// by the host.
    Hosted { reset_requested: bool },
}

pub(crate) enum CoreBackend {
    Ds(Box<emu::Emu<Interpreter>>),
    Console {
        core: Box<dyn ConsoleCore>,
        kind: ConsoleKind,
        last_frame: FrameBuffer,
        rom_bytes: Vec<u8>,
    },
}

#[cfg(feature = "blood-core")]
fn use_blood_backend() -> bool {
    std::env::var("DUST_BACKEND").as_deref() == Ok("blood")
}

#[cfg(not(feature = "blood-core"))]
fn use_blood_backend() -> bool {
    false
}

fn build_console_core(
    kind: ConsoleKind,
    rom_bytes: Vec<u8>,
) -> Result<(Box<dyn ConsoleCore>, FrameBuffer, String), Error> {
    #[cfg(feature = "blood-core")]
    if use_blood_backend() {
        let core = emu_api::BloodConsoleCore::from_env(kind, &rom_bytes)
            .map_err(|e| Error::InvalidRom(e.to_string()))?;
        let title = core
            .rom_metadata()
            .map(|m| m.title.clone())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| format!("{kind:?} (Blood)"));
        let fb = FrameBuffer::new(core.screen_layout());
        return Ok((Box::new(core), fb, title));
    }

    match kind {
        ConsoleKind::Ctr => {
            let core = dust_3ds::CtrCore::from_bytes(rom_bytes, dust_3ds::CtrConfig::default())
                .map_err(Error::InvalidRom)?;
            let title = core
                .rom_metadata()
                .map(|m| m.title.clone())
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| "Nintendo 3DS".to_string());
            let fb = FrameBuffer::new(core.screen_layout());
            Ok((Box::new(core), fb, title))
        }
        ConsoleKind::Nx => {
            let core = dust_switch::NxCore::from_bytes(rom_bytes, dust_switch::NxConfig::default())
                .map_err(Error::InvalidRom)?;
            let title = core
                .rom_metadata()
                .map(|m| m.title.clone())
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| "Nintendo Switch".to_string());
            let fb = FrameBuffer::new(core.screen_layout());
            Ok((Box::new(core), fb, title))
        }
        ConsoleKind::Ds => Err(Error::InvalidArgument(
            "build_console_core called for DS".into(),
        )),
    }
}

/// One emulator instance, advanced only by [`Session::step`] (and, for hosted sessions, by the
/// host's own frames).
pub struct Session {
    pub(crate) source: Source,
    pub(crate) backend: CoreBackend,
    game_title: String,
    pub(crate) frame: u64,
    paused: bool,
    pub(crate) control: Control,
    watches: Watches,
    /// Agent input, applied before every frame (see `input.rs`).
    pub(crate) keys: Keys,
    pub(crate) extra_buttons: ConsoleButtons,
    pub(crate) left_stick: Stick,
    pub(crate) right_stick: Stick,
    pub(crate) touch: Option<[u16; 2]>,
    /// Human input from a host (see `input.rs`); the touch position is in touchscreen units.
    pub(crate) human_keys: Keys,
    pub(crate) human_touch: Option<[u16; 2]>,
    /// Breakpoints and watchpoints (see `breakpoints.rs`).
    pub(crate) hooks: Hooks,
    /// Shown instead of the renderer's framebuffer until the next frame after loading a state.
    pub(crate) screen_override: Option<Box<Framebuffer>>,
    /// Diagnostics of the emulator's components. Hosted sessions' emulators log to their host
    /// instead, so this stays empty for them.
    pub(crate) logs: LogCapture,
    /// Root logger of the emulator's components.
    pub(crate) logger: slog::Logger,
    pub(crate) stats: StatsTracker,
    /// Human handoff and host settings (see `handoff.rs`).
    pub(crate) handoff: Handoff,
    /// The loaded RL scenario and its episode (see `scenario.rs`).
    pub(crate) scenario: Option<ScenarioState>,
    /// Runs and shows agent steps (see `host.rs`).
    pub(crate) step_host: Option<Box<dyn crate::StepHost>>,
    /// State files saved and states loaded, for a host (see `states.rs`).
    pub(crate) state_events: Vec<crate::StateEvent>,
}

impl Session {
    pub fn new(rom: impl Into<PathBuf>, opts: &SessionOptions) -> Result<Self, Error> {
        let rom_path = rom.into();
        let kind = opts
            .console
            .or_else(|| ConsoleKind::detect_from_path(&rom_path))
            .unwrap_or(ConsoleKind::Ds);
        if kind != ConsoleKind::Ds || use_blood_backend() {
            let rom_bytes = fs::read(&rom_path).map_err(|err| Error::Io {
                path: rom_path.clone(),
                err,
            })?;
            let (core, last_frame, title) = build_console_core(kind, rom_bytes.clone())?;
            let game_title = if title.is_empty() {
                rom_path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_owned()
            } else {
                title
            };
            let logs = LogCapture::default();
            return Ok(Session {
                source: Source::ConsoleOwned,
                backend: CoreBackend::Console {
                    core,
                    kind,
                    last_frame,
                    rom_bytes,
                },
                game_title,
                frame: 0,
                paused: false,
                control: Control::default(),
                watches: Watches::default(),
                keys: Keys::empty(),
                extra_buttons: ConsoleButtons::empty(),
                left_stick: Stick::default(),
                right_stick: Stick::default(),
                touch: None,
                human_keys: Keys::empty(),
                human_touch: None,
                hooks: Hooks::default(),
                screen_override: None,
                logger: logs.logger(),
                logs,
                stats: StatsTracker::default(),
                handoff: Handoff::default(),
                scenario: None,
                step_host: None,
                state_events: Vec::new(),
            });
        }

        let inputs = Inputs::load(&rom_path, opts)?;
        let logs = LogCapture::default();
        let stats = StatsTracker::default();
        let emu = inputs.build_emu(&logs, &stats)?;
        let game_title = inputs.game_title();
        Ok(Self::with_source(
            Source::Owned(inputs),
            emu,
            game_title,
            logs,
            stats,
        ))
    }

    pub fn console_kind(&self) -> ConsoleKind {
        match &self.backend {
            CoreBackend::Ds(_) => ConsoleKind::Ds,
            CoreBackend::Console { kind, .. } => *kind,
        }
    }

    pub(crate) fn ds_emu(&self) -> Result<&emu::Emu<Interpreter>, Error> {
        match &self.backend {
            CoreBackend::Ds(emu) => Ok(emu),
            CoreBackend::Console { .. } => Err(Error::InvalidArgument(
                "operation is only supported on DS sessions".into(),
            )),
        }
    }

    pub(crate) fn ds_emu_mut(&mut self) -> Result<&mut emu::Emu<Interpreter>, Error> {
        match &mut self.backend {
            CoreBackend::Ds(emu) => Ok(emu),
            CoreBackend::Console { .. } => Err(Error::InvalidArgument(
                "operation is only supported on DS sessions".into(),
            )),
        }
    }

    /// Wraps an emulator built and run by a host, such as the desktop GUI. The host runs its own
    /// frames through [`Session::run_host_frame`], feeds human input with
    /// [`Session::set_human_input`] and performs resets (see [`Session::reset_requested`]).
    ///
    /// The game title is read from the ROM header, as for [`Session::new`]; `fallback_title`
    /// (such as the ROM's file name) is used when there's no ROM or its header has no title.
    pub fn hosted(emu: emu::Emu<Interpreter>, fallback_title: String) -> Self {
        let game_title = rom_header_title(&emu).unwrap_or(fallback_title);
        Self::with_source(
            Source::Hosted {
                reset_requested: false,
            },
            emu,
            game_title,
            LogCapture::default(),
            StatsTracker::default(),
        )
    }

    fn with_source(
        source: Source,
        mut emu: emu::Emu<Interpreter>,
        game_title: String,
        logs: LogCapture,
        stats: StatsTracker,
    ) -> Self {
        let mut hooks = Hooks::default();
        hooks.install(&mut emu);
        Session {
            source,
            backend: CoreBackend::Ds(Box::new(emu)),
            game_title,
            frame: 0,
            paused: false,
            control: Control::default(),
            watches: Watches::default(),
            keys: Keys::empty(),
            extra_buttons: ConsoleButtons::empty(),
            left_stick: Stick::default(),
            right_stick: Stick::default(),
            touch: None,
            human_keys: Keys::empty(),
            human_touch: None,
            hooks,
            screen_override: None,
            logger: logs.logger(),
            logs,
            stats,
            handoff: Handoff::default(),
            scenario: None,
            step_host: None,
            state_events: Vec::new(),
        }
    }

    /// Emulates `frames` whole frames. Stepping works while paused: pausing only stops
    /// free-running hosts (such as the desktop GUI) from advancing on their own. Breakpoint and
    /// watchpoint hits call the hit handler mid-frame (see [`Session::set_hit_handler`]).
    pub fn step(&mut self, frames: u32) -> Result<StepResult, Error> {
        if self.handoff.is_active() {
            return Err(Error::HumanHasControl);
        }
        for _ in 0..frames {
            self.apply_input();
            self.run_frame()?;
            self.frame_finished();
            self.host_frame_finished()?;
        }
        let changes = match &mut self.backend {
            CoreBackend::Ds(emu) => self.watches.changes(emu),
            CoreBackend::Console { core, .. } => self.watches.changes_with_reader(|_cpu, addr, len| {
                core.read_memory(addr as u64, len as usize).unwrap_or_default()
            }),
        };
        Ok(StepResult {
            status: self.status(),
            changes,
        })
    }

    fn frame_finished(&mut self) {
        self.frame += 1;
        self.screen_override = None;
        self.handoff.frame_finished();
    }

    /// Runs one frame of a hosted session's own loop, applying the merged agent and human input
    /// first and handling hook hits like [`Session::step`].
    pub fn run_host_frame(&mut self) -> Result<(), Error> {
        self.apply_input();
        self.run_frame()?;
        self.frame_finished();
        Ok(())
    }

    /// Like [`Session::run_host_frame`], with the host running the emulator itself (`run` is
    /// called again after each stop at one of the session's hooks). Other outputs, such as stops
    /// at the host's own debugger hooks, are returned as they are; a frame is counted when one
    /// finishes.
    pub fn run_host_frame_with(
        &mut self,
        mut run: impl FnMut(&mut emu::Emu<Interpreter>) -> RunOutput,
    ) -> Result<RunOutput, Error> {
        self.check_not_stopped()?;
        self.apply_input();
        self.logs.frame.store(self.frame, Ordering::Relaxed);
        let mut emulation_time = Duration::ZERO;
        loop {
            let start = Instant::now();
            let output = {
                let CoreBackend::Ds(emu) = &mut self.backend else {
                    return Err(Error::InvalidArgument(
                        "run_host_frame_with is only supported on DS sessions".into(),
                    ));
                };
                run(emu)
            };
            emulation_time += start.elapsed();
            match output {
                RunOutput::StoppedByDebugHook if self.hooks.has_triggers() => {
                    self.handle_stop()?;
                    // The host's own breakpoints and watchpoints: see `take_foreign_stops`.
                    if !self.hooks.foreign.is_empty() {
                        return Ok(output);
                    }
                }
                RunOutput::FrameFinished => {
                    self.stats.record_frame(emulation_time);
                    self.frame_finished();
                    return Ok(output);
                }
                _ => return Ok(output),
            }
        }
    }

    pub fn control(&self) -> Control {
        self.control
    }

    /// Chooses whose input reaches the emulator (see [`Session::set_human_input`]). During a help
    /// request this changes the current mode only; handing control back restores the mode from
    /// before the request.
    pub fn set_control(&mut self, control: Control) {
        self.control = control;
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn pause(&mut self) {
        self.paused = true;
    }

    pub fn resume(&mut self) {
        self.paused = false;
    }

    /// Rebuilds the emulator from the same ROM and options (and the last imported save); the frame
    /// counter restarts at 0 and agent input is released.
    ///
    /// A hosted session only records the request (the frame counter and agent input are reset
    /// right away); its host rebuilds the emulator with [`Session::rebuild`] before running
    /// anything else.
    pub fn reset(&mut self) -> Result<(), Error> {
        if self.current_hit().is_some() {
            return Err(Error::StoppedAtHook);
        }
        match (&mut self.source, &mut self.backend) {
            (Source::Owned(inputs), CoreBackend::Ds(emu)) => {
                *emu = Box::new(inputs.build_emu(&self.logs, &self.stats)?);
                self.hooks.install(emu);
            }
            (
                Source::ConsoleOwned,
                CoreBackend::Console {
                    core,
                    kind,
                    last_frame,
                    rom_bytes,
                },
            ) => {
                let (new_core, new_fb, _) = build_console_core(*kind, rom_bytes.clone())?;
                *core = new_core;
                *last_frame = new_fb;
            }
            (Source::Hosted { reset_requested }, _) => *reset_requested = true,
            _ => {}
        }
        self.reset_state();
        Ok(())
    }

    fn reset_state(&mut self) {
        self.frame = 0;
        self.keys = Keys::empty();
        self.extra_buttons = ConsoleButtons::empty();
        self.left_stick = Stick::default();
        self.right_stick = Stick::default();
        self.touch = None;
        self.screen_override = None;
    }

    /// Whether [`Session::reset`] was called on a hosted session since its last rebuild.
    pub fn reset_requested(&self) -> bool {
        matches!(
            self.source,
            Source::Hosted {
                reset_requested: true
            }
        )
    }

    /// Replaces the emulator with the one `rebuild` makes from it (a host's reset), then resets
    /// the session like [`Session::reset`]. Watches, hooks, control and pause state are kept.
    /// Returns `None`, dropping the session, if `rebuild` does.
    pub fn rebuild(
        self,
        rebuild: impl FnOnce(emu::Emu<Interpreter>) -> Option<emu::Emu<Interpreter>>,
    ) -> Option<Self> {
        let Session {
            mut source,
            backend,
            game_title,
            frame,
            paused,
            control,
            watches,
            keys,
            extra_buttons,
            left_stick,
            right_stick,
            touch,
            human_keys,
            human_touch,
            mut hooks,
            screen_override,
            logs,
            logger,
            stats,
            handoff,
            scenario,
            step_host,
            state_events,
        } = self;
        if let Source::Hosted { reset_requested } = &mut source {
            *reset_requested = false;
        }
        let CoreBackend::Ds(emu) = backend else {
            return None;
        };
        let mut emu = rebuild(*emu)?;
        hooks.install(&mut emu);
        let mut session = Session {
            source,
            backend: CoreBackend::Ds(Box::new(emu)),
            game_title,
            frame,
            paused,
            control,
            watches,
            keys,
            extra_buttons,
            left_stick,
            right_stick,
            touch,
            human_keys,
            human_touch,
            hooks,
            screen_override,
            logs,
            logger,
            stats,
            handoff,
            scenario,
            step_host,
            state_events,
        };
        session.reset_state();
        Some(session)
    }

    pub fn status(&self) -> Status {
        let console = self.console_kind();
        let (screen_width, screen_height) = match &self.backend {
            CoreBackend::Ds(_) => ScreenLayout::DS.canvas_size(),
            CoreBackend::Console { last_frame, .. } => last_frame.layout.canvas_size(),
        };
        Status {
            frame: self.frame,
            game_title: self.game_title.clone(),
            paused: self.paused,
            control: self.control,
            console,
            screen_width,
            screen_height,
        }
    }

    pub fn read(&mut self, cpu: Cpu, addr: u32, len: u32) -> Result<Vec<u8>, Error> {
        match &mut self.backend {
            CoreBackend::Ds(emu) => memory::read(emu, cpu, addr, len),
            CoreBackend::Console { core, .. } => {
                if len > memory::MAX_LEN {
                    return Err(Error::InvalidArgument(format!(
                        "read length {len} exceeds maximum {}",
                        memory::MAX_LEN
                    )));
                }
                core.read_memory(addr as u64, len as usize)
                    .map_err(|e| Error::InvalidArgument(e.to_string()))
            }
        }
    }

    /// Writes `data` byte by byte.
    pub fn write(&mut self, cpu: Cpu, addr: u32, data: &[u8]) -> Result<(), Error> {
        match &mut self.backend {
            CoreBackend::Ds(emu) => memory::write(emu, cpu, addr, data),
            CoreBackend::Console { core, .. } => core
                .write_memory(addr as u64, data)
                .map_err(|e| Error::InvalidArgument(e.to_string())),
        }
    }

    /// Writes `value` as a single `size`-byte (1, 2 or 4) access.
    pub fn write_value(&mut self, cpu: Cpu, addr: u32, value: u32, size: u32) -> Result<(), Error> {
        match &mut self.backend {
            CoreBackend::Ds(emu) => memory::write_value(emu, cpu, addr, value, size),
            CoreBackend::Console { core, .. } => {
                let bytes = match size {
                    1 => vec![value as u8],
                    2 => (value as u16).to_le_bytes().to_vec(),
                    4 => value.to_le_bytes().to_vec(),
                    _ => {
                        return Err(Error::InvalidArgument(format!(
                            "invalid write size {size}"
                        )))
                    }
                };
                core.write_memory(addr as u64, &bytes)
                    .map_err(|e| Error::InvalidArgument(e.to_string()))
            }
        }
    }

    pub fn regs(&self, cpu: Cpu) -> Regs {
        match &self.backend {
            CoreBackend::Ds(emu) => memory::regs(emu, cpu),
            CoreBackend::Console { .. } => Regs {
                gprs: [0; 16],
                cpsr: 0,
            },
        }
    }

    /// `reg` 0-14 are r0-r14; 15 ([`memory::REG_PC`]) jumps to `value` as the next instruction;
    /// 16 ([`memory::REG_CPSR`]) is cpsr.
    pub fn set_reg(&mut self, cpu: Cpu, reg: u32, value: u32) -> Result<(), Error> {
        memory::set_reg(self.ds_emu_mut()?, cpu, reg, value)
    }

    /// Watches `len` bytes at `addr`; changes are reported by [`Session::step`].
    pub fn watch(&mut self, cpu: Cpu, addr: u32, len: u32) -> Result<u32, Error> {
        match &mut self.backend {
            CoreBackend::Ds(emu) => self.watches.add(emu, cpu, addr, len),
            CoreBackend::Console { core, .. } => {
                self.watches
                    .add_with_reader(cpu, addr, len, |_cpu, addr, len| {
                        core.read_memory(addr as u64, len as usize)
                            .map_err(|e| Error::InvalidArgument(e.to_string()))
                    })
            }
        }
    }

    pub fn unwatch(&mut self, watch_id: u32) -> Result<(), Error> {
        self.watches.remove(watch_id)
    }

    /// The named memory regions [`Session::dump`] accepts.
    pub fn memory_map(&self) -> Vec<MemoryRegion> {
        match &self.backend {
            CoreBackend::Ds(emu) => observe::memory_map(emu),
            CoreBackend::Console { .. } => Vec::new(),
        }
    }

    /// The contents of a region from [`Session::memory_map`].
    pub fn dump(&mut self, region: &str) -> Result<Vec<u8>, Error> {
        observe::dump(self.ds_emu_mut()?, region)
    }

    /// Disassembles `count` instructions from `addr` (aligned down to the instruction size), as
    /// `cpu` sees memory, like the desktop GUI's disassembly view.
    pub fn disasm(
        &mut self,
        cpu: Cpu,
        addr: u32,
        count: u32,
        thumb: bool,
    ) -> Result<Vec<Instruction>, Error> {
        observe::disasm(self.ds_emu_mut()?, cpu, addr, count, thumb)
    }

    /// Emulator health over the last `window` frames (0 = [`observe::DEFAULT_STATS_WINDOW`]).
    /// Hosted sessions report no 3D counts or dropped frames: their renderer is the host's.
    pub fn stats(&self, window: u32) -> Stats {
        match &self.backend {
            CoreBackend::Ds(emu) => self.stats.stats(emu, window),
            CoreBackend::Console { .. } => Stats::default(),
        }
    }

    /// Captured core diagnostics (invalid I/O accesses, unimplemented features...) with
    /// `seq > since` and at least `min_level`; the last [`observe::LOG_CAPACITY`] are kept.
    pub fn logs(&self, since: u64, min_level: LogLevel) -> Vec<LogEntry> {
        self.logs.entries(since, min_level)
    }

    /// Calls `subscriber` with every new log entry, from the session's thread, until it returns
    /// `false`.
    pub fn subscribe_logs(&self, subscriber: LogSubscriber) {
        self.logs.subscribe(subscriber);
    }

    pub fn emu(&mut self) -> &mut emu::Emu<Interpreter> {
        match &mut self.backend {
            CoreBackend::Ds(emu) => emu,
            CoreBackend::Console { .. } => panic!("emu() is only available for DS sessions"),
        }
    }

    pub fn into_emu(self) -> emu::Emu<Interpreter> {
        match self.backend {
            CoreBackend::Ds(emu) => *emu,
            CoreBackend::Console { .. } => panic!("into_emu() is only available for DS sessions"),
        }
    }

    pub fn emu_ref(&self) -> &emu::Emu<Interpreter> {
        match &self.backend {
            CoreBackend::Ds(emu) => emu,
            CoreBackend::Console { .. } => panic!("emu_ref() is only available for DS sessions"),
        }
    }
}

/// The trimmed game title in the header of `emu`'s ROM, if it has a ROM and the title isn't empty.
fn rom_header_title(emu: &emu::Emu<Interpreter>) -> Option<String> {
    let contents = emu.ds_slot.rom.contents()?;
    if contents.len() < 0x170 {
        return None;
    }
    let mut header_bytes = Bytes::new([0; 0x170]);
    contents.read_header(&mut header_bytes);
    let title = Header::new(&header_bytes).game_title()?.trim().to_owned();
    (!title.is_empty()).then_some(title)
}
