//! The desktop GUI's hosting of its session: unlinking and relinking it as games stop and start,
//! answering calls while paused, and the game title of hosted sessions.

#[path = "../../agent/tests/common/mod.rs"]
mod common;

use dust_agent::{Session, SessionOptions};
use dust_agent_grpc::{
    pb::{self, dust_agent_server::DustAgent},
    AgentService, HostedJobs,
};
use std::{
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use tonic::{Code, Request};

const GUI: &str = "gui";

fn session_request() -> Request<pb::SessionRequest> {
    Request::new(pb::SessionRequest {
        session_id: GUI.to_owned(),
    })
}

fn hosted_session() -> Session {
    let emu = Session::new(common::test_rom(), &SessionOptions::default())
        .unwrap()
        .into_emu();
    Session::hosted(emu, "file name".to_owned())
}

/// A paused GUI loop: waits for agent calls up to `wait` at a time, until `stop` receives.
fn paused_host(
    jobs: HostedJobs,
    wait: Duration,
    stop: mpsc::Receiver<()>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mut session = hosted_session();
        session.pause();
        let poller = jobs.attach(&mut session);
        while stop.try_recv().is_err() {
            poller.run_pending_or_wait(&mut session, wait);
        }
    })
}

#[test]
fn hosted_title_comes_from_the_rom_header() {
    let owned = Session::new(common::test_rom(), &SessionOptions::default()).unwrap();
    let title = owned.status().game_title;
    assert!(!title.is_empty());
    assert_eq!(hosted_session().status().game_title, title);
}

#[tokio::test(flavor = "multi_thread")]
async fn unlink_then_relink() {
    let service = AgentService::new();
    let registry = service.registry();

    let (stop_tx, stop_rx) = mpsc::channel();
    let host = paused_host(registry.host(GUI), Duration::from_millis(5), stop_rx);
    service.get_status(session_request()).await.unwrap();

    // The GUI stops the game: calls fail with NOT_FOUND.
    registry.remove(GUI);
    stop_tx.send(()).unwrap();
    host.join().unwrap();
    let err = service.get_status(session_request()).await.unwrap_err();
    assert_eq!(err.code(), Code::NotFound);
    let err = service
        .step(Request::new(pb::StepRequest {
            session_id: GUI.to_owned(),
            frames: 1,
        }))
        .await
        .unwrap_err();
    assert_eq!(err.code(), Code::NotFound);

    // A new game is loaded: the session works again, starting from frame 0.
    let (stop_tx, stop_rx) = mpsc::channel();
    let host = paused_host(registry.host(GUI), Duration::from_millis(5), stop_rx);
    let status = service
        .step(Request::new(pb::StepRequest {
            session_id: GUI.to_owned(),
            frames: 2,
        }))
        .await
        .unwrap()
        .into_inner()
        .status
        .unwrap();
    assert_eq!(status.frame, 2);
    stop_tx.send(()).unwrap();
    host.join().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn paused_host_answers_without_waiting_for_its_loop() {
    let service = AgentService::new();
    let (stop_tx, stop_rx) = mpsc::channel();
    // A loop iteration as slow as a paused GUI with a very low paused framerate limit.
    let host = paused_host(
        service.registry().host(GUI),
        Duration::from_secs(5),
        stop_rx,
    );
    // Let the host reach its wait.
    service.get_status(session_request()).await.unwrap();

    let start = Instant::now();
    for _ in 0..5 {
        service.get_status(session_request()).await.unwrap();
    }
    assert!(
        start.elapsed() < Duration::from_secs(2),
        "calls took {:?}",
        start.elapsed()
    );

    stop_tx.send(()).unwrap();
    // Wakes the host so it sees the stop.
    service.get_status(session_request()).await.unwrap();
    host.join().unwrap();
}
