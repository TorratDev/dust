//! Minimal HLE handlers for `apm`, `set`, `set:sys`, `time:u`, `audout:u`, and `appletOE`.

use crate::audio::AudoutDevice;
use horizon_hle::{NxIpcBuffer, ResultCode, VirtualMemory};

pub fn handle_audout(
    cmd_id: u32,
    buf: &mut NxIpcBuffer,
    audout: &mut AudoutDevice,
    mem: &VirtualMemory,
) {
    match cmd_id {
        0 => {
            // ListAudioOuts -> count = 1
            buf.write_cmif_response(ResultCode::OK, &1u32.to_le_bytes());
        }
        1 => {
            // OpenAudioOut -> sample_rate, channel_count, pcm_format, state
            let mut resp = [0u8; 16];
            resp[0..4].copy_from_slice(&audout.sample_rate.to_le_bytes());
            resp[4..8].copy_from_slice(&audout.channels.to_le_bytes());
            resp[8..12].copy_from_slice(&2u32.to_le_bytes()); // Int16
            resp[12..16].copy_from_slice(&(audout.started as u32).to_le_bytes());
            buf.write_cmif_response(ResultCode::OK, &resp);
        }
        2 => {
            // StartAudioOut
            audout.started = true;
            buf.write_cmif_response(ResultCode::OK, &[]);
        }
        3 => {
            // StopAudioOut
            audout.started = false;
            buf.write_cmif_response(ResultCode::OK, &[]);
        }
        4 => {
            // AppendAudioOutBuffer(tag, buffer_addr, data_size)
            if let Some((_, p)) = buf.read_cmif_request() {
                if p.len() >= 24 {
                    let tag = u64::from_le_bytes(p[0..8].try_into().unwrap());
                    let data_addr = u64::from_le_bytes(p[8..16].try_into().unwrap());
                    let data_size = u64::from_le_bytes(p[16..24].try_into().unwrap()) as usize;
                    let mut pcm = vec![0u8; data_size.min(0x40000)];
                    if mem.read(data_addr, &mut pcm).is_ok() {
                        audout.append_buffer(tag, &pcm);
                    }
                }
            }
            buf.write_cmif_response(ResultCode::OK, &[]);
        }
        _ => {
            buf.write_cmif_response(ResultCode::OK, &[]);
        }
    }
}

pub fn handle_misc_service(service_name: &str, cmd_id: u32, buf: &mut NxIpcBuffer) {
    match (service_name, cmd_id) {
        ("time:u", 0) => {
            // GetStandardUserSystemClock -> OK
            buf.write_cmif_response(ResultCode::OK, &[]);
        }
        ("time:u", 100 | 300) => {
            // GetCurrentTime -> u64 posix seconds
            buf.write_cmif_response(ResultCode::OK, &1_700_000_000u64.to_le_bytes());
        }
        ("set", 0) => {
            // GetLanguageCode -> "en-US\0\0\0"
            buf.write_cmif_response(ResultCode::OK, b"en-US\0\0\0");
        }
        _ => {
            buf.write_cmif_response(ResultCode::OK, &[]);
        }
    }
}
