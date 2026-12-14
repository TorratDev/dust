//! `fs:USER` IPC service and File/Directory sub-session handlers.

use crate::hle::fs::{ArchiveId, FsState};
use horizon_hle::{CtrIpcBuffer, ResultCode, VirtualMemory};

pub struct FsUserService;

impl FsUserService {
    pub fn handle(
        buf: &mut CtrIpcBuffer,
        mem: &mut VirtualMemory,
        fs: &mut FsState,
        alloc_handle: &mut dyn FnMut(bool, u32) -> u32,
    ) -> ResultCode {
        let cmd = buf.header().command_id();
        let params = buf.read_normal_params().to_vec();
        let trans = buf.read_translate_params().to_vec();

        match cmd {
            // Initialize / InitializeWithSdkVersion
            0x0801 | 0x0861 => {
                buf.write_reply(cmd, ResultCode::OK, &[], &[]);
                ResultCode::OK
            }
            // OpenFileDirectly (0x0803) or OpenFile (0x0802)
            0x0802 | 0x0803 => {
                let (archive_id, path_type, path_size, open_flags, path_ptr) = if cmd == 0x0803 {
                    (
                        params.get(1).copied().unwrap_or(0),
                        params.get(5).copied().unwrap_or(1),
                        params.get(6).copied().unwrap_or(0) as usize,
                        params.get(7).copied().unwrap_or(1),
                        trans.get(3).or_else(|| trans.get(1)).copied().unwrap_or(0),
                    )
                } else {
                    (
                        params.get(1).copied().unwrap_or(0),
                        params.get(3).copied().unwrap_or(1),
                        params.get(4).copied().unwrap_or(0) as usize,
                        params.get(5).copied().unwrap_or(1),
                        trans.get(1).copied().unwrap_or(0),
                    )
                };

                let Some(archive) = ArchiveId::from_raw(archive_id) else {
                    let err = ResultCode(0xC880_4470);
                    buf.write_reply(cmd, err, &[], &[]);
                    return err;
                };
                let path = read_fs_path(mem, path_ptr, path_type, path_size);
                let create = (open_flags & 4) != 0 || (open_flags & 2) != 0;
                match fs.open_file(archive, &path, create) {
                    Ok(fid) => {
                        let handle = alloc_handle(false, fid);
                        buf.write_reply(cmd, ResultCode::OK, &[], &[0x10, handle]);
                        ResultCode::OK
                    }
                    Err(err) => {
                        buf.write_reply(cmd, err, &[], &[]);
                        err
                    }
                }
            }
            // DeleteFile
            0x0804 => {
                let archive_id = params.get(1).copied().unwrap_or(0);
                let path_type = params.get(2).copied().unwrap_or(1);
                let path_size = params.get(3).copied().unwrap_or(0) as usize;
                let path_ptr = trans.get(1).copied().unwrap_or(0);
                if let Some(archive) = ArchiveId::from_raw(archive_id) {
                    let path = read_fs_path(mem, path_ptr, path_type, path_size);
                    let _ = fs.delete_file(archive, &path);
                }
                buf.write_reply(cmd, ResultCode::OK, &[], &[]);
                ResultCode::OK
            }
            // OpenDirectory
            0x080B => {
                let archive_id = params.get(1).copied().unwrap_or(0);
                let path_type = params.get(2).copied().unwrap_or(1);
                let path_size = params.get(3).copied().unwrap_or(0) as usize;
                let path_ptr = trans.get(1).copied().unwrap_or(0);
                let Some(archive) = ArchiveId::from_raw(archive_id) else {
                    let err = ResultCode(0xC880_4470);
                    buf.write_reply(cmd, err, &[], &[]);
                    return err;
                };
                let path = read_fs_path(mem, path_ptr, path_type, path_size);
                match fs.open_dir(archive, &path) {
                    Ok(did) => {
                        let handle = alloc_handle(true, did);
                        buf.write_reply(cmd, ResultCode::OK, &[], &[0x10, handle]);
                        ResultCode::OK
                    }
                    Err(err) => {
                        buf.write_reply(cmd, err, &[], &[]);
                        err
                    }
                }
            }
            // OpenArchive (0x080C) -> returns handle-like 64-bit archive id = archive_id
            0x080C => {
                let archive_id = params.first().copied().unwrap_or(0);
                buf.write_reply(cmd, ResultCode::OK, &[archive_id, 0], &[]);
                ResultCode::OK
            }
            // CloseArchive (0x080E) / ControlArchive (0x080D) / SetPriority (0x0862)
            0x080D | 0x080E | 0x0862 => {
                buf.write_reply(cmd, ResultCode::OK, &[], &[]);
                ResultCode::OK
            }
            _ => {
                buf.write_reply(cmd, ResultCode::OK, &[], &[]);
                ResultCode::OK
            }
        }
    }

    pub fn handle_file(
        file_id: u32,
        buf: &mut CtrIpcBuffer,
        mem: &mut VirtualMemory,
        fs: &mut FsState,
    ) -> ResultCode {
        let cmd = buf.header().command_id();
        let params = buf.read_normal_params().to_vec();
        let trans = buf.read_translate_params().to_vec();

        match cmd {
            // Read
            0x0802 => {
                let off_lo = params.first().copied().unwrap_or(0) as u64;
                let off_hi = params.get(1).copied().unwrap_or(0) as u64;
                let offset = off_lo | (off_hi << 32);
                let len = params.get(2).copied().unwrap_or(0) as usize;
                let ptr = trans.get(1).copied().unwrap_or(0);
                match fs.read_file(file_id, offset, len) {
                    Ok(data) => {
                        if ptr != 0 && !data.is_empty() {
                            let _ = mem.write(ptr as u64, &data);
                        }
                        buf.write_reply(cmd, ResultCode::OK, &[data.len() as u32], &[]);
                        ResultCode::OK
                    }
                    Err(err) => {
                        buf.write_reply(cmd, err, &[], &[]);
                        err
                    }
                }
            }
            // Write
            0x0803 => {
                let off_lo = params.first().copied().unwrap_or(0) as u64;
                let off_hi = params.get(1).copied().unwrap_or(0) as u64;
                let offset = off_lo | (off_hi << 32);
                let len = params.get(2).copied().unwrap_or(0) as usize;
                let ptr = trans.get(1).copied().unwrap_or(0);
                let mut data = vec![0u8; len.min(16 * 1024 * 1024)];
                if ptr != 0 && !data.is_empty() {
                    let _ = mem.read(ptr as u64, &mut data);
                }
                match fs.write_file(file_id, offset, &data) {
                    Ok(written) => {
                        buf.write_reply(cmd, ResultCode::OK, &[written as u32], &[]);
                        ResultCode::OK
                    }
                    Err(err) => {
                        buf.write_reply(cmd, err, &[], &[]);
                        err
                    }
                }
            }
            // GetSize
            0x0804 => match fs.file_size(file_id) {
                Ok(sz) => {
                    buf.write_reply(cmd, ResultCode::OK, &[sz as u32, (sz >> 32) as u32], &[]);
                    ResultCode::OK
                }
                Err(err) => {
                    buf.write_reply(cmd, err, &[], &[]);
                    err
                }
            },
            // Close
            0x0808 | 0x0809 => {
                if cmd == 0x0808 {
                    fs.close_file(file_id);
                }
                buf.write_reply(cmd, ResultCode::OK, &[], &[]);
                ResultCode::OK
            }
            _ => {
                buf.write_reply(cmd, ResultCode::OK, &[], &[]);
                ResultCode::OK
            }
        }
    }

    pub fn handle_dir(
        dir_id: u32,
        buf: &mut CtrIpcBuffer,
        mem: &mut VirtualMemory,
        fs: &mut FsState,
    ) -> ResultCode {
        let cmd = buf.header().command_id();
        let params = buf.read_normal_params().to_vec();
        let trans = buf.read_translate_params().to_vec();

        match cmd {
            // Read
            0x0801 => {
                let max_entries = params.first().copied().unwrap_or(0) as usize;
                let out_ptr = trans.get(1).copied().unwrap_or(0);
                let mut count = 0u32;
                if let Some(dir) = fs.dirs.get_mut(&dir_id) {
                    while (count as usize) < max_entries && dir.cursor < dir.entries.len() {
                        let ent = &dir.entries[dir.cursor];
                        dir.cursor += 1;
                        if out_ptr != 0 {
                            let mut rec = [0u8; 0x228];
                            for (i, u) in ent.name.encode_utf16().take(260).enumerate() {
                                rec[i * 2..i * 2 + 2].copy_from_slice(&u.to_le_bytes());
                            }
                            rec[0x21C] = u8::from(ent.is_dir);
                            rec[0x220..0x228].copy_from_slice(&ent.size.to_le_bytes());
                            let _ = mem.write(out_ptr as u64 + (count as u64) * 0x228, &rec);
                        }
                        count += 1;
                    }
                }
                buf.write_reply(cmd, ResultCode::OK, &[count], &[]);
                ResultCode::OK
            }
            // Close
            0x0802 => {
                fs.close_dir(dir_id);
                buf.write_reply(cmd, ResultCode::OK, &[], &[]);
                ResultCode::OK
            }
            _ => {
                buf.write_reply(cmd, ResultCode::OK, &[], &[]);
                ResultCode::OK
            }
        }
    }
}

fn read_fs_path(mem: &VirtualMemory, ptr: u32, path_type: u32, size: usize) -> String {
    if ptr == 0 || size == 0 {
        return "/".to_string();
    }
    let mut raw = vec![0u8; size.min(512)];
    if mem.read(ptr as u64, &mut raw).is_err() {
        return "/".to_string();
    }
    match path_type {
        // UTF-16
        4 => {
            let units: Vec<u16> = raw
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .take_while(|&u| u != 0)
                .collect();
            String::from_utf16_lossy(&units)
        }
        // ASCII / Empty
        _ => {
            let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
            let s = String::from_utf8_lossy(&raw[..end]).into_owned();
            if s.is_empty() {
                "/".to_string()
            } else {
                s
            }
        }
    }
}
