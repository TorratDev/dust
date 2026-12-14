//! `dsp::DSP` IPC service bridged to [`DspBackend`].

use crate::audio::DspBackend;
use horizon_hle::{CtrIpcBuffer, ResultCode, VirtualMemory};

pub struct DspService {
    pub sem_handle: u32,
}

impl DspService {
    pub fn new(sem_handle: u32) -> Self {
        DspService { sem_handle }
    }

    pub fn handle(
        &self,
        buf: &mut CtrIpcBuffer,
        mem: &mut VirtualMemory,
        dsp: &mut dyn DspBackend,
    ) -> ResultCode {
        let cmd = buf.header().command_id();
        let params = buf.read_normal_params().to_vec();
        let trans = buf.read_translate_params().to_vec();

        match cmd {
            // RecvData
            0x0001 => {
                let reg = params.first().copied().unwrap_or(0);
                let val = if reg == 0 { 1 } else { 0 };
                buf.write_reply(cmd, ResultCode::OK, &[val], &[]);
            }
            // RecvDataIsReady
            0x0002 => {
                buf.write_reply(cmd, ResultCode::OK, &[1], &[]);
            }
            // WriteProcessPipe
            0x000D => {
                let channel = params.first().copied().unwrap_or(0) as u8;
                let size = params.get(1).copied().unwrap_or(0) as usize;
                let ptr = trans.get(1).copied().unwrap_or(0);
                if ptr != 0 && size > 0 {
                    let mut data = vec![0u8; size.min(0x4000)];
                    if mem.read(ptr as u64, &mut data).is_ok() {
                        dsp.write_pipe(channel, &data);
                    }
                }
                buf.write_reply(cmd, ResultCode::OK, &[], &[]);
            }
            // ReadPipe / ReadPipeIfPossible
            0x000E | 0x0010 => {
                let channel = params.first().copied().unwrap_or(0) as u8;
                let size = params.get(2).copied().unwrap_or(0) as usize;
                let ptr = trans.get(1).copied().unwrap_or(0);
                let data = dsp.read_pipe(channel, size);
                if ptr != 0 && !data.is_empty() {
                    let _ = mem.write(ptr as u64, &data);
                }
                buf.write_reply(cmd, ResultCode::OK, &[data.len() as u32], &[]);
            }
            // LoadComponent
            0x0011 => {
                let size = params.first().copied().unwrap_or(0) as usize;
                let prog_mask = params.get(1).copied().unwrap_or(0) as u16;
                let data_mask = params.get(2).copied().unwrap_or(0) as u16;
                let ptr = trans.get(1).copied().unwrap_or(0);
                let mut data = vec![0u8; size.min(0x4_0000)];
                if ptr != 0 && !data.is_empty() {
                    let _ = mem.read(ptr as u64, &mut data);
                }
                let ok = dsp.load_component(&data, prog_mask, data_mask);
                buf.write_reply(cmd, ResultCode::OK, &[u32::from(ok)], &[]);
            }
            // UnloadComponent
            0x0012 => {
                dsp.unload_component();
                buf.write_reply(cmd, ResultCode::OK, &[], &[]);
            }
            // GetSemaphoreHandle
            0x0016 => {
                buf.write_reply(cmd, ResultCode::OK, &[], &[0x0, self.sem_handle]);
            }
            // GetPipeReadableSize
            0x000F => {
                let channel = params.first().copied().unwrap_or(0) as u8;
                let sz = dsp.pipe_readable_size(channel) as u32;
                buf.write_reply(cmd, ResultCode::OK, &[sz], &[]);
            }
            _ => {
                buf.write_reply(cmd, ResultCode::OK, &[], &[]);
            }
        }
        ResultCode::OK
    }
}
