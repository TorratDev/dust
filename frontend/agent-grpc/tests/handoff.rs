//! Human handoff, control and settings RPCs on a hosted session, with a host thread standing in
//! for the desktop GUI.

#[path = "../../agent/tests/common/mod.rs"]
mod common;

use dust_agent::{ConfigRequest, HostConfig, Session, SessionOptions};
use dust_agent_grpc::{
    pb::{self, dust_agent_server::DustAgent},
    AgentService,
};
use std::{
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use tonic::{Code, Request};

const GUI: &str = "gui";

enum HostCommand {
    /// Runs a frame, as the GUI does while playing.
    Frame,
    /// The human presses the hand-back hotkey.
    ReturnControl,
    Stop,
}

/// Hosts a session on its own thread like the desktop GUI's emulation thread: polls agent jobs,
/// keeps settings in memory and reports help requests on `help_tx`.
fn host(service: &AgentService) -> (mpsc::Sender<HostCommand>, mpsc::Receiver<String>) {
    let jobs = service.registry().host(GUI);
    let (commands_tx, commands_rx) = mpsc::channel();
    let (help_tx, help_rx) = mpsc::channel();
    let rom = common::test_rom();
    thread::spawn(move || {
        let emu = Session::new(rom, &SessionOptions::default())
            .unwrap()
            .into_emu();
        let mut session = Session::hosted(emu, "TEST".to_owned());
        let mut config = HostConfig {
            framerate_ratio_limit: Some(1.0),
            sync_to_audio: true,
            input_map_json: r#"{"keypad":{},"hotkeys":{}}"#.to_owned(),
        };
        let (config_tx, config_rx) = mpsc::channel();
        // Like the GUI, the reply comes later, from another thread's loop iteration.
        session.set_config_handler(Some(Box::new(move |request, reply| {
            config_tx.send((request, reply)).unwrap();
        })));
        let poller = jobs.attach(&mut session);
        loop {
            poller.run_pending(&mut session);
            if let Some(reason) = session.take_help_request() {
                help_tx.send(reason).unwrap();
            }
            for (request, reply) in config_rx.try_iter() {
                reply(match request {
                    ConfigRequest::Get => Ok(config.clone()),
                    ConfigRequest::Set(update)
                        if update.framerate_ratio_limit == Some(Some(-1.0)) =>
                    {
                        Err("framerate_ratio_limit must be positive".to_owned())
                    }
                    ConfigRequest::Set(update) => {
                        if let Some(json) = update.input_map_json {
                            config.input_map_json = json;
                        }
                        if let Some(limit) = update.framerate_ratio_limit {
                            config.framerate_ratio_limit = limit;
                        }
                        if let Some(sync_to_audio) = update.sync_to_audio {
                            config.sync_to_audio = sync_to_audio;
                        }
                        Ok(config.clone())
                    }
                });
            }
            match commands_rx.recv_timeout(Duration::from_millis(1)) {
                Ok(HostCommand::Frame) => session.run_host_frame().unwrap(),
                Ok(HostCommand::ReturnControl) => {
                    session.return_control().unwrap();
                }
                Ok(HostCommand::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    });
    (commands_tx, help_rx)
}

fn session_request() -> Request<pb::SessionRequest> {
    Request::new(pb::SessionRequest {
        session_id: GUI.to_owned(),
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn help_request_then_hand_back() {
    let service = std::sync::Arc::new(AgentService::new());
    let (host, help) = host(&service);

    let err = service
        .wait_for_control(session_request())
        .await
        .unwrap_err();
    assert_eq!(err.code(), Code::FailedPrecondition);

    service
        .request_help(Request::new(pb::RequestHelpRequest {
            session_id: GUI.to_owned(),
            reason: "stuck at the boss".to_owned(),
        }))
        .await
        .unwrap();
    assert_eq!(
        help.recv_timeout(Duration::from_secs(5)).unwrap(),
        "stuck at the boss"
    );
    let status = service
        .get_status(session_request())
        .await
        .unwrap()
        .into_inner();
    assert_eq!(status.control(), pb::Control::Human);

    // The agent can't step while the human plays.
    let err = service
        .step(Request::new(pb::StepRequest {
            session_id: GUI.to_owned(),
            frames: 1,
        }))
        .await
        .unwrap_err();
    assert_eq!(err.code(), Code::FailedPrecondition);

    let mut events = service
        .events(session_request())
        .await
        .unwrap()
        .into_inner();
    let waiter = tokio::spawn({
        let service = std::sync::Arc::clone(&service);
        async move { service.wait_for_control(session_request()).await }
    });
    for _ in 0..5 {
        host.send(HostCommand::Frame).unwrap();
    }
    host.send(HostCommand::ReturnControl).unwrap();

    let returned = tokio::time::timeout(Duration::from_secs(10), waiter)
        .await
        .unwrap()
        .unwrap()
        .unwrap()
        .into_inner();
    assert_eq!(returned.frames_played, 5);
    assert!(!returned.state_before.is_empty() && !returned.state_after.is_empty());

    use tokio_stream::StreamExt;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let event = tokio::time::timeout_at(deadline.into(), events.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        if let Some(pb::event::Kind::ControlReturned(event)) = event.kind {
            assert_eq!(event, returned);
            break;
        }
    }

    // Already returned: WaitForControl answers at once, and the agent can step again.
    let again = service.wait_for_control(session_request()).await.unwrap();
    assert_eq!(again.into_inner(), returned);
    let status = service
        .step(Request::new(pb::StepRequest {
            session_id: GUI.to_owned(),
            frames: 1,
        }))
        .await
        .unwrap()
        .into_inner()
        .status
        .unwrap();
    assert_eq!(status.control(), pb::Control::Agent);

    let status = service
        .set_control(Request::new(pb::SetControlRequest {
            session_id: GUI.to_owned(),
            control: pb::Control::Shared as i32,
        }))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(status.control(), pb::Control::Shared);

    host.send(HostCommand::Stop).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn config_round_trip_through_the_host() {
    let service = AgentService::new();
    let (host, _help) = host(&service);

    let config = service
        .get_config(session_request())
        .await
        .unwrap()
        .into_inner();
    assert_eq!(config.framerate_ratio_limit, Some(1.0));
    assert!(config.sync_to_audio);

    // Only the fields given change; 0 removes the speed limit.
    let applied = service
        .set_config(Request::new(pb::SetConfigRequest {
            session_id: GUI.to_owned(),
            framerate_ratio_limit: Some(0.0),
            ..Default::default()
        }))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(applied.framerate_ratio_limit, None);
    assert!(applied.sync_to_audio);
    assert_eq!(applied.input_map_json, config.input_map_json);

    let applied = service
        .set_config(Request::new(pb::SetConfigRequest {
            session_id: GUI.to_owned(),
            sync_to_audio: Some(false),
            ..Default::default()
        }))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(applied.framerate_ratio_limit, None);
    assert!(!applied.sync_to_audio);

    let err = service
        .set_config(Request::new(pb::SetConfigRequest {
            session_id: GUI.to_owned(),
            framerate_ratio_limit: Some(-1.0),
            ..Default::default()
        }))
        .await
        .unwrap_err();
    assert_eq!(err.code(), Code::InvalidArgument);

    host.send(HostCommand::Stop).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn sessions_without_a_host_refuse_handoff_and_settings() {
    let service = AgentService::new();
    let created = service
        .create_session(Request::new(pb::CreateSessionRequest {
            rom_path: common::test_rom().to_string_lossy().into_owned(),
            ..Default::default()
        }))
        .await
        .unwrap()
        .into_inner();
    let request = || {
        Request::new(pb::SessionRequest {
            session_id: created.session_id.clone(),
        })
    };
    let err = service
        .request_help(Request::new(pb::RequestHelpRequest {
            session_id: created.session_id.clone(),
            reason: "stuck".to_owned(),
        }))
        .await
        .unwrap_err();
    assert_eq!(err.code(), Code::FailedPrecondition);
    for err in [
        service.get_config(request()).await.unwrap_err(),
        service.wait_for_control(request()).await.unwrap_err(),
    ] {
        assert_eq!(err.code(), Code::FailedPrecondition);
    }
}
