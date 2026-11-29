//! Human handoff and host settings on hosted sessions.

mod common;

use common::test_rom;
use dust_agent::{
    ConfigRequest, ConfigUpdate, Control, Error, HandoffState, HostConfig, Keys, Session,
    SessionOptions,
};
use dust_core::cpu::{arm9, bus::DebugCpuAccess};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{Arc, Mutex},
};

const KEYINPUT: u32 = 0x0400_0130;

fn owned() -> Session {
    Session::new(test_rom(), &SessionOptions::default()).unwrap()
}

fn hosted() -> Session {
    Session::hosted(owned().into_emu(), "TEST".to_owned())
}

fn keyinput(session: &mut Session) -> u16 {
    arm9::bus::read_16::<DebugCpuAccess, _>(session.emu(), KEYINPUT)
}

#[test]
fn sessions_without_a_host_refuse_handoff_and_settings() {
    let mut session = owned();
    assert!(matches!(
        session.request_help("stuck".to_owned()),
        Err(Error::NoHost)
    ));
    assert!(matches!(
        session.config_request(ConfigRequest::Get, Box::new(|_| {})),
        Err(Error::NoHost)
    ));
    assert_eq!(session.handoff_state(), HandoffState::Idle);
    session.step(1).unwrap();
}

#[test]
fn help_request_hands_control_to_the_human_and_back() {
    let mut session = hosted();
    session.set_control(Control::Shared);
    session.run_host_frame().unwrap();
    session.pause();
    assert!(matches!(
        session.return_control(),
        Err(Error::NoHelpRequest)
    ));

    session
        .request_help("can't find the exit".to_owned())
        .unwrap();
    assert!(session.help_requested());
    assert_eq!(session.handoff_state(), HandoffState::Waiting);
    // The agent pause is lifted so the human can play; the host pauses on its own.
    assert!(!session.is_paused());
    assert_eq!(session.control(), Control::Human);
    assert_eq!(
        session.take_help_request().as_deref(),
        Some("can't find the exit")
    );
    assert_eq!(session.take_help_request(), None);
    assert!(matches!(
        session.request_help("again".to_owned()),
        Err(Error::HumanHasControl)
    ));

    // Only the human's input counts, and the agent can't advance emulation.
    session.hold(Keys::A);
    session.set_human_input(Keys::START, None);
    assert!(matches!(session.step(1), Err(Error::HumanHasControl)));
    assert!(matches!(
        session.press(Keys::B, 1),
        Err(Error::HumanHasControl)
    ));
    for _ in 0..3 {
        session.run_host_frame().unwrap();
    }
    assert_eq!(keyinput(&mut session) & 0x3FF, 0x3F7);

    let events = Rc::new(RefCell::new(Vec::new()));
    session.set_control_returned_handler(Some(Box::new({
        let events = Rc::clone(&events);
        move |returned| events.borrow_mut().push(returned.clone())
    })));
    let returned = session.return_control().unwrap();
    assert_eq!(returned.frames_played, 3);
    assert_ne!(returned.state_before, returned.state_after);
    assert_eq!(*events.borrow(), std::slice::from_ref(&returned));
    assert_eq!(session.control(), Control::Shared);
    assert!(!session.help_requested());
    assert_eq!(
        session.handoff_state(),
        HandoffState::Returned(returned.clone())
    );

    // Agent input is back, and both states load.
    session.set_human_input(Keys::empty(), None);
    session.step(1).unwrap();
    assert_eq!(keyinput(&mut session) & 0x3FF, 0x3FE);
    session
        .load_state_bytes(&returned.state_before, None)
        .unwrap();
    session
        .load_state_bytes(&returned.state_after, None)
        .unwrap();

    // A new request forgets the previous hand-back.
    session.request_help("again".to_owned()).unwrap();
    assert_eq!(session.handoff_state(), HandoffState::Waiting);
}

#[test]
fn handoff_survives_a_host_reset() {
    let mut session = hosted();
    session.request_help("reset me".to_owned()).unwrap();
    session.run_host_frame().unwrap();
    session.reset().unwrap();
    let mut session = session.rebuild(Some).unwrap();
    session.run_host_frame().unwrap();
    assert!(session.help_requested());
    assert_eq!(session.return_control().unwrap().frames_played, 2);
    assert_eq!(session.control(), Control::Agent);
}

#[test]
fn config_requests_reach_the_host_handler() {
    let mut session = hosted();
    let config = Arc::new(Mutex::new(HostConfig {
        framerate_ratio_limit: Some(1.0),
        sync_to_audio: true,
        input_map_json: "{}".to_owned(),
    }));
    session.set_config_handler(Some(Box::new({
        let config = Arc::clone(&config);
        move |request, reply| {
            let mut config = config.lock().unwrap();
            if let ConfigRequest::Set(update) = request {
                if let Some(limit) = update.framerate_ratio_limit {
                    config.framerate_ratio_limit = limit;
                }
                if let Some(sync_to_audio) = update.sync_to_audio {
                    config.sync_to_audio = sync_to_audio;
                }
            }
            reply(Ok(config.clone()));
        }
    })));

    let replies = Arc::new(Mutex::new(Vec::new()));
    let reply = || {
        let replies = Arc::clone(&replies);
        Box::new(move |result| replies.lock().unwrap().push(result)) as dust_agent::ConfigReply
    };
    let update = ConfigUpdate {
        framerate_ratio_limit: Some(None),
        ..Default::default()
    };
    session
        .config_request(ConfigRequest::Set(update), reply())
        .unwrap();
    let new = HostConfig {
        framerate_ratio_limit: None,
        sync_to_audio: true,
        input_map_json: "{}".to_owned(),
    };
    session.config_request(ConfigRequest::Get, reply()).unwrap();
    assert_eq!(*replies.lock().unwrap(), [Ok(new.clone()), Ok(new)]);
}
