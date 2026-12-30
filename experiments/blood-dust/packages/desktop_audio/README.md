# desktop_audio — F0 emulator audio host extension

Small Blood + C11 host output stream for Dust audio: interleaved stereo S16 at
the requested rate (8000–192000 Hz accepted; DS uses 32768 Hz, while the UI
opens 32728 Hz for 3DS and 48000 Hz for Switch), bounded ring buffer, writer
thread and simple dynamic rate control (DRC) over Linux ALSA, with a portable
null backend on macOS/Windows (compile/check only, no sound; the DC/gain
adjust hook is DS-only). The C shim owns only host mechanics (ring,
interpolation, ALSA), never emulator domain logic; the Blood side exposes thin
`extern service` wrappers plus pure Blood ring/DC/drift models with VM tests.

## Files

- `package.blood` — package `desktop_audio`, FFI symbols and per-platform
  links: Linux uses `c/desktop_audio_alsa.c` with `asound`/`pthread`; macOS and
  Windows use `c/desktop_audio_null.c` with no extra libraries.
- `c/desktop_audio.h` — C API: `open`, `close`, `queue`, `queued_bytes`,
  `underrun_count`, `set_volume`, `set_muted`, `set_paused`,
  `set_fast_forward`, `set_drift_ppm`, `set_adjust`,
  `desktop_audio_stats_get` plus scalar telemetry getters and `apply_volume`.
  Stats include `paused`/`fast_forward` flags, and `desktop_audio_paused` /
  `desktop_audio_fast_forward` mirror the mode setters.
- `c/desktop_audio_alsa.c` — ALSA S16_LE playback, sample-rate-scaled ring
  capacity `sample_rate / 8` clamped to `[1024, 32768]` frames (32768 → 4096,
  32728 → 4091, 48000 → 6000; drop oldest on overflow), writer thread, linear
  resampler with Q32 ratio, proportional fill controller (`target = capacity /
  16`, clamped to at least 64 frames: 256 frames / ~7.8 ms at 32768 Hz, 255 at
  32728 Hz, 375 at 48000 Hz),
  ALSA underrun recovery/counter, click-free volume/mute gain ramp (128 frames
  for 0..200%, clamped i16 output), pause/fast-forward modes, overflow/drop
  counters and optional drift/DC/gain hooks. Pause drops the device stream and
  waits without consuming the ring or counting underruns; fast-forward keeps
  draining the ring while outputting silence with no underrun penalty. Leaving
  either mode resets underruns/stream interpolation before resuming output.
- `c/desktop_audio_null.c` — portable stub for macOS/Windows: `open` and
  `queue` return `DESKTOP_AUDIO_ERR_STATE`, setters/getters/stats are no-ops
  returning zero, and `apply_volume` still scales/clamps/mutes, so compile/
  check works without ALSA (UI stays muted).
- `src/audio.blood` — `DesktopAudio` extern service and wrappers (`open`,
  `open_default`, `close`, `queue`, `queued_bytes`, `underrun_count`,
  `set_volume`, `set_muted`, `volume_milli`, `muted`, `set_paused`, `paused`,
  `set_fast_forward`, `fast_forward`, `stats`, `set_drift_ppm`, `set_adjust`,
  `set_ds_adjust`).
- `src/ring.blood` — pure Blood `PcmRing`, `adjust_sample`, volume/mute
  clamping/scaling/ramp helpers, `AudioStats` + latency/formatting helpers,
  `drift_correction_ppm`, `effective_ratio_q32`, `DriftController`, and
  sync-to-audio pacing helpers (`frames_queued_from_bytes`, `buffered_ms`,
  `pacing_sleep_ns`, `SyncController`).
- `src/tests.blood` — pure Blood tests for ring wrap/overflow/bytes, DC/gain
  conversion (DS 0..1023 around 512 -> centred S16), DRC ratio math,
  volume/mute math, stats latency/formatting, and sync pacing for
  underflow/stable/overflow, fast-forward mute and pause.
- `c/test_desktop_audio.c` — Linux standalone C smoke test (uses ALSA `null`
  PCM via `DESKTOP_AUDIO_PCM=null`), including pause/resume, fast-forward mute
  and stats flag checks.
- `c/test_desktop_audio_null.c` — portable C null-backend test: `open`/`queue`
  `ERR_STATE`, zeroed getters/stats, no-op setters and `apply_volume` scaling/
  mute/clamping.
- `build.sh` — on Linux compiles and runs both the ALSA smoke test and the null
  test; on non-Linux runs only the portable null test, with no ALSA/Linux
  headers or pthread (`cc` or `clang`).

## Dependencies

- C11 compiler (`cc`/`clang`).
- Linux only: ALSA development headers/library (`pkg-config --cflags --libs
  alsa` -> `-lasound`) and POSIX threads (`-lpthread`). The null backend/test
  on non-Linux needs no ALSA headers, Linux headers or pthread. No vendored
  miniaudio or other third-party dependency.

## Build and test

```bash
# C build + smoke: Linux runs ALSA null-PCM smoke and null test;
# non-Linux runs only the portable null test.
packages/desktop_audio/build.sh
CC=clang packages/desktop_audio/build.sh

# Portable null test only (no ALSA headers/pthread)
cc -std=c11 -O2 -Wall -Wextra -Werror -Ipackages/desktop_audio/c \
  packages/desktop_audio/c/desktop_audio_null.c \
  packages/desktop_audio/c/test_desktop_audio_null.c \
  -o packages/desktop_audio/build/test_desktop_audio_null
packages/desktop_audio/build/test_desktop_audio_null

# Linux ALSA object compile only with both compilers
cc -std=c11 -O2 -Wall -Wextra -Werror -c \
  packages/desktop_audio/c/desktop_audio_alsa.c $(pkg-config --cflags alsa)
clang -std=c11 -O2 -Wall -Wextra -Werror -c \
  packages/desktop_audio/c/desktop_audio_alsa.c $(pkg-config --cflags alsa)

# Blood 0.0.26 package check, VM tests and lint
cd experiments/blood-dust
BLOOD_TOOLCHAIN=local /tmp/opencode/bloodtc/.toolchain/0.0.26/blood check desktop_audio
BLOOD_TOOLCHAIN=local /tmp/opencode/bloodtc/.toolchain/0.0.26/blood test desktop_audio
BLOOD_TOOLCHAIN=local /tmp/opencode/bloodtc/.toolchain/0.0.26/blood lint desktop_audio
```

On Linux the C smoke outputs `desktop_audio C smoke OK` and
`desktop_audio null C smoke OK`; non-Linux outputs only
`desktop_audio null C smoke OK`. Blood tests run 10/10 pass, `blood check
desktop_audio` reports `ok: check`, and lint reports 0 findings.

## Sync-to-audio pacing

`desktop_audio.SyncController` models pacing at frame boundaries: queue bytes
convert to frames via `frames_queued_from_bytes` / `buffered_frames`,
`buffered_ms` reports queued latency, and `sleep_ns` returns 0 on underflow or
at target fill (default 256 frames, ~7.8 ms at 32768 Hz) or the sleep for
excess frames above a configurable budget, capped at 100 ms. Pause and
fast-forward report muted output and skip pacing/DRC waits. The C writer still
uses the existing proportional DRC fill controller for resampling.

## Usage sketch

```blood
provide { desktop_audio.DesktopAudio } {
    if desktop_audio.open_default() == 0i32 {
        desktop_audio.set_ds_adjust() // DC=512, gain shift=6 for DS audio samples
        let samples: [i16] = core.audio_samples()
        let _ = desktop_audio.queue(samples)
        desktop_audio.set_volume(1000i32) // 100% (0..2000 milli)
        desktop_audio.set_muted(false)
        desktop_audio.set_paused(true)       // preserve queued audio, silence device
        desktop_audio.set_paused(false)
        desktop_audio.set_fast_forward(true) // mute while draining queued audio
        desktop_audio.set_fast_forward(false)
        let s: desktop_audio.AudioStats = desktop_audio.stats()
        let pending: u64 = desktop_audio.queued_bytes()
        let underruns: u64 = desktop_audio.underrun_count()
        desktop_audio.set_drift_ppm(0i32)
        desktop_audio.close()
    }
}
```

`desktop_audio.queue` expects interleaved i16 values (for stereo, two values
per frame). Default adjust is identity; `set_ds_adjust()` maps the DS biased
10-bit range by `(sample - 512) << 6`, matching the Rust oracle's centred
output. Optional environment override `DESKTOP_AUDIO_PCM` selects another ALSA
PCM name (default `default`; tests use `null`).

## Current limits / blockers

- Linux ALSA only; macOS/Windows select `c/desktop_audio_null.c` (open fails,
  UI muted, no sound) until native CoreAudio/WASAPI backends exist. `build.sh`
  runs the ALSA smoke only on Linux and runs the portable null test on every
  host (non-Linux needs no ALSA/Linux headers or pthread), but real macOS/
  Windows compilation and runtime behavior remain unverified here.
- No mic input yet. Pause/fast-forward and pure sync-to-audio pacing helpers
  are available for UI, engine loop and audio callers.
- DRC is a simple proportional fill controller plus linear resampling, not a
  cubic/high-quality resampler.
- Verified with Blood 0.0.26 local toolchain: check, 10/10 tests and lint clean.
