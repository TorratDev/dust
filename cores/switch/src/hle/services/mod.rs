pub mod fsp;
pub mod hid;
pub mod misc;
pub mod nvdrv;
pub mod sm;
pub mod vi;

pub const KNOWN_SERVICES: &[&str] = &[
    "sm:",
    "vi:m",
    "vi:u",
    "nvdrv",
    "nvdrv:a",
    "nvdrv:s",
    "hid",
    "apm",
    "fsp-srv",
    "set",
    "set:sys",
    "time:u",
    "audout:u",
    "appletOE",
    "appletAE",
];
