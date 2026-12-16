//! MCP server exposing one dust session's emulator commands as tools, on top of `dust-client`.
//!
//! [`DustMcp::new`] wraps a [`dust_client::Session`]; serve it with any rmcp transport (the
//! `dust-mcp` binary uses stdio).

use base64::Engine as _;
use dust_client::{Button, ConsoleKind, Cpu, ImageFormat, LogLevel, Session};
use rmcp::{
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig},
    schemars::{self, JsonSchema},
    tool, tool_handler, tool_router, ErrorData as McpError, ServerHandler,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Names of every tool, in the order they're declared.
pub const TOOLS: [&str; 15] = [
    "status",
    "step",
    "press",
    "touch",
    "set_sticks",
    "read",
    "write",
    "regs",
    "screenshot",
    "save_state",
    "load_state",
    "stats",
    "logs",
    "disasm",
    "request_help",
];

/// Largest `read` and `disasm` request, so a single call can't flood the model's context.
const MAX_READ: u32 = 4096;
const MAX_DISASM: u32 = 256;

/// An integer given as a JSON number or as a string (`"0x02000000"`, `"0b101"` or decimal).
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Int {
    Number(u64),
    Text(String),
}

impl Int {
    fn parse(&self, what: &str) -> Result<u32, String> {
        let value = match self {
            Int::Number(n) => *n,
            Int::Text(text) => {
                let text = text.trim().replace('_', "");
                let (digits, radix) = if let Some(hex) =
                    text.strip_prefix("0x").or_else(|| text.strip_prefix("0X"))
                {
                    (hex, 16)
                } else if let Some(bin) = text.strip_prefix("0b") {
                    (bin, 2)
                } else {
                    (text.as_str(), 10)
                };
                u64::from_str_radix(digits, radix)
                    .map_err(|_| format!("{what}: {text:?} isn't a number"))?
            }
        };
        u32::try_from(value).map_err(|_| format!("{what}: {value:#x} doesn't fit in 32 bits"))
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum CpuArg {
    #[default]
    Arm9,
    Arm7,
}

impl From<CpuArg> for Cpu {
    fn from(cpu: CpuArg) -> Self {
        match cpu {
            CpuArg::Arm9 => Cpu::Arm9,
            CpuArg::Arm7 => Cpu::Arm7,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ButtonArg {
    A,
    B,
    X,
    Y,
    L,
    R,
    Start,
    Select,
    Up,
    Down,
    Left,
    Right,
    Debug,
    /// Closes the lid while held.
    Lid,
    Zl,
    Zr,
    L3,
    R3,
    Home,
    Capture,
}

impl From<ButtonArg> for Button {
    fn from(button: ButtonArg) -> Self {
        match button {
            ButtonArg::A => Button::A,
            ButtonArg::B => Button::B,
            ButtonArg::X => Button::X,
            ButtonArg::Y => Button::Y,
            ButtonArg::L => Button::L,
            ButtonArg::R => Button::R,
            ButtonArg::Start => Button::Start,
            ButtonArg::Select => Button::Select,
            ButtonArg::Up => Button::Up,
            ButtonArg::Down => Button::Down,
            ButtonArg::Left => Button::Left,
            ButtonArg::Right => Button::Right,
            ButtonArg::Debug => Button::Debug,
            ButtonArg::Lid => Button::LidClosed,
            ButtonArg::Zl => Button::Zl,
            ButtonArg::Zr => Button::Zr,
            ButtonArg::L3 => Button::L3,
            ButtonArg::R3 => Button::R3,
            ButtonArg::Home => Button::Home,
            ButtonArg::Capture => Button::Capture,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum LevelArg {
    Trace,
    Debug,
    #[default]
    Info,
    Warning,
    Error,
}

impl From<LevelArg> for LogLevel {
    fn from(level: LevelArg) -> Self {
        match level {
            LevelArg::Trace => LogLevel::Trace,
            LevelArg::Debug => LogLevel::Debug,
            LevelArg::Info => LogLevel::Info,
            LevelArg::Warning => LogLevel::Warning,
            LevelArg::Error => LogLevel::Error,
        }
    }
}

fn one() -> u32 {
    1
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StepArgs {
    /// Whole frames to emulate (the DS runs ~60 per second).
    #[serde(default = "one")]
    pub frames: u32,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PressArgs {
    /// Buttons held together.
    pub buttons: Vec<ButtonArg>,
    /// Frames to hold them for before releasing; the emulator runs during them.
    #[serde(default = "one")]
    pub frames: u32,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TouchArgs {
    /// Touchscreen X pixel coordinate.
    pub x: u32,
    /// Touchscreen Y pixel coordinate.
    pub y: u32,
    /// Frames to keep the pen down before lifting it; the emulator runs during them.
    #[serde(default = "one")]
    pub frames: u32,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SetSticksArgs {
    /// Left analog stick X axis (-1.0 to 1.0).
    pub left_x: Option<f32>,
    /// Left analog stick Y axis (-1.0 to 1.0).
    pub left_y: Option<f32>,
    /// Right analog stick X axis (-1.0 to 1.0).
    pub right_x: Option<f32>,
    /// Right analog stick Y axis (-1.0 to 1.0).
    pub right_y: Option<f32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReadArgs {
    /// Address as the CPU sees it, e.g. "0x02000000".
    pub addr: Int,
    /// Bytes to read (at most 4096).
    #[serde(default = "four")]
    pub len: u32,
    #[serde(default)]
    pub cpu: CpuArg,
}

fn four() -> u32 {
    4
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct WriteArgs {
    /// Address as the CPU sees it, e.g. "0x02000000".
    pub addr: Int,
    /// Bytes to write as hex ("0a0b0c"); give either this or `value`.
    pub data: Option<String>,
    /// A little-endian value of `size` bytes; give either this or `data`.
    pub value: Option<Int>,
    /// 1, 2 or 4 (default 4); only with `value`.
    pub size: Option<u32>,
    #[serde(default)]
    pub cpu: CpuArg,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CpuArgs {
    #[serde(default)]
    pub cpu: CpuArg,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SaveStateArgs {
    /// State file path on the server's file system.
    pub path: String,
    /// Also store the cartridge save.
    #[serde(default)]
    pub include_save: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct LoadStateArgs {
    /// State file from save_state or the desktop GUI.
    pub path: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StatsArgs {
    /// Frames averaged over (0 = 60, at most 3600).
    #[serde(default)]
    pub window: u32,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct LogsArgs {
    /// Only entries with a larger `seq`; pass the last one seen to get new entries.
    #[serde(default)]
    pub since: u64,
    #[serde(default)]
    pub min_level: LevelArg,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DisasmArgs {
    /// Address of the first instruction, e.g. "0x02000000".
    pub addr: Int,
    /// Instructions to disassemble (at most 256).
    #[serde(default = "sixteen")]
    pub count: u32,
    /// Thumb instead of ARM.
    #[serde(default)]
    pub thumb: bool,
    #[serde(default)]
    pub cpu: CpuArg,
}

fn sixteen() -> u32 {
    16
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RequestHelpArgs {
    /// Why the agent is stuck; shown to the human.
    pub reason: String,
}

#[derive(Serialize)]
struct StatusOut {
    frame: u64,
    game_title: String,
    paused: bool,
    control: &'static str,
    console: &'static str,
    screen_width: u32,
    screen_height: u32,
}

impl From<dust_client::Status> for StatusOut {
    fn from(status: dust_client::Status) -> Self {
        StatusOut {
            frame: status.frame,
            game_title: status.game_title,
            paused: status.paused,
            control: match status.control {
                dust_client::Control::Agent => "agent",
                dust_client::Control::Human => "human",
                dust_client::Control::Shared => "shared",
            },
            console: match status.console {
                ConsoleKind::ConsoleAuto => "auto",
                ConsoleKind::ConsoleDs => "ds",
                ConsoleKind::Console3ds => "3ds",
                ConsoleKind::ConsoleSwitch => "switch",
            },
            screen_width: status.screen_width,
            screen_height: status.screen_height,
        }
    }
}

fn hex(data: &[u8]) -> String {
    data.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn parse_hex(text: &str) -> Result<Vec<u8>, String> {
    let text: String = text
        .trim()
        .trim_start_matches("0x")
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    if !text.len().is_multiple_of(2) {
        return Err("data: odd number of hex digits".to_owned());
    }
    (0..text.len())
        .step_by(2)
        .map(|i| {
            u8::from_str_radix(&text[i..i + 2], 16)
                .map_err(|_| format!("data: {:?} isn't hex", &text[i..i + 2]))
        })
        .collect()
}

type ToolResult = Result<CallToolResult, McpError>;

/// A failed command, reported to the model as a tool error rather than a protocol error.
fn fail(message: impl ToString) -> ToolResult {
    Ok(CallToolResult::error(vec![ContentBlock::text(
        message.to_string(),
    )]))
}

fn ok_json(value: impl Serialize) -> ToolResult {
    Ok(CallToolResult::success(vec![ContentBlock::text(
        serde_json::to_string_pretty(&value).expect("tool output serializes"),
    )]))
}

/// Unwraps a result, or returns it from the tool as an error.
macro_rules! tri {
    ($expr:expr) => {
        match $expr {
            Ok(value) => value,
            Err(err) => return fail(err),
        }
    };
}

/// The MCP server: one dust session's commands as tools.
#[derive(Clone)]
pub struct DustMcp {
    session: Session,
    #[allow(dead_code, reason = "used by #[tool_handler]")]
    tool_router: ToolRouter<Self>,
}

impl DustMcp {
    pub fn new(session: Session) -> Self {
        DustMcp {
            session,
            tool_router: Self::tool_router(),
        }
    }

    pub fn session(&self) -> &Session {
        &self.session
    }
}

#[tool_router]
impl DustMcp {
    #[tool(
        description = "The session's frame counter, game title, pause state and who has \
                          control (agent, human or shared)."
    )]
    async fn status(&self) -> ToolResult {
        ok_json(StatusOut::from(tri!(self.session.status().await)))
    }

    #[tool(
        description = "Emulates `frames` whole frames with the current input; returns the \
                          status afterwards."
    )]
    async fn step(&self, Parameters(args): Parameters<StepArgs>) -> ToolResult {
        ok_json(StatusOut::from(tri!(self.session.cycle(args.frames).await)))
    }

    #[tool(
        description = "Holds `buttons` for `frames` frames while emulating, then releases \
                          them; returns the status afterwards."
    )]
    async fn press(&self, Parameters(args): Parameters<PressArgs>) -> ToolResult {
        let buttons: Vec<Button> = args.buttons.into_iter().map(Button::from).collect();
        ok_json(StatusOut::from(tri!(
            self.session.press(&buttons, args.frames).await
        )))
    }

    #[tool(
        description = "Touches (x, y) on the touchscreen for `frames` frames \
                          while emulating, then lifts the pen; returns the status afterwards."
    )]
    async fn touch(&self, Parameters(args): Parameters<TouchArgs>) -> ToolResult {
        ok_json(StatusOut::from(tri!(
            self.session.touch(args.x, args.y, args.frames).await
        )))
    }

    #[tool(
        description = "Sets analog stick axes (-1.0 to 1.0) for 3DS/Switch sessions; returns \
                          the status afterwards."
    )]
    async fn set_sticks(&self, Parameters(args): Parameters<SetSticksArgs>) -> ToolResult {
        let left = match (args.left_x, args.left_y) {
            (Some(x), Some(y)) => Some((x, y)),
            (Some(x), None) => Some((x, 0.0)),
            (None, Some(y)) => Some((0.0, y)),
            (None, None) => None,
        };
        let right = match (args.right_x, args.right_y) {
            (Some(x), Some(y)) => Some((x, y)),
            (Some(x), None) => Some((x, 0.0)),
            (None, Some(y)) => Some((0.0, y)),
            (None, None) => None,
        };
        tri!(self.session.set_sticks(left, right).await);
        ok_json(StatusOut::from(tri!(self.session.status().await)))
    }

    #[tool(
        description = "Reads `len` bytes of memory as `cpu` (arm9 by default) sees it; \
                          returns them as hex, plus the little-endian value for 1, 2 or 4 \
                          bytes."
    )]
    async fn read(&self, Parameters(args): Parameters<ReadArgs>) -> ToolResult {
        let addr = tri!(args.addr.parse("addr"));
        if args.len == 0 || args.len > MAX_READ {
            return fail(format!("read: len must be 1-{MAX_READ}"));
        }
        let data = tri!(self.session.read(args.cpu.into(), addr, args.len).await);
        let mut out = json!({ "addr": format!("{addr:#010x}"), "hex": hex(&data) });
        if matches!(data.len(), 1 | 2 | 4) {
            let mut bytes = [0; 4];
            bytes[..data.len()].copy_from_slice(&data);
            let value = u32::from_le_bytes(bytes);
            out["value"] = json!(value);
            out["value_hex"] = json!(format!("{value:#x}"));
        }
        ok_json(out)
    }

    #[tool(
        description = "Writes memory as `cpu` (arm9 by default) sees it: either `data` (hex \
                          bytes) or a little-endian `value` of `size` bytes."
    )]
    async fn write(&self, Parameters(args): Parameters<WriteArgs>) -> ToolResult {
        let addr = tri!(args.addr.parse("addr"));
        let cpu = args.cpu.into();
        match (args.data, args.value) {
            (Some(data), None) => {
                if args.size.is_some() {
                    return fail("write: size only goes with value");
                }
                let data = tri!(parse_hex(&data));
                if data.is_empty() {
                    return fail("write: data is empty");
                }
                tri!(self.session.write(cpu, addr, &data).await);
                ok_json(json!({ "written": data.len() }))
            }
            (None, Some(value)) => {
                let value = tri!(value.parse("value"));
                let size = args.size.unwrap_or(4);
                if !matches!(size, 1 | 2 | 4) {
                    return fail("write: size must be 1, 2 or 4");
                }
                if size < 4 && value >> (size * 8) != 0 {
                    return fail(format!("write: {value:#x} doesn't fit in {size} bytes"));
                }
                tri!(self.session.write_value(cpu, addr, value, size).await);
                ok_json(json!({ "written": size }))
            }
            _ => fail("write: give exactly one of data and value"),
        }
    }

    #[tool(
        description = "The registers of `cpu` (arm9 by default): r0-r15 and cpsr, with the \
                          mode and Thumb state. r15 reads ahead of the next instruction (+8 ARM, \
                          +4 Thumb)."
    )]
    async fn regs(&self, Parameters(args): Parameters<CpuArgs>) -> ToolResult {
        let regs = tri!(self.session.regs(args.cpu.into()).await);
        let mut out = serde_json::Map::new();
        for (i, value) in regs.gprs.iter().enumerate() {
            out.insert(format!("r{i}"), json!(format!("{value:#010x}")));
        }
        out.insert("cpsr".to_owned(), json!(format!("{:#010x}", regs.cpsr)));
        let mode = match regs.cpsr & 0x1F {
            0x10 => "user",
            0x11 => "fiq",
            0x12 => "irq",
            0x13 => "supervisor",
            0x17 => "abort",
            0x1B => "undefined",
            0x1F => "system",
            _ => "invalid",
        };
        out.insert("mode".to_owned(), json!(mode));
        out.insert("thumb".to_owned(), json!(regs.cpsr & 1 << 5 != 0));
        ok_json(Value::Object(out))
    }

    #[tool(
        description = "A PNG of both screens, top above bottom (256x384): the last finished \
                          frame."
    )]
    async fn screenshot(&self) -> ToolResult {
        let image = tri!(self.session.screenshot(ImageFormat::Png).await);
        Ok(CallToolResult::success(vec![ContentBlock::image(
            base64::engine::general_purpose::STANDARD.encode(&image.data),
            "image/png",
        )]))
    }

    #[tool(description = "Writes a save state file (the desktop GUI's format) on the server.")]
    async fn save_state(&self, Parameters(args): Parameters<SaveStateArgs>) -> ToolResult {
        tri!(self.session.save_state(&args.path, args.include_save).await);
        ok_json(json!({ "saved": args.path }))
    }

    #[tool(
        description = "Loads a save state file, frame counter included; on error the \
                          session is unchanged. Returns the status afterwards."
    )]
    async fn load_state(&self, Parameters(args): Parameters<LoadStateArgs>) -> ToolResult {
        ok_json(StatusOut::from(tri!(
            self.session.load_state(&args.path).await
        )))
    }

    #[tool(
        description = "Emulator health over the last `window` frames: FPS, speed, frame \
                          times, late and dropped frames, 3D polygon/vertex counts and \
                          overflows."
    )]
    async fn stats(&self, Parameters(args): Parameters<StatsArgs>) -> ToolResult {
        let stats = tri!(self.session.stats(args.window).await);
        ok_json(json!({
            "fps": stats.fps,
            "speed_percent": stats.speed_percent,
            "frame_time_avg_us": stats.frame_time_avg_us,
            "frame_time_max_us": stats.frame_time_max_us,
            "late_frames": stats.late_frames,
            "dropped_frames": stats.dropped_frames,
            "total_frames": stats.total_frames,
            "polygons": stats.polygons,
            "vertices": stats.vertices,
            "polygon_ram_overflow": stats.polygon_ram_overflow,
            "vertex_ram_overflow": stats.vertex_ram_overflow,
            "geometry_fifo_level": stats.geometry_fifo_level,
        }))
    }

    #[tool(
        description = "Emulator core diagnostics (invalid I/O accesses, unimplemented \
                          features...) with seq > `since` and at least `min_level` (info by \
                          default)."
    )]
    async fn logs(&self, Parameters(args): Parameters<LogsArgs>) -> ToolResult {
        let entries = tri!(self.session.logs(args.since, args.min_level.into()).await);
        let entries: Vec<Value> = entries
            .into_iter()
            .map(|entry| {
                let level = match entry.level() {
                    LogLevel::Trace => "trace",
                    LogLevel::Debug => "debug",
                    LogLevel::Info => "info",
                    LogLevel::Warning => "warning",
                    LogLevel::Error => "error",
                };
                json!({
                    "seq": entry.seq,
                    "frame": entry.frame,
                    "level": level,
                    "message": entry.message,
                    "fields": entry.fields,
                })
            })
            .collect();
        ok_json(entries)
    }

    #[tool(
        description = "Disassembles `count` ARM (or Thumb) instructions from `addr` as `cpu` \
                          (arm9 by default) sees memory."
    )]
    async fn disasm(&self, Parameters(args): Parameters<DisasmArgs>) -> ToolResult {
        let addr = tri!(args.addr.parse("addr"));
        if args.count == 0 || args.count > MAX_DISASM {
            return fail(format!("disasm: count must be 1-{MAX_DISASM}"));
        }
        let instructions = tri!(
            self.session
                .disasm(args.cpu.into(), addr, args.count, args.thumb)
                .await
        );
        let width = if args.thumb { 6 } else { 10 };
        let lines: Vec<String> = instructions
            .into_iter()
            .map(|instr| {
                format!(
                    "{:#010x}: {:#0width$x}  {}",
                    instr.addr,
                    instr.raw,
                    instr.text,
                    width = width
                )
            })
            .collect();
        Ok(CallToolResult::success(vec![ContentBlock::text(
            lines.join("\n"),
        )]))
    }

    #[tool(
        description = "Asks a human for help when stuck: saves a state, pauses and hands \
                          control to the human with `reason` shown. Needs the desktop GUI host."
    )]
    async fn request_help(&self, Parameters(args): Parameters<RequestHelpArgs>) -> ToolResult {
        tri!(self
            .session
            .client()
            .grpc()
            .request_help(dust_client::pb::RequestHelpRequest {
                session_id: self.session.id().to_owned(),
                reason: args.reason,
            })
            .await
            .map_err(dust_client::Error::from));
        ok_json(json!({ "requested": true }))
    }
}

#[tool_handler]
impl ServerHandler for DustMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(
                env!("CARGO_PKG_NAME"),
                env!("CARGO_PKG_VERSION"),
            ))
            .with_instructions(
                "Controls a Nintendo DS emulator (dust). The emulator only advances during step, \
                 press and touch. Use screenshot to see both screens (top above bottom).",
            )
    }
}
