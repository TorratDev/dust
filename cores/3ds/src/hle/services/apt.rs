//! `apt:u` / `apt:a` / `apt:s` applet manager service.

use horizon_hle::{CtrIpcBuffer, ResultCode};

pub struct AptService {
    pub lock_handle: u32,
    pub notif_event: u32,
    pub resume_event: u32,
}

impl AptService {
    pub fn new(lock_handle: u32, notif_event: u32, resume_event: u32) -> Self {
        AptService {
            lock_handle,
            notif_event,
            resume_event,
        }
    }

    pub fn handle(&self, buf: &mut CtrIpcBuffer) -> ResultCode {
        let cmd = buf.header().command_id();
        match cmd {
            // GetLockHandle
            0x0001 => {
                buf.write_reply(cmd, ResultCode::OK, &[0, 0], &[0x0, self.lock_handle]);
            }
            // Initialize
            0x0002 => {
                buf.write_reply(
                    cmd,
                    ResultCode::OK,
                    &[],
                    &[0x04, self.notif_event, self.resume_event],
                );
            }
            // ReceiveParameter / GlanceParameter
            0x000D | 0x000E => {
                // AppId=0x300, Command=1 (Wakeup), ParamSize=0
                buf.write_reply(cmd, ResultCode::OK, &[0x300, 1, 0], &[0x10, 0]);
            }
            // InquireNotification
            0x000B => {
                buf.write_reply(cmd, ResultCode::OK, &[0], &[]);
            }
            // IsRegistered
            0x0009 => {
                buf.write_reply(cmd, ResultCode::OK, &[1], &[]);
            }
            _ => {
                buf.write_reply(cmd, ResultCode::OK, &[], &[]);
            }
        }
        ResultCode::OK
    }
}
