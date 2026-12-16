//! `sm:` (Service Manager) HLE handler.

use horizon_hle::{NxIpcBuffer, ResultCode};

pub fn handle_sm(cmd_id: u32, buf: &mut NxIpcBuffer, service_names: &[&str]) -> (ResultCode, Option<String>) {
    match cmd_id {
        0 => {
            // RegisterClient
            buf.write_cmif_response(ResultCode::OK, &[]);
            (ResultCode::OK, None)
        }
        1 => {
            // GetService: 8-byte ASCII service name
            let name = buf
                .read_cmif_request()
                .map(|(_, payload)| {
                    let raw = &payload[..payload.len().min(8)];
                    let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
                    String::from_utf8_lossy(&raw[..end]).into_owned()
                })
                .unwrap_or_default();
            let _known = service_names.iter().any(|&s| s == name);
            buf.write_cmif_response(ResultCode::OK, &[]);
            (ResultCode::OK, Some(name))
        }
        2 | 3 => {
            // RegisterService / UnregisterService
            buf.write_cmif_response(ResultCode::OK, &[]);
            (ResultCode::OK, None)
        }
        _ => {
            buf.write_cmif_response(ResultCode::OK, &[]);
            (ResultCode::OK, None)
        }
    }
}
