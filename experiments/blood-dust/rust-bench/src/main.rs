mod common;
mod ctr_bench;
mod ds_bench;
mod nx_bench;

fn parse_suite() -> Result<String, String> {
    let mut suite = "all".to_string();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--suite" {
            let val = args
                .next()
                .ok_or_else(|| "missing value after --suite".to_string())?;
            suite = val;
        } else if let Some(val) = arg.strip_prefix("--suite=") {
            suite = val.to_string();
        } else if arg == "--help" || arg == "-h" {
            println!("usage: dust-rust-bench [--suite all|ds|3ds|switch]");
            std::process::exit(0);
        } else {
            return Err(format!("unknown argument: {arg}"));
        }
    }
    match suite.as_str() {
        "all" | "ds" | "3ds" | "switch" => Ok(suite),
        _ => Err(format!("invalid --suite value: {suite} (expected all|ds|3ds|switch)")),
    }
}

fn main() {
    let suite = match parse_suite() {
        Ok(s) => s,
        Err(err) => {
            eprintln!("error: {err}");
            std::process::exit(1);
        }
    };

    if suite == "all" || suite == "ds" {
        for r in ds_bench::run_ds_benches() {
            common::print_bench(&r);
        }
    }
    if suite == "all" || suite == "3ds" {
        for r in ctr_bench::run_ctr_benches() {
            common::print_bench(&r);
        }
    }
    if suite == "all" || suite == "switch" {
        for r in nx_bench::run_nx_benches() {
            common::print_bench(&r);
        }
    }
}
