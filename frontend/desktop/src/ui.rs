#[macro_use]
pub mod utils;
mod config_editor;
use config_editor::Editor as ConfigEditor;
mod save_slot_editor;
use save_slot_editor::Editor as SaveSlotEditor;
mod savestate_editor;
use savestate_editor::Editor as SavestateEditor;
mod start_hub;
use start_hub::{StartHub, StartHubAction};
mod title_menu_bar;
use title_menu_bar::TitleMenuBarState;

#[cfg(feature = "logging")]
mod log;
#[allow(dead_code)]
pub mod window;

#[cfg(feature = "debug-views")]
use crate::debug_views;
use crate::{
    audio,
    config::{self, Launch, Renderer2dKind, Renderer3dKind},
    emu::{
        self,
        ds_slot_rom::{self, DsSlotRom},
    },
    game_db, input,
    utils::{base_dirs, Lazy},
    FrameData,
};
use dust_core::{
    ds_slot::rom::Contents,
    gpu::{engine_2d, engine_3d, SCREEN_HEIGHT, SCREEN_WIDTH},
};
use emu_utils::triple_buffer;
#[cfg(feature = "logging")]
use log::Log;
use rfd::FileDialog;
#[cfg(feature = "gdb-server")]
use std::net::SocketAddr;
#[cfg(feature = "xq-audio")]
use std::num::NonZeroU32;
#[cfg(feature = "discord-presence")]
use std::time::SystemTime;
use std::{
    env, fs, io, panic,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
};
use utils::{add2, scale_to_fit_rotated};

#[cfg(feature = "xq-audio")]
fn adjust_custom_sample_rate(sample_rate: Option<NonZeroU32>) -> Option<NonZeroU32> {
    sample_rate.map(|sample_rate| {
        NonZeroU32::new((sample_rate.get() as f64 / audio::SAMPLE_RATE_ADJUSTMENT_RATIO) as u32)
            .unwrap_or(NonZeroU32::new(1).unwrap())
    })
}

enum Renderer2dData {
    Soft,
    Wgpu(dust_wgpu_2d::threaded::lockstep_scanlines::FrontendChannels),
}

enum Renderer3dData {
    Soft,
    Wgpu(dust_wgpu_3d::threaded::FrontendChannels),
}

struct EmuState {
    playing: bool,
    title: String,
    game_loaded: bool,
    save_path_update: Option<emu::SavePathUpdate>,
    #[cfg(feature = "gdb-server")]
    gdb_server_addr: Option<SocketAddr>,

    thread: thread::JoinHandle<triple_buffer::Sender<FrameData>>,

    shared_state: Arc<emu::SharedState>,
    from_emu: crossbeam_channel::Receiver<emu::Notification>,
    to_emu: crossbeam_channel::Sender<emu::Message>,

    mic_input_stream: Option<audio::input::InputStream>,

    renderer_2d: Renderer2dData,
    renderer_3d: Renderer3dData,
}

impl EmuState {
    fn send_message(&self, msg: emu::Message) {
        self.to_emu
            .send(msg)
            .expect("couldn't send message to emulation thread");
    }
}

struct Config {
    games_base_path: Option<PathBuf>,
    config: config::Config,
    global_path: Option<PathBuf>,
    game_path: Option<PathBuf>,
}

impl Config {
    fn new() -> Self {
        let base_path = &base_dirs().config;
        let games_base_path = base_path.join("games");
        let (base_path, games_base_path) = if let Err(err) = fs::create_dir_all(&games_base_path) {
            config_error!(
                "Couldn't create the configuration directory at `{}`: {}\n\nThe default \
                 configuration will be used, new changes will not be saved.",
                games_base_path.display(),
                err,
            );
            (None, None)
        } else {
            (Some(base_path.to_path_buf()), Some(games_base_path))
        };

        let global = base_path
            .as_ref()
            .map(|base_path| {
                config::File::<config::Global>::read_or_show_dialog(base_path, "global_config.json")
            })
            .unwrap_or_default();

        Config {
            games_base_path,
            config: config::Config::from_global(&global.contents),
            global_path: global.path,
            game_path: None,
        }
    }
}

#[cfg(feature = "discord-presence")]
struct DiscordPresence {
    rpc_connection: discord_rpc::Rpc,
    presence: discord_rpc::Presence,
    updated: bool,
}

#[cfg(feature = "discord-presence")]
impl DiscordPresence {
    fn new() -> Self {
        DiscordPresence {
            rpc_connection: discord_rpc::Rpc::new(
                "914286657849667645".to_owned(),
                Default::default(),
                false,
            ),
            presence: Default::default(),
            updated: false,
        }
    }

    fn start(&mut self, title: &str) {
        self.presence.state = Some(format!("Playing {title}"));
        self.presence.timestamps = Some(discord_rpc::Timestamps {
            start: Some(SystemTime::now()),
            end: None,
        });
        self.updated = true;
    }

    fn stop(&mut self) {
        self.presence.state = Some("Not playing anything".to_owned());
        self.presence.timestamps = Some(discord_rpc::Timestamps {
            start: Some(SystemTime::now()),
            end: None,
        });
        self.updated = true;
    }

    fn flush(&mut self) {
        if !self.updated {
            return;
        }
        self.updated = false;
        self.rpc_connection.update_presence(Some(&self.presence));
    }
}

#[cfg(feature = "discord-presence")]
impl Drop for DiscordPresence {
    fn drop(&mut self) {
        self.rpc_connection.update_presence(None);
    }
}

pub struct UiState {
    game_db: Lazy<Option<game_db::Database>>,

    emu: Option<EmuState>,

    fb_texture: FbTexture,
    frame_tx: Option<triple_buffer::Sender<FrameData>>,
    frame_rx: triple_buffer::Receiver<FrameData>,

    title_menu_bar: TitleMenuBarState,

    screen_focused: bool,

    input: input::State,
    fast_forward_active: bool,

    config_editor: Option<ConfigEditor>,

    save_slot_editor: SaveSlotEditor,
    savestate_editor: SavestateEditor,
    start_hub: StartHub,

    audio_channel: Option<audio::output::Channel>,

    #[cfg(feature = "logging")]
    log: Log,

    #[cfg(feature = "debug-views")]
    debug_views: debug_views::UiState,

    #[cfg(feature = "discord-presence")]
    discord_presence: Option<DiscordPresence>,

    #[cfg(feature = "agent-server")]
    agent: Option<AgentState>,
    /// Agents take screenshots from the soft 2D renderer's framebuffer.
    force_soft_renderer: bool,

    bench_frames: Option<u64>,
    bench_start: Option<std::time::Instant>,
    bench_rom: String,
}

fn save_global_config(config: &Config) {
    if let Some(path) = &config.global_path {
        let global_config = config::File {
            contents: config.config.serialize_global(),
            path: Some(path.clone()),
        };
        if let Err(err) = global_config.write() {
            error!(
                "Global configuration error",
                "Couldn't save global configuration: {err}"
            );
        }
    }
}

fn find_default_game_db_path() -> Option<PathBuf> {
    let candidates = [
        Some(base_dirs().data.join("game_db.json")),
        Some(PathBuf::from("game_db.json")),
        env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("game_db.json"))),
    ];
    candidates.into_iter().flatten().find(|p| p.is_file())
}

fn effective_speed_settings(
    config: &config::Config,
    fast_forward: bool,
) -> (Option<f32>, bool, bool) {
    if fast_forward {
        (
            config!(config, fast_forward_speed).ratio(),
            false,
            config!(config, fast_forward_mute_audio),
        )
    } else {
        let (active, ratio) = config!(config, framerate_ratio_limit);
        (active.then_some(ratio), config!(config, sync_to_audio), false)
    }
}

#[cfg(feature = "agent-server")]
struct AgentState {
    server: emu::agent_host::Server,
    control: emu::agent_host::Control,
    /// The reason of the agent's pending help request, shown until the human hands control back.
    help_reason: Option<String>,
}

#[cfg(feature = "agent-server")]
impl AgentState {
    /// The settings agents can read, as `GetConfig` returns them.
    fn config(config: &config::Config) -> emu::agent_host::HostConfig {
        use crate::config::Setting;

        let (active, value) = config!(config, framerate_ratio_limit);
        emu::agent_host::HostConfig {
            framerate_ratio_limit: active.then_some(value as f64),
            sync_to_audio: config!(config, sync_to_audio),
            input_map_json: serde_json::to_string(config.input_map.inner().global())
                .expect("couldn't serialize the input map"),
        }
    }

    /// Applies an agent's `SetConfig` like the configuration editor would (only the settings
    /// given), then saves the configuration files so the changes persist.
    fn set_config(
        config: &mut Config,
        update: emu::agent_host::ConfigUpdate,
    ) -> Result<emu::agent_host::HostConfig, String> {
        use crate::config::Setting;

        if let Some(Some(limit)) = update.framerate_ratio_limit {
            if !(limit.is_finite() && limit > 0.0) {
                return Err(format!(
                    "framerate_ratio_limit must be positive, or 0 for no limit (got {limit})"
                ));
            }
        }
        let input_map = update
            .input_map_json
            .map(|json| {
                serde_json::from_str::<input::Map>(&json)
                    .map_err(|err| format!("invalid input_map_json: {err}"))
            })
            .transpose()?;

        if let Some(limit) = update.framerate_ratio_limit {
            let (_, value) = config!(config.config, framerate_ratio_limit);
            set_config!(
                config.config,
                framerate_ratio_limit,
                match limit {
                    Some(limit) => (true, limit as f32),
                    None => (false, value),
                }
            );
        }
        if let Some(sync_to_audio) = update.sync_to_audio {
            set_config!(config.config, sync_to_audio, sync_to_audio);
        }
        if let Some(changes) = input_map {
            config
                .config
                .input_map
                .inner_mut()
                .update_global(|map| map.0 = map.0.clone().merge(changes));
        }

        if let Some(path) = &config.global_path {
            config::File {
                contents: config.config.serialize_global(),
                path: Some(path.clone()),
            }
            .write()
            .map_err(|err| format!("the settings were applied but couldn't be saved: {err}"))?;
        }
        // Framerate and audio sync can be overridden per game; keep its file in sync too.
        if let Some(path) = &config.game_path {
            config::File {
                contents: config.config.serialize_game(),
                path: Some(path.clone()),
            }
            .write()
            .map_err(|err| format!("the settings were applied but couldn't be saved: {err}"))?;
        }
        Ok(Self::config(&config.config))
    }
}

/// Command-line arguments:
/// `[--agent-port N] [--agent-host ADDR] [--agent-control agent|human|shared] [ROM]`.
struct Args {
    rom_path: Option<std::ffi::OsString>,
    bench_frames: Option<u64>,
    /// Starts the agent server at this port (overriding the configured start on launch).
    #[cfg(feature = "agent-server")]
    agent_port: Option<u16>,
    /// The address the agent server binds to, instead of the configured one.
    #[cfg(feature = "agent-server")]
    agent_host: Option<std::net::IpAddr>,
    #[cfg(feature = "agent-server")]
    agent_control: Option<emu::agent_host::Control>,
}

impl Args {
    // With the agent server, option values are taken from `iter` inside the loop.
    #[cfg_attr(not(feature = "agent-server"), allow(clippy::while_let_on_iterator))]
    fn parse() -> Self {
        let mut args = Args {
            rom_path: None,
            bench_frames: None,
            #[cfg(feature = "agent-server")]
            agent_port: None,
            #[cfg(feature = "agent-server")]
            agent_host: None,
            #[cfg(feature = "agent-server")]
            agent_control: None,
        };
        let mut iter = env::args_os().skip(1);
        while let Some(arg) = iter.next() {
            if arg == "--bench-frames" {
                let value = iter.next();
                match value
                    .as_deref()
                    .and_then(|v| v.to_str())
                    .and_then(|v| v.parse::<u64>().ok())
                {
                    Some(n) if n > 0 => args.bench_frames = Some(n),
                    _ => eprintln!("Ignoring invalid --bench-frames value"),
                }
                continue;
            }
            if let Some(value) = arg.to_str().and_then(|arg| arg.strip_prefix("--bench-frames="))
            {
                match value.parse::<u64>() {
                    Ok(n) if n > 0 => args.bench_frames = Some(n),
                    _ => eprintln!("Ignoring invalid --bench-frames value {value:?}"),
                }
                continue;
            }
            #[cfg(feature = "agent-server")]
            {
                let (name, inline_value) = match arg.to_str().and_then(|arg| arg.split_once('=')) {
                    Some((name, value)) => (name.to_owned(), Some(value.into())),
                    None => (arg.to_string_lossy().into_owned(), None),
                };
                if matches!(
                    name.as_str(),
                    "--agent-port" | "--agent-host" | "--agent-control"
                ) {
                    let value = inline_value.or_else(|| iter.next()).unwrap_or_default();
                    let value = value.to_string_lossy();
                    if name == "--agent-port" {
                        match value.parse() {
                            Ok(port) => args.agent_port = Some(port),
                            Err(_) => eprintln!("Ignoring invalid --agent-port value {value:?}"),
                        }
                    } else if name == "--agent-host" {
                        match value.parse() {
                            Ok(host) => args.agent_host = Some(host),
                            Err(_) => eprintln!(
                                "Ignoring invalid --agent-host value {value:?} (expected an IP \
                                 address)"
                            ),
                        }
                    } else {
                        match emu::agent_host::parse_control(&value) {
                            Some(control) => args.agent_control = Some(control),
                            None => eprintln!(
                                "Ignoring invalid --agent-control value {value:?} (expected \
                                 agent, human or shared)"
                            ),
                        }
                    }
                    continue;
                }
            }
            if args.rom_path.is_none() {
                args.rom_path = Some(arg);
            }
        }
        args
    }
}

static ALLOWED_ROM_EXTENSIONS: &[&str] = &[
    "nds",
    "bin",
    #[cfg(feature = "3ds")]
    "3dsx",
    #[cfg(feature = "3ds")]
    "elf",
    #[cfg(feature = "3ds")]
    "3ds",
    #[cfg(feature = "3ds")]
    "cci",
    #[cfg(feature = "3ds")]
    "cxi",
    #[cfg(feature = "switch")]
    "nro",
    #[cfg(feature = "switch")]
    "nsp",
    #[cfg(feature = "switch")]
    "xci",
];

#[cfg(feature = "agent-server")]
fn agent_control_from_config(mode: config::AgentControlMode) -> emu::agent_host::Control {
    use emu::agent_host::Control;
    match mode {
        config::AgentControlMode::Shared => Control::Shared,
        config::AgentControlMode::Agent => Control::Agent,
        config::AgentControlMode::Human => Control::Human,
    }
}

/// Starts the agent server, reporting failures to the user.
#[cfg(feature = "agent-server")]
fn start_agent_server(
    addr: std::net::SocketAddr,
    control: emu::agent_host::Control,
) -> Option<AgentState> {
    match emu::agent_host::Server::start(addr) {
        Ok(server) => {
            // Like dust-headless, so scripts can find the port when it's 0.
            println!("dust agent server listening on {}", server.addr());
            Some(AgentState {
                server,
                control,
                help_reason: None,
            })
        }
        Err(err) => {
            error!(
                "Agent server not started",
                "Couldn't start the agent server on {addr}: {err}"
            );
            None
        }
    }
}

impl UiState {
    /// Starts the agent server from the menu; a running game is exposed right away (switching to
    /// the soft renderers agents take screenshots from).
    #[cfg(feature = "agent-server")]
    fn start_agent_server(&mut self, config: &config::Config, window: &window::Window) {
        if self.agent.is_some() {
            return;
        }
        let control = agent_control_from_config(config!(config, agent_control));
        let Some(agent) = start_agent_server(config!(config, agent_server_addr), control) else {
            return;
        };
        if let Some(emu) = &self.emu {
            emu.send_message(emu::Message::LinkAgent(Some(agent.server.link(control))));
        }
        self.agent = Some(agent);
        self.set_force_soft_renderer(true, config, window);
    }

    /// Stops the agent server; the running game goes back to keyboard-only input.
    #[cfg(feature = "agent-server")]
    fn stop_agent_server(&mut self, config: &config::Config, window: &window::Window) {
        let Some(agent) = self.agent.take() else {
            return;
        };
        // Unlink first: an agent breakpoint stop blocks the emulation thread until the session's
        // job channel closes.
        agent.server.unlink();
        if let Some(emu) = &self.emu {
            emu.send_message(emu::Message::LinkAgent(None));
        }
        agent.server.stop();
        self.set_force_soft_renderer(false, config, window);
    }

    #[cfg(feature = "agent-server")]
    fn set_force_soft_renderer(
        &mut self,
        value: bool,
        config: &config::Config,
        window: &window::Window,
    ) {
        if self.force_soft_renderer != value {
            self.force_soft_renderer = value;
            self.update_renderers(config, window);
        }
    }

    /// Recreates the running emulator's renderers from the configuration.
    #[cfg(feature = "agent-server")]
    fn update_renderers(&mut self, config: &config::Config, window: &window::Window) {
        let Some(emu) = &mut self.emu else {
            return;
        };
        let (renderer_2d_is_accel, renderer_2d, renderer_3d_tx, renderer_2d_data, renderer_3d_data) =
            Self::create_renderers(
                window,
                config,
                &mut self.fb_texture,
                self.force_soft_renderer,
            );
        emu.renderer_2d = renderer_2d_data;
        emu.renderer_3d = renderer_3d_data;
        emu.send_message(emu::Message::UpdateRenderers {
            renderer_2d_is_accel,
            renderer_2d,
            renderer_3d_tx,
        });
    }

    fn play_pause(&mut self) {
        if let Some(emu) = &mut self.emu {
            emu.playing = !emu.playing;
            emu.shared_state
                .playing
                .store(emu.playing, Ordering::Relaxed);
        }
    }

    fn reset(&mut self) {
        if let Some(emu) = &mut self.emu {
            emu.send_message(emu::Message::Reset);
        }
    }
}

impl UiState {
    fn load_from_rom_path(
        &mut self,
        path: &Path,
        config: &mut Config,
        window: &mut window::Window,
        savestate_name: Option<&str>,
    ) {
        let Some(game_title) = path.file_stem().and_then(|path| path.to_str()) else {
            error!("Invalid ROM path", "Invalid ROM path provided: {path:?}");
            return;
        };

        self.stop(config, window);

        let game_config: config::File<config::Game> = config
            .games_base_path
            .as_ref()
            .map(|base_path| {
                config::File::read_or_show_dialog(base_path, &format!("{game_title}.json"))
            })
            .unwrap_or_default();

        config.config.deserialize_game(&game_config.contents);

        match config::Launch::new(&config.config, false) {
            Ok((launch_config, warnings)) => {
                if !warnings.is_empty() {
                    config_warning!("{}", format_list!(warnings));
                }

                let detected_console =
                    emu_api::ConsoleKind::detect_from_path(path).unwrap_or(emu_api::ConsoleKind::Ds);
                if detected_console != emu_api::ConsoleKind::Ds {
                    let supported = match detected_console {
                        emu_api::ConsoleKind::Ctr => cfg!(feature = "3ds"),
                        emu_api::ConsoleKind::Nx => cfg!(feature = "switch"),
                        emu_api::ConsoleKind::Ds => true,
                    };
                    if !supported {
                        config.config.unset_game();
                        error!(
                            "Console not enabled",
                            "{} ROMs require building dust-desktop with the `{}` feature.",
                            detected_console.display_name(),
                            match detected_console {
                                emu_api::ConsoleKind::Ctr => "3ds",
                                emu_api::ConsoleKind::Nx => "switch",
                                emu_api::ConsoleKind::Ds => "ds",
                            }
                        );
                        return;
                    }
                    #[cfg(any(feature = "3ds", feature = "switch"))]
                    {
                        self.start(
                            config,
                            launch_config,
                            None,
                            game_title.to_owned(),
                            None,
                            Some((detected_console, path.to_path_buf())),
                            window,
                        );
                        config.game_path = game_config.path;
                        config.config.record_recent_game(path);
                        save_global_config(config);
                        self.start_hub.mark_dirty();
                        return;
                    }
                }

                let ds_slot_rom = match DsSlotRom::new(
                    path,
                    config!(config.config, ds_slot_rom_in_memory_max_size),
                    launch_config.model,
                ) {
                    Ok(ds_slot_rom) => ds_slot_rom,
                    Err(err) => {
                        config.config.unset_game();
                        match err {
                            ds_slot_rom::CreationError::Io(err) => {
                                error!(
                                    "Couldn't load ROM file",
                                    "Couldn't load the specified ROM file: {err}"
                                );
                            }
                            ds_slot_rom::CreationError::InvalidFileSize(got) => {
                                error!("Invalid ROM file", "Invalid ROM file size: {got} B");
                            }
                        }
                        return;
                    }
                };

                self.start(
                    config,
                    launch_config,
                    config.config.save_path(game_title),
                    game_title.to_owned(),
                    Some((ds_slot_rom, path)),
                    #[cfg(any(feature = "3ds", feature = "switch"))]
                    None,
                    window,
                );
                if let Some(name) = savestate_name {
                    self.savestate_editor.apply_by_name(name, &self.emu);
                }
                config.game_path = game_config.path;
                config.config.record_recent_game(path);
                save_global_config(config);
                self.start_hub.mark_dirty();
            }

            Err(errors) => {
                config.config.unset_game();
                config_error!(
                    "Couldn't determine final configuration for game: {}",
                    format_list!(errors)
                );
            }
        }
    }

    fn load_firmware(&mut self, config: &mut Config, window: &mut window::Window) {
        self.stop(config, window);
        match config::Launch::new(&config.config, true) {
            Ok((launch_config, warnings)) => {
                if !warnings.is_empty() {
                    config_warning!("{}", format_list!(warnings));
                }
                self.start(
                    config,
                    launch_config,
                    None,
                    "Firmware".to_owned(),
                    None,
                    #[cfg(any(feature = "3ds", feature = "switch"))]
                    None,
                    window,
                );
            }

            Err(errors) => {
                config_error!(
                    "Couldn't determine final configuration for firmware: {}",
                    format_list!(errors)
                );
            }
        }
    }

    fn create_renderers(
        window: &window::Window,
        config: &config::Config,
        fb_texture: &mut FbTexture,
        force_soft: bool,
    ) -> (
        bool,
        Box<dyn engine_2d::Renderer + Send>,
        Box<dyn engine_3d::RendererTx + Send>,
        Renderer2dData,
        Renderer3dData,
    ) {
        let mut renderer_2d_kind = config!(config, renderer_2d_kind);
        let mut renderer_3d_kind = config!(config, renderer_3d_kind);
        if force_soft {
            renderer_3d_kind = Renderer3dKind::Soft;
            if renderer_2d_kind == Renderer2dKind::WgpuLockstepScanlines {
                renderer_2d_kind = Renderer2dKind::SoftSync;
            }
        }
        if renderer_3d_kind == Renderer3dKind::Wgpu {
            renderer_2d_kind = Renderer2dKind::WgpuLockstepScanlines;
        }

        let resolution_scale_shift = config!(config, resolution_scale_shift);

        let (renderer_2d, renderer_3d_tx, renderer_2d_data, renderer_3d_data) = {
            match renderer_2d_kind {
                Renderer2dKind::WgpuLockstepScanlines => {
                    let (tx_3d, rx_3d_2d_data, renderer_3d_data) = match renderer_3d_kind {
                        Renderer3dKind::Soft => {
                            let (tx_3d, rx_3d) = emu::soft_renderer_3d::init();
                            (
                                Box::new(tx_3d) as Box<dyn engine_3d::RendererTx + Send>,
                                dust_wgpu_2d::Renderer3dRx::Soft(Box::new(rx_3d)),
                                Renderer3dData::Soft,
                            )
                        }

                        Renderer3dKind::Wgpu => {
                            let (tx_3d, rx_3d, renderer_3d_channels, rx_3d_2d_data) =
                                dust_wgpu_3d::threaded::init(
                                    Arc::clone(window.gfx_device()),
                                    Arc::clone(window.gfx_queue()),
                                    resolution_scale_shift,
                                );
                            (
                                Box::new(tx_3d) as Box<dyn engine_3d::RendererTx + Send>,
                                dust_wgpu_2d::Renderer3dRx::Accel {
                                    rx: Box::new(rx_3d),
                                    color_output_view: rx_3d_2d_data.color_output_view,
                                    color_output_view_rx: rx_3d_2d_data.color_output_view_rx,
                                    last_submitted_frame: rx_3d_2d_data.last_submitted_frame,
                                },
                                Renderer3dData::Wgpu(renderer_3d_channels),
                            )
                        }
                    };

                    let (renderer_2d, color_output_view, renderer_2d_data) =
                        dust_wgpu_2d::threaded::lockstep_scanlines::Renderer::new(
                            Arc::clone(window.gfx_device()),
                            Arc::clone(window.gfx_queue()),
                            resolution_scale_shift,
                            rx_3d_2d_data,
                        );
                    fb_texture.set_view(window, color_output_view);

                    (
                        Box::new(renderer_2d) as Box<dyn engine_2d::Renderer + Send>,
                        tx_3d,
                        Renderer2dData::Wgpu(renderer_2d_data),
                        renderer_3d_data,
                    )
                }

                _ => {
                    let (tx_3d, rx_3d) = emu::soft_renderer_3d::init();

                    let (renderer_2d, renderer_2d_data) = match renderer_2d_kind {
                        Renderer2dKind::SoftSync => {
                            let renderer_2d = dust_soft_2d::sync::Renderer::new(Box::new(rx_3d));
                            (
                                Box::new(renderer_2d) as Box<dyn engine_2d::Renderer + Send>,
                                Renderer2dData::Soft,
                            )
                        }

                        Renderer2dKind::SoftLockstepScanlines => {
                            let renderer_2d =
                                dust_soft_2d::threaded::lockstep_scanlines::Renderer::new(
                                    Box::new(rx_3d),
                                );
                            (
                                Box::new(renderer_2d) as Box<dyn engine_2d::Renderer + Send>,
                                Renderer2dData::Soft,
                            )
                        }

                        _ => unreachable!(),
                    };
                    fb_texture.set_owned(window);

                    (
                        renderer_2d,
                        Box::new(tx_3d) as Box<dyn engine_3d::RendererTx + Send>,
                        renderer_2d_data,
                        Renderer3dData::Soft,
                    )
                }
            }
        };

        (
            matches!(renderer_2d_kind, Renderer2dKind::WgpuLockstepScanlines),
            renderer_2d,
            renderer_3d_tx,
            renderer_2d_data,
            renderer_3d_data,
        )
    }

    fn start(
        &mut self,
        config: &Config,
        launch_config: Launch,
        save_path: Option<PathBuf>,
        title: String,
        ds_slot_rom: Option<(DsSlotRom, &Path)>,
        #[cfg(any(feature = "3ds", feature = "switch"))]
        non_ds_rom: Option<(emu_api::ConsoleKind, PathBuf)>,
        window: &mut window::Window,
    ) {
        #[cfg(feature = "discord-presence")]
        if let Some(presence) = &mut self.discord_presence {
            presence.start(&title);
        }

        let playing = !config!(config.config, pause_on_launch);
        let game_loaded = ds_slot_rom.is_some();

        self.savestate_editor.update_game(
            window,
            &config.config,
            game_loaded.then_some(title.as_str()),
        );

        #[cfg(feature = "logging")]
        let logger = self.log.logger().clone();

        let (mut ds_slot_rom, ds_slot_rom_path) = ds_slot_rom.unzip();

        self.title_menu_bar.start_game(
            ds_slot_rom.as_mut(),
            ds_slot_rom_path,
            &config.config,
            window,
        );

        #[allow(unused_mut, clippy::bind_instead_of_map)]
        let ds_slot = ds_slot_rom.and_then(|mut rom| {
            let game_code = rom.game_code();

            let save_type = self
                .game_db
                .get(|| {
                    let configured_path = config!(config.config, game_db_path);
                    let configured = configured_path.as_ref().map(|p| &p.0);
                    let default_legacy_path = base_dirs().data.join("game_db.json");
                    let path_to_load = match configured {
                        Some(path) => match game_db::Database::read_from_file(path) {
                            Ok(db) => return Some(db),
                            Err(game_db::Error::Io(err))
                                if err.kind() == io::ErrorKind::NotFound
                                    && *path == default_legacy_path =>
                            {
                                find_default_game_db_path()
                            }
                            Err(err) => {
                                match err {
                                    game_db::Error::Io(err) => {
                                        if err.kind() == io::ErrorKind::NotFound {
                                            warning!(
                                                "Missing game database",
                                                "The game database was not found at `{}`.",
                                                path.display()
                                            );
                                        } else {
                                            config_error!(
                                                "Couldn't read game database at `{}`: {err}",
                                                path.display()
                                            );
                                        }
                                    }
                                    game_db::Error::Json(err) => {
                                        config_error!(
                                            "Couldn't load game database at `{}`: {err}",
                                            path.display()
                                        );
                                    }
                                }
                                return None;
                            }
                        },
                        None => find_default_game_db_path(),
                    };
                    path_to_load.and_then(|path| match game_db::Database::read_from_file(&path) {
                        Ok(db) => Some(db),
                        Err(err) => {
                            match err {
                                game_db::Error::Io(err) => config_error!(
                                    "Couldn't read game database at `{}`: {err}",
                                    path.display()
                                ),
                                game_db::Error::Json(err) => config_error!(
                                    "Couldn't load game database at `{}`: {err}",
                                    path.display()
                                ),
                            };
                            None
                        }
                    })
                })
                .as_ref()
                .and_then(|db| db.lookup(game_code))
                .map(|entry| {
                    if entry.rom_size as u64 != rom.len() {
                        warning!(
                            "Unexpected ROM size",
                            "Unexpected ROM size: expected {} B, got {} B",
                            entry.rom_size,
                            rom.len()
                        );
                    }
                    entry.save_type
                });
            Some(emu::DsSlot {
                rom,
                save_type,
                has_ir: game_code as u8 == b'I',
            })
        });

        let frame_tx = self
            .frame_tx
            .take()
            .expect("expected frame_tx to be Some while the emulator is stopped");

        // TODO: False positive
        #[allow(clippy::useless_asref)]
        let audio_tx_data = self
            .audio_channel
            .as_ref()
            .map(|audio_channel| audio_channel.tx_data.clone());

        let (mic_input_stream, mic_rx) = if config!(config.config, audio_input_enabled) {
            if let Some(channel) =
                audio::input::Channel::new(config!(config.config, audio_input_interp_method))
            {
                (Some(channel.input_stream), Some(channel.rx))
            } else {
                (None, None)
            }
        } else {
            (None, None)
        };

        let (to_emu, from_ui) = crossbeam_channel::unbounded::<emu::Message>();
        let (to_ui, from_emu) = crossbeam_channel::unbounded::<emu::Notification>();

        let shared_state = Arc::new(emu::SharedState {
            playing: AtomicBool::new(playing),

            #[cfg(feature = "gdb-server")]
            gdb_server_active: AtomicBool::new(false),
        });

        let (renderer_2d_is_accel, renderer_2d, renderer_3d_tx, renderer_2d_data, renderer_3d_data) =
            Self::create_renderers(
                window,
                &config.config,
                &mut self.fb_texture,
                self.force_soft_renderer,
            );

        let (framerate_ratio_limit, sync_to_audio, audio_muted) =
            effective_speed_settings(&config.config, self.fast_forward_active);

        let launch_data = emu::LaunchData {
            sys_files: launch_config.sys_files,
            ds_slot,
            #[cfg(any(feature = "3ds", feature = "switch"))]
            non_ds_rom,
            #[cfg(feature = "dldi")]
            dldi: ds_slot_rom_path.and_then(|rom_path| {
                Some(emu::Dldi {
                    root_path: rom_path.parent()?.to_path_buf(),
                    skip_path: rom_path.to_path_buf(),
                })
            }),

            model: launch_config.model,
            skip_firmware: launch_config.skip_firmware,
            #[cfg(feature = "jit")]
            use_jit: config!(config.config, use_jit),
            #[cfg(feature = "blood-core")]
            use_blood_core: config!(config.config, use_blood_core),
            #[cfg(feature = "blood-core")]
            ds_slot_rom_path: ds_slot_rom_path.map(Path::to_path_buf),

            save_path,
            save_interval_ms: config!(config.config, save_interval_ms),

            shared_state: Arc::clone(&shared_state),
            from_ui,
            to_ui,

            audio_tx_data,
            mic_rx,
            frame_tx,

            framerate_ratio_limit,
            paused_framerate_limit: config!(config.config, paused_framerate_limit),
            bench_uncapped: self.bench_frames.is_some(),

            sync_to_audio,
            audio_muted,
            audio_sample_chunk_size: config!(config.config, audio_sample_chunk_size),
            #[cfg(feature = "xq-audio")]
            audio_custom_sample_rate: config!(config.config, audio_custom_sample_rate),
            #[cfg(feature = "xq-audio")]
            audio_channel_interp_method: config!(config.config, audio_channel_interp_method),

            rtc_time_offset_seconds: config!(config.config, rtc_time_offset_seconds),

            renderer_2d_is_accel,
            renderer_2d,
            renderer_3d_tx,

            #[cfg(feature = "agent-server")]
            agent: self
                .agent
                .as_ref()
                .map(|agent| agent.server.link(agent.control)),
            #[cfg(feature = "agent-server")]
            game_title: title.clone(),

            #[cfg(feature = "logging")]
            logger,
        };

        let thread = thread::Builder::new()
            .name("emulation".to_owned())
            .spawn(move || emu::run(launch_data))
            .expect("couldn't spawn emulation thread");

        #[cfg(feature = "debug-views")]
        self.debug_views.emu_started(window, &to_emu);

        self.emu = Some(EmuState {
            playing,
            title,
            game_loaded,
            save_path_update: None,
            #[cfg(feature = "gdb-server")]
            gdb_server_addr: None,

            thread,

            shared_state,
            from_emu,
            to_emu,

            mic_input_stream,

            renderer_2d: renderer_2d_data,
            renderer_3d: renderer_3d_data,
        });
    }

    fn stop_emu(&mut self, config: &mut Config, _window: &mut window::Window) {
        if let Some(emu) = self.emu.take() {
            #[cfg(feature = "debug-views")]
            self.debug_views.emu_stopped(_window, &emu.to_emu);

            // Unlink first: an agent breakpoint stop blocks the emulation thread until the
            // session's job channel closes.
            #[cfg(feature = "agent-server")]
            if let Some(agent) = &self.agent {
                agent.server.unlink();
            }

            emu.send_message(emu::Message::Stop);
            self.frame_tx = Some(emu.thread.join().expect("couldn't join emulation thread"));

            if let Some(path) = config.game_path.take() {
                let game_config = config::File {
                    contents: config.config.serialize_game(),
                    path: Some(path),
                };
                if let Err(err) = game_config.write() {
                    error!(
                        "Game configuration error",
                        "Couldn't save game configuration: {err}"
                    );
                }
            }
        }
    }

    fn stop(&mut self, config: &mut Config, window: &mut window::Window) {
        self.fast_forward_active = false;
        self.stop_emu(config, window);

        self.savestate_editor
            .update_game(window, &config.config, None);

        if let Some(config_editor) = &mut self.config_editor {
            config_editor.emu_stopped();
        }

        config.config.unset_game();

        triple_buffer::reset(
            (
                self.frame_tx
                    .as_mut()
                    .expect("expected frame_tx to be Some while the emulator is stopped"),
                &mut self.frame_rx,
            ),
            |frame_data| {
                for data in frame_data {
                    data.fb.clear();
                    data.fps = 0.0;
                    #[cfg(feature = "debug-views")]
                    data.debug.clear();
                }
            },
        );

        self.title_menu_bar.stop_game(&config.config, window);

        #[cfg(feature = "discord-presence")]
        if let Some(presence) = &mut self.discord_presence {
            presence.stop();
        }

        self.fb_texture.set_owned(window);
        self.fb_texture.clear(window);
        self.start_hub.mark_dirty();
    }

    fn playing(&self) -> bool {
        self.emu.as_ref().is_some_and(|emu| emu.playing)
    }
}

struct FbTexture {
    id: imgui::TextureId,
    is_view: bool,
    width: u32,
    height: u32,
    rgba_buf: Vec<u8>,
}

impl FbTexture {
    fn create_owned(window: &window::Window, width: u32, height: u32) -> imgui::TextureId {
        window.imgui_gfx.create_and_add_owned_texture(
            Some("Framebuffer".into()),
            imgui_wgpu::TextureDescriptor {
                width,
                height,
                format: wgpu::TextureFormat::Rgba8Unorm,
                ..Default::default()
            },
            imgui_wgpu::SamplerDescriptor {
                mag_filter: wgpu::FilterMode::Nearest,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            },
        )
    }

    fn create_view(window: &window::Window, view: wgpu::TextureView) -> imgui::TextureId {
        window.imgui_gfx.create_and_add_texture_view(
            Some("Framebuffer".into()),
            view,
            imgui_wgpu::SamplerDescriptor {
                mag_filter: wgpu::FilterMode::Nearest,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            },
        )
    }

    fn new(window: &window::Window) -> Self {
        let width = SCREEN_WIDTH as u32;
        let height = SCREEN_HEIGHT as u32 * 2;
        let result = FbTexture {
            id: Self::create_owned(window, width, height),
            is_view: false,
            width,
            height,
            rgba_buf: Vec::new(),
        };
        result.clear(window);
        result
    }

    fn set_owned(&mut self, window: &window::Window) {
        if !self.is_view {
            return;
        }
        window.imgui_gfx.remove_texture(self.id);
        self.id = Self::create_owned(window, self.width, self.height);
        self.is_view = false;
    }

    fn set_view(&mut self, window: &window::Window, view: wgpu::TextureView) {
        if self.is_view {
            window
                .imgui_gfx
                .texture_mut(self.id)
                .unwrap_view_mut()
                .set_texture_view(view);
        } else {
            window.imgui_gfx.remove_texture(self.id);
            self.id = Self::create_view(window, view);
            self.is_view = true;
        }
    }

    fn id(&self) -> imgui::TextureId {
        self.id
    }

    fn clear(&self, window: &window::Window) {
        let mut data = vec![0u8; self.width as usize * self.height as usize * 4];
        for i in (3..data.len()).step_by(4) {
            data[i] = 0xFF;
        }
        window
            .imgui_gfx
            .texture(self.id)
            .unwrap_owned_ref()
            .set_data(
                window.gfx_device(),
                window.gfx_queue(),
                &data,
                imgui_wgpu::TextureSetRange::default(),
            );
    }

    fn set_data(&mut self, window: &window::Window, fb: &emu_api::FrameBuffer) {
        let (w, h, data) = if let Some(bytes) = fb.as_rgba_bytes() {
            let (w, h) = fb.layout.canvas_size();
            (w, h, bytes)
        } else {
            let (w, h) = fb.write_to_rgba_canvas(&mut self.rgba_buf);
            (w, h, self.rgba_buf.as_slice())
        };
        if w != self.width || h != self.height {
            window.imgui_gfx.remove_texture(self.id);
            self.width = w;
            self.height = h;
            self.id = Self::create_owned(window, w, h);
        }
        window
            .imgui_gfx
            .texture(self.id)
            .unwrap_owned_ref()
            .set_data(
                window.gfx_device(),
                window.gfx_queue(),
                data,
                imgui_wgpu::TextureSetRange::default(),
            );
    }
}

pub fn main() {
    let panic_hook = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let thread_name = thread.name().unwrap_or("<unnamed>");

        error!(
            "Unexpected panic",
            "Thread \"{thread_name}\" {info}\n\nThe emulator will now quit."
        );

        panic_hook(info);
        std::process::exit(1);
    }));

    let mut config = Config::new();

    let args = Args::parse();

    if args.bench_frames.is_some() {
        crate::utils::BENCH_MODE.store(true, Ordering::Relaxed);
        set_config!(config.config, pause_on_launch, false);
        set_config!(config.config, framerate_ratio_limit, (false, 1.0));
        set_config!(config.config, sync_to_audio, false);
        set_config!(
            config.config,
            renderer_2d_kind,
            Renderer2dKind::SoftLockstepScanlines
        );
        set_config!(config.config, renderer_3d_kind, Renderer3dKind::Soft);
    }

    // `--agent-port` starts the server whatever the configuration says; the other options
    // override the configured address and control mode.
    #[cfg(feature = "agent-server")]
    let agent = {
        let mut addr = config!(config.config, agent_server_addr);
        if let Some(host) = args.agent_host {
            addr.set_ip(host);
        }
        if let Some(port) = args.agent_port {
            addr.set_port(port);
        }
        let control = args
            .agent_control
            .unwrap_or_else(|| agent_control_from_config(config!(config.config, agent_control)));
        (args.agent_port.is_some() || config!(config.config, agent_server_on_launch))
            .then(|| start_agent_server(addr, control))
            .flatten()
    };

    #[cfg(feature = "logging")]
    let log = Log::new(&config.config);

    let mut window_builder = pollster::block_on(window::Builder::new(
        "Dust",
        wgpu::Features::empty(),
        window::AdapterSelection::Auto(wgpu::PowerPreference::HighPerformance),
        config.config.window_size,
        window::SrgbMode::None,
        args.bench_frames.map(|_| wgpu::PresentMode::Immediate),
        #[cfg(target_os = "macos")]
        config!(config.config, title_bar_mode).system_title_bar_is_transparent(),
    ));
    // TODO: Allow custom styles
    window_builder.apply_default_imgui_style();

    let init_imgui_config_path = config!(config.config, &imgui_config_path).clone();
    if let Some(path) = &init_imgui_config_path {
        if let Ok(config) = fs::read_to_string(&path.0) {
            window_builder.imgui.load_ini_settings(&config);
        }
    }

    let audio_channel = audio::output::Channel::new(
        config!(config.config, audio_output_interp_method),
        config!(config.config, audio_volume),
        #[cfg(feature = "xq-audio")]
        adjust_custom_sample_rate(config!(config.config, audio_custom_sample_rate)),
    );

    let (frame_tx, frame_rx) = triple_buffer::init([
        FrameData::default(),
        FrameData::default(),
        FrameData::default(),
    ]);

    window_builder.run(
        move |window| {
            let fb_texture = FbTexture::new(window);

            let mut state = UiState {
                game_db: Lazy::new(),

                emu: None,

                fb_texture,
                frame_tx: Some(frame_tx),
                frame_rx,

                title_menu_bar: TitleMenuBarState::new(&config.config),

                screen_focused: true,

                input: input::State::new(),
                fast_forward_active: false,

                config_editor: None,

                save_slot_editor: SaveSlotEditor::new(),
                savestate_editor: SavestateEditor::new(),
                start_hub: StartHub::new(),

                audio_channel,

                #[cfg(feature = "logging")]
                log,

                #[cfg(feature = "debug-views")]
                debug_views: debug_views::UiState::new(),

                #[cfg(feature = "discord-presence")]
                discord_presence: if config!(config.config, discord_presence_enabled) {
                    Some(DiscordPresence::new())
                } else {
                    None
                },

                #[cfg(feature = "agent-server")]
                force_soft_renderer: agent.is_some(),
                #[cfg(not(feature = "agent-server"))]
                force_soft_renderer: false,
                #[cfg(feature = "agent-server")]
                agent,

                bench_frames: args.bench_frames,
                bench_start: None,
                bench_rom: args
                    .rom_path
                    .as_ref()
                    .and_then(|path| path.to_str())
                    .unwrap_or("")
                    .to_owned(),
            };

            #[cfg(feature = "discord-presence")]
            if let Some(discord_presence) = &mut state.discord_presence {
                discord_presence.stop();
            }

            if let Some(rom_path) = &args.rom_path {
                state.load_from_rom_path(Path::new(&rom_path), &mut config, window, None);
            }

            (config, state)
        },
        |window, (config, state), event| {
            use winit::event::{Event, WindowEvent};

            if let Event::WindowEvent { event, .. } = event {
                match event {
                    WindowEvent::HoveredFile(_) => state.start_hub.set_hovered_file(true),
                    WindowEvent::HoveredFileCancelled => state.start_hub.set_hovered_file(false),
                    WindowEvent::DroppedFile(path) => {
                        state.start_hub.set_hovered_file(false);
                        state.load_from_rom_path(path, config, window, None);
                    }
                    _ => {}
                }
            }

            state
                .input
                .process_event(event, window.scale_factor(), state.screen_focused);

            if let Some(config_editor) = &mut state.config_editor {
                config_editor.process_event(event, config);
            }
        },
        |window, (config, state), ui| {
            // Drain input updates
            let (input_actions, emu_input_changes) = state.input.drain_changes(
                config!(config.config, &input_map),
                if let Some(emu) = &state.emu {
                    emu.playing
                } else {
                    false
                },
            );

            // Process input actions
            let mut fast_forward_changed = false;
            for action in input_actions {
                match action {
                    input::Action::PlayPause => state.play_pause(),
                    input::Action::Reset => state.reset(),
                    input::Action::Stop => {
                        state.stop(config, window);
                    }
                    input::Action::ToggleFramerateLimit => {
                        let (active, value) = config!(config.config, framerate_ratio_limit);
                        set_config!(config.config, framerate_ratio_limit, (!active, value));
                    }
                    input::Action::FastForwardHold => {
                        state.fast_forward_active = !state.fast_forward_active;
                        fast_forward_changed = true;
                    }
                    input::Action::ToggleSyncToAudio => {
                        toggle_config!(config.config, sync_to_audio)
                    }
                    input::Action::ToggleFullWindowScreen => {
                        toggle_config!(config.config, full_window_screen)
                    }
                    input::Action::QuickSave => {
                        state.savestate_editor.quick_save(&config.config, &state.emu);
                    }
                    input::Action::QuickLoad => {
                        state.savestate_editor.quick_load(&state.emu);
                    }
                    input::Action::ReturnControlToAgent => {
                        #[cfg(feature = "agent-server")]
                        if let Some(emu) = &state.emu {
                            emu.send_message(emu::Message::ReturnControlToAgent);
                        }
                    }
                }
            }

            // Process configuration changes
            {
                state.title_menu_bar.update_config(&config.config, window);

                #[cfg(feature = "logging")]
                if state.log.update(&config.config) {
                    if let Some(emu) = &state.emu {
                        emu.send_message(emu::Message::UpdateLogger(state.log.logger().clone()));
                    }
                }

                #[cfg(feature = "discord-presence")]
                if let Some(value) = config_changed_value!(config.config, discord_presence_enabled)
                {
                    if value != state.discord_presence.is_some() {
                        state.discord_presence = if value {
                            let mut presence = DiscordPresence::new();
                            if let Some(emu) = &state.emu {
                                presence.start(&emu.title);
                            } else {
                                presence.stop();
                            }
                            Some(presence)
                        } else {
                            None
                        }
                    }
                }

                if config_changed!(config.config, game_db_path) {
                    state.game_db.invalidate();
                }

                let ff_speed = config!(config.config, fast_forward_speed);
                state.title_menu_bar.set_fast_forward(
                    state.fast_forward_active.then_some(ff_speed),
                    &state.emu,
                    &config.config,
                    window,
                );

                if let Some(emu) = &mut state.emu {
                    let framerate_limit_changed =
                        config_changed!(config.config, framerate_ratio_limit);
                    let ff_speed_changed = config_changed!(config.config, fast_forward_speed);
                    let sync_to_audio_changed = config_changed!(config.config, sync_to_audio);
                    let ff_mute_changed = config_changed!(config.config, fast_forward_mute_audio);
                    let (effective_limit, effective_sync, effective_muted) =
                        effective_speed_settings(&config.config, state.fast_forward_active);

                    if fast_forward_changed || framerate_limit_changed || ff_speed_changed {
                        emu.send_message(emu::Message::UpdateFramerateLimit(effective_limit));
                    }

                    if let Some(value) =
                        config_changed_value!(config.config, paused_framerate_limit)
                    {
                        emu.send_message(emu::Message::UpdatePausedFramerateLimit(value));
                    }

                    if config_changed!(config.config, save_dir_path | save_path_config)
                        && emu.save_path_update.is_none()
                    {
                        let new_path = config.config.save_path(&emu.title);
                        emu.save_path_update = Some(emu::SavePathUpdate {
                            new: new_path.clone(),
                            new_prev: Some(new_path),
                            reload: false,
                            reset: false,
                        });
                    }

                    if let Some(update) = emu.save_path_update.take() {
                        emu.send_message(emu::Message::UpdateSavePath(update));
                    }

                    if let Some(value) = config_changed_value!(config.config, save_interval_ms) {
                        emu.send_message(emu::Message::UpdateSaveIntervalMs(value));
                    }

                    if let Some(value) =
                        config_changed_value!(config.config, rtc_time_offset_seconds)
                    {
                        emu.send_message(emu::Message::UpdateRtcTimeOffsetSeconds(value));
                    }

                    if fast_forward_changed || sync_to_audio_changed {
                        emu.send_message(emu::Message::UpdateSyncToAudio(effective_sync));
                    }
                    if fast_forward_changed || ff_mute_changed {
                        emu.send_message(emu::Message::UpdateAudioMuted(effective_muted));
                    }

                    if let Some(value) =
                        config_changed_value!(config.config, audio_sample_chunk_size)
                    {
                        emu.send_message(emu::Message::UpdateAudioSampleChunkSize(value));
                    }

                    #[cfg(feature = "xq-audio")]
                    {
                        if let Some(value) =
                            config_changed_value!(config.config, audio_custom_sample_rate)
                        {
                            emu.send_message(emu::Message::UpdateAudioCustomSampleRate(
                                adjust_custom_sample_rate(value),
                            ));
                        }

                        if let Some(value) =
                            config_changed_value!(config.config, audio_channel_interp_method)
                        {
                            emu.send_message(emu::Message::UpdateAudioChannelInterpMethod(value));
                        }
                    }

                    if let Some(mic_input_stream) = &mut emu.mic_input_stream {
                        if let Some(value) =
                            config_changed_value!(config.config, audio_input_interp_method)
                        {
                            mic_input_stream.set_interp_method(value);
                        }
                    }

                    if let Some(value) = config_changed_value!(config.config, audio_input_enabled) {
                        'change: {
                            let (mic_input_stream, mic_rx) = if value {
                                if let Some(channel) = audio::input::Channel::new(config!(
                                    config.config,
                                    audio_input_interp_method
                                )) {
                                    (Some(channel.input_stream), Some(channel.rx))
                                } else {
                                    break 'change;
                                }
                            } else {
                                (None, None)
                            };
                            emu.mic_input_stream = mic_input_stream;
                            emu.send_message(emu::Message::ToggleAudioInput(mic_rx));
                        }
                    }

                    if config_changed!(config.config, renderer_2d_kind | renderer_3d_kind) {
                        let (
                            renderer_2d_is_accel,
                            renderer_2d,
                            renderer_3d_tx,
                            renderer_2d_data,
                            renderer_3d_data,
                        ) = UiState::create_renderers(
                            window,
                            &config.config,
                            &mut state.fb_texture,
                            state.force_soft_renderer,
                        );

                        emu.renderer_2d = renderer_2d_data;
                        emu.renderer_3d = renderer_3d_data;

                        emu.send_message(emu::Message::UpdateRenderers {
                            renderer_2d_is_accel,
                            renderer_2d,
                            renderer_3d_tx,
                        });
                    }

                    if let Some(value) =
                        config_changed_value!(config.config, resolution_scale_shift)
                    {
                        match &emu.renderer_2d {
                            Renderer2dData::Soft => {}
                            Renderer2dData::Wgpu(channels) => {
                                channels.set_resolution_scale_shift(value);
                            }
                        }
                        match &emu.renderer_3d {
                            Renderer3dData::Soft => {}
                            Renderer3dData::Wgpu(channels) => {
                                channels.set_resolution_scale_shift(value);
                            }
                        }
                    }
                }

                if let Some(channel) = state.audio_channel.as_mut() {
                    if let Some(value) = config_changed_value!(config.config, audio_volume) {
                        channel.output_stream.set_volume(value);
                    }

                    if let Some(value) =
                        config_changed_value!(config.config, audio_output_interp_method)
                    {
                        channel.output_stream.set_interp_method(value);
                    }

                    #[cfg(feature = "xq-audio")]
                    if let Some(value) =
                        config_changed_value!(config.config, audio_custom_sample_rate)
                    {
                        channel.set_custom_sample_rate(adjust_custom_sample_rate(value));
                    }
                }

                config.config.clear_updates();
            }

            // Process emulator-visible input changes
            if let Some(changes) = emu_input_changes {
                if let Some(emu) = &mut state.emu {
                    if emu.playing {
                        emu.send_message(emu::Message::UpdateInput(changes));
                    }
                }
            }

            // Update Discord presence
            #[cfg(feature = "discord-presence")]
            if let Some(presence) = &mut state.discord_presence {
                presence.rpc_connection.check_events();
                presence.flush();
            }

            // Process emulator messages
            'process_notifs: loop {
                if let Some(emu) = &mut state.emu {
                    for notif in emu.from_emu.try_iter() {
                        match notif {
                            emu::Notification::Stopped => {
                                state.stop(config, window);
                                continue 'process_notifs;
                            }

                            #[cfg(feature = "debug-views")]
                            emu::Notification::DebugViews(notif) => {
                                state.debug_views.handle_notif(notif, window);
                            }

                            emu::Notification::RtcTimeOffsetSecondsUpdated(value) => {
                                set_config!(config.config, rtc_time_offset_seconds, value);
                                config.config.rtc_time_offset_seconds.clear_updates();
                            }

                            emu::Notification::SavestateCreated(name, savestate) => {
                                state
                                    .savestate_editor
                                    .savestate_created(name, savestate, window);
                            }

                            emu::Notification::SavestateFailed(name) => {
                                state.savestate_editor.savestate_failed(name);
                            }

                            #[cfg(feature = "agent-server")]
                            emu::Notification::AgentHelpRequested(reason) => {
                                // The human resumes when ready.
                                emu.playing = false;
                                emu.shared_state.playing.store(false, Ordering::Relaxed);
                                if let Some(agent) = &mut state.agent {
                                    agent.help_reason = Some(reason);
                                }
                            }

                            #[cfg(feature = "agent-server")]
                            emu::Notification::AgentControlReturned => {
                                if let Some(agent) = &mut state.agent {
                                    agent.help_reason = None;
                                }
                            }

                            #[cfg(feature = "agent-server")]
                            emu::Notification::AgentControlChanged(control) => {
                                if let Some(agent) = &mut state.agent {
                                    agent.control = control;
                                }
                            }

                            #[cfg(feature = "agent-server")]
                            emu::Notification::AgentStates(events) => {
                                state.savestate_editor.agent_state_events(events, window);
                            }

                            #[cfg(feature = "agent-server")]
                            emu::Notification::AgentConfig(request, reply) => {
                                reply(match request {
                                    emu::agent_host::ConfigRequest::Get => {
                                        Ok(AgentState::config(&config.config))
                                    }
                                    emu::agent_host::ConfigRequest::Set(new) => {
                                        AgentState::set_config(config, new)
                                    }
                                });
                            }
                        }
                    }
                }
                break;
            }

            // Process new frame data, if present
            if let Ok(frame) = state.frame_rx.get() {
                #[cfg(feature = "debug-views")]
                state
                    .debug_views
                    .update_from_frame_data(&frame.debug, window);

                if !state.fb_texture.is_view {
                    state.fb_texture.set_data(window, &frame.fb);
                }

                state.title_menu_bar.update_fps(frame.fps);

                if let Some(limit) = state.bench_frames {
                    if state.emu.is_some() {
                        let now = std::time::Instant::now();
                        let start = *state.bench_start.get_or_insert(now);
                        if frame.presented >= limit {
                            let elapsed = now.duration_since(start);
                            let wall_ns = elapsed.as_nanos().max(1) as u64;
                            let mut hash = 0xcbf29ce484222325u64;
                            for &px in &frame.fb.pixels {
                                for b in px.to_le_bytes() {
                                    hash ^= b as u64;
                                    hash = hash.wrapping_mul(0x100000001b3);
                                }
                            }
                            println!(
                                "DESKTOP_BENCH backend=rust_desktop rom={} frames={} wall_ns={} wall_ms_per_frame={:.3} wall_fps={:.2} fb_hash=0x{:016x}",
                                state.bench_rom,
                                limit,
                                wall_ns,
                                wall_ns as f64 / 1_000_000.0 / limit as f64,
                                limit as f64 * 1_000_000_000.0 / wall_ns as f64,
                                hash
                            );
                            let _ = io::Write::flush(&mut io::stdout());
                            std::process::exit(0);
                        }
                    }
                }
            }

            // Draw menu bar
            if ui.is_key_pressed(imgui::Key::Escape) && !ui.is_any_item_focused() {
                state.title_menu_bar.toggle_menu_bar(&config.config);
            }
            #[cfg(feature = "agent-server")]
            let mut toggle_agent_server = false;
            if state.title_menu_bar.menu_bar_is_visible() {
                window.main_menu_bar(ui, |window| {
                    macro_rules! icon {
                        ($tooltip: expr, $inner: expr) => {{
                            {
                                let _font = ui.push_font(window.imgui.large_icon_font);
                                $inner;
                            }
                            if ui.is_item_hovered() {
                                ui.tooltip_text($tooltip);
                            }
                        }};
                    }

                    ui.menu("Emulation", || {
                        ui.enabled(state.emu.is_some(), || {
                            let button_width = ((ui.content_region_avail()[0]
                                - style!(ui, item_spacing)[0] * 2.0)
                                / 3.0)
                                .max(40.0 + style!(ui, frame_padding)[0] * 2.0);

                            icon!(
                                "Stop",
                                if ui.button_with_size("\u{f04d}", [button_width, 0.0]) {
                                    state.stop(config, window);
                                }
                            );

                            ui.same_line();
                            icon!(
                                "Reset",
                                if ui.button_with_size("\u{f2ea}", [button_width, 0.0]) {
                                    state.reset();
                                }
                            );

                            ui.same_line();
                            let (play_pause_icon, play_pause_tooltip) = if state.playing() {
                                ("\u{f04c}", "Pause")
                            } else {
                                ("\u{f04b}", "Play")
                            };
                            icon!(
                                play_pause_tooltip,
                                if ui.button_with_size(play_pause_icon, [button_width, 0.0]) {
                                    state.play_pause();
                                }
                            );
                        });

                        ui.separator();

                        if ui.menu_item("\u{f07c} Load game...") {
                            if let Some(path) = FileDialog::new()
                                .add_filter("NDS ROM file", ALLOWED_ROM_EXTENSIONS)
                                .pick_file()
                            {
                                state.load_from_rom_path(&path, config, window, None);
                            }
                        }

                        if ui.menu_item("\u{f2db} Load firmware") {
                            state.load_firmware(config, window);
                        }

                        ui.separator();

                        state
                            .save_slot_editor
                            .draw(ui, &mut config.config, &mut state.emu);

                        state
                            .savestate_editor
                            .draw(ui, window, &config.config, &state.emu);
                    });

                    ui.menu("Config", || {
                        {
                            let button_width = ui.content_region_avail()[0]
                                .max(40.0 + style!(ui, frame_padding)[0] * 2.0);

                            icon!(
                                "Settings",
                                if ui.button_with_size("\u{f013}", [button_width, 0.0])
                                    && state.config_editor.is_none()
                                {
                                    state.config_editor = Some(ConfigEditor::new());
                                }
                            );
                        }

                        ui.separator();

                        let audio_volume = config!(config.config, audio_volume);

                        ui.menu(
                            if audio_volume == 0.0 {
                                "\u{f6a9} Volume###volume"
                            } else if audio_volume < 0.5 {
                                "\u{f027} Volume###volume"
                            } else {
                                "\u{f028} Volume###volume"
                            },
                            || {
                                let mut volume = audio_volume * 100.0;
                                ui.set_next_item_width(
                                    ui.calc_text_size("000.00%")[0] * 5.0
                                        + style!(ui, frame_padding)[0] * 2.0,
                                );
                                if ui
                                    .slider_config("##audio_volume", 0.0, 100.0)
                                    .flags(imgui::SliderFlags::ALWAYS_CLAMP)
                                    .display_format("%.02f%%")
                                    .build(&mut volume)
                                {
                                    set_config!(config.config, audio_volume, volume / 100.0);
                                }
                            },
                        );

                        ui.menu("\u{f2f1} Screen rotation", || {
                            let frame_padding_x = style!(ui, frame_padding)[0];
                            let buttons_and_widths =
                                [("0°", 0), ("90°", 90), ("180°", 180), ("270°", 270)].map(
                                    |(text, degrees)| {
                                        (
                                            text,
                                            degrees,
                                            ui.calc_text_size(text)[0] + frame_padding_x * 2.0,
                                        )
                                    },
                                );
                            let buttons_width = buttons_and_widths
                                .into_iter()
                                .map(|(_, _, width)| width)
                                .sum::<f32>();
                            let buttons_spacing = style!(ui, item_spacing)[0] * 3.0;
                            let input_width =
                                ui.calc_text_size("000")[0] * 8.0 + frame_padding_x * 2.0;
                            let width = input_width.max(buttons_width + buttons_spacing);

                            {
                                let mut screen_rot = config!(config.config, screen_rot);
                                ui.set_next_item_width(width);
                                if ui
                                    .slider_config("##screen_rot", 0, 359)
                                    .flags(imgui::SliderFlags::ALWAYS_CLAMP)
                                    .display_format("%d°")
                                    .build(&mut screen_rot)
                                {
                                    set_config!(config.config, screen_rot, screen_rot.min(359));
                                }
                            }

                            let button_width_scale = (width - buttons_spacing) / buttons_width;
                            for (text, degrees, base_width) in buttons_and_widths {
                                if ui.button_with_size(text, [base_width * button_width_scale, 0.0])
                                {
                                    set_config!(config.config, screen_rot, degrees);
                                }
                                ui.same_line();
                            }
                        });

                        macro_rules! draw_config_toggle {
                            ($ident: ident, $desc: literal) => {{
                                let mut value = config!(config.config, $ident);
                                if ui.menu_item_config($desc).build_with_ref(&mut value) {
                                    set_config!(config.config, $ident, value);
                                }
                            }};
                        }

                        draw_config_toggle!(full_window_screen, "\u{f31e} Full-window screen");

                        ui.separator();

                        {
                            let (mut active, value) = config!(config.config, framerate_ratio_limit);
                            if ui
                                .menu_item_config("\u{e163} Limit framerate")
                                .build_with_ref(&mut active)
                            {
                                set_config!(config.config, framerate_ratio_limit, (active, value));
                            }
                        }
                        ui.menu("\u{f04e} Fast-forward speed", || {
                            let current = config!(config.config, fast_forward_speed);
                            for speed in [
                                config::FastForwardSpeed::X2,
                                config::FastForwardSpeed::X4,
                                config::FastForwardSpeed::Max,
                            ] {
                                if ui
                                    .menu_item_config(speed.label())
                                    .selected(current == speed)
                                    .build()
                                {
                                    set_config!(config.config, fast_forward_speed, speed);
                                }
                            }
                        });
                        draw_config_toggle!(sync_to_audio, "\u{f026} Sync to audio");
                    });

                    #[cfg(feature = "logging")]
                    let imgui_log_enabled = state.log.is_imgui();
                    #[cfg(not(feature = "logging"))]
                    let imgui_log_enabled = false;
                    if cfg!(any(
                        feature = "debug-views",
                        feature = "gdb-server",
                        feature = "agent-server"
                    )) || imgui_log_enabled
                    {
                        #[allow(unused_assignments)]
                        ui.menu("Debug", || {
                            #[allow(unused_mut, unused_variables)]
                            let mut separator_needed = false;

                            #[allow(unused_macros)]
                            macro_rules! section {
                                ($content: block) => {
                                    if separator_needed {
                                        ui.separator();
                                    }
                                    $content
                                    separator_needed = true;
                                }
                            }

                            #[cfg(feature = "logging")]
                            if let Log::Imgui { console_opened, .. } = &mut state.log {
                                section! {{
                                    ui.menu_item_config("Log").build_with_ref(console_opened);
                                }}
                            }

                            #[cfg(feature = "gdb-server")]
                            section! {{
                                let active = state.emu.as_ref().is_some_and(
                                    |emu| emu.shared_state.gdb_server_active.load(
                                        Ordering::Relaxed,
                                    ),
                                );
                                if ui
                                    .menu_item_config(if active {
                                        "Stop GDB server"
                                    } else {
                                        "Start GDB server"
                                    })
                                    .enabled(state.emu.is_some())
                                    .build()
                                {
                                    if let Some(emu) = &mut state.emu {
                                        emu.gdb_server_addr = if active {
                                            None
                                        } else {
                                            Some(config!(config.config, gdb_server_addr))
                                        };
                                        emu.send_message(emu::Message::ToggleGdbServer(
                                            emu.gdb_server_addr,
                                        ));
                                    }
                                }
                            }}

                            #[cfg(feature = "agent-server")]
                            section! {{
                                if ui
                                    .menu_item(if state.agent.is_some() {
                                        "Stop agent server"
                                    } else {
                                        "Start agent server"
                                    })
                                {
                                    toggle_agent_server = true;
                                }
                            }}

                            #[cfg(feature = "agent-server")]
                            if let Some(agent) = &mut state.agent {
                                section! {{
                                    use emu::agent_host::Control;
                                    ui.menu("Agent control", || {
                                        for (control, label) in [
                                            (Control::Shared, "Shared (agent and keyboard)"),
                                            (Control::Agent, "Agent only"),
                                            (Control::Human, "Keyboard only"),
                                        ] {
                                            if ui
                                                .menu_item_config(label)
                                                .selected(agent.control == control)
                                                .build()
                                            {
                                                agent.control = control;
                                                if let Some(emu) = &state.emu {
                                                    emu.send_message(
                                                        emu::Message::UpdateAgentControl(control),
                                                    );
                                                }
                                            }
                                        }
                                    });
                                }}
                            }

                            #[cfg(feature = "debug-views")]
                            section! {{
                                state.debug_views.draw_menu(ui, window, state.emu.as_ref().map(|emu| &emu.to_emu));
                            }}
                        });
                    }

                    #[allow(unused)]
                    let mut right_title_limit = ui.window_size()[0];

                    #[cfg(feature = "gdb-server")]
                    if let Some(emu) = &state.emu {
                        if emu.shared_state.gdb_server_active.load(Ordering::Relaxed) {
                            if let Some(server_addr) = emu.gdb_server_addr.as_ref() {
                                let orig_cursor_pos = ui.cursor_pos();
                                let text = format!("GDB: {server_addr}");
                                let width =
                                    ui.calc_text_size(&text)[0] + style!(ui, item_spacing)[0];
                                right_title_limit = ui.content_region_max()[0] - width;
                                ui.set_cursor_pos([right_title_limit, ui.cursor_pos()[1]]);
                                ui.separator();
                                ui.text(&text);
                                ui.set_cursor_pos(orig_cursor_pos);
                            }
                        }
                    }

                    #[cfg(feature = "agent-server")]
                    if let Some(agent) = &state.agent {
                        let orig_cursor_pos = ui.cursor_pos();
                        let text = format!("Agent: {}", agent.server.addr());
                        let width = ui.calc_text_size(&text)[0] + style!(ui, item_spacing)[0];
                        right_title_limit = right_title_limit.min(ui.content_region_max()[0]) - width;
                        ui.set_cursor_pos([right_title_limit, ui.cursor_pos()[1]]);
                        ui.separator();
                        ui.text(&text);
                        ui.set_cursor_pos(orig_cursor_pos);
                    }

                    state.title_menu_bar.draw_imgui_title(
                        right_title_limit,
                        ui,
                        &state.emu,
                        &config.config,
                    );
                });
            }
            #[cfg(feature = "agent-server")]
            if toggle_agent_server {
                if state.agent.is_some() {
                    state.stop_agent_server(&config.config, window);
                } else {
                    state.start_agent_server(&config.config, window);
                }
            }

            // Draw log
            #[cfg(feature = "logging")]
            state.log.draw(ui, window.imgui.mono_font);

            // Draw debug views
            #[cfg(feature = "debug-views")]
            state.debug_views.draw(ui, window, state.emu.as_ref().map(|emu| &emu.to_emu));

            // Draw config editor
            if let Some(editor) = &mut state.config_editor {
                let mut opened = true;
                editor.draw(ui, config, state.emu.as_mut(), &mut opened);
                if !opened {
                    state.config_editor = None;
                }
            }

            // Draw screen or Start Hub
            if let Some(emu) = &mut state.emu {
                match &emu.renderer_2d {
                    Renderer2dData::Soft => {}
                    Renderer2dData::Wgpu(channels) => {
                        if let Some(color_output_view) = channels.new_color_output_view() {
                            state.fb_texture.set_view(window, color_output_view);
                        }
                    }
                }

                let window_size = window.inner_size();
                let screen_integer_scale = config!(config.config, screen_integer_scale);
                let screen_rot = (config!(config.config, screen_rot) as f32).to_radians();
                if config!(config.config, full_window_screen) {
                    let (center, points) = scale_to_fit_rotated(
                        [SCREEN_WIDTH as f32, (2 * SCREEN_HEIGHT) as f32],
                        screen_integer_scale,
                        screen_rot,
                        window_size.into(),
                    );
                    ui.get_background_draw_list()
                        .add_image_quad(
                            state.fb_texture.id(),
                            points[0],
                            points[1],
                            points[2],
                            points[3],
                        )
                        .build();
                    state.screen_focused =
                        !ui.is_window_focused_with_flags(imgui::WindowFocusedFlags::ANY_WINDOW);
                    state
                        .input
                        .set_touchscreen_bounds_from_points(center, &points, screen_rot);
                } else {
                    let _window_padding =
                        ui.push_style_var(imgui::StyleVar::WindowPadding([0.0; 2]));
                    let title_bar_height =
                        style!(ui, frame_padding)[1] * 2.0 + ui.current_font_size();
                    const DEFAULT_SCALE: f32 = 2.0;
                    state.screen_focused = false;
                    ui.window("Screen")
                        .size(
                            [
                                SCREEN_WIDTH as f32 * DEFAULT_SCALE,
                                (SCREEN_HEIGHT * 2) as f32 * DEFAULT_SCALE + title_bar_height,
                            ],
                            imgui::Condition::FirstUseEver,
                        )
                        .position(
                            [
                                (window_size.width * 0.5) as f32,
                                (window_size.height * 0.5) as f32,
                            ],
                            imgui::Condition::FirstUseEver,
                        )
                        .position_pivot([0.5; 2])
                        .build(|| {
                            let (center, points) = scale_to_fit_rotated(
                                [SCREEN_WIDTH as f32, (2 * SCREEN_HEIGHT) as f32],
                                screen_integer_scale,
                                screen_rot,
                                ui.content_region_avail(),
                            );
                            let mut min = [f32::INFINITY; 2];
                            for point in &points {
                                min[0] = min[0].min(point[0]);
                                min[1] = min[1].min(point[1]);
                            }
                            ui.dummy([0, 1].map(|i| {
                                (points[0][i] - points[2][i])
                                    .abs()
                                    .max((points[1][i] - points[3][i]).abs())
                            }));
                            let window_pos = ui.window_pos();
                            let content_region_min = ui.window_content_region_min();
                            let upper_left = [
                                window_pos[0] + content_region_min[0],
                                window_pos[1] + content_region_min[1],
                            ];
                            let abs_points = points.map(|point| add2(point, upper_left));
                            ui.get_window_draw_list()
                                .add_image_quad(
                                    state.fb_texture.id(),
                                    abs_points[0],
                                    abs_points[1],
                                    abs_points[2],
                                    abs_points[3],
                                )
                                .build();
                            state.screen_focused = ui.is_window_focused();
                            state.input.set_touchscreen_bounds_from_points(
                                [center[0] + upper_left[0], center[1] + upper_left[1]],
                                &abs_points,
                                screen_rot,
                            );
                        });
                }
            } else {
                state.screen_focused = false;
                let game_db_available = config!(config.config, &game_db_path)
                    .as_ref()
                    .is_some_and(|p| p.0.is_file())
                    || find_default_game_db_path().is_some();
                let keyboard_nav_enabled =
                    state.config_editor.is_none() && !ui.is_any_item_active();
                if let Some(hub_action) = state.start_hub.draw(
                    ui,
                    window,
                    &config.config,
                    game_db_available,
                    keyboard_nav_enabled,
                    state.title_menu_bar.menu_bar_is_visible(),
                ) {
                    match hub_action {
                        StartHubAction::LaunchRom(path) => {
                            state.load_from_rom_path(&path, config, window, None);
                        }
                        StartHubAction::ResumeSavestate {
                            rom_path,
                            savestate_name,
                        } => {
                            state.load_from_rom_path(
                                &rom_path,
                                config,
                                window,
                                Some(&savestate_name),
                            );
                        }
                        StartHubAction::OpenRomDialog => {
                            if let Some(path) = FileDialog::new()
                                .add_filter("NDS ROM file", ALLOWED_ROM_EXTENSIONS)
                                .pick_file()
                            {
                                state.load_from_rom_path(&path, config, window, None);
                            }
                        }
                        StartHubAction::BootFirmware => {
                            state.load_firmware(config, window);
                        }
                        StartHubAction::OpenSettings => {
                            if state.config_editor.is_none() {
                                state.config_editor = Some(ConfigEditor::new());
                            }
                        }
                        StartHubAction::RemoveRecent(path) => {
                            config.config.remove_recent_game(&path);
                            save_global_config(config);
                            state.start_hub.mark_dirty();
                        }
                        StartHubAction::ClearRecents => {
                            config.config.clear_recent_games();
                            save_global_config(config);
                            state.start_hub.mark_dirty();
                        }
                    }
                }
            }

            let window_size = window.inner_size();

            // Draw the agent's help request
            #[cfg(feature = "agent-server")]
            if let (Some(agent), Some(emu)) = (&state.agent, &state.emu) {
                if let Some(reason) = &agent.help_reason {
                    let hotkey = config!(config.config, &input_map)
                        .hotkeys
                        .get(&input::Action::ReturnControlToAgent)
                        .cloned()
                        .flatten();
                    ui.window("Agent needs help")
                        .position(
                            [(window_size.width * 0.5) as f32, 40.0],
                            imgui::Condition::Appearing,
                        )
                        .position_pivot([0.5, 0.0])
                        .always_auto_resize(true)
                        .collapsible(false)
                        // Keep keyboard focus on the screen so the human can play right away.
                        .focus_on_appearing(false)
                        .build(|| {
                            ui.text_wrapped(reason);
                            ui.separator();
                            ui.text(match &hotkey {
                                Some(trigger) => format!(
                                    "You have control. Press {} or click below to hand it back.",
                                    trigger.label()
                                ),
                                None => "You have control. Click below to hand it back.".to_owned(),
                            });
                            if ui.button("Return control to agent") {
                                emu.send_message(emu::Message::ReturnControlToAgent);
                            }
                        });
                }
            }

            // Process title bar changes
            state
                .title_menu_bar
                .update_system_title_bar(&state.emu, &config.config, window);

            window::ControlFlow::Continue
        },
        move |_, (config, _), mut imgui| {
            if let Some(path) = config!(config.config, &imgui_config_path) {
                if let Some(init_path) = init_imgui_config_path {
                    if init_path != *path {
                        let _ = fs::remove_file(&init_path.0);
                    }
                }
                let mut buf = String::new();
                imgui.save_ini_settings(&mut buf);
                if let Err(err) = fs::write(&path.0, &buf) {
                    error!(
                        "ImGui configuration error",
                        "Couldn't save ImGui configuration: {err}"
                    );
                }
            }
        },
        move |_, _, frame, encoder, _| {
            encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &frame.texture.create_view(&Default::default()),
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            window::ControlFlow::Continue
        },
        move |mut window, (mut config, mut state)| {
            state.stop_emu(&mut config, &mut window);
            state.start_hub.cleanup(&window);

            config.config.window_size = window.inner_size().into();
            save_global_config(&config);
        },
    );
}

#[cfg(test)]
mod tests {
    use super::effective_speed_settings;
    use crate::config::{Config, FastForwardSpeed, Global};

    #[test]
    fn effective_speed_settings_respects_fast_forward_and_sync_to_audio() {
        let mut config = Config::from_global(&Global::default());
        set_config!(config, framerate_ratio_limit, (true, 1.0));
        set_config!(config, fast_forward_speed, FastForwardSpeed::Max);
        set_config!(config, fast_forward_mute_audio, true);
        set_config!(config, sync_to_audio, true);

        assert_eq!(
            effective_speed_settings(&config, false),
            (Some(1.0), true, false)
        );
        assert_eq!(
            effective_speed_settings(&config, true),
            (None, false, true)
        );

        set_config!(config, fast_forward_speed, FastForwardSpeed::X2);
        assert_eq!(
            effective_speed_settings(&config, true),
            (Some(2.0), false, true)
        );

        set_config!(config, fast_forward_speed, FastForwardSpeed::X4);
        set_config!(config, fast_forward_mute_audio, false);
        assert_eq!(
            effective_speed_settings(&config, true),
            (Some(4.0), false, false)
        );
        assert_eq!(
            effective_speed_settings(&config, false),
            (Some(1.0), true, false)
        );
    }
}
