# desktop_presence_ipc

Optional Discord rich presence transport for Dust desktop. It is a small
three-layer package:

1. **C socket shim (`c/discord_ipc.c`)** — connects to a Discord local IPC
   Unix-domain socket, sends whole buffers, receives exact byte counts with a
   timeout, and closes handles. It carries raw bytes only; framing and JSON
   stay in Blood. Handles live in a fixed slot table in this process.
   `c/discord_ipc_null.c` is the portable Windows/no-I/O stub (`connect`
   returns 0 and sets `ERR_SOCKET`; `last_error` starts `OK`; valid-handle
   send/recv return `ERR_SOCKET`, invalid handles or NULL buffers with nonzero
   length/cap return `ERR_ARGS`, oversized length/cap returns `ERR_TOO_LARGE`,
   and `close` never changes `last_error`).
2. **Protocol and state machine (`src/ipc.blood`, `src/connection.blood`)** —
   `desktop_presence` owns Discord framing, handshake/activity JSON and the
   `UpdateGate` throttle. `Connection` is the pure phase model
   (`Disconnected → Connecting → Handshaking → Ready`, plus `Stopped`) and
   emits `Action`s (`Connect`, `Send`, `Close`). Ping/pong, READY dispatch,
   remote close and transport-error reset are handled here.
3. **Presence service (`src/service.blood`)** — `PresenceService` (and the
   thin `PresenceRunner` wrapper) combines the `UpdateGate`, state machine and
   transport. Transport I/O is an injectable Blood service,
   `PresenceTransport`. `HostTransport` wires the live C shim; tests provide
   `FakeTransport` with scripted connect failures and incoming frames
   (READY, PING/PONG, DISCONNECT).

## Usage sketch

```blood
// Host application (needs the live transport service and FFI host).
let cfg: PresenceConfig = PresenceConfig.default(4242u32)
let runner = PresenceRunner.new(cfg)
let _ = runner.start("123456789012345678", now_ms)
runner.set_game("Game Title", false, start_timestamp)

// Periodic app tick (for example every 50-100 ms); safe to call with no Discord.
runner.on_tick(now_ms)

runner.clear_game()
runner.stop()
let snap: PresenceSnapshot = runner.snapshot() // status + config
```

`PresenceConfig.default(pid)` enables presence with a 15 s activity throttle,
a 5 s handshake timeout, a 30 s client ping interval, and 5 bounded connect
retries with capped exponential backoff (1 s base, 30 s max).
`PresenceConfig.disabled(pid)` makes start, ticks, game updates and clear
no-ops with no socket I/O. When no Discord socket exists, start attempts fail
into the backoff schedule; after the retry cap the service enters `Stopped`
and ticks do nothing (no busy loop). Explicit `start` resets retry state.

For example wiring at a program root:

```blood
provide { DiscordIpcHost } {
    provide { HostTransport } {
        // PresenceRunner / PresenceService calls
    }
}
```

Tests provide `FakeTransport` instead, so the package's Blood tests need no
real socket.

## Build and test

Blood (toolchain 0.0.26+):

```sh
BLOOD_TOOLCHAIN=local \
BLOOD_STD_STORE=/tmp/opencode/bloodtc/.toolchain/0.0.26/std-store \
/tmp/opencode/bloodtc/.toolchain/0.0.26/blood check .
BLOOD_TOOLCHAIN=local \
BLOOD_STD_STORE=/tmp/opencode/bloodtc/.toolchain/0.0.26/std-store \
/tmp/opencode/bloodtc/.toolchain/0.0.26/blood test .
BLOOD_TOOLCHAIN=local \
BLOOD_STD_STORE=/tmp/opencode/bloodtc/.toolchain/0.0.26/std-store \
/tmp/opencode/bloodtc/.toolchain/0.0.26/blood lint .
```

C smoke tests: on Linux `build.sh` builds and runs the UDS/pthread smoke
(`test_discord_ipc`, temporary Unix socket server) and then the portable null
smoke (`test_discord_ipc_null`). On non-Linux it runs only the null smoke, with
no Unix-socket/Linux headers or pthread:

```sh
CC=cc ./build.sh
CC=clang ./build.sh
```

or directly (Linux UDS smoke):

```sh
cc -std=c11 -O2 -Wall -Wextra -Werror -Ic \
    c/discord_ipc.c tests/test_discord_ipc.c -lpthread -o build/test_discord_ipc
```

Portable null smoke (no pthread):

```sh
cc -std=c11 -O2 -Wall -Wextra -Werror -Ic \
    c/discord_ipc_null.c tests/test_discord_ipc_null.c \
    -o build/test_discord_ipc_null
```

## Limits

- **One connection per process/thread semantics**: C handles are process-local
  slots (max 8) and are not synchronized across threads; a single presence
  service/runner should own its connection.
- **Unix sockets only**: Linux/macOS `AF_UNIX` paths. Windows named pipes are
  not implemented; Windows uses `c/discord_ipc_null.c` (no Discord presence).
- **Null shim contract**: initial `last_error` is `OK`; `connect` returns 0 and
  sets `ERR_SOCKET`; `send`/`recv` with handles 1..8 and valid buffers return
  `ERR_SOCKET`; invalid handles (`<=0` or `>8`) or NULL buffer with nonzero
  length/cap set and return `ERR_ARGS`; lengths/caps above
  `DUST_DISCORD_IPC_MAX_FRAME_BYTES` set and return `ERR_TOO_LARGE`; `close`
  is ignored for any handle and does not modify `last_error`. `build.sh` runs
  the UDS smoke only on Linux and always runs the portable null smoke; real
  macOS/Windows compilation and runtime are still unverified here.
- **Socket discovery**: honors `DUST_DISCORD_IPC_PATH`; otherwise scans
  `$XDG_RUNTIME_DIR`, `$TMPDIR`, and `/run/user/<uid>` for
  `discord-ipc-0..9`.
- **Not tested against a real Discord client**: protocol behavior is covered
  by pure Blood tests and a scripted fake transport; the C smoke test uses a
  local echo/hold/close Unix socket server.
- READY handling recognizes `{"cmd":"DISPATCH","evt":"READY"}`. Frame reads
  are bounded per tick; payload reads assume a local server delivers the body
  within the short read timeout, otherwise the connection resets and retries.
