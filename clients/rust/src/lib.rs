//! Client for dust's gRPC control API.
//!
//! dust itself runs in its own process (`dust-headless`); this crate only speaks the protocol in
//! `proto/dust_agent.proto`. Either [`launch`] a local `dust-headless` and get a [`Session`] on it,
//! or [`Client::connect`] to a running server and [`Client::create_session`].
//!
//! ```no_run
//! # async fn run() -> Result<(), dust_client::Error> {
//! let session = dust_client::launch("game.nds", &Default::default()).await?;
//! session.cycle(60).await?;
//! assert_eq!(session.status().await?.frame, 60);
//! # Ok(())
//! # }
//! ```

pub mod pb {
    tonic::include_proto!("dust_agent");
}

pub use pb::{
    Button, Config, ConsoleKind, Control, ControlReturned, Cpu, EmuStats, HookKind, Image,
    ImageFormat, Instruction, LogEntry, LogLevel, MemRange, MemoryRegion, ObservationSpec, Regs,
    SaveFormat, ScenarioInfo, StateBytes, StickAxis, WatchChange,
};

use pb::dust_agent_client::DustAgentClient;
use std::{
    collections::HashMap,
    fmt,
    future::Future,
    io,
    path::{Path, PathBuf},
    pin::Pin,
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
    sync::Mutex,
};
use tonic::{transport::Channel, Streaming};

/// Environment variable naming the `dust-headless` binary used by [`launch`] when
/// [`LaunchOptions::headless_bin`] is unset.
pub const HEADLESS_BIN_ENV: &str = "DUST_HEADLESS";

/// Id of the desktop GUI's own session when it runs with `--agent-port` (see [`Client::session`]).
pub const GUI_SESSION_ID: &str = "gui";

const LISTENING_PREFIX: &str = "dust-headless listening on ";
/// Largest request or reply (save states and big reads exceed gRPC's default 4 MiB); the
/// server uses the same limit.
const MAX_MESSAGE_SIZE: usize = 64 << 20;
const LAUNCH_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug)]
pub enum Error {
    /// Couldn't connect to the server.
    Connect(tonic::transport::Error),
    /// The server answered with an error.
    Rpc(tonic::Status),
    /// Couldn't start `dust-headless`.
    Launch(String),
    Io(io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Connect(err) => write!(f, "couldn't connect to dust: {err}"),
            Error::Rpc(status) => {
                write!(f, "dust returned {:?}: {}", status.code(), status.message())
            }
            Error::Launch(msg) => write!(f, "couldn't launch dust-headless: {msg}"),
            Error::Io(err) => write!(f, "I/O error: {err}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Connect(err) => Some(err),
            Error::Rpc(status) => Some(status),
            Error::Launch(_) => None,
            Error::Io(err) => Some(err),
        }
    }
}

impl From<tonic::Status> for Error {
    fn from(status: tonic::Status) -> Self {
        Error::Rpc(status)
    }
}

impl From<tonic::transport::Error> for Error {
    fn from(err: tonic::transport::Error) -> Self {
        Error::Connect(err)
    }
}

impl From<io::Error> for Error {
    fn from(err: io::Error) -> Self {
        Error::Io(err)
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Emulator settings for a new session. Paths are read by the server.
#[derive(Clone, Debug, Default)]
pub struct SessionOptions {
    /// Target console; `None` auto-detects from the ROM header and file extension.
    pub console: Option<ConsoleKind>,
    /// Firmware dump; dust's built-in firmware is used without one. The boot seed of many games
    /// comes from the firmware MAC, so use the same dump as other emulators to match them.
    pub firmware: Option<PathBuf>,
    /// BIOS dumps. Booting through the firmware needs both; otherwise the ROM is booted directly.
    pub arm7_bios: Option<PathBuf>,
    pub arm9_bios: Option<PathBuf>,
    /// Fixed RTC time in Unix seconds (UTC), for reproducible runs; `None` uses the host clock.
    pub rtc_unix_time: Option<i64>,
    /// Cartridge save (raw `.sav` or DeSmuME `.dsv`); its size sets the save type. Without one
    /// the cartridge has no save memory until [`Session::import_save`].
    pub save: Option<PathBuf>,
    /// When stopped at a breakpoint or watchpoint hit, resume by itself after this long without
    /// any call on the session (the client went away without continuing). `None` waits for
    /// [`Session::continue_hit`] forever.
    pub hit_timeout: Option<Duration>,
}

/// One step of [`Session::sequence`]: hold exactly `buttons` (and touch `touch`, in bottom-screen
/// pixels) for `frames` frames.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InputStep {
    pub buttons: Vec<Button>,
    pub touch: Option<(u32, u32)>,
    pub frames: u32,
}

#[derive(Clone, Debug, Default)]
pub struct LaunchOptions {
    /// `dust-headless` binary; defaults to `$DUST_HEADLESS`, then `dust-headless` on `PATH`.
    pub headless_bin: Option<PathBuf>,
    pub session: SessionOptions,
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

impl From<pb::SessionStatus> for Status {
    fn from(status: pb::SessionStatus) -> Self {
        let console = status.console();
        Status {
            frame: status.frame,
            control: status.control(),
            game_title: status.game_title,
            paused: status.paused,
            console,
            screen_width: status.screen_width,
            screen_height: status.screen_height,
        }
    }
}

fn absolute(path: &Path) -> Result<String> {
    Ok(std::path::absolute(path)?.to_string_lossy().into_owned())
}

fn optional_absolute(path: &Option<PathBuf>) -> Result<String> {
    path.as_deref()
        .map(absolute)
        .transpose()
        .map(Option::unwrap_or_default)
}

/// Settings for [`Session::set_config`]; `None` fields keep their current values.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ConfigUpdate {
    /// Emulation speed relative to the DS's (1.0 = full speed); 0 removes the limit.
    pub framerate_ratio_limit: Option<f64>,
    pub sync_to_audio: Option<bool>,
    /// Input map entries to change, in [`Config::input_map_json`]'s format, e.g.
    /// `{"keypad": {"a": "vC"}}`; entries left out keep their triggers.
    pub input_map_json: Option<String>,
}

/// A connection to a dust server.
#[derive(Clone)]
pub struct Client {
    grpc: DustAgentClient<Channel>,
}

impl Client {
    /// Connects to a server, e.g. `"http://127.0.0.1:50051"`.
    pub async fn connect(endpoint: impl Into<String>) -> Result<Self> {
        Ok(Client {
            grpc: DustAgentClient::connect(endpoint.into())
                .await?
                .max_decoding_message_size(MAX_MESSAGE_SIZE)
                .max_encoding_message_size(MAX_MESSAGE_SIZE),
        })
    }

    /// The generated gRPC client, for RPCs this crate doesn't wrap yet.
    pub fn grpc(&self) -> DustAgentClient<Channel> {
        self.grpc.clone()
    }

    /// A handle to an existing session, such as the desktop GUI's [`GUI_SESSION_ID`]. Nothing is
    /// checked until the first call.
    pub fn session(&self, id: impl Into<String>) -> Session {
        Session {
            client: self.clone(),
            id: id.into(),
            _server: None,
            hooks: Arc::default(),
        }
    }

    /// Starts a new emulator session on the server with `rom`.
    pub async fn create_session(
        &self,
        rom: impl AsRef<Path>,
        opts: &SessionOptions,
    ) -> Result<Session> {
        let response = self
            .grpc()
            .create_session(pb::CreateSessionRequest {
                rom_path: absolute(rom.as_ref())?,
                firmware_path: optional_absolute(&opts.firmware)?,
                arm7_bios_path: optional_absolute(&opts.arm7_bios)?,
                arm9_bios_path: optional_absolute(&opts.arm9_bios)?,
                rtc_unix_time: opts.rtc_unix_time,
                save_path: optional_absolute(&opts.save)?,
                hit_timeout_ms: opts.hit_timeout.map_or(0, |timeout| {
                    timeout.as_millis().clamp(1, u32::MAX as u128) as u32
                }),
                console: opts.console.unwrap_or(ConsoleKind::ConsoleAuto) as i32,
            })
            .await?
            .into_inner();
        Ok(Session {
            client: self.clone(),
            id: response.session_id,
            _server: None,
            hooks: Arc::default(),
        })
    }
}

/// A `dust-headless` process started by [`launch`]; killed when the last session using it drops.
struct ServerProcess {
    _child: Child,
}

/// Spawns `dust-headless` on a free local port, connects to it and creates a session with `rom`.
/// The server process is killed when the returned session (and its clones' sources) drop.
pub async fn launch(rom: impl AsRef<Path>, opts: &LaunchOptions) -> Result<Session> {
    let bin = opts
        .headless_bin
        .clone()
        .or_else(|| std::env::var_os(HEADLESS_BIN_ENV).map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("dust-headless"));
    let mut child = Command::new(&bin)
        .args(["--port", "0"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .map_err(|err| Error::Launch(format!("couldn't run {}: {err}", bin.display())))?;

    let stdout = child.stdout.take().expect("stdout is piped");
    let mut lines = BufReader::new(stdout).lines();
    let addr = tokio::time::timeout(LAUNCH_TIMEOUT, async {
        while let Some(line) = lines.next_line().await? {
            if let Some(addr) = line.strip_prefix(LISTENING_PREFIX) {
                return Ok(addr.trim().to_owned());
            }
        }
        Err(Error::Launch(
            "dust-headless exited before listening".to_owned(),
        ))
    })
    .await
    .map_err(|_| Error::Launch("timed out waiting for dust-headless to listen".to_owned()))??;

    let client = Client::connect(format!("http://{addr}")).await?;
    let mut session = client.create_session(rom, &opts.session).await?;
    session._server = Some(Arc::new(ServerProcess { _child: child }));
    Ok(session)
}

/// A breakpoint or watchpoint hit. The emulator is stopped mid-frame until it is continued.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    /// 1, 2, 3... for every hit of the session; see [`Session::continue_hit_seq`].
    pub seq: u64,
    pub id: u32,
    pub kind: HookKind,
    pub cpu: Cpu,
    /// Executed address for breakpoints, accessed address for watchpoints (as the CPU issued it;
    /// hooks on main RAM also fire through its mirrors).
    pub addr: u32,
    /// Bytes accessed (1, 2 or 4); 0 for breakpoints.
    pub size: u32,
    /// Write watchpoints: the value stored (as wide as the store). Read watchpoints: memory
    /// right after the load. 0 for breakpoints.
    pub value: u32,
    /// Frames finished before the hit.
    pub frame: u64,
    /// As [`Session::regs`] returns them: r15 reads ahead of the next instruction to execute.
    pub regs: Regs,
    /// Results of the reads registered with the hook, in order.
    pub reads: Vec<Vec<u8>>,
}

impl From<pb::HookHit> for Hit {
    fn from(hit: pb::HookHit) -> Self {
        Hit {
            kind: hit.kind(),
            cpu: hit.cpu(),
            seq: hit.seq,
            id: hit.id,
            addr: hit.addr,
            size: hit.size,
            value: hit.value,
            frame: hit.frame,
            regs: hit.regs.unwrap_or_default(),
            reads: hit.reads,
        }
    }
}

/// A registered breakpoint or watchpoint.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct HookId {
    pub id: u32,
    pub kind: HookKind,
}

type BoxedHandler = Box<dyn FnMut(Session, Hit) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send>;

/// Hit handlers registered with [`Session::on_exec`] and [`Session::on_write`], shared by a
/// session's clones and run by one dispatcher task.
#[derive(Default)]
struct Hooks {
    handlers: Mutex<HashMap<u32, Arc<Mutex<BoxedHandler>>>>,
    dispatcher_started: Mutex<bool>,
    /// Errors the dispatcher ran into since the last [`Session::take_handler_errors`].
    errors: std::sync::Mutex<Vec<Error>>,
}

/// One emulator instance on a server.
#[derive(Clone)]
pub struct Session {
    client: Client,
    id: String,
    _server: Option<Arc<ServerProcess>>,
    hooks: Arc<Hooks>,
}

impl Session {
    /// See [`launch`].
    pub async fn launch(rom: impl AsRef<Path>, opts: &LaunchOptions) -> Result<Self> {
        launch(rom, opts).await
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn client(&self) -> &Client {
        &self.client
    }

    fn request(&self) -> pb::SessionRequest {
        pb::SessionRequest {
            session_id: self.id.clone(),
        }
    }

    pub async fn status(&self) -> Result<Status> {
        let status = self.client.grpc().get_status(self.request()).await?;
        Ok(status.into_inner().into())
    }

    /// Emulates `frames` frames and returns the status afterwards.
    pub async fn cycle(&self, frames: u32) -> Result<Status> {
        Ok(self.step(frames).await?.0)
    }

    /// Like [`Session::cycle`], also returning the watched ranges that changed (see
    /// [`Session::watch`]).
    pub async fn step(&self, frames: u32) -> Result<(Status, Vec<WatchChange>)> {
        let response = self
            .client
            .grpc()
            .step(pb::StepRequest {
                session_id: self.id.clone(),
                frames,
            })
            .await?
            .into_inner();
        Ok((response.status.unwrap_or_default().into(), response.changes))
    }

    /// Reads `len` bytes at `addr` as `cpu` sees them.
    pub async fn read(&self, cpu: Cpu, addr: u32, len: u32) -> Result<Vec<u8>> {
        let response = self
            .client
            .grpc()
            .read(pb::ReadRequest {
                session_id: self.id.clone(),
                cpu: cpu as i32,
                addr,
                len,
            })
            .await?;
        Ok(response.into_inner().data)
    }

    pub async fn read_u8(&self, cpu: Cpu, addr: u32) -> Result<u8> {
        Ok(self.read(cpu, addr, 1).await?[0])
    }

    pub async fn read_u16(&self, cpu: Cpu, addr: u32) -> Result<u16> {
        let data = self.read(cpu, addr, 2).await?;
        Ok(u16::from_le_bytes([data[0], data[1]]))
    }

    pub async fn read_u32(&self, cpu: Cpu, addr: u32) -> Result<u32> {
        let data = self.read(cpu, addr, 4).await?;
        Ok(u32::from_le_bytes([data[0], data[1], data[2], data[3]]))
    }

    /// Reads several ranges in one round trip.
    pub async fn read_many(&self, cpu: Cpu, ranges: &[MemRange]) -> Result<Vec<Vec<u8>>> {
        let response = self
            .client
            .grpc()
            .read_many(pb::ReadManyRequest {
                session_id: self.id.clone(),
                cpu: cpu as i32,
                ranges: ranges.to_vec(),
            })
            .await?;
        Ok(response.into_inner().data)
    }

    async fn write_request(
        &self,
        cpu: Cpu,
        addr: u32,
        value: pb::write_request::Value,
    ) -> Result<()> {
        self.client
            .grpc()
            .write(pb::WriteRequest {
                session_id: self.id.clone(),
                cpu: cpu as i32,
                addr,
                value: Some(value),
            })
            .await?;
        Ok(())
    }

    /// Writes `data` byte by byte.
    pub async fn write(&self, cpu: Cpu, addr: u32, data: &[u8]) -> Result<()> {
        self.write_request(cpu, addr, pb::write_request::Value::Data(data.to_vec()))
            .await
    }

    /// Writes `value` as a single `size`-byte (1, 2 or 4) little-endian access.
    pub async fn write_value(&self, cpu: Cpu, addr: u32, value: u32, size: u32) -> Result<()> {
        self.write_request(
            cpu,
            addr,
            pb::write_request::Value::Word(pb::ValueWrite { value, size }),
        )
        .await
    }

    pub async fn write_u8(&self, cpu: Cpu, addr: u32, value: u8) -> Result<()> {
        self.write_value(cpu, addr, value.into(), 1).await
    }

    pub async fn write_u16(&self, cpu: Cpu, addr: u32, value: u16) -> Result<()> {
        self.write_value(cpu, addr, value.into(), 2).await
    }

    pub async fn write_u32(&self, cpu: Cpu, addr: u32, value: u32) -> Result<()> {
        self.write_value(cpu, addr, value, 4).await
    }

    /// r0-r15 (r15 reads ahead of the executing instruction) and cpsr.
    pub async fn regs(&self, cpu: Cpu) -> Result<Regs> {
        let response = self
            .client
            .grpc()
            .get_regs(pb::RegsRequest {
                session_id: self.id.clone(),
                cpu: cpu as i32,
            })
            .await?;
        Ok(response.into_inner())
    }

    /// `reg` 0-14 are r0-r14, 15 sets the next instruction to execute, 16 is cpsr.
    pub async fn set_reg(&self, cpu: Cpu, reg: u32, value: u32) -> Result<()> {
        self.client
            .grpc()
            .set_reg(pb::SetRegRequest {
                session_id: self.id.clone(),
                cpu: cpu as i32,
                reg,
                value,
            })
            .await?;
        Ok(())
    }

    /// Watches `len` bytes at `addr`; changes are returned by [`Session::step`].
    pub async fn watch(&self, cpu: Cpu, addr: u32, len: u32) -> Result<u32> {
        let response = self
            .client
            .grpc()
            .watch(pb::WatchRequest {
                session_id: self.id.clone(),
                cpu: cpu as i32,
                addr,
                len,
            })
            .await?;
        Ok(response.into_inner().watch_id)
    }

    pub async fn unwatch(&self, watch_id: u32) -> Result<()> {
        self.client
            .grpc()
            .unwatch(pb::UnwatchRequest {
                session_id: self.id.clone(),
                watch_id,
            })
            .await?;
        Ok(())
    }

    pub async fn pause(&self) -> Result<Status> {
        Ok(self
            .client
            .grpc()
            .pause(self.request())
            .await?
            .into_inner()
            .into())
    }

    pub async fn resume(&self) -> Result<Status> {
        Ok(self
            .client
            .grpc()
            .resume(self.request())
            .await?
            .into_inner()
            .into())
    }

    /// Restarts the emulator with the same ROM and options; the frame counter goes back to 0.
    pub async fn reset(&self) -> Result<Status> {
        Ok(self
            .client
            .grpc()
            .reset(self.request())
            .await?
            .into_inner()
            .into())
    }

    /// Asks the human at the desktop GUI for help: saves a state, pauses, shows `reason` and gives
    /// them control (agent input is ignored and stepping fails until they hand it back). Fails
    /// with `FAILED_PRECONDITION` on sessions without a human (`dust-headless`).
    pub async fn request_help(&self, reason: impl Into<String>) -> Result<()> {
        self.client
            .grpc()
            .request_help(pb::RequestHelpRequest {
                session_id: self.id.clone(),
                reason: reason.into(),
            })
            .await?;
        Ok(())
    }

    /// Waits until the human hands control back after [`Session::request_help`] (returns at once
    /// if they already did).
    pub async fn wait_for_control(&self) -> Result<ControlReturned> {
        Ok(self
            .client
            .grpc()
            .wait_for_control(self.request())
            .await?
            .into_inner())
    }

    /// Chooses whose input reaches the emulator: the agent's, the human's or both.
    pub async fn set_control(&self, control: Control) -> Result<Status> {
        Ok(self
            .client
            .grpc()
            .set_control(pb::SetControlRequest {
                session_id: self.id.clone(),
                control: control as i32,
            })
            .await?
            .into_inner()
            .into())
    }

    /// The desktop GUI's settings (speed limit, audio sync, input map).
    pub async fn config(&self) -> Result<Config> {
        Ok(self
            .client
            .grpc()
            .get_config(self.request())
            .await?
            .into_inner())
    }

    /// Changes and saves the desktop GUI's settings given in `update` (the others are kept), e.g.
    /// `ConfigUpdate { sync_to_audio: Some(false), ..Default::default() }`. Returns the settings
    /// now in effect.
    pub async fn set_config(&self, update: ConfigUpdate) -> Result<Config> {
        Ok(self
            .client
            .grpc()
            .set_config(pb::SetConfigRequest {
                session_id: self.id.clone(),
                framerate_ratio_limit: update.framerate_ratio_limit,
                sync_to_audio: update.sync_to_audio,
                input_map_json: update.input_map_json,
            })
            .await?
            .into_inner())
    }

    fn buttons_request(&self, buttons: &[Button]) -> pb::ButtonsRequest {
        pb::ButtonsRequest {
            session_id: self.id.clone(),
            buttons: buttons.iter().map(|&button| button as i32).collect(),
        }
    }

    /// Holds `buttons` for `frames` frames, then releases them.
    pub async fn press(&self, buttons: &[Button], frames: u32) -> Result<Status> {
        let response = self
            .client
            .grpc()
            .press(pb::PressRequest {
                session_id: self.id.clone(),
                buttons: buttons.iter().map(|&button| button as i32).collect(),
                frames,
            })
            .await?
            .into_inner();
        Ok(response.status.unwrap_or_default().into())
    }

    /// Holds `buttons` from the next frame on, until [`Session::release`].
    pub async fn hold(&self, buttons: &[Button]) -> Result<()> {
        self.client
            .grpc()
            .hold(self.buttons_request(buttons))
            .await?;
        Ok(())
    }

    pub async fn release(&self, buttons: &[Button]) -> Result<()> {
        self.client
            .grpc()
            .release(self.buttons_request(buttons))
            .await?;
        Ok(())
    }

    /// Sets analog stick axes (range `-1.0..=1.0`) for 3DS/Switch sessions.
    pub async fn set_sticks(
        &self,
        left: Option<(f32, f32)>,
        right: Option<(f32, f32)>,
    ) -> Result<()> {
        self.client
            .grpc()
            .set_sticks(pb::SetSticksRequest {
                session_id: self.id.clone(),
                left: left.map(|(x, y)| pb::StickAxis { x, y }),
                right: right.map(|(x, y)| pb::StickAxis { x, y }),
            })
            .await?;
        Ok(())
    }

    /// Touches pixel (`x`, `y`) of the 256x192 bottom screen for `frames` frames, then lifts the
    /// pen. With `frames` = 0 the touch stays until [`Session::touch_end`].
    pub async fn touch(&self, x: u32, y: u32, frames: u32) -> Result<Status> {
        let response = self
            .client
            .grpc()
            .touch(pb::TouchRequest {
                session_id: self.id.clone(),
                x,
                y,
                frames,
            })
            .await?
            .into_inner();
        Ok(response.status.unwrap_or_default().into())
    }

    pub async fn touch_end(&self) -> Result<()> {
        self.client.grpc().touch_end(self.request()).await?;
        Ok(())
    }

    /// Runs `steps` in order; afterwards the held buttons and touch are back to what they were.
    pub async fn sequence(&self, steps: &[InputStep]) -> Result<Status> {
        let response = self
            .client
            .grpc()
            .sequence(pb::SequenceRequest {
                session_id: self.id.clone(),
                steps: steps
                    .iter()
                    .map(|step| pb::InputStep {
                        buttons: step.buttons.iter().map(|&button| button as i32).collect(),
                        touch: step.touch.map(|(x, y)| pb::TouchPoint { x, y }),
                        frames: step.frames,
                    })
                    .collect(),
            })
            .await?
            .into_inner();
        Ok(response.status.unwrap_or_default().into())
    }

    /// Replaces the held buttons with a raw mask in py-desmume's bit order (`1 << (KEY_x - 1)`),
    /// so existing py-desmume input files work unchanged.
    pub async fn keypad(&self, mask: u32) -> Result<()> {
        self.client
            .grpc()
            .set_keypad(pb::KeypadRequest {
                session_id: self.id.clone(),
                mask,
            })
            .await?;
        Ok(())
    }

    /// Both screens, top above bottom (256x384): 3 bytes per pixel for
    /// [`ImageFormat::RawRgb`], a PNG file for [`ImageFormat::Png`].
    pub async fn screenshot(&self, format: ImageFormat) -> Result<Image> {
        Ok(self
            .client
            .grpc()
            .screenshot(pb::ScreenshotRequest {
                session_id: self.id.clone(),
                format: format as i32,
            })
            .await?
            .into_inner())
    }

    /// Writes a state file (the desktop GUI's savestate format) on the server;
    /// `include_save` also stores the cartridge save.
    pub async fn save_state(&self, path: impl AsRef<Path>, include_save: bool) -> Result<()> {
        self.client
            .grpc()
            .save_state(pb::StatePathRequest {
                session_id: self.id.clone(),
                path: absolute(path.as_ref())?,
                include_save,
            })
            .await?;
        Ok(())
    }

    /// Loads a state file from [`Session::save_state`] or the desktop GUI; the frame counter is
    /// restored too. On error the session is unchanged.
    pub async fn load_state(&self, path: impl AsRef<Path>) -> Result<Status> {
        Ok(self
            .client
            .grpc()
            .load_state(pb::StatePathRequest {
                session_id: self.id.clone(),
                path: absolute(path.as_ref())?,
                include_save: false,
            })
            .await?
            .into_inner()
            .into())
    }

    /// An in-memory state, for fast resets with [`Session::load_state_bytes`].
    pub async fn save_state_bytes(&self, include_save: bool) -> Result<StateBytes> {
        Ok(self
            .client
            .grpc()
            .save_state_bytes(pb::SaveStateBytesRequest {
                session_id: self.id.clone(),
                include_save,
            })
            .await?
            .into_inner())
    }

    pub async fn load_state_bytes(&self, state: &StateBytes) -> Result<Status> {
        Ok(self
            .client
            .grpc()
            .load_state_bytes(pb::LoadStateBytesRequest {
                session_id: self.id.clone(),
                state: state.state.clone(),
                save: state.save.clone(),
            })
            .await?
            .into_inner()
            .into())
    }

    /// Loads an RL scenario: `data` is `games/<id>/data.json` (named RAM variables), `scenario`
    /// is `scenario.json` (rewards, done conditions, start states, actions, frame skip); both are
    /// read by the server. See `frontend/agent/src/scenario.rs` for the format.
    pub async fn load_scenario(
        &self,
        data: impl AsRef<Path>,
        scenario: impl AsRef<Path>,
    ) -> Result<ScenarioInfo> {
        Ok(self
            .client
            .grpc()
            .load_scenario(pb::LoadScenarioRequest {
                session_id: self.id.clone(),
                data_path: absolute(data.as_ref())?,
                scenario_path: absolute(scenario.as_ref())?,
            })
            .await?
            .into_inner())
    }

    /// Starts an episode of the loaded scenario from one of its start states (`seed` reseeds the
    /// random choice) and returns the first observation.
    pub async fn reset_episode(
        &self,
        observation: &ObservationSpec,
        seed: Option<u64>,
    ) -> Result<Observation> {
        Ok(self
            .client
            .grpc()
            .reset_episode(pb::ResetEpisodeRequest {
                session_id: self.id.clone(),
                observation: Some(observation.clone()),
                seed,
            })
            .await?
            .into_inner()
            .into())
    }

    /// Writes the cartridge save as a raw `.sav` or a DeSmuME `.dsv` on the server.
    pub async fn export_save(&self, path: impl AsRef<Path>, format: SaveFormat) -> Result<()> {
        self.client
            .grpc()
            .export_save(pb::SaveFileRequest {
                session_id: self.id.clone(),
                path: absolute(path.as_ref())?,
                format: format as i32,
            })
            .await?;
        Ok(())
    }

    /// Replaces the cartridge save with a `.sav` or `.dsv` file (a DeSmuME footer is stripped,
    /// like py-desmume's `backup.import_file`). The save type follows the file size and the save
    /// is kept across [`Session::reset`]; games usually read it after a reset.
    pub async fn import_save(&self, path: impl AsRef<Path>) -> Result<()> {
        self.client
            .grpc()
            .import_save(pb::SaveFileRequest {
                session_id: self.id.clone(),
                path: absolute(path.as_ref())?,
                format: SaveFormat::Raw as i32,
            })
            .await?;
        Ok(())
    }

    /// The named regions [`Session::dump`] accepts: RAM, VRAM banks, palettes, OAM and I/O.
    pub async fn memory_map(&self) -> Result<Vec<MemoryRegion>> {
        Ok(self
            .client
            .grpc()
            .memory_map(self.request())
            .await?
            .into_inner()
            .regions)
    }

    /// The contents of a region from [`Session::memory_map`], by name (e.g. `"main_ram"`).
    pub async fn dump(&self, region: &str) -> Result<Vec<u8>> {
        Ok(self
            .client
            .grpc()
            .dump(pb::DumpRequest {
                session_id: self.id.clone(),
                region: region.to_owned(),
            })
            .await?
            .into_inner()
            .data)
    }

    /// Disassembles `count` ARM (or Thumb) instructions from `addr` as `cpu` sees memory.
    pub async fn disasm(
        &self,
        cpu: Cpu,
        addr: u32,
        count: u32,
        thumb: bool,
    ) -> Result<Vec<Instruction>> {
        Ok(self
            .client
            .grpc()
            .disasm(pb::DisasmRequest {
                session_id: self.id.clone(),
                cpu: cpu as i32,
                addr,
                count,
                thumb,
            })
            .await?
            .into_inner()
            .instructions)
    }

    /// Emulator health over the last `window` frames (0 = the server's default).
    pub async fn stats(&self, window: u32) -> Result<EmuStats> {
        Ok(self
            .client
            .grpc()
            .stats(pb::StatsRequest {
                session_id: self.id.clone(),
                window,
            })
            .await?
            .into_inner())
    }

    /// Core diagnostics with `seq > since` and at least `min_level`. Pass the last entry's `seq`
    /// as `since` to poll for new ones.
    pub async fn logs(&self, since: u64, min_level: LogLevel) -> Result<Vec<LogEntry>> {
        Ok(self
            .client
            .grpc()
            .logs(pb::LogsRequest {
                session_id: self.id.clone(),
                since,
                min_level: min_level as i32,
            })
            .await?
            .into_inner()
            .entries)
    }

    /// Stops before `cpu` executes the instruction at `addr`. `reads` are read on every hit and
    /// sent with it. Hits arrive on [`Session::events`] and must be continued with
    /// [`Session::continue_hit`]; [`Session::on_exec`] does both.
    pub async fn break_add(&self, cpu: Cpu, addr: u32, reads: &[MemRange]) -> Result<HookId> {
        let id = self
            .client
            .grpc()
            .break_add(pb::BreakAddRequest {
                session_id: self.id.clone(),
                cpu: cpu as i32,
                addr,
                reads: reads.to_vec(),
            })
            .await?
            .into_inner()
            .id;
        Ok(HookId {
            id,
            kind: HookKind::Breakpoint,
        })
    }

    /// Stops after `cpu` stores to any of the `size` bytes from `addr`; see
    /// [`Session::break_add`].
    pub async fn watch_write_add(
        &self,
        cpu: Cpu,
        addr: u32,
        size: u32,
        reads: &[MemRange],
    ) -> Result<HookId> {
        let id = self
            .client
            .grpc()
            .watch_write_add(pb::WatchWriteAddRequest {
                session_id: self.id.clone(),
                cpu: cpu as i32,
                addr,
                size,
                reads: reads.to_vec(),
            })
            .await?
            .into_inner()
            .id;
        Ok(HookId {
            id,
            kind: HookKind::WriteWatchpoint,
        })
    }

    /// Stops after `cpu` loads from any of the `size` bytes from `addr`; see
    /// [`Session::break_add`].
    pub async fn watch_read_add(
        &self,
        cpu: Cpu,
        addr: u32,
        size: u32,
        reads: &[MemRange],
    ) -> Result<HookId> {
        let id = self
            .client
            .grpc()
            .watch_read_add(pb::WatchWriteAddRequest {
                session_id: self.id.clone(),
                cpu: cpu as i32,
                addr,
                size,
                reads: reads.to_vec(),
            })
            .await?
            .into_inner()
            .id;
        Ok(HookId {
            id,
            kind: HookKind::ReadWatchpoint,
        })
    }

    /// Removes a breakpoint or watchpoint, and its handler if it has one.
    pub async fn remove_hook(&self, hook: HookId) -> Result<()> {
        self.hooks.handlers.lock().await.remove(&hook.id);
        let request = pb::HookRequest {
            session_id: self.id.clone(),
            id: hook.id,
        };
        match hook.kind {
            HookKind::Breakpoint => self.client.grpc().break_remove(request).await?,
            HookKind::WriteWatchpoint => self.client.grpc().watch_write_remove(request).await?,
            HookKind::ReadWatchpoint => self.client.grpc().watch_read_remove(request).await?,
        };
        Ok(())
    }

    /// Registered breakpoints and watchpoints, oldest first.
    pub async fn hooks(&self) -> Result<Vec<pb::Hook>> {
        Ok(self
            .client
            .grpc()
            .break_list(self.request())
            .await?
            .into_inner()
            .hooks)
    }

    /// The session's event stream: hook hits and log entries from now on, starting with the hit
    /// the emulator is stopped at, if any.
    pub async fn events(&self) -> Result<Streaming<pb::Event>> {
        Ok(self
            .client
            .grpc()
            .events(self.request())
            .await?
            .into_inner())
    }

    /// Lets the emulator go on after a hit; call it once per hit event.
    pub async fn continue_hit(&self) -> Result<()> {
        self.continue_request(None).await
    }

    /// Like [`Session::continue_hit`], but fails (`FAILED_PRECONDITION`) unless the session is
    /// stopped at hit `seq` ([`Hit::seq`]); use it when several listeners may resume hits.
    pub async fn continue_hit_seq(&self, seq: u64) -> Result<()> {
        self.continue_request(Some(seq)).await
    }

    async fn continue_request(&self, seq: Option<u64>) -> Result<()> {
        self.client
            .grpc()
            .r#continue(pb::ContinueRequest {
                session_id: self.id.clone(),
                seq,
            })
            .await?;
        Ok(())
    }

    /// Errors the hit dispatcher of [`Session::on_exec`] and friends ran into since the last
    /// call (the events stream failing, a `Continue` refused); the dispatcher stops at the first
    /// one and starts again with the next `on_*` call.
    pub fn take_handler_errors(&self) -> Vec<Error> {
        std::mem::take(&mut self.hooks.errors.lock().unwrap())
    }

    /// Calls `handler` whenever `cpu` is about to execute `addr`, then continues. The emulator
    /// stays stopped while the handler's future runs, so it can read memory and use the session.
    ///
    /// ```no_run
    /// # async fn run(session: dust_client::Session) -> Result<(), dust_client::Error> {
    /// use dust_client::{Cpu, MemRange};
    /// let reads = [MemRange { addr: 0x0200_1000, len: 4 }];
    /// session
    ///     .on_exec(Cpu::Arm9, 0x0200_0000, &reads, |_emu, hit| async move {
    ///         println!("r0 = {:#x}, data = {:?}", hit.regs.gprs[0], hit.reads[0]);
    ///     })
    ///     .await?;
    /// session.cycle(60).await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn on_exec<F, Fut>(
        &self,
        cpu: Cpu,
        addr: u32,
        reads: &[MemRange],
        handler: F,
    ) -> Result<HookId>
    where
        F: FnMut(Session, Hit) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.add_handled(self.break_add(cpu, addr, reads), handler)
            .await
    }

    /// Calls `handler` after every store by `cpu` to the `size` bytes from `addr`, then
    /// continues; see [`Session::on_exec`].
    pub async fn on_write<F, Fut>(
        &self,
        cpu: Cpu,
        addr: u32,
        size: u32,
        reads: &[MemRange],
        handler: F,
    ) -> Result<HookId>
    where
        F: FnMut(Session, Hit) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.add_handled(self.watch_write_add(cpu, addr, size, reads), handler)
            .await
    }

    /// Calls `handler` after every load by `cpu` from the `size` bytes from `addr`, then
    /// continues; see [`Session::on_exec`].
    pub async fn on_read<F, Fut>(
        &self,
        cpu: Cpu,
        addr: u32,
        size: u32,
        reads: &[MemRange],
        handler: F,
    ) -> Result<HookId>
    where
        F: FnMut(Session, Hit) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.add_handled(self.watch_read_add(cpu, addr, size, reads), handler)
            .await
    }

    async fn add_handled<F, Fut>(
        &self,
        add: impl Future<Output = Result<HookId>>,
        mut handler: F,
    ) -> Result<HookId>
    where
        F: FnMut(Session, Hit) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.start_dispatcher().await?;
        // Holding the lock until the handler is in makes the dispatcher wait for it if the hook
        // fires right away.
        let mut handlers = self.hooks.handlers.lock().await;
        let hook = add.await?;
        let handler: BoxedHandler = Box::new(move |session, hit| Box::pin(handler(session, hit)));
        handlers.insert(hook.id, Arc::new(Mutex::new(handler)));
        Ok(hook)
    }

    async fn start_dispatcher(&self) -> Result<()> {
        let mut started = self.hooks.dispatcher_started.lock().await;
        if *started {
            return Ok(());
        }
        let mut events = self.events().await?;
        // Handlers get a session that doesn't keep a launched server alive, so dropping the
        // user's sessions still shuts it down and ends this task.
        let session = Session {
            client: self.client.clone(),
            id: self.id.clone(),
            _server: None,
            hooks: Arc::clone(&self.hooks),
        };
        tokio::spawn(async move {
            let error = loop {
                let event = match events.message().await {
                    Ok(Some(event)) => event,
                    // The session or server went away.
                    Ok(None) => break None,
                    Err(status) => break Some(Error::Rpc(status)),
                };
                let Some(pb::event::Kind::HookHit(hit)) = event.kind else {
                    continue;
                };
                // Hits of hooks without a handler are left to whoever added them.
                let Some(handler) = session.hooks.handlers.lock().await.get(&hit.id).cloned()
                else {
                    continue;
                };
                let seq = hit.seq;
                let handled = (handler.lock().await)(session.clone(), hit.into());
                handled.await;
                // Resume this hit only, so other listeners can't be raced into a later one.
                if let Err(err) = session.continue_hit_seq(seq).await {
                    break Some(err);
                }
            };
            if let Some(error) = error {
                session.hooks.errors.lock().unwrap().push(error);
            }
            *session.hooks.dispatcher_started.lock().await = false;
        });
        *started = true;
        Ok(())
    }

    /// Ends the session on the server.
    pub async fn destroy(self) -> Result<()> {
        self.client.grpc().destroy_session(self.request()).await?;
        Ok(())
    }
}

/// Input for one session in a [`Batch::step`]: held for exactly that step's frames.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Action {
    pub buttons: Vec<Button>,
    /// Bottom-screen pixel to touch.
    pub touch: Option<(u32, u32)>,
    /// Index into the loaded scenario's action set; replaces `buttons` and `touch` when set.
    pub discrete: Option<u32>,
}

impl Action {
    pub fn buttons(buttons: &[Button]) -> Self {
        Action {
            buttons: buttons.to_vec(),
            ..Default::default()
        }
    }

    /// One of the loaded scenario's discrete actions (see [`Session::load_scenario`]).
    pub fn discrete(index: u32) -> Self {
        Action {
            discrete: Some(index),
            ..Default::default()
        }
    }

    fn to_pb(&self) -> pb::Action {
        pb::Action {
            buttons: self.buttons.iter().map(|&button| button as i32).collect(),
            touch: self.touch.map(|(x, y)| pb::TouchPoint { x, y }),
            discrete: self.discrete,
        }
    }
}

/// What one session looks like after a [`Batch::step`] or [`Session::reset_episode`].
#[derive(Clone, Debug)]
pub struct Observation {
    pub status: Status,
    /// Set when [`ObservationSpec::screen`] is.
    pub screen: Option<Image>,
    /// One entry per [`ObservationSpec::ram`] range.
    pub ram: Vec<Vec<u8>>,
    /// The scenario's variables, with [`ObservationSpec::variables`] (order:
    /// [`ScenarioInfo::variables`]).
    pub variables: Vec<f64>,
    /// With a scenario: the weighted change of its variables since the previous observation.
    pub reward: f64,
    /// With a scenario: its done conditions hold.
    pub terminated: bool,
    /// With a scenario: the episode reached `max_episode_frames`.
    pub truncated: bool,
}

impl From<pb::Observation> for Observation {
    fn from(observation: pb::Observation) -> Self {
        Observation {
            status: observation.status.unwrap_or_default().into(),
            screen: observation.screen,
            ram: observation.ram,
            variables: observation.variables,
            reward: observation.reward,
            terminated: observation.terminated,
            truncated: observation.truncated,
        }
    }
}

/// Several sessions on one server, stepped together with one `StepBatch` call: the server runs
/// them concurrently, one thread each.
///
/// ```no_run
/// # async fn run() -> Result<(), dust_client::Error> {
/// use dust_client::{Action, Batch, Button};
/// let batch = Batch::launch("game.nds", &Default::default(), 8).await?;
/// let actions = vec![Action::buttons(&[Button::A]); batch.len()];
/// let observations = batch.step(&actions, 4).await?;
/// assert_eq!(observations[0].status.frame, 4);
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct Batch {
    client: Client,
    sessions: Vec<Session>,
    observation: ObservationSpec,
}

impl Batch {
    /// Groups existing sessions; they must all be on `client`'s server.
    pub fn new(client: Client, sessions: Vec<Session>) -> Self {
        Batch {
            client,
            sessions,
            observation: ObservationSpec::default(),
        }
    }

    /// Creates `count` sessions with `rom` on `client`'s server.
    pub async fn create(
        client: &Client,
        rom: impl AsRef<Path>,
        opts: &SessionOptions,
        count: usize,
    ) -> Result<Self> {
        let rom = rom.as_ref().to_owned();
        let mut tasks = tokio::task::JoinSet::new();
        for index in 0..count {
            let (client, rom, opts) = (client.clone(), rom.clone(), opts.clone());
            tasks.spawn(async move { (index, client.create_session(rom, &opts).await) });
        }
        let mut sessions: Vec<Option<Session>> = vec![None; count];
        while let Some(joined) = tasks.join_next().await {
            let (index, session) = joined.map_err(|err| Error::Io(io::Error::other(err)))?;
            sessions[index] = Some(session?);
        }
        Ok(Batch::new(
            client.clone(),
            sessions.into_iter().map(Option::unwrap).collect(),
        ))
    }

    /// Starts a `dust-headless` (see [`launch`]) hosting `count` sessions with `rom`; the server
    /// is killed when the batch drops.
    pub async fn launch(rom: impl AsRef<Path>, opts: &LaunchOptions, count: usize) -> Result<Self> {
        let first = launch(rom.as_ref(), opts).await?;
        let mut batch =
            Batch::create(first.client(), rom, &opts.session, count.saturating_sub(1)).await?;
        if count > 0 {
            batch.sessions.insert(0, first);
        }
        Ok(batch)
    }

    /// Sets what [`Batch::step`] returns besides each session's status.
    pub fn with_observation(mut self, observation: ObservationSpec) -> Self {
        self.observation = observation;
        self
    }

    pub fn sessions(&self) -> &[Session] {
        &self.sessions
    }

    pub fn len(&self) -> usize {
        self.sessions.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sessions.is_empty()
    }

    /// The observation spec [`Batch::step`] uses.
    pub fn observation(&self) -> &ObservationSpec {
        &self.observation
    }

    /// Steps every session `frames` frames (0 = the scenario's frame skip, or 1 without a
    /// scenario), session `i` holding `actions[i]`;
    /// returns the observations in session order. `actions` must have one entry per session.
    pub async fn step(&self, actions: &[Action], frames: u32) -> Result<Vec<Observation>> {
        if actions.len() != self.sessions.len() {
            return Err(Error::Rpc(tonic::Status::invalid_argument(format!(
                "{} actions for {} sessions",
                actions.len(),
                self.sessions.len()
            ))));
        }
        let response = self
            .client
            .grpc()
            .step_batch(pb::StepBatchRequest {
                items: self
                    .sessions
                    .iter()
                    .zip(actions)
                    .map(|(session, action)| pb::BatchItem {
                        session_id: session.id.clone(),
                        action: Some(action.to_pb()),
                        frames,
                    })
                    .collect(),
                observation: Some(self.observation.clone()),
            })
            .await?
            .into_inner();
        Ok(response
            .observations
            .into_iter()
            .map(Observation::from)
            .collect())
    }

    /// Steps every session with the same action.
    pub async fn step_all(&self, action: &Action, frames: u32) -> Result<Vec<Observation>> {
        self.step(&vec![action.clone(); self.sessions.len()], frames)
            .await
    }
}
