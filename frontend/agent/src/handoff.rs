//! Human handoff and host settings, for sessions whose host has a human at the keyboard (the
//! desktop GUI; see [`Session::hosted`]).
//!
//! [`Session::request_help`] saves a state and gives control to the human; the host shows the
//! reason ([`Session::take_help_request`]) and, when the human hands control back, calls
//! [`Session::return_control`], which reports a [`ControlReturned`] to the agent.
//!
//! The host's settings live on its own UI thread: [`Session::config_request`] passes the request
//! to the host's [`ConfigHandler`], which replies once the UI has handled it, without blocking
//! the session's thread.

use crate::{session::Source, Control, Error, Session};

/// Reported when the human hands control back after [`Session::request_help`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ControlReturned {
    /// Frames emulated while the human had control.
    pub frames_played: u64,
    /// In-memory save states (see [`Session::save_state_bytes`]) taken when help was requested
    /// and when control came back.
    pub state_before: Vec<u8>,
    pub state_after: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HandoffState {
    /// No help was requested since the session was created.
    Idle,
    /// The human has control.
    Waiting,
    /// The human handed control back; kept until the next [`Session::request_help`].
    Returned(ControlReturned),
}

/// The host's settings exposed to agents.
#[derive(Clone, Debug, PartialEq)]
pub struct HostConfig {
    /// Emulation speed limit relative to the DS's; `None` = unlimited.
    pub framerate_ratio_limit: Option<f64>,
    pub sync_to_audio: bool,
    /// The input map as the host's config file stores it (JSON).
    pub input_map_json: String,
}

/// Settings to change; `None` fields keep their current values.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ConfigUpdate {
    /// `Some(None)` removes the limit.
    pub framerate_ratio_limit: Option<Option<f64>>,
    pub sync_to_audio: Option<bool>,
    /// Input map entries to change (JSON, in [`HostConfig::input_map_json`]'s format); entries it
    /// leaves out are kept.
    pub input_map_json: Option<String>,
}

pub enum ConfigRequest {
    Get,
    /// Applies and saves the given settings.
    Set(ConfigUpdate),
}

/// Called once with the host's settings after the request was handled, or an error message for
/// invalid settings. Dropping it without calling it means the host went away.
pub type ConfigReply = Box<dyn FnOnce(Result<HostConfig, String>) + Send>;

/// The host's side of [`Session::config_request`]; it must not block waiting for the reply's
/// recipient.
pub type ConfigHandler = Box<dyn FnMut(ConfigRequest, ConfigReply)>;

/// Called on the session's thread with every [`ControlReturned`].
pub type ControlReturnedHandler = Box<dyn FnMut(&ControlReturned)>;

struct Active {
    state_before: Vec<u8>,
    frames_played: u64,
    /// Restored when control comes back.
    prev_control: Control,
}

#[derive(Default)]
pub(crate) struct Handoff {
    active: Option<Active>,
    returned: Option<ControlReturned>,
    /// A help request the host hasn't shown yet.
    pending_reason: Option<String>,
    on_returned: Option<ControlReturnedHandler>,
    config: Option<ConfigHandler>,
}

impl Handoff {
    pub(crate) fn is_active(&self) -> bool {
        self.active.is_some()
    }

    pub(crate) fn frame_finished(&mut self) {
        if let Some(active) = &mut self.active {
            active.frames_played += 1;
        }
    }
}

impl Session {
    fn check_hosted(&self) -> Result<(), Error> {
        match self.source {
            Source::Hosted { .. } => Ok(()),
            Source::Owned(_) | Source::ConsoleOwned => Err(Error::NoHost),
        }
    }

    /// Saves a state and gives control to the host's human (agent input is ignored until
    /// [`Session::return_control`]); the host shows `reason` and pauses. An agent pause is lifted
    /// so the human can play. Needs a hosted session.
    pub fn request_help(&mut self, reason: String) -> Result<(), Error> {
        self.check_hosted()?;
        self.check_not_stopped()?;
        if self.handoff.is_active() {
            return Err(Error::HumanHasControl);
        }
        let state_before = self.save_state_bytes(false)?.state;
        self.handoff.active = Some(Active {
            state_before,
            frames_played: 0,
            prev_control: self.control,
        });
        self.handoff.returned = None;
        self.handoff.pending_reason = Some(reason);
        self.control = Control::Human;
        self.resume();
        Ok(())
    }

    /// The reason of a help request the host hasn't taken yet.
    pub fn take_help_request(&mut self) -> Option<String> {
        self.handoff.pending_reason.take()
    }

    /// Whether a human has control after [`Session::request_help`].
    pub fn help_requested(&self) -> bool {
        self.handoff.is_active()
    }

    /// Hands control back to the agent (the control mode from before the request is restored),
    /// reporting it to the [`ControlReturnedHandler`] and [`Session::handoff_state`].
    pub fn return_control(&mut self) -> Result<ControlReturned, Error> {
        if !self.handoff.is_active() {
            return Err(Error::NoHelpRequest);
        }
        let state_after = self.save_state_bytes(false)?.state;
        let active = self.handoff.active.take().expect("checked above");
        self.control = active.prev_control;
        let returned = ControlReturned {
            frames_played: active.frames_played,
            state_before: active.state_before,
            state_after,
        };
        if let Some(handler) = &mut self.handoff.on_returned {
            handler(&returned);
        }
        self.handoff.returned = Some(returned.clone());
        Ok(returned)
    }

    pub fn handoff_state(&self) -> HandoffState {
        if self.handoff.is_active() {
            HandoffState::Waiting
        } else if let Some(returned) = &self.handoff.returned {
            HandoffState::Returned(returned.clone())
        } else {
            HandoffState::Idle
        }
    }

    pub fn set_control_returned_handler(&mut self, handler: Option<ControlReturnedHandler>) {
        self.handoff.on_returned = handler;
    }

    /// Set by a host whose settings agents can read and change.
    pub fn set_config_handler(&mut self, handler: Option<ConfigHandler>) {
        self.handoff.config = handler;
    }

    /// Passes `request` to the host, which calls `reply` once handled; fails with
    /// [`Error::NoHost`] (dropping `reply`) without a [`ConfigHandler`].
    pub fn config_request(
        &mut self,
        request: ConfigRequest,
        reply: ConfigReply,
    ) -> Result<(), Error> {
        let handler = self.handoff.config.as_mut().ok_or(Error::NoHost)?;
        handler(request, reply);
        Ok(())
    }
}
