//! `dust-mcp`: an MCP server on stdio exposing one dust session's commands as tools.

use dust_client::{Client, LaunchOptions, Session, SessionOptions, GUI_SESSION_ID};
use dust_mcp::DustMcp;
use rmcp::{transport::stdio, ServiceExt};
use std::{path::PathBuf, process::ExitCode};

const USAGE: &str = "\
Usage:
  dust-mcp --rom <game.nds> [session options] [--headless-bin <dust-headless>]
      Launches a local dust-headless with a new session on <game.nds>.
  dust-mcp --connect <http://host:port> [--session <id> | --rom <game.nds> [session options]]
      Uses a running server: an existing session (default \"gui\", the desktop GUI's own
      session), or a new one on <game.nds>.

Session options:
  --firmware <path>  --arm7-bios <path>  --arm9-bios <path>  --save <path>
  --rtc <unix seconds>   fixed RTC time, for reproducible runs

dust-headless defaults to $DUST_HEADLESS, then dust-headless on PATH.
The MCP protocol runs on stdin/stdout; diagnostics go to stderr.";

#[derive(Default)]
struct Args {
    rom: Option<PathBuf>,
    connect: Option<String>,
    session: Option<String>,
    headless_bin: Option<PathBuf>,
    opts: SessionOptions,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args::default();
    let mut iter = std::env::args().skip(1);
    while let Some(flag) = iter.next() {
        if flag == "-h" || flag == "--help" {
            println!("{USAGE}");
            std::process::exit(0);
        }
        let mut value = || iter.next().ok_or_else(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--rom" => args.rom = Some(value()?.into()),
            "--connect" => args.connect = Some(value()?),
            "--session" => args.session = Some(value()?),
            "--headless-bin" => args.headless_bin = Some(value()?.into()),
            "--firmware" => args.opts.firmware = Some(value()?.into()),
            "--arm7-bios" => args.opts.arm7_bios = Some(value()?.into()),
            "--arm9-bios" => args.opts.arm9_bios = Some(value()?.into()),
            "--save" => args.opts.save = Some(value()?.into()),
            "--rtc" => {
                let text = value()?;
                args.opts.rtc_unix_time = Some(
                    text.parse()
                        .map_err(|_| format!("--rtc: bad time {text:?}"))?,
                );
            }
            _ => return Err(format!("unknown argument {flag:?}")),
        }
    }
    match (&args.connect, &args.rom, &args.session) {
        (None, None, _) => Err("give --rom or --connect".to_owned()),
        (None, _, Some(_)) => Err("--session needs --connect".to_owned()),
        (_, Some(_), Some(_)) => Err("give either --session or --rom".to_owned()),
        (Some(_), _, _) if args.headless_bin.is_some() => {
            Err("--headless-bin only goes with a launched server (no --connect)".to_owned())
        }
        _ => Ok(args),
    }
}

async fn open_session(args: Args) -> dust_client::Result<Session> {
    match (args.connect, args.rom) {
        (Some(endpoint), rom) => {
            let client = Client::connect(endpoint).await?;
            match rom {
                Some(rom) => client.create_session(rom, &args.opts).await,
                None => {
                    let session = client.session(args.session.as_deref().unwrap_or(GUI_SESSION_ID));
                    // Fail now rather than on the first tool call.
                    session.status().await?;
                    Ok(session)
                }
            }
        }
        (None, Some(rom)) => {
            dust_client::launch(
                rom,
                &LaunchOptions {
                    headless_bin: args.headless_bin,
                    session: args.opts,
                },
            )
            .await
        }
        (None, None) => unreachable!("checked by parse_args"),
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(args) => args,
        Err(err) => {
            eprintln!("dust-mcp: {err}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let session = match open_session(args).await {
        Ok(session) => session,
        Err(err) => {
            eprintln!("dust-mcp: {err}");
            return ExitCode::FAILURE;
        }
    };
    eprintln!("dust-mcp: serving session {:?} on stdio", session.id());
    let result = async {
        let service = DustMcp::new(session).serve(stdio()).await?;
        service.waiting().await?;
        Ok::<_, Box<dyn std::error::Error>>(())
    }
    .await;
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("dust-mcp: {err}");
            ExitCode::FAILURE
        }
    }
}
