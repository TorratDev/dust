mod common;
mod ctr_bench;
mod ds_bench;
mod nx_bench;

use std::path::PathBuf;

const DEFAULT_E2E_FRAMES: usize = 600;

struct CliArgs {
    suite: String,
    rom: Option<PathBuf>,
    frames: usize,
}

fn parse_args() -> Result<CliArgs, String> {
    let mut suite = "all".to_string();
    let mut rom: Option<PathBuf> = None;
    let mut frames = DEFAULT_E2E_FRAMES;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--suite" {
            suite = args
                .next()
                .ok_or_else(|| "missing value after --suite".to_string())?;
        } else if let Some(val) = arg.strip_prefix("--suite=") {
            suite = val.to_string();
        } else if arg == "--rom" {
            let val = args
                .next()
                .ok_or_else(|| "missing value after --rom".to_string())?;
            rom = Some(PathBuf::from(val));
        } else if let Some(val) = arg.strip_prefix("--rom=") {
            rom = Some(PathBuf::from(val));
        } else if arg == "--frames" {
            let val = args
                .next()
                .ok_or_else(|| "missing value after --frames".to_string())?;
            frames = val
                .parse::<usize>()
                .map_err(|_| format!("invalid --frames value: {val}"))?;
        } else if let Some(val) = arg.strip_prefix("--frames=") {
            frames = val
                .parse::<usize>()
                .map_err(|_| format!("invalid --frames value: {val}"))?;
        } else if arg == "--help" || arg == "-h" {
            println!("usage: dust-rust-bench [--suite all|ds|3ds|switch|e2e] [--rom <path>] [--frames <N>]");
            std::process::exit(0);
        } else {
            return Err(format!("unknown argument: {arg}"));
        }
    }
    if frames == 0 {
        return Err("--frames must be >= 1".to_string());
    }
    match suite.as_str() {
        "all" | "ds" | "3ds" | "switch" | "e2e" => Ok(CliArgs { suite, rom, frames }),
        _ => Err(format!(
            "invalid --suite value: {suite} (expected all|ds|3ds|switch|e2e)"
        )),
    }
}

fn detect_rom_console(path: &std::path::Path) -> Result<emu_api::ConsoleKind, String> {
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        if ext.eq_ignore_ascii_case("3dsx")
            || ext.eq_ignore_ascii_case("elf")
            || ext.eq_ignore_ascii_case("ncch")
            || ext.eq_ignore_ascii_case("3ds")
            || ext.eq_ignore_ascii_case("cci")
            || ext.eq_ignore_ascii_case("cxi")
        {
            return Ok(emu_api::ConsoleKind::Ctr);
        }
        if ext.eq_ignore_ascii_case("nro")
            || ext.eq_ignore_ascii_case("nso")
            || ext.eq_ignore_ascii_case("pfs0")
            || ext.eq_ignore_ascii_case("nsp")
            || ext.eq_ignore_ascii_case("xci")
        {
            return Ok(emu_api::ConsoleKind::Nx);
        }
    }
    emu_api::ConsoleKind::detect_from_path(path).ok_or_else(|| {
        format!(
            "could not detect console kind for ROM: {}",
            path.display()
        )
    })
}

fn main() {
    let args = match parse_args() {
        Ok(a) => a,
        Err(err) => {
            eprintln!("error: {err}");
            std::process::exit(1);
        }
    };

    if let Some(rom_path) = &args.rom {
        let console = match detect_rom_console(rom_path) {
            Ok(c) => c,
            Err(err) => {
                eprintln!("error: {err}");
                std::process::exit(1);
            }
        };
        match console {
            emu_api::ConsoleKind::Ds => match ds_bench::run_ds_rom_bench(rom_path, args.frames) {
                Ok(r) => {
                    common::print_bench_with_tier(&r.bench, "rom");
                    r.print_rom_result();
                }
                Err(err) => {
                    eprintln!("error: {err}");
                    std::process::exit(1);
                }
            },
            emu_api::ConsoleKind::Ctr => match ctr_bench::run_ctr_rom_bench(rom_path, args.frames) {
                Ok(r) => common::print_bench_with_tier(&r, "rom"),
                Err(err) => {
                    eprintln!("error: {err}");
                    std::process::exit(1);
                }
            },
            emu_api::ConsoleKind::Nx => match nx_bench::run_nx_rom_bench(rom_path, args.frames) {
                Ok(r) => common::print_bench_with_tier(&r, "rom"),
                Err(err) => {
                    eprintln!("error: {err}");
                    std::process::exit(1);
                }
            },
        }
        return;
    }

    if args.suite == "all" || args.suite == "ds" {
        for r in ds_bench::run_ds_benches() {
            common::print_bench(&r);
        }
    }
    if args.suite == "all" || args.suite == "3ds" {
        for r in ctr_bench::run_ctr_benches() {
            common::print_bench(&r);
        }
    }
    if args.suite == "all" || args.suite == "switch" {
        for r in nx_bench::run_nx_benches() {
            common::print_bench(&r);
        }
    }
    if args.suite == "all" || args.suite == "e2e" {
        let ds_frames = if args.frames == DEFAULT_E2E_FRAMES {
            ds_bench::DS_E2E_FRAMES
        } else {
            args.frames
        };
        for (tier, r) in ds_bench::run_ds_e2e_benches(ds_frames) {
            common::print_bench_with_tier(&r, tier);
        }
        for (tier, r) in ctr_bench::run_ctr_e2e_benches(args.frames) {
            common::print_bench_with_tier(&r, tier);
        }
        for (tier, r) in nx_bench::run_nx_e2e_benches(args.frames) {
            common::print_bench_with_tier(&r, tier);
        }
    }
}
