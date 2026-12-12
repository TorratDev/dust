mod map;
pub use map::{GlobalMap, Map};
mod state;
pub use state::{Changes, State};
pub mod key_codes;
pub mod trigger;
pub use key_codes::{KeyCode, ScanCode};

use dust_core::emu::input::Keys;
use winit::keyboard::PhysicalKey;

/// The lid switch, as a keypad entry: held to keep the lid closed. Its status bit (bit 23, as in
/// dust-agent's `LID_CLOSED`) is set while the lid is closed, unlike buttons'.
pub const LID_CLOSED: Keys = Keys::from_bits_retain(1 << 23);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Action {
    PlayPause,
    Reset,
    Stop,
    ToggleFramerateLimit,
    FastForwardHold,
    ToggleSyncToAudio,
    ToggleFullWindowScreen,
    QuickSave,
    QuickLoad,
    /// Ends a help request from the agent (see `emu::agent_host`).
    ReturnControlToAgent,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum PressedKey {
    KeyCode(KeyCode),
    ScanCode(ScanCode),
}

impl TryFrom<PhysicalKey> for PressedKey {
    type Error = ();

    fn try_from(value: PhysicalKey) -> Result<Self, ()> {
        Ok(match value {
            PhysicalKey::Code(key_code) => PressedKey::KeyCode(key_code.into()),
            PhysicalKey::Unidentified(scan_code) => {
                let Ok(scan_code) = scan_code.try_into() else {
                    return Err(());
                };
                PressedKey::ScanCode(scan_code)
            }
        })
    }
}
