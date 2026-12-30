# PGO builds

`tools/pgo.sh` builds `dust-core`'s `perf_bench` example with Rust's
profile-guided optimization and leaves the final binary in the cargo target
directory.

## Usage

```sh
tools/pgo.sh                    # instrument, profile, rebuild with --profile ci
tools/pgo.sh --profile release-fast
tools/pgo.sh --dry-run          # print the commands without running them
```

The script:

1. Builds `perf_bench` with `-Cprofile-generate=<tmpdir>/raw` into
   `PGO_TARGET_DIR` (default `target/pgo`).
2. Runs every synthetic workload (`alu mem thumb dual idle`) with `interp`
   and, when `core/Cargo.toml` defines the `jit` feature, with `jit`, for
   `PGO_FRAMES` frames each (default 20).
3. Merges `.profraw` files with the `llvm-profdata` matching rustc.
4. Rebuilds with `-Cprofile-use=<merged>` and the LTO profile selected by
   `--profile` (`ci` by default, or `release-fast`, which is `release` plus
   `lto = "fat"` and `codegen-units = 1`), then prints the final binary path.

Temporary profile data is removed on exit; only the cargo artifacts stay in
`PGO_TARGET_DIR`. Source files are never modified.

Environment overrides:

| Variable | Default | Meaning |
|---|---|---|
| `PGO_TARGET_DIR` | `target/pgo` | cargo target directory for all PGO builds |
| `PGO_PROFILE` | `ci` | final profile: `ci` or `release-fast` |
| `PGO_FRAMES` | `20` | frames per workload/engine |
| `LLVM_PROFDATA` | auto | explicit path to `llvm-profdata` |

## Finding `llvm-profdata`

The script tries, in order:

1. `$LLVM_PROFDATA` if set.
2. The rustup sysroot tool:
   `$(rustc --print sysroot)/lib/rustlib/$(rustc -vV | sed -n 's/^host: //p')/bin/llvm-profdata`
   (install with `rustup component add llvm-tools-preview`).
3. `llvm-profdata` on `PATH`.
4. Versioned distro paths such as `/usr/bin/llvm-profdata-*` and
   `/usr/lib/llvm-*/bin/llvm-profdata`.

The tool must be the LLVM version matching rustc; a mismatched distro
`llvm-profdata` may reject profiles or miscompile. The script exits with
instructions if none is found.

## Measuring expectations and caveats

PGO typically helps the interpreter dispatch loop most; expect roughly low
single-digit to ~10% improvement on interpreted `perf_bench` workloads, and
less on JIT-heavy runs (JIT code is generated at runtime and is not covered by
the profile-use compile of Rust code). Treat these as expectations to verify,
not guarantees: run the same binary settings before/after with several
repetitions, for example:

```sh
target/pgo/ci/examples/perf_bench interp 120 alu
```

and compare against a plain `--release` build of the same example on the same
machine.

Caveats:

- `-Ctarget-cpu=native` can add extra speed but produces binaries that only
  run on the build CPU; this script does not set it, and enabling it makes
  comparisons against portable builds unfair.
- LLVM's indirect-call promotion (ICP) uses the profile data automatically and
  can bloat code or occasionally regress cold paths; check `--profile ci` and
  `--profile release-fast` and inspect before/after numbers rather than
  assuming a win.
- Profiles from synthetic workloads only represent those workloads. For a
  real game, profile with a representative run instead or supplement with one.
- Keep `RUSTFLAGS` consistent between baseline and PGO builds (the script
  preserves existing `RUSTFLAGS` and appends the PGO flags).

## ROM validation helper

`tools/validate_roms.sh [rom.nds ...]` runs
`cargo run --release -p dust-core --example headless_validate -- <rom> <frames>`
for the given ROMs, or for `tests/roms/*.nds` and
`/tmp/opencode/live-homebrew_ds*.nds` if no paths are given. Use
`VALIDATE_FRAMES` to change the frame count (default 300). If the
`headless_validate` example does not exist yet, the script explains what is
needed instead of failing silently.
