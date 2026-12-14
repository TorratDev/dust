use bitflags::bitflags;

bitflags! {
    /// Unified digital button mask across DS, 3DS, and Switch.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct Buttons: u32 {
        const A       = 1 << 0;
        const B       = 1 << 1;
        const X       = 1 << 2;
        const Y       = 1 << 3;
        const L       = 1 << 4;
        const R       = 1 << 5;
        const ZL      = 1 << 6;
        const ZR      = 1 << 7;
        const UP      = 1 << 8;
        const DOWN    = 1 << 9;
        const LEFT    = 1 << 10;
        const RIGHT   = 1 << 11;
        const START   = 1 << 12;
        const SELECT  = 1 << 13;
        const L3      = 1 << 14;
        const R3      = 1 << 15;
        const HOME    = 1 << 16;
        const CAPTURE = 1 << 17;
        const DEBUG   = 1 << 18;
    }
}

/// Touchscreen coordinates in the console's native touch-panel space.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct TouchPoint {
    pub x: u16,
    pub y: u16,
}

/// Analog stick position in normalized signed 16-bit range (`-32768..=32767`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Stick {
    pub x: i16,
    pub y: i16,
}

/// Unified per-frame input snapshot passed to a [`crate::ConsoleCore`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InputState {
    pub buttons: Buttons,
    pub touch: Option<TouchPoint>,
    pub left_stick: Stick,
    pub right_stick: Stick,
    pub lid_closed: bool,
}
