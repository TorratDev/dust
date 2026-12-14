//! `srv:` service manager.

use horizon_hle::{CtrIpcBuffer, ResultCode};

pub struct SrvService;

impl SrvService {
    pub fn handle(
        buf: &mut CtrIpcBuffer,
        open_service: &mut dyn FnMut(&str) -> Result<u32, ResultCode>,
        notif_event_handle: u32,
    ) -> ResultCode {
        let cmd = buf.header().command_id();
        match cmd {
            // RegisterClient
            0x0001 => {
                buf.write_reply(cmd, ResultCode::OK, &[], &[]);
                ResultCode::OK
            }
            // EnableNotification
            0x0002 => {
                buf.write_reply(cmd, ResultCode::OK, &[], &[0x0, notif_event_handle]);
                ResultCode::OK
            }
            // GetServiceHandle
            0x0005 => {
                let p = buf.read_normal_params();
                let name_bytes: Vec<u8> = p.iter().take(2).flat_map(|w| w.to_le_bytes()).collect();
                let len = p.get(2).copied().unwrap_or(8) as usize;
                let end = len.min(name_bytes.len());
                let name = String::from_utf8_lossy(&name_bytes[..end])
                    .trim_end_matches('\0')
                    .to_string();
                match open_service(&name) {
                    Ok(handle) => {
                        buf.write_reply(cmd, ResultCode::OK, &[], &[0x10, handle]);
                        ResultCode::OK
                    }
                    Err(err) => {
                        buf.write_reply(cmd, err, &[], &[]);
                        err
                    }
                }
            }
            // Subscribe / Unsubscribe
            0x0009 | 0x000A => {
                buf.write_reply(cmd, ResultCode::OK, &[], &[]);
                ResultCode::OK
            }
            // ReceiveNotification
            0x000B => {
                buf.write_reply(cmd, ResultCode::OK, &[0], &[]);
                ResultCode::OK
            }
            _ => {
                buf.write_reply(cmd, ResultCode::OK, &[], &[]);
                ResultCode::OK
            }
        }
    }
}
