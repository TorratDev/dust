//! System service stubs for commercial 3DS titles (`am`, `ac`, `ptm`, `ndm`, `frd`, `boss`, `mic`, `cam`, `cecd`, `ns`, `y2r`).

use horizon_hle::{CtrIpcBuffer, ResultCode};

pub fn is_stub_service(name: &str) -> bool {
    matches!(
        name,
        "am:u"
            | "am:net"
            | "am:sys"
            | "ac:u"
            | "ac:i"
            | "ptm:u"
            | "ptm:sysm"
            | "ndm:u"
            | "frd:u"
            | "boss:u"
            | "mic:u"
            | "cam:u"
            | "cecd:u"
            | "ns:s"
            | "y2r:u"
    )
}

pub fn handle_stub_service(name: &str, buf: &mut CtrIpcBuffer) -> ResultCode {
    let cmd = buf.header().command_id();
    match (name, cmd) {
        // ac:u / ac:i GetWifiStatus / GetConnectStatus -> 0 (not connected)
        ("ac:u" | "ac:i", 0x000D | 0x000E) => {
            buf.write_reply(cmd, ResultCode::OK, &[0], &[]);
        }
        // ptm:u GetBatteryLevel -> 5 (full), GetAdapterState -> 1 (plugged)
        ("ptm:u" | "ptm:sysm", 0x0005 | 0x0007) => {
            buf.write_reply(cmd, ResultCode::OK, &[5], &[]);
        }
        ("ptm:u" | "ptm:sysm", 0x0008) => {
            buf.write_reply(cmd, ResultCode::OK, &[0], &[]);
        }
        // frd:u GetMyPresence / GetFriendKeyList -> empty
        ("frd:u", 0x0005) => {
            buf.write_reply(cmd, ResultCode::OK, &[0, 0, 0, 0], &[]);
        }
        // am:u GetTitleCount -> 0
        ("am:u" | "am:net" | "am:sys", 0x0001) => {
            buf.write_reply(cmd, ResultCode::OK, &[0], &[]);
        }
        // mic:u IsSampling -> 0
        ("mic:u", 0x0005) => {
            buf.write_reply(cmd, ResultCode::OK, &[0], &[]);
        }
        // y2r:u IsBusyConversion -> 0
        ("y2r:u", 0x0027) => {
            buf.write_reply(cmd, ResultCode::OK, &[0], &[]);
        }
        _ => {
            buf.write_reply(cmd, ResultCode::OK, &[], &[]);
        }
    }
    ResultCode::OK
}
