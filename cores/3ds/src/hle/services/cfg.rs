//! `cfg:u` / `cfg:s` / `cfg:i` configuration service.

use horizon_hle::{CtrIpcBuffer, ResultCode, VirtualMemory};

pub struct CfgService;

impl CfgService {
    pub fn handle(buf: &mut CtrIpcBuffer, mem: &mut VirtualMemory) -> ResultCode {
        let cmd = buf.header().command_id();
        let params = buf.read_normal_params().to_vec();
        let trans = buf.read_translate_params().to_vec();

        match cmd {
            // GetConfigInfoBlk2 / GetConfigInfoBlk8
            0x0001 | 0x0401 => {
                let size = params.first().copied().unwrap_or(0) as usize;
                let blk_id = params.get(1).copied().unwrap_or(0);
                let out_ptr = trans.get(1).copied().unwrap_or(0);
                if out_ptr != 0 && size > 0 {
                    let mut data = vec![0u8; size];
                    if blk_id == 0x000A_0002 && !data.is_empty() {
                        // System language: 1 = English
                        data[0] = 1;
                    }
                    let _ = mem.write(out_ptr as u64, &data);
                }
                buf.write_reply(cmd, ResultCode::OK, &[], &[]);
            }
            // SecureInfoGetRegion
            0x0002 => {
                // 1 = USA
                buf.write_reply(cmd, ResultCode::OK, &[1], &[]);
            }
            // GenHashConsoleUnique
            0x0003 => {
                buf.write_reply(cmd, ResultCode::OK, &[0x1234_5678, 0x9ABC_DEF0], &[]);
            }
            // GetSystemModel
            0x0005 => {
                // 0 = Old 3DS
                buf.write_reply(cmd, ResultCode::OK, &[0], &[]);
            }
            // GetModelNintendo2DS
            0x0006 => {
                // 1 = not 2DS
                buf.write_reply(cmd, ResultCode::OK, &[1], &[]);
            }
            _ => {
                buf.write_reply(cmd, ResultCode::OK, &[], &[]);
            }
        }
        ResultCode::OK
    }
}
