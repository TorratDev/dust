# desktop_gdb

Host-side GDB Remote Serial Protocol (RSP) server for debugging Nintendo DS
ROMs through `dust_ds`. The protocol codec, stub state machine, ARM9 register
layout and target description live in Blood; `c/gdb_socket.c` is only the
localhost socket / fd I/O shim.

## Run

```
dust_desktop_gdb --rom game.nds --port 3333
dust_desktop_gdb --rom game.nds --stdio
```

Connect with an ARM-capable GDB (for example `gdb-multiarch`):

```
gdb-multiarch -q \
  -ex 'set architecture arm' \
  -ex 'target remote 127.0.0.1:3333'
```

## Supported RSP

- Framing, checksums, binary escaping, ACK/NAK retry on bad checksums.
- `qSupported`, `QStartNoAckMode+`, `!` extended mode.
- `?` stop query (`S05`), `vCont?` (`vCont;c;C;s;S`), `vCont;c`/`vCont;s`
  (also `C`/`S`, with optional thread suffix), `s`, `c`, `k`.
- Target description via `qXfer:features:read:target.xml:offset,length`
  (`m`/`l` chunk replies). The XML advertises the `arm` architecture and the
  `org.gnu.gdb.arm.core` feature with `r0`..`r15` and `cpsr` (17 registers),
  matching the 136-hex-digit little-endian `g`/`G` layout.
- Registers: `g`, `G`, `p<hex reg>`, `P<hex reg>=<hex value>`.
- Memory: `m`, `M` (hex), `X` (binary); DS memory regions only.
- Breakpoints: `Z0`/`z0` with address and kind ignored; `Z1`/`z1` and other
  breakpoint types return empty (unsupported).
- Threads (single ARM9 thread): `Hg0`/`Hg-1`/`Hg1`, `Hc0`/`Hc-1`,
  `qC` (`QC1`), `qfThreadInfo` (`m1`), `qsThreadInfo` (`l`).
- Queries: `qAttached` (`1`), `qSymbol:` (`OK`), `qOffsets`, `qTStatus`,
  `qTfV`, `qTsV` (empty), `vMustReplyEmpty` (empty), `QPassSignals:`,
  `QProgramSignals:` (`OK`), `D` detach (`OK`), `qSupported` feature list
  advertising `PacketSize=4000`, `swbreak+`, `QStartNoAckMode+`,
  `qXfer:features:read+`, `vContSupported+`, `QPassSignals+` and negating
  multiprocess/memory-map/threads XML features.

## Not supported

- ARM7 core, Thumb/ARM execution-mode switching control, FPU/VFP/NEON
  registers (the XML advertises core registers only).
- Multiprocess/thread XML, memory-map XML, watchpoints (`Z2`..`Z4`), hardware
  breakpoints (`Z1`), restart (`R`), tracing (`qTStatus` returns empty),
  auxiliary vectors, shared-library lists, `qRcmd` monitor commands, and
  asynchronous/interrupt packets.
- `Z0` stop replies use plain `T05`; the optional `swbreak:;` annotation is
  not emitted yet.
- Continuation runs a bounded number of emulator steps (`max_steps`, default
  100000) and stops with `T05`.

## Test

From `experiments/blood-dust`:

```
BLOOD_TOOLCHAIN=local BLOOD_STD_STORE=... blood check packages/desktop_gdb
BLOOD_TOOLCHAIN=local BLOOD_STD_STORE=... blood test packages/desktop_gdb
BLOOD_TOOLCHAIN=local BLOOD_STD_STORE=... blood lint packages/desktop_gdb
BLOOD_TOOLCHAIN=local BLOOD_STD_STORE=... blood build packages/desktop_gdb --release -o target/dust-desktop-gdb
python3 packages/desktop_gdb/tests/smoke.py target/dust-desktop-gdb target/roms/homebrew_ds.nds
```

`smoke.py` covers socket and stdio transports, the GDB connect handshake,
fragmented target XML reads, thread/query/detach packets, registers, memory,
single-step, breakpoints and continue.
