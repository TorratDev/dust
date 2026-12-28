//! The emulator as the emulation thread holds it ([`Host`]) and, with the `agent-server` feature,
//! the dust-agent gRPC server the GUI can host ([`Server`]).
//!
//! With the server on, the GUI's emulator is exposed as the session [`SESSION_ID`]: agent calls
//! are queued by the server thread and run on the emulation thread once per loop (or as soon as
//! they arrive while paused), like the GDB server's packets, and agent input is merged with the
//! keyboard's according to the session's [`Control`] mode. The server can be started and stopped
//! while a game runs ([`Host::set_link`]).
//!
//! Agent steps run on the emulation thread too, one frame at a time through [`GuiStepHost`]: each
//! frame is shown and paced like the GUI's own, keyboard input reaches the emulator in between,
//! and stopping the game cancels the step. With the GDB server, the agent session's hooks catch
//! the GDB server's breakpoints and watchpoints as well and pass them on to it, so they stop
//! agent steps too; the step then waits for GDB to continue.
//!
//! Human handoff: an agent's `RequestHelp` is reported to the UI ([`Host::take_help_request`]),
//! which pauses and shows the reason; the human hands control back with
//! [`Host::return_control`]. Settings requests (`GetConfig`/`SetConfig`) are forwarded to the UI
//! thread as notifications carrying their reply.

use crate::input;
use dust_core::{
    cpu::interpreter::Interpreter,
    emu::{Emu, RunOutput},
    gpu::Framebuffer,
};
use std::{
    ops::{Deref, DerefMut},
    time::Duration,
};

#[cfg(feature = "agent-server")]
pub use server::*;

#[cfg(feature = "agent-server")]
mod server {
    #[cfg(feature = "gdb-server")]
    pub use dust_agent::ForeignStop;
    pub use dust_agent::{
        ConfigReply, ConfigRequest, ConfigUpdate, Control, HostConfig, StateEvent,
    };
    use dust_agent_grpc::{AgentService, HostedJobs, Registry};
    use std::{io, net::SocketAddr, sync::mpsc, thread};

    /// Id of the GUI's own session.
    pub const SESSION_ID: &str = "gui";

    /// What the emulation thread needs to serve the GUI session.
    pub struct Link {
        pub jobs: HostedJobs,
        pub control: Control,
    }

    /// The gRPC server, running on its own thread until it's stopped.
    pub struct Server {
        registry: Registry,
        addr: SocketAddr,
        shutdown: Option<tokio::sync::oneshot::Sender<()>>,
        thread: Option<thread::JoinHandle<()>>,
    }

    impl Server {
        /// Binds `addr` (port 0 picks a free port) and starts serving.
        pub fn start(addr: SocketAddr) -> io::Result<Self> {
            let (ready_tx, ready_rx) = mpsc::channel();
            let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
            let thread = thread::Builder::new()
                .name("agent server".to_owned())
                .spawn(move || {
                    let runtime = match tokio::runtime::Builder::new_multi_thread()
                        .worker_threads(2)
                        .enable_all()
                        .build()
                    {
                        Ok(runtime) => runtime,
                        Err(err) => {
                            let _ = ready_tx.send(Err(err));
                            return;
                        }
                    };
                    runtime.block_on(async move {
                        let (listener, local_addr) = match dust_agent_grpc::bind(addr).await {
                            Ok(bound) => bound,
                            Err(err) => {
                                let _ = ready_tx.send(Err(err));
                                return;
                            }
                        };
                        let service = AgentService::new();
                        let _ = ready_tx.send(Ok((service.registry(), local_addr)));
                        tokio::select! {
                            result = dust_agent_grpc::serve_service(listener, service) => {
                                if let Err(err) = result {
                                    eprintln!("Agent server failed: {err}");
                                }
                            }
                            // Stopping drops the listener; dropping the runtime below ends the
                            // open connections and calls.
                            _ = shutdown_rx => {}
                        }
                    });
                    runtime.shutdown_background();
                })?;
            let (registry, addr) = ready_rx
                .recv()
                .map_err(|_| io::Error::other("the agent server thread exited"))??;
            Ok(Server {
                registry,
                addr,
                shutdown: Some(shutdown_tx),
                thread: Some(thread),
            })
        }

        pub fn addr(&self) -> SocketAddr {
            self.addr
        }

        /// Exposes the running emulator as [`SESSION_ID`], replacing the previous one; send the
        /// link to the emulation thread ([`Host::set_link`](super::Host::set_link)).
        pub fn link(&self, control: Control) -> Link {
            Link {
                jobs: self.registry.host(SESSION_ID),
                control,
            }
        }

        /// Called when the emulator stops or is unlinked: calls with [`SESSION_ID`] then fail
        /// with `NOT_FOUND`.
        pub fn unlink(&self) {
            self.registry.remove(SESSION_ID);
        }

        /// Stops serving: the port is released and open calls fail. Unlink the emulator first.
        pub fn stop(mut self) {
            self.unlink();
            self.shutdown_and_join();
        }

        fn shutdown_and_join(&mut self) {
            if let Some(shutdown) = self.shutdown.take() {
                let _ = shutdown.send(());
            }
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    impl Drop for Server {
        fn drop(&mut self) {
            self.shutdown_and_join();
        }
    }

    pub fn parse_control(value: &str) -> Option<Control> {
        match value {
            "agent" => Some(Control::Agent),
            "human" => Some(Control::Human),
            "shared" => Some(Control::Shared),
            _ => None,
        }
    }
}

/// Applies keyboard/mouse changes from the UI to a hosted session's human input.
#[cfg(feature = "agent-server")]
fn apply_human_input(session: &mut dust_agent::Session, changes: input::Changes) {
    let (mut keys, mut touch) = session.human_input();
    keys.insert(changes.pressed);
    keys.remove(changes.released);
    if let Some(touch_pos) = changes.touch_pos {
        touch = touch_pos;
    }
    session.set_human_input(keys, touch);
}

/// Runs agent steps on the GUI's emulation thread a frame at a time, showing each (see the
/// module docs).
#[cfg(feature = "agent-server")]
pub struct GuiStepHost {
    pub output: std::rc::Rc<std::cell::RefCell<super::Output>>,
    pub from_ui: crossbeam_channel::Receiver<super::Message>,
    /// UI messages taken from `from_ui` during a step, for the emulation loop to handle after it.
    pub deferred_messages:
        std::rc::Rc<std::cell::RefCell<std::collections::VecDeque<super::Message>>>,
    /// The UI asked to stop the game: every step is cancelled from now on.
    pub stopping: bool,
    #[cfg(feature = "gdb-server")]
    pub gdb_server: std::rc::Rc<std::cell::RefCell<Option<super::gdb_server::GdbServer>>>,
}

#[cfg(feature = "agent-server")]
impl GuiStepHost {
    /// Handles what can't wait for the step to end (input, the framerate limit) and keeps the
    /// rest for the emulation loop; breaks once the UI asks to stop the game.
    fn take_ui_messages(&mut self, session: &mut dust_agent::Session) -> std::ops::ControlFlow<()> {
        use super::Message;
        for message in self.from_ui.try_iter() {
            match message {
                Message::UpdateInput(changes) => apply_human_input(session, changes),
                Message::UpdateFramerateLimit(value) => {
                    self.output.borrow_mut().frame_interval =
                        value.map(|value| super::FRAME_BASE_INTERVAL.div_f32(value));
                }
                Message::Stop => {
                    self.stopping = true;
                    self.deferred_messages.borrow_mut().push_back(Message::Stop);
                }
                message => self.deferred_messages.borrow_mut().push_back(message),
            }
        }
        if self.stopping {
            std::ops::ControlFlow::Break(())
        } else {
            std::ops::ControlFlow::Continue(())
        }
    }

    /// Serves the GDB server until it lets emulation go on (or is detached).
    #[cfg(feature = "gdb-server")]
    fn serve_gdb(
        &mut self,
        gdb_server: &mut super::gdb_server::GdbServer,
        session: &mut dust_agent::Session,
    ) -> std::ops::ControlFlow<()> {
        loop {
            if gdb_server.poll(session.emu()) == super::gdb_server::EmuControlFlow::Reset {
                // After the step, as for the UI's own resets.
                self.deferred_messages
                    .borrow_mut()
                    .push_back(super::Message::Reset);
            }
            if std::mem::take(&mut gdb_server.detached) {
                session.restore_hooks();
            }
            if gdb_server.is_running() {
                return std::ops::ControlFlow::Continue(());
            }
            self.take_ui_messages(session)?;
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

#[cfg(feature = "agent-server")]
impl dust_agent::StepHost for GuiStepHost {
    fn run(&mut self, emu: &mut Emu<Interpreter>) -> RunOutput {
        #[cfg(feature = "gdb-server")]
        if let Some(gdb_server) = &mut *self.gdb_server.borrow_mut() {
            return emu.run_with_cycles(&mut gdb_server.remaining_step_cycles);
        }
        let mut cycles = [1 << 60; 2];
        emu.run_with_cycles(&mut cycles)
    }

    fn frame_finished(&mut self, session: &mut dust_agent::Session) -> std::ops::ControlFlow<()> {
        self.output.borrow_mut().present(session.framebuffer());
        self.take_ui_messages(session)?;
        #[cfg(feature = "gdb-server")]
        {
            let gdb_server = std::rc::Rc::clone(&self.gdb_server);
            let mut gdb_server = gdb_server.borrow_mut();
            if let Some(gdb_server) = &mut *gdb_server {
                // GDB can interrupt a long step, as it would the GUI's own frames.
                self.serve_gdb(gdb_server, session)?;
            }
        }
        let interval = self.output.borrow().frame_interval;
        super::Output::pace(&self.output, interval, super::sleep);
        std::ops::ControlFlow::Continue(())
    }

    #[allow(unused_variables)]
    fn stopped(
        &mut self,
        session: &mut dust_agent::Session,
        output: RunOutput,
    ) -> std::ops::ControlFlow<()> {
        let stops = session.take_foreign_stops();
        #[cfg(feature = "gdb-server")]
        {
            let gdb_server = std::rc::Rc::clone(&self.gdb_server);
            let mut gdb_server = gdb_server.borrow_mut();
            if let Some(gdb_server) = &mut *gdb_server {
                for stop in stops {
                    gdb_server.foreign_stop(session.emu(), stop);
                }
                #[cfg(core_debugger_hooks)]
                if let RunOutput::CyclesOver(core_mask) = output {
                    gdb_server.cycles_over(session.emu(), core_mask);
                }
                return self.serve_gdb(gdb_server, session);
            }
        }
        // No debugger to report to: let the stopped CPUs go on.
        for stop in stops {
            match stop.cpu {
                dust_agent::Cpu::Arm9 => session.emu().arm9.is_stopped = false,
                dust_agent::Cpu::Arm7 => session.emu().arm7.is_stopped = false,
            }
        }
        std::ops::ControlFlow::Continue(())
    }
}

/// The emulator, dereferencing to [`Emu`]. With the `agent-server` feature it lives in a
/// [`dust_agent::Session`], which applies the merged human and agent input before every frame.
pub struct Host {
    #[cfg(feature = "agent-server")]
    session: dust_agent::Session,
    #[cfg(feature = "agent-server")]
    jobs: Option<dust_agent_grpc::HostedPoller>,
    /// The control mode the UI was last told about.
    #[cfg(feature = "agent-server")]
    reported_control: Control,

    #[cfg(not(feature = "agent-server"))]
    emu: Emu<Interpreter>,
}

impl Host {
    #[cfg(not(feature = "agent-server"))]
    pub fn new(emu: Emu<Interpreter>) -> Self {
        Host { emu }
    }

    /// Settings requests are sent to the UI through `to_ui`; `game_title` is used when the ROM
    /// header has none.
    #[cfg(feature = "agent-server")]
    pub fn new(
        emu: Emu<Interpreter>,
        game_title: String,
        link: Option<Link>,
        to_ui: crossbeam_channel::Sender<super::Notification>,
        step_host: GuiStepHost,
    ) -> Self {
        let mut session = dust_agent::Session::hosted(emu, game_title);
        session.set_config_handler(Some(Box::new(move |request, reply| {
            // If the UI is gone, the reply is dropped and the agent's call fails.
            let _ = to_ui.send(super::Notification::AgentConfig(request, reply));
        })));
        session.set_step_host(Some(Box::new(step_host)));
        let mut host = Host {
            session,
            jobs: None,
            reported_control: Control::Human,
        };
        host.set_link(link);
        host
    }

    /// Starts (or with `None`, stops) serving agent calls; the UI already knows the new control
    /// mode. Without a link, only the keyboard drives the emulator, as without the feature.
    #[cfg(feature = "agent-server")]
    pub fn set_link(&mut self, link: Option<Link>) {
        let control = match link {
            Some(link) => {
                // Breakpoint hits block this thread, serving agent calls until one continues.
                self.jobs = Some(link.jobs.attach(&mut self.session));
                link.control
            }
            None => {
                self.jobs = None;
                self.session.set_hit_handler(None);
                self.session.set_control_returned_handler(None);
                Control::Human
            }
        };
        self.session.set_control(control);
        self.reported_control = control;
    }

    /// Applies keyboard/mouse changes from the UI.
    pub fn update_input(&mut self, changes: input::Changes) {
        #[cfg(feature = "agent-server")]
        apply_human_input(&mut self.session, changes);
        #[cfg(not(feature = "agent-server"))]
        {
            let lid = input::LID_CLOSED;
            self.emu.press_keys(changes.pressed - lid);
            self.emu.release_keys(changes.released - lid);
            // The lid's bit is set while it's closed: "releasing" it closes the lid.
            if changes.pressed.contains(lid) {
                self.emu.release_keys(lid);
            } else if changes.released.contains(lid) {
                self.emu.press_keys(lid);
            }
            if let Some(new_touch_pos) = changes.touch_pos {
                if let Some(touch_pos) = new_touch_pos {
                    self.emu.set_touch_pos(touch_pos);
                } else {
                    self.emu.end_touch();
                }
            }
        }
    }

    /// Runs the queued agent calls; returns whether one requested a reset, which the caller must
    /// perform (with [`Host::rebuild`]) before polling again.
    pub fn poll_agent(&mut self) -> bool {
        #[cfg(feature = "agent-server")]
        {
            if let Some(jobs) = &self.jobs {
                jobs.run_pending(&mut self.session);
            }
            self.session.reset_requested()
        }
        #[cfg(not(feature = "agent-server"))]
        false
    }

    /// While the emulator is paused, waits up to `timeout` for an agent call and runs it (and any
    /// queued after it), so calls are answered without waiting for the paused loop's next
    /// iteration; returns whether one ran. Without agent calls to wait for, sleeps for `timeout`.
    pub fn wait_for_agent(&mut self, timeout: Duration) -> bool {
        #[cfg(feature = "agent-server")]
        if let Some(jobs) = &self.jobs {
            return jobs.run_pending_or_wait(&mut self.session, timeout);
        }
        super::sleep(timeout)
    }

    /// The screen to show: the last finished frame, or right after an agent loaded a state, the
    /// frame stored in it.
    pub fn framebuffer(&self) -> &Framebuffer {
        #[cfg(feature = "agent-server")]
        return self.session.framebuffer();
        #[cfg(not(feature = "agent-server"))]
        self.emu.gpu.renderer_2d().framebuffer()
    }

    /// Adds the agent session's breakpoints and watchpoints to the emulator again after the GDB
    /// server cleared them on detaching.
    #[cfg(feature = "gdb-server")]
    pub fn restore_agent_hooks(&mut self) {
        #[cfg(feature = "agent-server")]
        self.session.restore_hooks();
    }

    /// The GDB server's breakpoint and watchpoint hits during the last frame.
    #[cfg(all(feature = "agent-server", feature = "gdb-server"))]
    pub fn take_foreign_stops(&mut self) -> Vec<ForeignStop> {
        self.session.take_foreign_stops()
    }

    /// State files the agent saved and states it loaded since the last call.
    #[cfg(feature = "agent-server")]
    pub fn take_state_events(&mut self) -> Vec<StateEvent> {
        self.session.take_state_events()
    }

    /// Whether an agent paused the emulator.
    pub fn agent_paused(&self) -> bool {
        #[cfg(feature = "agent-server")]
        return self.session.is_paused();
        #[cfg(not(feature = "agent-server"))]
        false
    }

    /// Sets the control mode from the UI (which already knows about it).
    #[cfg(feature = "agent-server")]
    pub fn set_control(&mut self, control: Control) {
        self.session.set_control(control);
        self.reported_control = control;
    }

    /// The control mode, if an agent call or a hand-back changed it since the last call.
    #[cfg(feature = "agent-server")]
    pub fn take_control_change(&mut self) -> Option<Control> {
        let control = self.session.control();
        (control != self.reported_control).then(|| {
            self.reported_control = control;
            control
        })
    }

    /// The reason of a new help request from the agent, to show to the human.
    #[cfg(feature = "agent-server")]
    pub fn take_help_request(&mut self) -> Option<String> {
        self.session.take_help_request()
    }

    /// Hands control back to the agent after a help request; returns whether one was pending.
    #[cfg(feature = "agent-server")]
    pub fn return_control(&mut self) -> bool {
        match self.session.return_control() {
            Ok(_) => true,
            Err(dust_agent::Error::NoHelpRequest) => false,
            Err(err) => {
                eprintln!("Couldn't return control to the agent: {err}");
                false
            }
        }
    }

    /// Runs one frame (applying the merged input first and handling agent breakpoints).
    #[cfg(not(feature = "gdb-server"))]
    pub fn run_frame(&mut self) -> RunOutput {
        #[cfg(feature = "agent-server")]
        return agent_output(
            self.session
                .run_host_frame()
                .map(|()| RunOutput::FrameFinished),
        );
        #[cfg(not(feature = "agent-server"))]
        self.emu.run()
    }

    /// Like [`Host::run_frame`], with the caller running the emulator (the GDB server's stepping);
    /// `run` is called again after a stop at an agent breakpoint.
    #[cfg(feature = "gdb-server")]
    pub fn run_frame_with(
        &mut self,
        run: impl FnMut(&mut Emu<Interpreter>) -> RunOutput,
    ) -> RunOutput {
        #[cfg(feature = "agent-server")]
        return agent_output(self.session.run_host_frame_with(run));
        #[cfg(not(feature = "agent-server"))]
        {
            let mut run = run;
            run(&mut self.emu)
        }
    }

    /// Replaces the emulator with the one `rebuild` makes from it (a reset).
    pub fn rebuild(
        self,
        rebuild: impl FnOnce(Emu<Interpreter>) -> Option<Emu<Interpreter>>,
    ) -> Option<Self> {
        #[cfg(feature = "agent-server")]
        {
            let Host {
                session,
                jobs,
                reported_control,
            } = self;
            Some(Host {
                session: session.rebuild(rebuild)?,
                jobs,
                reported_control,
            })
        }
        #[cfg(not(feature = "agent-server"))]
        rebuild(self.emu).map(|emu| Host { emu })
    }
}

/// Agent errors while running a frame: only a shutdown matters to the GUI; an agent that aborted
/// a breakpoint stop (its session was removed) leaves the frame to finish on the next run.
#[cfg(feature = "agent-server")]
fn agent_output(result: Result<RunOutput, dust_agent::Error>) -> RunOutput {
    match result {
        Ok(output) => output,
        Err(dust_agent::Error::Shutdown) => RunOutput::Shutdown,
        Err(_) => RunOutput::StoppedByDebugHook,
    }
}

impl Deref for Host {
    type Target = Emu<Interpreter>;

    fn deref(&self) -> &Self::Target {
        #[cfg(feature = "agent-server")]
        return self.session.emu_ref();
        #[cfg(not(feature = "agent-server"))]
        &self.emu
    }
}

impl DerefMut for Host {
    fn deref_mut(&mut self) -> &mut Self::Target {
        #[cfg(feature = "agent-server")]
        return self.session.emu();
        #[cfg(not(feature = "agent-server"))]
        &mut self.emu
    }
}

/// The emulation thread's side of the GUI session, without a window: a thread stands in for the
/// emulation loop (see `emu::run`) and the API is called in-process.
#[cfg(all(test, feature = "agent-server"))]
mod tests {
    use super::*;
    use crate::{
        emu::{Message, Notification, Output},
        input::{Changes, LID_CLOSED},
        FrameData,
    };
    use dust_agent_grpc::{
        pb::{self, dust_agent_server::DustAgent},
        AgentService,
    };
    use dust_core::emu::input::Keys;
    use emu_utils::triple_buffer;
    use std::{
        cell::RefCell,
        collections::VecDeque,
        path::{Path, PathBuf},
        process::Command,
        rc::Rc,
        sync::mpsc,
        thread,
        time::Instant,
    };
    use tonic::{Code, Request};

    fn test_rom() -> PathBuf {
        if let Some(rom) = std::env::var_os("DUST_TEST_ROM") {
            return rom.into();
        }
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let output = Command::new("bash")
            .arg(root.join("tools/fetch_test_rom.sh"))
            .output()
            .expect("couldn't run tools/fetch_test_rom.sh");
        assert!(output.status.success(), "tools/fetch_test_rom.sh failed");
        root.join("tests/roms/test.nds")
    }

    fn build_emu() -> Emu<Interpreter> {
        dust_agent::Session::new(test_rom(), &Default::default())
            .unwrap()
            .into_emu()
    }

    /// The emulation thread's state, as `emu::run` sets it up.
    struct Gui {
        host: Option<Host>,
        output: Rc<RefCell<Output>>,
        deferred: Rc<RefCell<VecDeque<Message>>>,
        #[cfg(feature = "gdb-server")]
        gdb_server: Rc<RefCell<Option<crate::emu::gdb_server::GdbServer>>>,
        _frame_rx: triple_buffer::Receiver<FrameData>,
        _to_ui: crossbeam_channel::Receiver<Notification>,
    }

    impl Gui {
        fn new(
            link: Option<Link>,
            from_ui: crossbeam_channel::Receiver<Message>,
            frame_interval: Option<Duration>,
        ) -> Self {
            let (frame_tx, frame_rx) = triple_buffer::init([
                FrameData::default(),
                FrameData::default(),
                FrameData::default(),
            ]);
            let output = Rc::new(RefCell::new(Output::new(frame_tx, false, frame_interval, false)));
            let deferred = Rc::new(RefCell::new(VecDeque::new()));
            let (to_ui, to_ui_rx) = crossbeam_channel::unbounded();
            #[cfg(feature = "gdb-server")]
            let gdb_server = Rc::new(RefCell::new(None));
            let host = Host::new(
                build_emu(),
                "file name".to_owned(),
                link,
                to_ui,
                GuiStepHost {
                    output: Rc::clone(&output),
                    from_ui,
                    deferred_messages: Rc::clone(&deferred),
                    stopping: false,
                    #[cfg(feature = "gdb-server")]
                    gdb_server: Rc::clone(&gdb_server),
                },
            );
            Gui {
                host: Some(host),
                output,
                deferred,
                #[cfg(feature = "gdb-server")]
                gdb_server,
                _frame_rx: frame_rx,
                _to_ui: to_ui_rx,
            }
        }

        fn host(&mut self) -> &mut Host {
            self.host.as_mut().unwrap()
        }

        /// One iteration of the paused emulation loop: agent calls, then any reset they asked for.
        fn poll(&mut self) {
            if self.host().poll_agent() {
                let host = self.host.take().unwrap();
                self.host = host.rebuild(|_| Some(build_emu()));
            }
        }
    }

    type Command_ = Box<dyn FnOnce(&mut Gui) + Send>;

    /// Runs a [`Gui`] on its own thread, polling agent calls like the paused emulation loop and
    /// running the commands it's sent.
    struct GuiThread {
        commands: mpsc::Sender<Command_>,
        to_emu: crossbeam_channel::Sender<Message>,
        thread: Option<thread::JoinHandle<()>>,
    }

    impl GuiThread {
        fn start(link: Option<Link>, frame_interval: Option<Duration>) -> Self {
            let (commands_tx, commands_rx) = mpsc::channel::<Command_>();
            let (to_emu, from_ui) = crossbeam_channel::unbounded();
            let thread = thread::spawn(move || {
                let mut gui = Gui::new(link, from_ui, frame_interval);
                loop {
                    match commands_rx.recv_timeout(Duration::from_millis(1)) {
                        Ok(command) => command(&mut gui),
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                    gui.poll();
                }
            });
            GuiThread {
                commands: commands_tx,
                to_emu,
                thread: Some(thread),
            }
        }

        /// Runs `f` on the emulation thread and returns its result.
        fn with<R: Send + 'static>(&self, f: impl FnOnce(&mut Gui) -> R + Send + 'static) -> R {
            let (tx, rx) = mpsc::channel();
            self.commands
                .send(Box::new(move |gui| tx.send(f(gui)).unwrap()))
                .unwrap();
            rx.recv_timeout(Duration::from_secs(30)).unwrap()
        }
    }

    impl Drop for GuiThread {
        fn drop(&mut self) {
            let (commands, _) = mpsc::channel();
            drop(std::mem::replace(&mut self.commands, commands));
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    fn session_request() -> Request<pb::SessionRequest> {
        Request::new(pb::SessionRequest {
            session_id: SESSION_ID.to_owned(),
        })
    }

    fn step_request(frames: u32) -> Request<pb::StepRequest> {
        Request::new(pb::StepRequest {
            session_id: SESSION_ID.to_owned(),
            frames,
        })
    }

    fn link(service: &AgentService, control: Control) -> Link {
        Link {
            jobs: service.registry().host(SESSION_ID),
            control,
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn agent_steps_are_shown_and_paced_frame_by_frame() {
        let service = AgentService::new();
        let gui = GuiThread::start(
            Some(link(&service, Control::Agent)),
            Some(Duration::from_millis(10)),
        );
        let start = Instant::now();
        let status = service
            .step(step_request(5))
            .await
            .unwrap()
            .into_inner()
            .status
            .unwrap();
        assert_eq!(status.frame, 5);
        assert!(
            start.elapsed() >= Duration::from_millis(35),
            "{:?}",
            start.elapsed()
        );
        assert_eq!(gui.with(|gui| gui.output.borrow().presented), 5);
        // The ROM header's title, not the file name.
        assert_ne!(status.game_title, "file name");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn stopping_the_game_cancels_a_running_step() {
        let service = AgentService::new();
        let gui = GuiThread::start(
            Some(link(&service, Control::Agent)),
            Some(Duration::from_millis(16)),
        );
        let to_emu = gui.to_emu.clone();
        let stopper = thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            to_emu.send(Message::Stop).unwrap();
        });
        let start = Instant::now();
        // About 10 minutes at 60 fps.
        let err = service.step(step_request(36_000)).await.unwrap_err();
        assert_eq!(err.code(), Code::Aborted, "{err}");
        assert!(start.elapsed() < Duration::from_secs(5));
        stopper.join().unwrap();
        // The emulation loop gets the stop once the step returns.
        assert!(gui.with(|gui| matches!(gui.deferred.borrow().front(), Some(Message::Stop))));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn keyboard_input_reaches_the_emulator_during_steps() {
        let service = AgentService::new();
        let gui = GuiThread::start(Some(link(&service, Control::Shared)), None);
        gui.to_emu
            .send(Message::UpdateInput(Changes {
                pressed: Keys::B | LID_CLOSED,
                released: Keys::empty(),
                touch_pos: None,
            }))
            .unwrap();
        // The first frame takes the input; the second applies it.
        service.step(step_request(2)).await.unwrap();
        let status = gui.with(|gui| gui.host().input.status());
        assert!(!status.b(), "B pressed");
        assert!(status.lid_closed(), "lid closed by the human");
        assert!(status.a(), "A released");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn pause_and_deferred_reset() {
        let service = AgentService::new();
        let gui = GuiThread::start(Some(link(&service, Control::Agent)), None);
        service.step(step_request(3)).await.unwrap();
        let status = service.pause(session_request()).await.unwrap().into_inner();
        assert!(status.paused);
        assert!(gui.with(|gui| gui.host().agent_paused()));

        // The host rebuilds the emulator before the next call; pausing is kept.
        let status = service.reset(session_request()).await.unwrap().into_inner();
        assert_eq!(status.frame, 0);
        let status = service
            .get_status(session_request())
            .await
            .unwrap()
            .into_inner();
        assert_eq!(status.frame, 0);
        assert!(status.paused);
        service.resume(session_request()).await.unwrap();
        assert!(!gui.with(|gui| gui.host().agent_paused()));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn link_and_unlink_while_running() {
        let service = AgentService::new();
        let gui = GuiThread::start(None, None);
        let err = service.get_status(session_request()).await.unwrap_err();
        assert_eq!(err.code(), Code::NotFound);

        // The server is started while the game runs.
        let new_link = link(&service, Control::Shared);
        gui.with(move |gui| gui.host().set_link(Some(new_link)));
        let status = service.step(step_request(1)).await.unwrap().into_inner();
        assert_eq!(status.status.unwrap().control(), pb::Control::Shared);

        // And stopped: calls fail, and only the keyboard drives the emulator.
        service.registry().remove(SESSION_ID);
        gui.with(|gui| gui.host().set_link(None));
        let err = service.get_status(session_request()).await.unwrap_err();
        assert_eq!(err.code(), Code::NotFound);
        assert!(gui.with(|gui| {
            let host = gui.host();
            host.session.control() == Control::Human && host.jobs.is_none()
        }));

        // And started again.
        let new_link = link(&service, Control::Agent);
        gui.with(move |gui| gui.host().set_link(Some(new_link)));
        service.step(step_request(1)).await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn agent_state_files_are_reported() {
        let service = AgentService::new();
        let gui = GuiThread::start(Some(link(&service, Control::Agent)), None);
        let path =
            std::env::temp_dir().join(format!("dust-agent-host-test-{}.state", std::process::id()));
        let state_request = || {
            Request::new(pb::StatePathRequest {
                session_id: SESSION_ID.to_owned(),
                path: path.to_string_lossy().into_owned(),
                include_save: false,
            })
        };
        service.step(step_request(1)).await.unwrap();
        service.save_state(state_request()).await.unwrap();
        service.load_state(state_request()).await.unwrap();
        let events = gui.with(|gui| gui.host().take_state_events());
        let _ = std::fs::remove_file(&path);
        assert_eq!(
            events,
            [
                StateEvent::Saved(path.clone()),
                StateEvent::Loaded(Some(path.clone()))
            ]
        );
    }

    #[test]
    fn stopping_the_server_releases_its_port() {
        let server = Server::start(([127, 0, 0, 1], 0).into()).unwrap();
        let addr = server.addr();
        assert!(std::net::TcpListener::bind(addr).is_err());
        server.stop();
        std::net::TcpListener::bind(addr).unwrap();
    }

    /// With the GDB server on but no debugger connected, its breakpoints (none would be left
    /// after a detach; one is added by hand here) don't hold up agent steps.
    #[cfg(feature = "gdb-server")]
    #[tokio::test(flavor = "multi_thread")]
    async fn gdb_breakpoints_without_a_debugger_let_steps_go_on() {
        let service = AgentService::new();
        let gui = GuiThread::start(Some(link(&service, Control::Agent)), None);
        gui.with(|gui| {
            let server = crate::emu::gdb_server::GdbServer::new(
                "127.0.0.1:0",
                #[cfg(feature = "logging")]
                slog::Logger::root(slog::Discard, slog::o!()),
            )
            .unwrap();
            *gui.gdb_server.borrow_mut() = Some(server);
            let host = gui.host();
            // ARM9 code of the test ROM, run during the first frame.
            host.arm9.add_breakpoint(0x0200_0008);
            host.arm9.refresh_next_breakpoint();
        });
        let status = service
            .step(step_request(2))
            .await
            .unwrap()
            .into_inner()
            .status
            .unwrap();
        assert_eq!(status.frame, 2);
    }

    /// A minimal GDB remote protocol client (acknowledging every packet).
    #[cfg(feature = "gdb-server")]
    struct GdbClient(std::net::TcpStream);

    #[cfg(feature = "gdb-server")]
    impl GdbClient {
        fn connect(addr: std::net::SocketAddr) -> Self {
            let stream = std::net::TcpStream::connect(addr).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(20)))
                .unwrap();
            GdbClient(stream)
        }

        fn send_raw(&mut self, bytes: &[u8]) {
            use std::io::Write;
            self.0.write_all(bytes).unwrap();
        }

        /// Sends a packet and returns the reply.
        fn request(&mut self, data: &str) -> String {
            let checksum = data.bytes().fold(0u8, |sum, b| sum.wrapping_add(b));
            self.send_raw(format!("${data}#{checksum:02x}").as_bytes());
            self.reply()
        }

        /// Reads a packet (skipping acknowledgements) and acknowledges it.
        fn reply(&mut self) -> String {
            use std::io::Read;
            let mut byte = [0];
            loop {
                self.0.read_exact(&mut byte).unwrap();
                if byte[0] == b'$' {
                    break;
                }
            }
            let mut data = Vec::new();
            loop {
                self.0.read_exact(&mut byte).unwrap();
                if byte[0] == b'#' {
                    break;
                }
                data.push(byte[0]);
            }
            let mut checksum = [0; 2];
            self.0.read_exact(&mut checksum).unwrap();
            self.send_raw(b"+");
            String::from_utf8(data).unwrap()
        }
    }

    /// A breakpoint set over GDB stops an agent step until GDB continues.
    #[cfg(feature = "gdb-server")]
    #[tokio::test(flavor = "multi_thread")]
    async fn gdb_breakpoints_stop_agent_steps() {
        // The test ROM's ARM9 spin loop, run all the time.
        const ARM9_SPIN: u32 = 0x0200_001C;

        let service = std::sync::Arc::new(AgentService::new());
        let gui = GuiThread::start(Some(link(&service, Control::Agent)), None);
        let gdb_addr = gui.with(|gui| {
            let server = crate::emu::gdb_server::GdbServer::new(
                "127.0.0.1:0",
                #[cfg(feature = "logging")]
                slog::Logger::root(slog::Discard, slog::o!()),
            )
            .unwrap();
            let addr = server.local_addr();
            *gui.gdb_server.borrow_mut() = Some(server);
            addr
        });

        // A long step: the GDB server is served between its frames.
        let step = tokio::spawn({
            let service = std::sync::Arc::clone(&service);
            async move { service.step(step_request(1_000_000)).await }
        });

        let (stopped_tx, stopped_rx) = mpsc::channel();
        let (go_on_tx, go_on_rx) = mpsc::channel::<()>();
        let client = thread::spawn(move || {
            let mut gdb = GdbClient::connect(gdb_addr);
            gdb.request("?");
            // Interrupt, as GDB's Ctrl-C does, then set the breakpoint for both CPUs.
            gdb.send_raw(&[0x03]);
            let interrupted = gdb.reply();
            assert_eq!(gdb.request("Hc-1"), "OK");
            assert_eq!(gdb.request(&format!("B{ARM9_SPIN:x},S")), "OK");
            gdb.send_raw(b"$c#63");
            let hit = gdb.reply();
            stopped_tx.send((interrupted, hit)).unwrap();
            go_on_rx.recv().unwrap();
            assert_eq!(gdb.request(&format!("B{ARM9_SPIN:x},C")), "OK");
            gdb.send_raw(b"$c#63");
            gdb
        });

        let (interrupted, hit) = stopped_rx.recv_timeout(Duration::from_secs(20)).unwrap();
        assert!(interrupted.starts_with('T'), "{interrupted}");
        assert!(hit.starts_with("T05") && hit.contains("hwbreak"), "{hit}");
        // Stopped at the breakpoint: the step doesn't advance.
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(!step.is_finished());

        go_on_tx.send(()).unwrap();
        let _gdb = client.join().unwrap();
        // GDB let it go on; cancel the rest of the step.
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!step.is_finished());
        gui.to_emu.send(Message::Stop).unwrap();
        let err = tokio::time::timeout(Duration::from_secs(20), step)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err();
        assert_eq!(err.code(), Code::Aborted);
    }

    #[cfg(not(feature = "gdb-server"))]
    #[test]
    fn gui_frames_merge_input_by_control_mode() {
        let (_to_emu, from_ui) = crossbeam_channel::unbounded();
        let service = AgentService::new();
        let mut gui = Gui::new(Some(link(&service, Control::Human)), from_ui, None);
        gui.host().update_input(Changes {
            pressed: Keys::B | LID_CLOSED,
            released: Keys::empty(),
            touch_pos: None,
        });
        assert!(matches!(gui.host().run_frame(), RunOutput::FrameFinished));
        let status = gui.host().input.status();
        assert!(!status.b() && status.lid_closed());

        gui.host().update_input(Changes {
            pressed: Keys::empty(),
            released: Keys::B | LID_CLOSED,
            touch_pos: None,
        });
        gui.host().run_frame();
        let status = gui.host().input.status();
        assert!(status.b() && !status.lid_closed());
    }
}
