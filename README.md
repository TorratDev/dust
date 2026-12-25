# Dust

[![Build status](https://github.com/kelpsyberry/dust/actions/workflows/clippy.yml/badge.svg?branch=main&event=push)](https://github.com/kelpsyberry/dust/actions/workflows/clippy.yml?query=branch%3Amain+event%3Apush)
[![Discord server](https://dcbadge.vercel.app/api/server/MRDEvx8rKy?style=flat&theme=default-inverted)](https://discord.gg/MRDEvx8rKy)

![Screenshot](screenshot.png)

## Web version

[![Web deploy status](https://github.com/kelpsyberry/dust/actions/workflows/deploy-web.yml/badge.svg?branch=main&event=push)](https://github.com/kelpsyberry/dust/actions/workflows/deploy-web.yml?query=branch%3Amain+event%3Apush)

[Web frontend](https://dust-ds.netlify.app)

## Prebuilt binaries

[![Binary release build status](https://github.com/kelpsyberry/dust/actions/workflows/build-release.yml/badge.svg?branch=main&event=push)](https://github.com/kelpsyberry/dust/actions/workflows/build-release.yml?query=branch%3Amain+event%3Apush)
[![macOS app bundle release build status](https://github.com/kelpsyberry/dust/actions/workflows/build-release-macos-app-bundles.yml/badge.svg?branch=main&event=push)](https://github.com/kelpsyberry/dust/actions/workflows/build-release-macos-app-bundles.yml?query=branch%3Amain+event%3Apush)

- The base configuration only includes all features necessary to run games as an end user
- The debugging configuration additionally enables logging of diagnostic events on the emulated system (i.e. invalid I/O device usage or port accesses) and several debugging views (i.e. memory and register viewer and a disassembly view), all accessible from the Debug menu
- The debugging + GDB server configuration also enables support for a GDB client to attach to and debug the emulated program, by starting/stopping the server from the Debug menu while running a program

> **NB**: The debugging configurations only add debugging features for loaded programs; all binaries are compiled with optimizations and don't include debug symbols for the emulator itself.

| OS and binary type | Base | Debugging | Debugging + GDB server |
| ------------------ | ---- | --------- | ---------------------- |
| Windows x86_64 .exe | [Windows.zip](https://nightly.link/kelpsyberry/dust/workflows/build-release/main/Windows.zip) | [Windows-debug.zip](https://nightly.link/kelpsyberry/dust/workflows/build-release/main/Windows-debug.zip) | [Windows-debug-gdb.zip](https://nightly.link/kelpsyberry/dust/workflows/build-release/main/Windows-debug-gdb.zip) |
| Linux x86_64 binary | [Linux.zip](https://nightly.link/kelpsyberry/dust/workflows/build-release/main/Linux.zip) | [Linux-debug.zip](https://nightly.link/kelpsyberry/dust/workflows/build-release/main/Linux-debug.zip) | [Linux-debug-gdb.zip](https://nightly.link/kelpsyberry/dust/workflows/build-release/main/Linux-debug-gdb.zip) |
| macOS universal app | [macOS-app.zip](https://nightly.link/kelpsyberry/dust/workflows/build-release-macos-app-bundles/main/macOS-app.zip) | [macOS-app-debug.zip](https://nightly.link/kelpsyberry/dust/workflows/build-release-macos-app-bundles/main/macOS-app-debug.zip) | [macOS-app-debug-gdb.zip](https://nightly.link/kelpsyberry/dust/workflows/build-release-macos-app-bundles/main/macOS-app-debug-gdb.zip) |
| macOS x86_64 binary | [macOS-x86_64.zip](https://nightly.link/kelpsyberry/dust/workflows/build-release/main/macOS-x86_64.zip) | [macOS-x86_64-debug.zip](https://nightly.link/kelpsyberry/dust/workflows/build-release/main/macOS-x86_64-debug.zip) | [macOS-x86_64-debug-gdb.zip](https://nightly.link/kelpsyberry/dust/workflows/build-release/main/macOS-x86_64-debug-gdb.zip) |
| macOS ARM64 binary | [macOS-aarch64.zip](https://nightly.link/kelpsyberry/dust/workflows/build-release/main/macOS-aarch64.zip) | [macOS-aarch64-debug.zip](https://nightly.link/kelpsyberry/dust/workflows/build-release/main/macOS-aarch64-debug.zip) | [macOS-aarch64-debug-gdb.zip](https://nightly.link/kelpsyberry/dust/workflows/build-release/main/macOS-aarch64-debug-gdb.zip) |

## Debugging build

To build the desktop frontend from source with the debugging features of the "Debugging" binaries above:

```bash
cargo release-debug
```

This is an alias (see `.cargo/config.toml`) for `cargo build --release -p dust-desktop --features log,debug-views`; the binary is `target/release/dust-desktop`. The Debug menu then has:

- CPU state (registers) and memory editors for the ARM7 and ARM9, and a disassembly view for each
- 2D BG maps and palettes, audio channels, DS ROM info and the cartridge file system
- A log window with the emulated system's diagnostics (invalid I/O accesses, unimplemented features...)

## Agent observability

`dust-headless` serves the same information over gRPC (`proto/dust_agent.proto`, client in `clients/rust`):

- `MemoryMap` / `Dump`: named regions (`main_ram`, `shared_wram`, `arm7_wram`, `vram_a`-`vram_i`, `palettes`, `oam`, `arm9_io`, `arm7_io`) and their contents
- `Disasm`: the disassembly view's output for any address, CPU and ARM/Thumb state
- `Stats`: emulation FPS and speed, frame time average/max, late frames, dropped 3D frames, total frames, the last 3D frame's polygon/vertex counts and RAM overflow, and the geometry FIFO level
- `Logs` / `Events`: the core's diagnostics (the log window's contents), each with a sequence number, the frame it happened on, its level and the logging component (e.g. `cpu = "arm9"`). Unmapped bus accesses also carry `addr`, `size`, `access` and (for writes) `value` fields; other entries only have their details in the message. The agent's own memory reads and writes don't log.

## Parallel sessions (agent API)

One `dust-headless` hosts many sessions, each on its own thread; `StepBatch` (`dust_client::Batch`
in the Rust client) steps them concurrently and returns every observation in one reply. Several
`dust-headless` processes on different ports work side by side as well.

Total emulated frames/s with `StepBatch` (10 frames per call, test ROM from
`tools/fetch_test_rom.sh`, 4-core Xeon @ 2.30 GHz, release build):

| Sessions | Frames/s (total) | Frames/s (per session) |
|---:|---:|---:|
| 1 | 2726 | 2726 |
| 4 | 7805 | 1951 |
| 8 | 8600 | 1075 |
| 16 | 8790 | 549 |

Sessions beyond the core count stay usable: each session's 3D render thread handshake spins
briefly, then yields the CPU. With 32 free-running sessions on the same machine this raised the
total from ~1,600 to ~9,700 frames/s (16 sessions: ~7,300 to ~9,700).

To measure on your machine:

```sh
cargo build --release -p dust-headless
cd clients/rust
DUST_HEADLESS=../../target/release/dust-headless \
    cargo run --release --example batch_bench -- ../../tests/roms/test.nds
```

## Breakpoints and watchpoints (agent API)

`BreakAdd`, `WatchWriteAdd` and `WatchReadAdd` stop the emulator mid-frame (before the instruction
at a breakpoint runs, after the access that hit a watchpoint) and send a `HookHit` on `Events`;
`Continue` resumes it. In the Rust client, `on_exec`, `on_write` and `on_read` run an async handler
per hit and continue by themselves.

- Hooks fire for accesses by their CPU and its DMA controller (DMA writes fire write watchpoints),
  never for the agent's own `Read`/`Write`.
- Main RAM is matched through its mirrors: a hook at `0x02001000` also fires for `0x02401000`.
  Hits report the address the CPU issued.
- Write hits carry the value the store wrote, captured from the store itself. Read hits carry the
  memory contents right after the load.
- Every hit has a `seq`. `Continue` with a `seq` only resumes that hit, so several `Events`
  listeners can't resume each other's hits. The client's dispatcher does this, and reports its
  errors through `Session::take_handler_errors`.
- `CreateSession`'s `hit_timeout_ms` resumes a stopped session by itself when no call reaches it
  for that long (a client that went away without continuing). By default a hit waits forever.
- There is no Python client: the API is gRPC, so any language with gRPC support can use
  `proto/dust_agent.proto` directly.

## MCP server (agent API)

`clients/mcp` (`dust-mcp`) gives LLM agents one emulator session as MCP tools over stdio:
`status`, `step`, `press`, `touch`, `read`, `write`, `regs`, `screenshot` (a PNG image), `save_state`,
`load_state`, `stats`, `logs`, `disasm` and `request_help`. The emulator only advances during `step`,
`press` and `touch`.

```sh
cargo build --release -p dust-headless
cd clients/mcp && cargo build --release
# Launch a local dust-headless with a new session:
target/release/dust-mcp --rom game.nds --headless-bin ../../target/release/dust-headless
# Or drive the desktop GUI's session (dust-desktop --agent-port 50051):
target/release/dust-mcp --connect http://127.0.0.1:50051
```

For an MCP client config, use the `dust-mcp` binary as the command and these flags as its arguments;
`npx @modelcontextprotocol/inspector target/release/dust-mcp --rom game.nds` lists the tools.

## Human handoff (agent API)

The desktop GUI can host an agent (the `agent-server` feature, on by default): start the server
from Debug > Start agent server, have it start on launch (Config > Agent server, which also sets
its address and initial control mode), or pass `--agent-port 50051` (optionally
`--agent-control agent|human|shared`, and `--agent-host ADDR` to bind to an address other than
the configured one, `127.0.0.1` by default). Its emulator is the session `gui`, titled from the ROM
header; stopping the server while a game runs hands the game back to the keyboard. Agent steps run
a frame at a time in the window, at the GUI's speed limit (turn it off with `SetConfig` to step as
fast as possible), with keyboard input reaching the game in between in shared control; stopping
the game cancels a running step. The lid can be bound to a key too ("Lid", held to keep it
closed). State files the agent saves in the game's savestate directory show up in the Savestates
menu, which marks the one it loaded last. With the GDB server on as well (`gdb-server` feature), its
breakpoints and watchpoints also stop agent steps, which wait until GDB continues.

When the agent is stuck it calls `RequestHelp(reason)`: the GUI saves a state, pauses and
shows the reason, and the keyboard gets control (agent input is ignored and agent stepping fails).
The human resumes, plays, then hands control back with the "Return control to agent" hotkey (F9
by default, remappable in the input settings) or the banner's button. `WaitForControl` (and the
`Events` stream) then returns `ControlReturned` with the frames played and save states from before
and after. `SetControl` switches between agent, human and shared input at any time.

`GetConfig`/`SetConfig` read and change the GUI's speed limit, audio sync and input map (the
`input-map` JSON of `global_config.json`). `SetConfig` changes only the settings it's given (and
only the input map entries listed, e.g. `{"keypad": {"a": "vC"}}`); changes apply live and are
saved to the configuration file. `clients/rust/examples/handoff_gui.rs` walks through a handoff.

## Reinforcement learning (agent API)

A scenario defines an RL task from game RAM, gym-retro style: `games/<id>/data.json` names RAM
variables (`{"info": {"score": {"address": "0x02001000", "type": "<u4"}}}`) and `scenario.json`
sets the reward (weighted change of variables per step), done conditions, start states (one
picked at random per reset), the discrete action set (button combinations) and `frame_skip`; the
full format is in `frontend/agent/src/scenario.rs`. `LoadScenario` loads it into a session; dust
then computes reward and done in the session after each `StepBatch` step and returns them with the
observation, and `ResetEpisode` starts an episode.

`clients/rl` (`dust-rl`, MIT, stable Rust) wraps this as `Env` (`reset() -> Obs`,
`step(action) -> Step { obs, reward, terminated, truncated, info }`) and `VecEnv` (many sessions in
one `StepBatch`, finished episodes reset automatically). Observations are the screens (optionally
grayscale and downscaled), RAM bytes or the variables vector. `examples/ppo.rs` is a minimal PPO
with `burn`, an example rather than a framework:

```sh
cargo build --release -p dust-headless
cd clients/rl
cargo run --release --example ppo --features ppo-example -- --steps 10000
# or: -- --rom game.nds --data games/x/data.json --scenario games/x/scenario.json
```

The agent learns only what the reward says: a careless scenario gives an agent that games it.

## Documentation & Research Wiki

Multi-console architecture research, HLE/LLE comparisons, and reference guides live in [`docs/`](docs/README.md):

- [Wiki Index & Console Support Status](docs/README.md)
- [Multi-Console Landscape & Strategy](docs/multi-console-landscape.md)
- [Nintendo 3DS (`ctr-core`) Architecture & C/C++ References](docs/3ds-architecture-and-references.md)
- [Nintendo Switch Architecture & Reference Analysis](docs/switch-architecture-and-references.md)
- [Dust Integration Realities, Risks & Blind-Spots](docs/dust-integration-and-risks.md)
- [Multi-Console Solution Blueprint & Graphics Comparison](docs/multi-console-solution-blueprint.md)

## Credits
- Martin Korth, for summarizing resources on the DS on [GBATEK](https://problemkaputt.de/gbatek.htm)
- [Arisotura](https://github.com/Arisotura), for her research on the system in melonDS, [test ROMs](https://github.com/Arisotura/arm7wrestler) and [corrections and additions to the info on GBATEK](https://melonds.kuribo64.net/board/thread.php?id=13), and for the game database used in this emulator
- [StrikerX3](https://github.com/StrikerX3), for his research on 3D rendering on the DS
- [Simone Coco](https://github.com/CocoSimone), [Fleroviux](https://github.com/fleroviux), [Lady Starbreeze](https://github.com/LadyStarbreeze), [Merry](https://github.com/merryhime), [Powerlated](https://github.com/Powerlated) and [Peach](https://github.com/wheremyfoodat) for help throughout development
- The Emulation Development server on Discord as a whole, for providing several invaluable resources

## Sister projects
- [**Kaizen**](https://github.com/SimoneN64/Kaizen): Experimental work-in-progress low-level N64 emulator
- [**n64**](https://github.com/Dillonb/n64): Low-level, accurate, fast and easy to use Nintendo 64 emulator
- [**Panda3DS**](https://github.com/wheremyfoodat/Panda3DS): A new HLE Nintendo 3DS emulator
- [**melonDS**](https://github.com/melonDS-emu/melonDS): "DS emulator, sorta"; a DS emulator that focuses on being accurate and easy to use
- [**SkyEmu**](https://github.com/skylersaleh/SkyEmu): A low-level GameBoy, GameBoy Color, GameBoy Advance and Nintendo DS emulator that is designed to be easy to use, cross platform and accurate
- [**NanoBoyAdvance**](https://github.com/nba-emu/NanoBoyAdvance): A Game Boy Advance emulator focusing on hardware research and cycle-accurate emulation
- [**Chonkystation**](https://github.com/liuk7071/ChonkyStation): WIP PS1 emulator
