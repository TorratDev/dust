//! Human handoff with the desktop GUI: start it with the agent server on, e.g.
//!
//! ```text
//! cargo run -p dust-desktop --features agent-server -- --agent-port 50051 tests/roms/test.nds
//! ```
//!
//! then run `cargo run --example handoff_gui -- [ENDPOINT]` here (default
//! `http://127.0.0.1:50051`). It shows the GUI's settings, asks for help (the GUI pauses and shows
//! a banner; resume, play, then press the "return control to agent" hotkey, F9 by default) and
//! reports what the human did.

use dust_client::{Client, GUI_SESSION_ID};

#[tokio::main]
async fn main() -> dust_client::Result<()> {
    let endpoint = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "http://127.0.0.1:50051".to_owned());
    let session = Client::connect(endpoint).await?.session(GUI_SESSION_ID);

    let config = session.config().await?;
    println!(
        "settings: framerate_ratio_limit {:?}, sync_to_audio {}\ninput map: {}",
        config.framerate_ratio_limit, config.sync_to_audio, config.input_map_json
    );

    session
        .request_help("Demo: play a bit, then hand control back (F9 by default)")
        .await?;
    println!(
        "waiting for the human (control: {:?})...",
        session.status().await?.control
    );
    let returned = session.wait_for_control().await?;
    println!(
        "control returned after {} frames (states: {} B before, {} B after); control: {:?}",
        returned.frames_played,
        returned.state_before.len(),
        returned.state_after.len(),
        session.status().await?.control
    );
    Ok(())
}
