# desktop_audio — F0 emulator audio host extension

Small Blood + C11 host output stream for Dust DS audio: stereo 32768 Hz S16,
bounded ring buffer, writer thread and simple dynamic rate control (DRC) over
Linux ALSA. The C shim owns only host mechanics (ring, interpolation, ALSA),
never emulator domain logic; the Blood side exposes thin `extern service`
wrappers plus pure Blood ring/DC/drift models with VM tests.

## Files

- `package.blood` — package `desktop_audio`, FFI symbols and ALSA link
  (`c/desktop_audio_alsa.c`, `asound`, `pthread`).
- `c/desktop_audio.h` — C API: `open`, `close`, `queue`, `queued_bytes`,
  `underrun_count`, `set_drift_ppm`, `set_adjust`.
- `c/desktop_audio_alsa.c` — ALSA S16_LE playback, 4096-frame ring (drop oldest
  on overflow), writer thread, linear resampler with Q32 ratio, proportional
  fill controller (`target = capacity / 16`, 256 frames / ~7.8 ms at 32768 Hz), ALSA underrun recovery/counter,
  and optional drift/DC/gain hooks.
- `src/audio.blood` — `DesktopAudio` extern service and wrappers (`open`,
  `open_default`, `close`, `queue`, `queued_bytes`, `underrun_count`,
  `set_drift_ppm`, `set_adjust`, `set_ds_adjust`).
- `src/ring.blood` — pure Blood `PcmRing`, `adjust_sample`,
  `drift_correction_ppm`, `effective_ratio_q32`, `DriftController`.
- `src/tests.blood` — pure Blood tests for ring wrap/overflow/bytes, DC/gain
  conversion (DS 0..1023 around 512 -> centred S16) and DRC ratio math.
- `c/test_desktop_audio.c` — standalone C smoke test (uses ALSA `null` PCM via
  `DESKTOP_AUDIO_PCM=null`).
- `build.sh` — compiles and runs the C smoke test (`cc` or `clang`).

## Dependencies

- C11 compiler (`cc`/`clang`) and POSIX threads (no extra library).
- ALSA development headers/library (`pkg-config --cflags --libs alsa` ->
  `-lasound`). No vendored miniaudio or other third-party dependency.

## Build and test

```bash
# C standalone build + smoke (default uses ALSA null PCM)
packages/desktop_audio/build.sh
CC=clang packages/desktop_audio/build.sh

# Object compile only with both compilers
cc -std=c11 -O2 -Wall -Wextra -Werror -c \
  packages/desktop_audio/c/desktop_audio_alsa.c $(pkg-config --cflags alsa)
clang -std=c11 -O2 -Wall -Wextra -Werror -c \
  packages/desktop_audio/c/desktop_audio_alsa.c $(pkg-config --cflags alsa)

# Blood 0.0.25 package check and VM tests
cd experiments/blood-dust
BLOOD_TOOLCHAIN=local ~/.blood/bin/blood check desktop_audio
BLOOD_TOOLCHAIN=local ~/.blood/bin/blood test desktop_audio
```

The C smoke output is `desktop_audio C smoke OK`; Blood tests run 4/4 pass and
`blood check desktop_audio` reports `ok: check`.

## Usage sketch

```blood
provide { desktop_audio.DesktopAudio } {
    if desktop_audio.open_default() == 0i32 {
        desktop_audio.set_ds_adjust() // DC=512, gain shift=6 for DS audio samples
        let samples: [i16] = core.audio_samples()
        let _ = desktop_audio.queue(samples)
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

- Linux ALSA only; macOS/Windows backends are future host ports.
- No mic input, volume slider or sync-to-audio pacing wrapper yet (the stream
  exposes `queued_bytes`/`underrun_count` for callers to pace or monitor).
- DRC is a simple proportional fill controller plus linear resampling, not a
  cubic/high-quality resampler.
- Blood 0.0.26 verification was skipped because `experiments/blood-dust/workspace.blood`
  is still pinned to `0.0.23` (out of scope for this package); local Blood 0.0.25
  check/test and lint are clean.
