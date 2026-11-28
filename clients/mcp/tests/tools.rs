//! Runs the `dust-mcp` binary over stdio, as an MCP client such as the inspector does, against
//! the test ROM (see `clients/rust/tests/common` for the server binary and ROM).

#[path = "../../rust/tests/common/mod.rs"]
mod common;

use base64::Engine as _;
use rmcp::{
    model::{CallToolRequestParams, CallToolResult},
    service::RunningService,
    transport::TokioChildProcess,
    RoleClient, ServiceExt,
};
use serde_json::{json, Value};

async fn connect() -> RunningService<RoleClient, ()> {
    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_dust-mcp"));
    command
        .arg("--rom")
        .arg(common::test_rom())
        .arg("--headless-bin")
        .arg(common::headless_bin())
        .args(["--rtc", "1700000000"]);
    let transport = TokioChildProcess::new(command).expect("couldn't run dust-mcp");
    ().serve(transport).await.expect("MCP handshake failed")
}

async fn call(client: &RunningService<RoleClient, ()>, tool: &str, args: Value) -> CallToolResult {
    let Value::Object(args) = args else {
        panic!("arguments must be an object")
    };
    client
        .call_tool(CallToolRequestParams::new(tool.to_owned()).with_arguments(args))
        .await
        .unwrap_or_else(|err| panic!("{tool} failed: {err}"))
}

fn text(result: &CallToolResult) -> &str {
    &result.content[0].as_text().expect("text content").text
}

fn json_of(result: &CallToolResult) -> Value {
    assert_ne!(result.is_error, Some(true), "{}", text(result));
    serde_json::from_str(text(result)).expect("tool output is JSON")
}

/// The decoded PNG bytes of a `screenshot` call.
async fn screenshot(client: &RunningService<RoleClient, ()>) -> Vec<u8> {
    let result = call(client, "screenshot", json!({})).await;
    assert_ne!(result.is_error, Some(true));
    let image = result.content[0].as_image().expect("image content");
    assert_eq!(image.mime_type, "image/png");
    let png = base64::engine::general_purpose::STANDARD
        .decode(&image.data)
        .expect("base64 image");
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    png
}

#[tokio::test]
async fn lists_every_tool() {
    let client = connect().await;
    let mut names: Vec<String> = client
        .list_all_tools()
        .await
        .unwrap()
        .into_iter()
        .map(|tool| tool.name.into_owned())
        .collect();
    names.sort();
    let mut expected = dust_mcp::TOOLS.map(str::to_owned).to_vec();
    expected.sort();
    assert_eq!(names, expected);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn press_and_step_change_the_screen() {
    let client = connect().await;
    assert_eq!(
        json_of(&call(&client, "step", json!({ "frames": 10 })).await)["frame"],
        10
    );
    let idle = screenshot(&client).await;

    // The test ROM paints the top screen's backdrop from the pressed buttons.
    let status = json_of(&call(&client, "press", json!({ "buttons": ["a"], "frames": 2 })).await);
    assert_eq!(status["frame"], 12);
    let pressed = screenshot(&client).await;
    assert_ne!(pressed, idle, "pressing A didn't change the screen");

    call(&client, "step", json!({ "frames": 2 })).await;
    assert_eq!(
        screenshot(&client).await,
        idle,
        "releasing A didn't restore the screen"
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn memory_regs_and_disasm() {
    let client = connect().await;
    call(&client, "step", json!({ "frames": 1 })).await;

    // Written once by the test ROM at boot.
    let read = json_of(&call(&client, "read", json!({ "addr": "0x02001000" })).await);
    assert_eq!(read["value"], 0x5A);

    let write = call(
        &client,
        "write",
        json!({ "addr": 0x0200_2000u32, "value": "0xBEEF", "size": 2 }),
    )
    .await;
    json_of(&write);
    let read = json_of(&call(&client, "read", json!({ "addr": "0x02002000", "len": 2 })).await);
    assert_eq!(read["hex"], "efbe");
    call(
        &client,
        "write",
        json!({ "addr": "0x02002000", "data": "0102" }),
    )
    .await;
    let read = json_of(&call(&client, "read", json!({ "addr": "0x02002000", "len": 2 })).await);
    assert_eq!(read["value_hex"], "0x201");

    let regs = json_of(&call(&client, "regs", json!({ "cpu": "arm9" })).await);
    assert!(regs["r15"].as_str().unwrap().starts_with("0x0200"));
    assert_eq!(regs["thumb"], false);

    let disasm = call(
        &client,
        "disasm",
        json!({ "addr": "0x0200001C", "count": 1 }),
    )
    .await;
    assert!(
        text(&disasm).starts_with("0x0200001c: 0xea000002"),
        "{}",
        text(&disasm)
    );

    // Errors are tool results the model can read, not protocol failures.
    let bad = call(&client, "read", json!({ "addr": "nope" })).await;
    assert_eq!(bad.is_error, Some(true));
    let bad = call(
        &client,
        "write",
        json!({ "addr": 0, "value": 1, "data": "00" }),
    )
    .await;
    assert_eq!(bad.is_error, Some(true));
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn states_stats_logs_and_status() {
    let client = connect().await;
    call(&client, "step", json!({ "frames": 5 })).await;
    let dir = std::env::temp_dir().join(format!("dust-mcp-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("state.bin");
    let path = path.to_str().unwrap();

    json_of(&call(&client, "save_state", json!({ "path": path })).await);
    call(&client, "step", json!({ "frames": 7 })).await;
    let status = json_of(&call(&client, "load_state", json!({ "path": path })).await);
    assert_eq!(status["frame"], 5);
    std::fs::remove_dir_all(&dir).unwrap();

    let status = json_of(&call(&client, "status", json!({})).await);
    assert_eq!(status["game_title"], "DUSTTEST");
    assert_eq!(status["control"], "agent");

    let stats = json_of(&call(&client, "stats", json!({})).await);
    assert!(stats["total_frames"].as_u64().unwrap() >= 12);
    assert!(json_of(&call(&client, "logs", json!({ "min_level": "trace" })).await).is_array());

    // dust-headless has no human to hand control to.
    let help = call(&client, "request_help", json!({ "reason": "stuck" })).await;
    assert_eq!(help.is_error, Some(true));
    client.cancel().await.unwrap();
}
