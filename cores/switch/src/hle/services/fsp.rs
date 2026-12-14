//! `fsp-srv` filesystem service HLE (RomFS & host save root).

use crate::loader::romfs::RomFs;
use horizon_hle::{NxIpcBuffer, ResultCode};
use std::path::PathBuf;

pub struct FspState {
    pub romfs: Option<RomFs>,
    pub save_root: Option<PathBuf>,
}

impl FspState {
    pub fn new(romfs: Option<RomFs>, save_root: Option<PathBuf>) -> Self {
        FspState { romfs, save_root }
    }

    pub fn handle(&mut self, cmd_id: u32, buf: &mut NxIpcBuffer) {
        match cmd_id {
            1 => {
                // SetCurrentProcess
                buf.write_cmif_response(ResultCode::OK, &[]);
            }
            18 | 51 | 200 => {
                // OpenSdCardFileSystem / OpenSaveDataFileSystem / OpenDataStorageByCurrentProcess
                buf.write_cmif_response(ResultCode::OK, &[]);
            }
            _ => {
                buf.write_cmif_response(ResultCode::OK, &[]);
            }
        }
    }
}
