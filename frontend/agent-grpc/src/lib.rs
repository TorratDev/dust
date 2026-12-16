//! tonic server for `proto/dust_agent.proto`: many sessions per process, one worker thread each.
//! A host process (the desktop GUI) can also expose its own emulator as a session, see
//! [`Registry::host`].

mod worker;

pub mod pb {
    tonic::include_proto!("dust_agent");
}

use dust_agent::{
    ConfigRequest, ConfigUpdate, Control, ControlReturned, Cpu, HandoffState, Hook, HookHit,
    HookKind, HostConfig, ImageFormat, InputStep, Keys, LogEntry, LogLevel, MemRange, SaveFormat,
    SessionOptions, LID_CLOSED,
};
use pb::dust_agent_server::{DustAgent, DustAgentServer};
use std::{
    collections::HashMap,
    net::SocketAddr,
    path::PathBuf,
    pin::Pin,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use tokio::{net::TcpListener, sync::broadcast};
use tokio_stream::{
    wrappers::{errors::BroadcastStreamRecvError, BroadcastStream, TcpListenerStream},
    Stream, StreamExt,
};
use tonic::{Request, Response, Status};
use worker::{CallError, Worker};
pub use worker::{HostedJobs, HostedPoller};

/// Largest request or reply: save states (main RAM alone is 4 MiB) and big reads don't fit in
/// gRPC's default 4 MiB.
pub const MAX_MESSAGE_SIZE: usize = 64 << 20;

type Sessions = Arc<Mutex<HashMap<String, Worker>>>;

#[derive(Default)]
pub struct AgentService {
    sessions: Sessions,
    next_id: AtomicU64,
}

/// A handle to a service's sessions, usable from outside the server (e.g. by the desktop GUI).
#[derive(Clone)]
pub struct Registry {
    sessions: Sessions,
}

impl Registry {
    /// Exposes a session that lives on the caller's thread under `session_id`, replacing any
    /// session with that id. The caller polls the returned jobs with
    /// [`HostedJobs::run_pending`]; calls fail with `ABORTED` once it drops them. Hosted sessions
    /// can't be destroyed over the API.
    pub fn host(&self, session_id: impl Into<String>) -> HostedJobs {
        let (worker, jobs) = Worker::hosted();
        self.sessions
            .lock()
            .unwrap()
            .insert(session_id.into(), worker);
        jobs
    }

    /// Removes a session; calls with its id then fail with `NOT_FOUND`.
    pub fn remove(&self, session_id: &str) {
        self.sessions.lock().unwrap().remove(session_id);
    }
}

impl AgentService {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn registry(&self) -> Registry {
        Registry {
            sessions: Arc::clone(&self.sessions),
        }
    }

    pub fn into_server(self) -> DustAgentServer<Self> {
        DustAgentServer::new(self)
            .max_decoding_message_size(MAX_MESSAGE_SIZE)
            .max_encoding_message_size(MAX_MESSAGE_SIZE)
    }

    fn worker(&self, session_id: &str) -> Result<Worker, Status> {
        self.sessions
            .lock()
            .unwrap()
            .get(session_id)
            .cloned()
            .ok_or_else(|| Status::not_found(format!("no session with id {session_id:?}")))
    }

    async fn call<R: Send + 'static>(
        &self,
        session_id: &str,
        f: impl FnOnce(&mut dust_agent::Session) -> R + Send + 'static,
    ) -> Result<R, Status> {
        // Don't hold on to the worker while waiting: destroying the session must be able to
        // drop its last handle and abort a step stopped at a hook hit.
        let result = self.worker(session_id)?.call(f);
        result.await.map_err(stopped)
    }
}

impl AgentService {
    /// Passes a settings request to the session's host and waits for its reply (from the host's
    /// UI thread, without blocking the session's thread).
    async fn config_request(
        &self,
        session_id: &str,
        request: ConfigRequest,
    ) -> Result<pb::Config, Status> {
        let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
        self.call(session_id, move |session| {
            session.config_request(
                request,
                Box::new(move |result| {
                    let _ = reply_tx.send(result);
                }),
            )
        })
        .await?
        .map_err(agent_error)?;
        match reply_rx.await {
            Ok(Ok(config)) => Ok(host_config_to_pb(config)),
            Ok(Err(msg)) => Err(Status::invalid_argument(msg)),
            Err(_) => Err(Status::aborted(
                "the host stopped before handling the settings request",
            )),
        }
    }
}

fn stopped(_: CallError) -> Status {
    Status::aborted("the session's worker thread stopped")
}

/// Serves the API on `listener` until the process exits.
pub async fn serve(listener: TcpListener) -> Result<(), tonic::transport::Error> {
    serve_service(listener, AgentService::new()).await
}

/// Like [`serve`], with a service created beforehand (to keep its [`AgentService::registry`]).
pub async fn serve_service(
    listener: TcpListener,
    service: AgentService,
) -> Result<(), tonic::transport::Error> {
    tonic::transport::Server::builder()
        .add_service(service.into_server())
        .serve_with_incoming(TcpListenerStream::new(listener).map(|stream| {
            // Small request/response exchanges (such as a hook hit and its Continue) otherwise
            // wait out Nagle's algorithm and delayed ACKs: about 40 ms each.
            let stream = stream?;
            stream.set_nodelay(true)?;
            Ok::<_, std::io::Error>(stream)
        }))
        .await
}

/// Binds `addr` (port 0 picks a free port) and returns the listener with its bound address.
pub async fn bind(addr: SocketAddr) -> std::io::Result<(TcpListener, SocketAddr)> {
    let listener = TcpListener::bind(addr).await?;
    let local_addr = listener.local_addr()?;
    Ok((listener, local_addr))
}

fn status_to_pb(status: dust_agent::Status) -> pb::SessionStatus {
    pb::SessionStatus {
        frame: status.frame,
        game_title: status.game_title,
        paused: status.paused,
        control: match status.control {
            Control::Agent => pb::Control::Agent,
            Control::Human => pb::Control::Human,
            Control::Shared => pb::Control::Shared,
        } as i32,
        console: console_to_pb(status.console) as i32,
        screen_width: status.screen_width,
        screen_height: status.screen_height,
    }
}

fn console_to_pb(kind: dust_agent::ConsoleKind) -> pb::ConsoleKind {
    match kind {
        dust_agent::ConsoleKind::Ds => pb::ConsoleKind::ConsoleDs,
        dust_agent::ConsoleKind::Ctr => pb::ConsoleKind::Console3ds,
        dust_agent::ConsoleKind::Nx => pb::ConsoleKind::ConsoleSwitch,
    }
}

fn console_from_pb(console: i32) -> Result<Option<dust_agent::ConsoleKind>, Status> {
    match pb::ConsoleKind::try_from(console) {
        Ok(pb::ConsoleKind::ConsoleAuto) => Ok(None),
        Ok(pb::ConsoleKind::ConsoleDs) => Ok(Some(dust_agent::ConsoleKind::Ds)),
        Ok(pb::ConsoleKind::Console3ds) => Ok(Some(dust_agent::ConsoleKind::Ctr)),
        Ok(pb::ConsoleKind::ConsoleSwitch) => Ok(Some(dust_agent::ConsoleKind::Nx)),
        Err(_) => Err(Status::invalid_argument(format!(
            "unknown console {console}"
        ))),
    }
}

fn control_from_pb(control: i32) -> Result<Control, Status> {
    match pb::Control::try_from(control) {
        Ok(pb::Control::Agent) => Ok(Control::Agent),
        Ok(pb::Control::Human) => Ok(Control::Human),
        Ok(pb::Control::Shared) => Ok(Control::Shared),
        Err(_) => Err(Status::invalid_argument(format!(
            "unknown control {control}"
        ))),
    }
}

fn control_returned_to_pb(returned: &ControlReturned) -> pb::ControlReturned {
    pb::ControlReturned {
        frames_played: returned.frames_played,
        state_before: returned.state_before.clone(),
        state_after: returned.state_after.clone(),
    }
}

pub(crate) fn control_returned_event(returned: &ControlReturned) -> pb::Event {
    pb::Event {
        kind: Some(pb::event::Kind::ControlReturned(control_returned_to_pb(
            returned,
        ))),
    }
}

fn host_config_to_pb(config: HostConfig) -> pb::Config {
    pb::Config {
        framerate_ratio_limit: config.framerate_ratio_limit,
        sync_to_audio: config.sync_to_audio,
        input_map_json: config.input_map_json,
    }
}

fn agent_error(err: dust_agent::Error) -> Status {
    use dust_agent::Error;
    match err {
        Error::Shutdown
        | Error::StoppedAtHook
        | Error::NotStopped
        | Error::NotCurrentHit { .. }
        | Error::NoHost
        | Error::HumanHasControl
        | Error::NoHelpRequest
        | Error::NoScenario => Status::failed_precondition(err.to_string()),
        Error::NoSuchHook(_) => Status::not_found(err.to_string()),
        Error::Interrupted | Error::Cancelled => Status::aborted(err.to_string()),
        Error::NoSave => Status::failed_precondition(err.to_string()),
        _ => Status::invalid_argument(err.to_string()),
    }
}

fn cpu_from_pb(cpu: i32) -> Result<Cpu, Status> {
    match pb::Cpu::try_from(cpu) {
        Ok(pb::Cpu::Arm9) => Ok(Cpu::Arm9),
        Ok(pb::Cpu::Arm7) => Ok(Cpu::Arm7),
        Err(_) => Err(Status::invalid_argument(format!("unknown cpu {cpu}"))),
    }
}

fn cpu_to_pb(cpu: Cpu) -> pb::Cpu {
    match cpu {
        Cpu::Arm9 => pb::Cpu::Arm9,
        Cpu::Arm7 => pb::Cpu::Arm7,
    }
}

fn hook_kind_to_pb(kind: HookKind) -> pb::HookKind {
    match kind {
        HookKind::Breakpoint => pb::HookKind::Breakpoint,
        HookKind::WriteWatchpoint => pb::HookKind::WriteWatchpoint,
        HookKind::ReadWatchpoint => pb::HookKind::ReadWatchpoint,
    }
}

fn ranges_from_pb(ranges: Vec<pb::MemRange>) -> Vec<MemRange> {
    ranges
        .into_iter()
        .map(|range| MemRange {
            addr: range.addr,
            len: range.len,
        })
        .collect()
}

fn hook_to_pb(hook: &Hook) -> pb::Hook {
    pb::Hook {
        id: hook.id,
        kind: hook_kind_to_pb(hook.kind) as i32,
        cpu: cpu_to_pb(hook.cpu) as i32,
        addr: hook.addr,
        size: hook.size,
        reads: hook
            .reads
            .iter()
            .map(|range| pb::MemRange {
                addr: range.addr,
                len: range.len,
            })
            .collect(),
    }
}

pub(crate) fn hit_event(hit: &HookHit) -> pb::Event {
    pb::Event {
        kind: Some(pb::event::Kind::HookHit(pb::HookHit {
            id: hit.id,
            kind: hook_kind_to_pb(hit.kind) as i32,
            cpu: cpu_to_pb(hit.cpu) as i32,
            addr: hit.addr,
            value: hit.value,
            frame: hit.frame,
            regs: Some(pb::Regs {
                gprs: hit.regs.gprs.to_vec(),
                cpsr: hit.regs.cpsr,
            }),
            reads: hit.reads.clone(),
            seq: hit.seq,
            size: hit.size,
        })),
    }
}

fn buttons_from_pb(buttons: &[i32]) -> Result<(Keys, dust_agent::ConsoleButtons), Status> {
    use dust_agent::ConsoleButtons;
    let mut keys = Keys::empty();
    let mut extra = ConsoleButtons::empty();
    for &button in buttons {
        match pb::Button::try_from(button) {
            Ok(pb::Button::A) => keys |= Keys::A,
            Ok(pb::Button::B) => keys |= Keys::B,
            Ok(pb::Button::Select) => keys |= Keys::SELECT,
            Ok(pb::Button::Start) => keys |= Keys::START,
            Ok(pb::Button::Right) => keys |= Keys::RIGHT,
            Ok(pb::Button::Left) => keys |= Keys::LEFT,
            Ok(pb::Button::Up) => keys |= Keys::UP,
            Ok(pb::Button::Down) => keys |= Keys::DOWN,
            Ok(pb::Button::R) => keys |= Keys::R,
            Ok(pb::Button::L) => keys |= Keys::L,
            Ok(pb::Button::X) => keys |= Keys::X,
            Ok(pb::Button::Y) => keys |= Keys::Y,
            Ok(pb::Button::Debug) => keys |= Keys::DEBUG,
            Ok(pb::Button::LidClosed) => keys |= LID_CLOSED,
            Ok(pb::Button::Zl) => extra |= ConsoleButtons::ZL,
            Ok(pb::Button::Zr) => extra |= ConsoleButtons::ZR,
            Ok(pb::Button::L3) => extra |= ConsoleButtons::L3,
            Ok(pb::Button::R3) => extra |= ConsoleButtons::R3,
            Ok(pb::Button::Home) => extra |= ConsoleButtons::HOME,
            Ok(pb::Button::Capture) => extra |= ConsoleButtons::CAPTURE,
            Err(_) => return Err(Status::invalid_argument(format!("unknown button {button}"))),
        }
    }
    Ok((keys, extra))
}

fn keys_from_pb(buttons: &[i32]) -> Result<Keys, Status> {
    buttons_from_pb(buttons).map(|(keys, _)| keys)
}

fn image_format_from_pb(format: i32) -> Result<ImageFormat, Status> {
    match pb::ImageFormat::try_from(format) {
        Ok(pb::ImageFormat::RawRgb) => Ok(ImageFormat::RawRgb),
        Ok(pb::ImageFormat::Png) => Ok(ImageFormat::Png),
        Ok(pb::ImageFormat::RawGray) => Ok(ImageFormat::RawGray),
        Err(_) => Err(Status::invalid_argument(format!(
            "unknown image format {format}"
        ))),
    }
}

fn save_format_from_pb(format: i32) -> Result<SaveFormat, Status> {
    match pb::SaveFormat::try_from(format) {
        Ok(pb::SaveFormat::Raw) => Ok(SaveFormat::Raw),
        Ok(pb::SaveFormat::Dsv) => Ok(SaveFormat::Dsv),
        Err(_) => Err(Status::invalid_argument(format!(
            "unknown save format {format}"
        ))),
    }
}

fn required_path(path: String) -> Result<PathBuf, Status> {
    if path.is_empty() {
        return Err(Status::invalid_argument("path is required"));
    }
    Ok(PathBuf::from(path))
}

fn touch_coord(value: u32) -> u16 {
    // Out-of-range values stay out of range and are rejected by the session.
    value.min(u16::MAX as u32) as u16
}

fn step_response(result: dust_agent::StepResult) -> pb::StepResponse {
    pb::StepResponse {
        status: Some(status_to_pb(result.status)),
        changes: result
            .changes
            .into_iter()
            .map(|change| pb::WatchChange {
                watch_id: change.watch_id,
                addr: change.addr,
                old_data: change.old_data,
                new_data: change.new_data,
            })
            .collect(),
    }
}

fn log_level_from_pb(level: i32) -> Result<LogLevel, Status> {
    match pb::LogLevel::try_from(level) {
        Ok(pb::LogLevel::Trace) => Ok(LogLevel::Trace),
        Ok(pb::LogLevel::Debug) => Ok(LogLevel::Debug),
        Ok(pb::LogLevel::Info) => Ok(LogLevel::Info),
        Ok(pb::LogLevel::Warning) => Ok(LogLevel::Warning),
        Ok(pb::LogLevel::Error) => Ok(LogLevel::Error),
        Err(_) => Err(Status::invalid_argument(format!(
            "unknown log level {level}"
        ))),
    }
}

pub(crate) fn log_event(entry: &LogEntry) -> pb::Event {
    pb::Event {
        kind: Some(pb::event::Kind::Log(log_entry_to_pb(entry))),
    }
}

fn log_entry_to_pb(entry: &LogEntry) -> pb::LogEntry {
    pb::LogEntry {
        seq: entry.seq,
        frame: entry.frame,
        level: match entry.level {
            LogLevel::Trace => pb::LogLevel::Trace,
            LogLevel::Debug => pb::LogLevel::Debug,
            LogLevel::Info => pb::LogLevel::Info,
            LogLevel::Warning => pb::LogLevel::Warning,
            LogLevel::Error => pb::LogLevel::Error,
        } as i32,
        message: entry.message.clone(),
        fields: entry
            .fields
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
    }
}

fn image_format_to_pb(format: ImageFormat) -> pb::ImageFormat {
    match format {
        ImageFormat::RawRgb => pb::ImageFormat::RawRgb,
        ImageFormat::Png => pb::ImageFormat::Png,
        ImageFormat::RawGray => pb::ImageFormat::RawGray,
    }
}

/// A `BatchItem`, checked and converted before any session steps.
struct BatchJob {
    worker: Worker,
    session_id: String,
    step: InputStep,
}

fn batch_job(service: &AgentService, item: pb::BatchItem) -> Result<BatchJob, Status> {
    let worker = service.worker(&item.session_id)?;
    let scenario = worker.scenario();
    let action = item.action.unwrap_or_default();
    let keys = match action.discrete {
        Some(index) => {
            let Some(scenario) = &scenario else {
                return Err(Status::failed_precondition(format!(
                    "session {:?}: discrete actions need a loaded scenario (LoadScenario)",
                    item.session_id
                )));
            };
            *scenario.actions.get(index as usize).ok_or_else(|| {
                Status::invalid_argument(format!(
                    "session {:?}: discrete action {index} is out of range (the scenario has {})",
                    item.session_id,
                    scenario.actions.len()
                ))
            })?
        }
        None => keys_from_pb(&action.buttons)?,
    };
    let touch = match action.discrete {
        Some(_) => None,
        None => action
            .touch
            .map(|p| {
                let (x, y) = (touch_coord(p.x), touch_coord(p.y));
                if x >= dust_agent::TOUCH_WIDTH || y >= dust_agent::TOUCH_HEIGHT {
                    return Err(Status::invalid_argument(format!(
                        "session {:?}: touch position ({}, {}) is outside the 256x192 screen",
                        item.session_id, p.x, p.y
                    )));
                }
                Ok([x, y])
            })
            .transpose()?,
    };
    let frames = match item.frames {
        0 => scenario.as_ref().map_or(1, |scenario| scenario.frame_skip),
        frames => frames,
    };
    Ok(BatchJob {
        worker,
        step: InputStep {
            keys,
            touch,
            frames,
        },
        session_id: item.session_id,
    })
}

fn check_observation_spec(spec: &pb::ObservationSpec) -> Result<(), Status> {
    if spec.downscale > dust_agent::SCREENSHOT_WIDTH {
        return Err(Status::invalid_argument(format!(
            "downscale {} is larger than the screen width",
            spec.downscale
        )));
    }
    Ok(())
}

/// Steps one batch item and builds its observation; runs on the session's thread.
fn step_and_observe(
    session: &mut dust_agent::Session,
    step: InputStep,
    spec: &pb::ObservationSpec,
) -> Result<pb::Observation, dust_agent::Error> {
    session.sequence(&[step])?;
    let transition = match session.scenario() {
        Some(_) => Some(session.scenario_step()?),
        None => None,
    };
    observe(session, spec, transition)
}

/// Builds an observation of the session's current state; `transition` is the scenario's.
fn observe(
    session: &mut dust_agent::Session,
    spec: &pb::ObservationSpec,
    transition: Option<dust_agent::Transition>,
) -> Result<pb::Observation, dust_agent::Error> {
    if spec.variables && transition.is_none() {
        return Err(dust_agent::Error::NoScenario);
    }
    let screen = if spec.screen {
        let image = session.observe_screen(spec.grayscale, spec.downscale)?;
        Some(pb::Image {
            width: image.width,
            height: image.height,
            format: image_format_to_pb(image.format) as i32,
            data: image.data,
        })
    } else {
        None
    };
    let ram = spec
        .ram
        .iter()
        .map(|range| session.read(dust_agent::Cpu::Arm9, range.addr, range.len))
        .collect::<Result<_, _>>()?;
    let transition = transition.unwrap_or(dust_agent::Transition {
        variables: Vec::new(),
        reward: 0.0,
        terminated: false,
        truncated: false,
    });
    Ok(pb::Observation {
        session_id: String::new(),
        status: Some(status_to_pb(session.status())),
        screen,
        ram,
        variables: if spec.variables {
            transition.variables
        } else {
            Vec::new()
        },
        reward: transition.reward,
        terminated: transition.terminated,
        truncated: transition.truncated,
    })
}

fn optional_path(path: String) -> Option<PathBuf> {
    (!path.is_empty()).then(|| PathBuf::from(path))
}

/// Implements the listed methods and makes every other RPC return `UNIMPLEMENTED`.
macro_rules! service_impl {
    (
        { $($implemented:tt)* }
        $( $method:ident ( $req:ty ) -> $resp:ty; )*
    ) => {
        #[tonic::async_trait]
        impl DustAgent for AgentService {
            $($implemented)*

            $(
                async fn $method(
                    &self,
                    _request: Request<$req>,
                ) -> Result<Response<$resp>, Status> {
                    Err(Status::unimplemented(concat!(
                        stringify!($method),
                        " is not implemented yet"
                    )))
                }
            )*
        }
    };
}

service_impl! {
    {
        type EventsStream = Pin<Box<dyn Stream<Item = Result<pb::Event, Status>> + Send>>;

        async fn create_session(
            &self,
            request: Request<pb::CreateSessionRequest>,
        ) -> Result<Response<pb::CreateSessionResponse>, Status> {
            let request = request.into_inner();
            if request.rom_path.is_empty() {
                return Err(Status::invalid_argument("rom_path is required"));
            }
            let opts = SessionOptions {
                console: console_from_pb(request.console)?,
                firmware: optional_path(request.firmware_path),
                arm7_bios: optional_path(request.arm7_bios_path),
                arm9_bios: optional_path(request.arm9_bios_path),
                rtc_unix_time: request.rtc_unix_time,
                save: optional_path(request.save_path),
            };
            let session_id = (self.next_id.fetch_add(1, Ordering::Relaxed) + 1).to_string();
            let hit_timeout = (request.hit_timeout_ms != 0)
                .then(|| std::time::Duration::from_millis(request.hit_timeout_ms.into()));
            let worker = Worker::spawn(
                session_id.clone(),
                request.rom_path.into(),
                opts,
                hit_timeout,
            )
            .await
                .map_err(agent_error)?;
            let status = worker
                .call(|session| session.status())
                .await
                .map_err(|CallError::Stopped| Status::internal("session thread stopped"))?;
            self.sessions
                .lock()
                .unwrap()
                .insert(session_id.clone(), worker);
            Ok(Response::new(pb::CreateSessionResponse {
                session_id,
                status: Some(status_to_pb(status)),
            }))
        }

        async fn destroy_session(
            &self,
            request: Request<pb::SessionRequest>,
        ) -> Result<Response<pb::Empty>, Status> {
            let session_id = request.into_inner().session_id;
            let mut sessions = self.sessions.lock().unwrap();
            let worker = sessions
                .get(&session_id)
                .ok_or_else(|| Status::not_found(format!("no session with id {session_id:?}")))?;
            if worker.is_hosted() {
                return Err(Status::failed_precondition(format!(
                    "session {session_id:?} belongs to its host (the GUI) and can't be destroyed"
                )));
            }
            sessions.remove(&session_id);
            Ok(Response::new(pb::Empty {}))
        }

        async fn get_status(
            &self,
            request: Request<pb::SessionRequest>,
        ) -> Result<Response<pb::SessionStatus>, Status> {
            let status = self
                .call(&request.into_inner().session_id, |session| session.status())
                .await?;
            Ok(Response::new(status_to_pb(status)))
        }

        async fn step(
            &self,
            request: Request<pb::StepRequest>,
        ) -> Result<Response<pb::StepResponse>, Status> {
            let request = request.into_inner();
            let frames = request.frames;
            let result = self
                .call(&request.session_id, move |session| session.step(frames))
                .await?
                .map_err(agent_error)?;
            Ok(Response::new(step_response(result)))
        }

        async fn read(
            &self,
            request: Request<pb::ReadRequest>,
        ) -> Result<Response<pb::ReadResponse>, Status> {
            let request = request.into_inner();
            let cpu = cpu_from_pb(request.cpu)?;
            let data = self
                .call(&request.session_id, move |session| {
                    session.read(cpu, request.addr, request.len)
                })
                .await?
                .map_err(agent_error)?;
            Ok(Response::new(pb::ReadResponse { data }))
        }

        async fn read_many(
            &self,
            request: Request<pb::ReadManyRequest>,
        ) -> Result<Response<pb::ReadManyResponse>, Status> {
            let request = request.into_inner();
            let cpu = cpu_from_pb(request.cpu)?;
            let data = self
                .call(&request.session_id, move |session| {
                    request
                        .ranges
                        .iter()
                        .map(|range| session.read(cpu, range.addr, range.len))
                        .collect::<Result<Vec<_>, _>>()
                })
                .await?
                .map_err(agent_error)?;
            Ok(Response::new(pb::ReadManyResponse { data }))
        }

        async fn write(
            &self,
            request: Request<pb::WriteRequest>,
        ) -> Result<Response<pb::Empty>, Status> {
            let request = request.into_inner();
            let cpu = cpu_from_pb(request.cpu)?;
            let value = request
                .value
                .ok_or_else(|| Status::invalid_argument("data or word is required"))?;
            self.call(&request.session_id, move |session| match value {
                pb::write_request::Value::Data(data) => session.write(cpu, request.addr, &data),
                pb::write_request::Value::Word(word) => {
                    session.write_value(cpu, request.addr, word.value, word.size)
                }
            })
            .await?
            .map_err(agent_error)?;
            Ok(Response::new(pb::Empty {}))
        }

        async fn get_regs(
            &self,
            request: Request<pb::RegsRequest>,
        ) -> Result<Response<pb::Regs>, Status> {
            let request = request.into_inner();
            let cpu = cpu_from_pb(request.cpu)?;
            let regs = self
                .call(&request.session_id, move |session| session.regs(cpu))
                .await?;
            Ok(Response::new(pb::Regs {
                gprs: regs.gprs.to_vec(),
                cpsr: regs.cpsr,
            }))
        }

        async fn set_reg(
            &self,
            request: Request<pb::SetRegRequest>,
        ) -> Result<Response<pb::Empty>, Status> {
            let request = request.into_inner();
            let cpu = cpu_from_pb(request.cpu)?;
            self.call(&request.session_id, move |session| {
                session.set_reg(cpu, request.reg, request.value)
            })
            .await?
            .map_err(agent_error)?;
            Ok(Response::new(pb::Empty {}))
        }

        async fn watch(
            &self,
            request: Request<pb::WatchRequest>,
        ) -> Result<Response<pb::WatchResponse>, Status> {
            let request = request.into_inner();
            let cpu = cpu_from_pb(request.cpu)?;
            let watch_id = self
                .call(&request.session_id, move |session| {
                    session.watch(cpu, request.addr, request.len)
                })
                .await?
                .map_err(agent_error)?;
            Ok(Response::new(pb::WatchResponse { watch_id }))
        }

        async fn unwatch(
            &self,
            request: Request<pb::UnwatchRequest>,
        ) -> Result<Response<pb::Empty>, Status> {
            let request = request.into_inner();
            self.call(&request.session_id, move |session| {
                session.unwatch(request.watch_id)
            })
            .await?
            .map_err(agent_error)?;
            Ok(Response::new(pb::Empty {}))
        }

        async fn pause(
            &self,
            request: Request<pb::SessionRequest>,
        ) -> Result<Response<pb::SessionStatus>, Status> {
            let status = self
                .call(&request.into_inner().session_id, |session| {
                    session.pause();
                    session.status()
                })
                .await?;
            Ok(Response::new(status_to_pb(status)))
        }

        async fn resume(
            &self,
            request: Request<pb::SessionRequest>,
        ) -> Result<Response<pb::SessionStatus>, Status> {
            let status = self
                .call(&request.into_inner().session_id, |session| {
                    session.resume();
                    session.status()
                })
                .await?;
            Ok(Response::new(status_to_pb(status)))
        }

        async fn reset(
            &self,
            request: Request<pb::SessionRequest>,
        ) -> Result<Response<pb::SessionStatus>, Status> {
            let status = self
                .call(&request.into_inner().session_id, |session| {
                    session.reset().map(|()| session.status())
                })
                .await?
                .map_err(agent_error)?;
            Ok(Response::new(status_to_pb(status)))
        }

        async fn press(
            &self,
            request: Request<pb::PressRequest>,
        ) -> Result<Response<pb::StepResponse>, Status> {
            let request = request.into_inner();
            let ((keys, extra), frames) = (buttons_from_pb(&request.buttons)?, request.frames);
            let status = self
                .call(&request.session_id, move |session| {
                    session.press_all(keys, extra, frames)
                })
                .await?
                .map_err(agent_error)?;
            Ok(Response::new(step_response(status)))
        }

        async fn hold(
            &self,
            request: Request<pb::ButtonsRequest>,
        ) -> Result<Response<pb::Empty>, Status> {
            let request = request.into_inner();
            let (keys, extra) = buttons_from_pb(&request.buttons)?;
            self.call(&request.session_id, move |session| {
                session.hold(keys);
                session.hold_extra(extra);
            })
            .await?;
            Ok(Response::new(pb::Empty {}))
        }

        async fn release(
            &self,
            request: Request<pb::ButtonsRequest>,
        ) -> Result<Response<pb::Empty>, Status> {
            let request = request.into_inner();
            let (keys, extra) = buttons_from_pb(&request.buttons)?;
            self.call(&request.session_id, move |session| {
                session.release(keys);
                session.release_extra(extra);
            })
            .await?;
            Ok(Response::new(pb::Empty {}))
        }

        async fn set_sticks(
            &self,
            request: Request<pb::SetSticksRequest>,
        ) -> Result<Response<pb::Empty>, Status> {
            let request = request.into_inner();
            let left = request.left.map(|s| [s.x, s.y]);
            let right = request.right.map(|s| [s.x, s.y]);
            self.call(&request.session_id, move |session| {
                session.set_sticks(left, right);
            })
            .await?;
            Ok(Response::new(pb::Empty {}))
        }

        async fn touch(
            &self,
            request: Request<pb::TouchRequest>,
        ) -> Result<Response<pb::StepResponse>, Status> {
            let request = request.into_inner();
            let (x, y, frames) = (touch_coord(request.x), touch_coord(request.y), request.frames);
            let status = self
                .call(&request.session_id, move |session| session.touch(x, y, frames))
                .await?
                .map_err(agent_error)?;
            Ok(Response::new(step_response(status)))
        }

        async fn touch_end(
            &self,
            request: Request<pb::SessionRequest>,
        ) -> Result<Response<pb::Empty>, Status> {
            self.call(&request.into_inner().session_id, |session| session.touch_end())
                .await?;
            Ok(Response::new(pb::Empty {}))
        }

        async fn sequence(
            &self,
            request: Request<pb::SequenceRequest>,
        ) -> Result<Response<pb::StepResponse>, Status> {
            let request = request.into_inner();
            let steps = request
                .steps
                .iter()
                .map(|step| {
                    Ok(InputStep {
                        keys: keys_from_pb(&step.buttons)?,
                        touch: step.touch.map(|p| [touch_coord(p.x), touch_coord(p.y)]),
                        frames: step.frames,
                    })
                })
                .collect::<Result<Vec<_>, Status>>()?;
            let status = self
                .call(&request.session_id, move |session| session.sequence(&steps))
                .await?
                .map_err(agent_error)?;
            Ok(Response::new(step_response(status)))
        }

        async fn screenshot(
            &self,
            request: Request<pb::ScreenshotRequest>,
        ) -> Result<Response<pb::Image>, Status> {
            let request = request.into_inner();
            let format = image_format_from_pb(request.format)?;
            let image = self
                .call(&request.session_id, move |session| session.screenshot(format))
                .await?
                .map_err(agent_error)?;
            Ok(Response::new(pb::Image {
                width: image.width,
                height: image.height,
                format: request.format,
                data: image.data,
            }))
        }

        async fn step_batch(
            &self,
            request: Request<pb::StepBatchRequest>,
        ) -> Result<Response<pb::StepBatchResponse>, Status> {
            let request = request.into_inner();
            let spec = std::sync::Arc::new(request.observation.unwrap_or_default());
            check_observation_spec(&spec)?;
            let mut seen = std::collections::HashSet::new();
            let jobs = request
                .items
                .into_iter()
                .map(|item| {
                    if !seen.insert(item.session_id.clone()) {
                        return Err(Status::invalid_argument(format!(
                            "session {:?} appears more than once",
                            item.session_id
                        )));
                    }
                    let job = batch_job(self, item)?;
                    if spec.variables && job.worker.scenario().is_none() {
                        return Err(Status::failed_precondition(format!(
                            "session {:?}: observation variables need a loaded scenario \
                             (LoadScenario)",
                            job.session_id
                        )));
                    }
                    Ok(job)
                })
                .collect::<Result<Vec<_>, _>>()?;

            // Queue every session's step before waiting on any, so they all run at once.
            let pending: Vec<_> = jobs
                .into_iter()
                .map(|job| {
                    let spec = spec.clone();
                    let reply = job
                        .worker
                        .call(move |session| step_and_observe(session, job.step, &spec));
                    (job.session_id, reply)
                })
                .collect();
            let mut observations = Vec::with_capacity(pending.len());
            let mut first_error = None;
            for (session_id, reply) in pending {
                let result = match reply.await {
                    Ok(Ok(observation)) => Ok(observation),
                    Ok(Err(err)) => Err(agent_error(err)),
                    Err(CallError::Stopped) => {
                        Err(Status::aborted("the session's worker thread stopped"))
                    }
                };
                match result {
                    Ok(mut observation) => {
                        observation.session_id = session_id;
                        observations.push(observation);
                    }
                    Err(status) => {
                        first_error.get_or_insert_with(|| {
                            Status::new(
                                status.code(),
                                format!("session {session_id:?}: {}", status.message()),
                            )
                        });
                    }
                }
            }
            match first_error {
                Some(status) => Err(status),
                None => Ok(Response::new(pb::StepBatchResponse { observations })),
            }
        }

        async fn load_scenario(
            &self,
            request: Request<pb::LoadScenarioRequest>,
        ) -> Result<Response<pb::ScenarioInfo>, Status> {
            let request = request.into_inner();
            let (data_path, scenario_path) = (
                required_path(request.data_path)?,
                required_path(request.scenario_path)?,
            );
            let worker = self.worker(&request.session_id)?;
            let scenario = tokio::task::spawn_blocking(move || {
                dust_agent::Scenario::load(&data_path, &scenario_path)
            })
            .await
            .map_err(|err| Status::internal(err.to_string()))?
            .map_err(agent_error)?;
            let scenario = Arc::new(scenario);
            let info = pb::ScenarioInfo {
                variables: scenario.variable_names(),
                actions: scenario.actions.len() as u32,
                frame_skip: scenario.frame_skip,
                start_states: scenario.start_states.len() as u32,
                max_episode_frames: scenario.max_episode_frames.unwrap_or(0),
            };
            let shared = scenario.clone();
            worker
                .call(move |session| session.load_scenario(shared))
                .await
                .map_err(stopped)?
                .map_err(agent_error)?;
            worker.set_scenario(scenario);
            Ok(Response::new(info))
        }

        async fn reset_episode(
            &self,
            request: Request<pb::ResetEpisodeRequest>,
        ) -> Result<Response<pb::Observation>, Status> {
            let request = request.into_inner();
            let spec = request.observation.unwrap_or_default();
            check_observation_spec(&spec)?;
            let seed = request.seed;
            let mut observation = self
                .call(&request.session_id, move |session| {
                    let transition = session.reset_episode(seed)?;
                    observe(session, &spec, Some(transition))
                })
                .await?
                .map_err(agent_error)?;
            observation.session_id = request.session_id;
            Ok(Response::new(observation))
        }

        async fn save_state(
            &self,
            request: Request<pb::StatePathRequest>,
        ) -> Result<Response<pb::Empty>, Status> {
            let request = request.into_inner();
            let (path, include_save) = (required_path(request.path)?, request.include_save);
            self.call(&request.session_id, move |session| {
                session.save_state(path, include_save)
            })
            .await?
            .map_err(agent_error)?;
            Ok(Response::new(pb::Empty {}))
        }

        async fn load_state(
            &self,
            request: Request<pb::StatePathRequest>,
        ) -> Result<Response<pb::SessionStatus>, Status> {
            let request = request.into_inner();
            let path = required_path(request.path)?;
            let status = self
                .call(&request.session_id, move |session| {
                    session.load_state(path).map(|()| session.status())
                })
                .await?
                .map_err(agent_error)?;
            Ok(Response::new(status_to_pb(status)))
        }

        async fn save_state_bytes(
            &self,
            request: Request<pb::SaveStateBytesRequest>,
        ) -> Result<Response<pb::StateBytes>, Status> {
            let request = request.into_inner();
            let include_save = request.include_save;
            let state = self
                .call(&request.session_id, move |session| {
                    session.save_state_bytes(include_save)
                })
                .await?
                .map_err(agent_error)?;
            Ok(Response::new(pb::StateBytes {
                state: state.state,
                save: state.save,
            }))
        }

        async fn load_state_bytes(
            &self,
            request: Request<pb::LoadStateBytesRequest>,
        ) -> Result<Response<pb::SessionStatus>, Status> {
            let request = request.into_inner();
            let (state, save) = (request.state, request.save);
            let status = self
                .call(&request.session_id, move |session| {
                    session
                        .load_state_bytes(&state, save.as_deref())
                        .map(|()| session.status())
                })
                .await?
                .map_err(agent_error)?;
            Ok(Response::new(status_to_pb(status)))
        }

        async fn export_save(
            &self,
            request: Request<pb::SaveFileRequest>,
        ) -> Result<Response<pb::Empty>, Status> {
            let request = request.into_inner();
            let format = save_format_from_pb(request.format)?;
            let path = required_path(request.path)?;
            self.call(&request.session_id, move |session| {
                session.export_save(path, format)
            })
            .await?
            .map_err(agent_error)?;
            Ok(Response::new(pb::Empty {}))
        }

        async fn import_save(
            &self,
            request: Request<pb::SaveFileRequest>,
        ) -> Result<Response<pb::Empty>, Status> {
            let request = request.into_inner();
            save_format_from_pb(request.format)?;
            let path = required_path(request.path)?;
            self.call(&request.session_id, move |session| session.import_save(path))
                .await?
                .map_err(agent_error)?;
            Ok(Response::new(pb::Empty {}))
        }

        async fn set_keypad(
            &self,
            request: Request<pb::KeypadRequest>,
        ) -> Result<Response<pb::Empty>, Status> {
            let request = request.into_inner();
            let mask = request.mask;
            self.call(&request.session_id, move |session| session.set_keypad(mask))
                .await?;
            Ok(Response::new(pb::Empty {}))
        }

        async fn memory_map(
            &self,
            request: Request<pb::SessionRequest>,
        ) -> Result<Response<pb::MemoryMapResponse>, Status> {
            let regions = self
                .call(&request.into_inner().session_id, |session| session.memory_map())
                .await?;
            Ok(Response::new(pb::MemoryMapResponse {
                regions: regions
                    .into_iter()
                    .map(|region| pb::MemoryRegion {
                        name: region.name.to_owned(),
                        cpu: cpu_to_pb(region.cpu) as i32,
                        start: region.start,
                        size: region.size,
                    })
                    .collect(),
            }))
        }

        async fn dump(
            &self,
            request: Request<pb::DumpRequest>,
        ) -> Result<Response<pb::ReadResponse>, Status> {
            let request = request.into_inner();
            let region = request.region;
            let data = self
                .call(&request.session_id, move |session| session.dump(&region))
                .await?
                .map_err(agent_error)?;
            Ok(Response::new(pb::ReadResponse { data }))
        }

        async fn disasm(
            &self,
            request: Request<pb::DisasmRequest>,
        ) -> Result<Response<pb::DisasmResponse>, Status> {
            let request = request.into_inner();
            let cpu = cpu_from_pb(request.cpu)?;
            let instrs = self
                .call(&request.session_id, move |session| {
                    session.disasm(cpu, request.addr, request.count, request.thumb)
                })
                .await?
                .map_err(agent_error)?;
            Ok(Response::new(pb::DisasmResponse {
                instructions: instrs
                    .into_iter()
                    .map(|instr| pb::Instruction {
                        addr: instr.addr,
                        raw: instr.raw,
                        text: instr.text,
                    })
                    .collect(),
            }))
        }

        async fn stats(
            &self,
            request: Request<pb::StatsRequest>,
        ) -> Result<Response<pb::EmuStats>, Status> {
            let request = request.into_inner();
            let window = request.window;
            let stats = self
                .call(&request.session_id, move |session| session.stats(window))
                .await?;
            Ok(Response::new(pb::EmuStats {
                fps: stats.fps,
                speed_percent: stats.speed_percent,
                frame_time_avg_us: stats.frame_time_avg_us,
                frame_time_max_us: stats.frame_time_max_us,
                late_frames: stats.late_frames,
                dropped_frames: stats.dropped_frames,
                total_frames: stats.total_frames,
                polygons: stats.polygons,
                vertices: stats.vertices,
                polygon_ram_overflow: stats.polygon_ram_overflow,
                vertex_ram_overflow: stats.vertex_ram_overflow,
                geometry_fifo_level: stats.geometry_fifo_level,
            }))
        }

        async fn logs(
            &self,
            request: Request<pb::LogsRequest>,
        ) -> Result<Response<pb::LogsResponse>, Status> {
            let request = request.into_inner();
            let min_level = log_level_from_pb(request.min_level)?;
            let since = request.since;
            let entries = self
                .call(&request.session_id, move |session| session.logs(since, min_level))
                .await?;
            Ok(Response::new(pb::LogsResponse {
                entries: entries.iter().map(log_entry_to_pb).collect(),
            }))
        }

        async fn break_add(
            &self,
            request: Request<pb::BreakAddRequest>,
        ) -> Result<Response<pb::HookId>, Status> {
            let request = request.into_inner();
            let (cpu, addr, reads) =
                (cpu_from_pb(request.cpu)?, request.addr, ranges_from_pb(request.reads));
            let id = self
                .call(&request.session_id, move |session| {
                    session.break_add(cpu, addr, reads)
                })
                .await?
                .map_err(agent_error)?;
            Ok(Response::new(pb::HookId { id }))
        }

        async fn break_remove(
            &self,
            request: Request<pb::HookRequest>,
        ) -> Result<Response<pb::Empty>, Status> {
            let request = request.into_inner();
            let id = request.id;
            self.call(&request.session_id, move |session| session.break_remove(id))
                .await?
                .map_err(agent_error)?;
            Ok(Response::new(pb::Empty {}))
        }

        async fn break_list(
            &self,
            request: Request<pb::SessionRequest>,
        ) -> Result<Response<pb::HookList>, Status> {
            let hooks = self
                .call(&request.into_inner().session_id, |session| {
                    session.hooks().iter().map(hook_to_pb).collect()
                })
                .await?;
            Ok(Response::new(pb::HookList { hooks }))
        }

        async fn watch_write_add(
            &self,
            request: Request<pb::WatchWriteAddRequest>,
        ) -> Result<Response<pb::HookId>, Status> {
            let request = request.into_inner();
            let (cpu, addr, size, reads) = (
                cpu_from_pb(request.cpu)?,
                request.addr,
                request.size,
                ranges_from_pb(request.reads),
            );
            let id = self
                .call(&request.session_id, move |session| {
                    session.watch_write_add(cpu, addr, size, reads)
                })
                .await?
                .map_err(agent_error)?;
            Ok(Response::new(pb::HookId { id }))
        }

        async fn watch_write_remove(
            &self,
            request: Request<pb::HookRequest>,
        ) -> Result<Response<pb::Empty>, Status> {
            let request = request.into_inner();
            let id = request.id;
            self.call(&request.session_id, move |session| session.watch_write_remove(id))
                .await?
                .map_err(agent_error)?;
            Ok(Response::new(pb::Empty {}))
        }

        async fn watch_read_add(
            &self,
            request: Request<pb::WatchWriteAddRequest>,
        ) -> Result<Response<pb::HookId>, Status> {
            let request = request.into_inner();
            let (cpu, addr, size, reads) = (
                cpu_from_pb(request.cpu)?,
                request.addr,
                request.size,
                ranges_from_pb(request.reads),
            );
            let id = self
                .call(&request.session_id, move |session| {
                    session.watch_read_add(cpu, addr, size, reads)
                })
                .await?
                .map_err(agent_error)?;
            Ok(Response::new(pb::HookId { id }))
        }

        async fn watch_read_remove(
            &self,
            request: Request<pb::HookRequest>,
        ) -> Result<Response<pb::Empty>, Status> {
            let request = request.into_inner();
            let id = request.id;
            self.call(&request.session_id, move |session| session.watch_read_remove(id))
                .await?
                .map_err(agent_error)?;
            Ok(Response::new(pb::Empty {}))
        }

        async fn events(
            &self,
            request: Request<pb::SessionRequest>,
        ) -> Result<Response<Self::EventsStream>, Status> {
            let subscribed = self.worker(&request.into_inner().session_id)?.subscribe();
            let (events, current) = subscribed.await.map_err(stopped)?;
            let live = BroadcastStream::new(events).map(|event| {
                event.map_err(|BroadcastStreamRecvError::Lagged(missed)| {
                    Status::data_loss(format!("this stream fell behind and missed {missed} events"))
                })
            });
            let stream = tokio_stream::iter(current.map(Ok)).chain(live);
            Ok(Response::new(Box::pin(stream) as Self::EventsStream))
        }

        async fn r#continue(
            &self,
            request: Request<pb::ContinueRequest>,
        ) -> Result<Response<pb::Empty>, Status> {
            let request = request.into_inner();
            let seq = request.seq;
            self.call(&request.session_id, move |session| {
                session.request_continue(seq)
            })
            .await?
            .map_err(agent_error)?;
            Ok(Response::new(pb::Empty {}))
        }

        async fn request_help(
            &self,
            request: Request<pb::RequestHelpRequest>,
        ) -> Result<Response<pb::Empty>, Status> {
            let request = request.into_inner();
            let reason = request.reason;
            self.call(&request.session_id, move |session| session.request_help(reason))
                .await?
                .map_err(agent_error)?;
            Ok(Response::new(pb::Empty {}))
        }

        async fn wait_for_control(
            &self,
            request: Request<pb::SessionRequest>,
        ) -> Result<Response<pb::ControlReturned>, Status> {
            let session_id = request.into_inner().session_id;
            loop {
                let subscribed = self
                    .worker(&session_id)?
                    .call_subscribed(|session| session.handoff_state());
                let (mut events, state) = subscribed.await.map_err(stopped)?;
                match state {
                    HandoffState::Idle => {
                        return Err(Status::failed_precondition(
                            "no help was requested (call RequestHelp first)",
                        ))
                    }
                    HandoffState::Returned(returned) => {
                        return Ok(Response::new(control_returned_to_pb(&returned)))
                    }
                    HandoffState::Waiting => {}
                }
                loop {
                    match events.recv().await {
                        Ok(pb::Event {
                            kind: Some(pb::event::Kind::ControlReturned(returned)),
                        }) => return Ok(Response::new(returned)),
                        Ok(_) => {}
                        // Missed events (e.g. a burst of logs): the session keeps the hand-back,
                        // so check its state again.
                        Err(broadcast::error::RecvError::Lagged(_)) => break,
                        Err(broadcast::error::RecvError::Closed) => {
                            return Err(Status::aborted(
                                "the session was closed before control came back",
                            ))
                        }
                    }
                }
            }
        }

        async fn set_control(
            &self,
            request: Request<pb::SetControlRequest>,
        ) -> Result<Response<pb::SessionStatus>, Status> {
            let request = request.into_inner();
            let control = control_from_pb(request.control)?;
            let status = self
                .call(&request.session_id, move |session| {
                    session.set_control(control);
                    session.status()
                })
                .await?;
            Ok(Response::new(status_to_pb(status)))
        }

        async fn get_config(
            &self,
            request: Request<pb::SessionRequest>,
        ) -> Result<Response<pb::Config>, Status> {
            self.config_request(&request.into_inner().session_id, ConfigRequest::Get)
                .await
                .map(Response::new)
        }

        async fn set_config(
            &self,
            request: Request<pb::SetConfigRequest>,
        ) -> Result<Response<pb::Config>, Status> {
            let request = request.into_inner();
            let update = ConfigUpdate {
                framerate_ratio_limit: request
                    .framerate_ratio_limit
                    .map(|limit| (limit != 0.0).then_some(limit)),
                sync_to_audio: request.sync_to_audio,
                input_map_json: request.input_map_json,
            };
            self.config_request(&request.session_id, ConfigRequest::Set(update))
                .await
                .map(Response::new)
        }
    }

}
