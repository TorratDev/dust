//! 3DS `fs:USER` archive management: RomFS, SaveData, ExtData, and SDMC.

use crate::loader::RomFs;
use horizon_hle::ResultCode;
use std::collections::HashMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ArchiveId {
    RomFs = 0x0000_0003,
    SaveData = 0x0000_0004,
    ExtData = 0x0000_0006,
    Sdmc = 0x0000_0009,
    SystemSaveData = 0x0000_0007,
}

impl ArchiveId {
    pub fn from_raw(id: u32) -> Option<Self> {
        match id {
            0x0000_0003 => Some(Self::RomFs),
            0x0000_0004 => Some(Self::SaveData),
            0x0000_0006 => Some(Self::ExtData),
            0x0000_0007 => Some(Self::SystemSaveData),
            0x0000_0009 => Some(Self::Sdmc),
            _ => None,
        }
    }

    pub const fn dir_name(self) -> &'static str {
        match self {
            Self::RomFs => "romfs",
            Self::SaveData => "savedata",
            Self::ExtData => "extdata",
            Self::SystemSaveData => "syssave",
            Self::Sdmc => "sdmc",
        }
    }
}

#[derive(Clone, Debug)]
pub enum OpenFileKind {
    RomFs { path: String, offset: u64 },
    MemFile { archive: ArchiveId, path: String },
    HostFile { path: PathBuf },
}

#[derive(Clone, Debug)]
pub struct OpenFile {
    pub kind: OpenFileKind,
}

#[derive(Clone, Debug)]
pub struct DirEntryInfo {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
}

#[derive(Clone, Debug)]
pub struct OpenDir {
    pub entries: Vec<DirEntryInfo>,
    pub cursor: usize,
}

pub struct FsState {
    pub title_id: u64,
    pub romfs: Option<RomFs>,
    pub save_root: Option<PathBuf>,
    mem_files: HashMap<(u32, String), Vec<u8>>,
    next_id: u32,
    pub files: HashMap<u32, OpenFile>,
    pub dirs: HashMap<u32, OpenDir>,
}

impl FsState {
    pub fn new(title_id: u64, romfs: Option<RomFs>, save_root: Option<PathBuf>) -> Self {
        if let Some(root) = &save_root {
            for arch in [ArchiveId::SaveData, ArchiveId::ExtData, ArchiveId::Sdmc] {
                let dir = root.join(format!("{title_id:016x}")).join(arch.dir_name());
                let _ = fs::create_dir_all(&dir);
            }
        }
        FsState {
            title_id,
            romfs,
            save_root,
            mem_files: HashMap::new(),
            next_id: 1,
            files: HashMap::new(),
            dirs: HashMap::new(),
        }
    }

    fn sanitize_rel_path(path: &str) -> Result<String, ResultCode> {
        let mut parts = Vec::new();
        for comp in Path::new(path.trim_start_matches('/')).components() {
            match comp {
                Component::Normal(s) => parts.push(s.to_string_lossy().into_owned()),
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    return Err(ResultCode(0xE0E0_46BE));
                }
            }
        }
        Ok(format!("/{}", parts.join("/")))
    }

    fn host_path(&self, archive: ArchiveId, rel: &str) -> Option<PathBuf> {
        let root = self.save_root.as_ref()?;
        let base = root.join(format!("{:016x}", self.title_id)).join(archive.dir_name());
        let trimmed = rel.trim_start_matches('/');
        if trimmed.is_empty() {
            Some(base)
        } else {
            Some(base.join(trimmed))
        }
    }

    pub fn open_file(
        &mut self,
        archive: ArchiveId,
        raw_path: &str,
        create_if_missing: bool,
    ) -> Result<u32, ResultCode> {
        let rel = Self::sanitize_rel_path(raw_path)?;
        let id = self.next_id;
        self.next_id += 1;

        if archive == ArchiveId::RomFs {
            let Some(rfs) = &self.romfs else {
                return Err(ResultCode(0xC880_4470));
            };
            if rfs.file_size(&rel).is_none() {
                return Err(ResultCode(0xC880_4470));
            }
            self.files.insert(
                id,
                OpenFile {
                    kind: OpenFileKind::RomFs { path: rel, offset: 0 },
                },
            );
            return Ok(id);
        }

        if let Some(hp) = self.host_path(archive, &rel) {
            if !hp.exists() {
                if create_if_missing {
                    if let Some(parent) = hp.parent() {
                        let _ = fs::create_dir_all(parent);
                    }
                    fs::write(&hp, []).map_err(|_| ResultCode(0xC880_4470))?;
                } else {
                    return Err(ResultCode(0xC880_4470));
                }
            }
            self.files.insert(
                id,
                OpenFile {
                    kind: OpenFileKind::HostFile { path: hp },
                },
            );
            Ok(id)
        } else {
            let key = (archive as u32, rel.clone());
            if let std::collections::hash_map::Entry::Vacant(e) = self.mem_files.entry(key) {
                if create_if_missing {
                    e.insert(Vec::new());
                } else {
                    return Err(ResultCode(0xC880_4470));
                }
            }
            self.files.insert(
                id,
                OpenFile {
                    kind: OpenFileKind::MemFile { archive, path: rel },
                },
            );
            Ok(id)
        }
    }

    pub fn read_file(&self, file_id: u32, offset: u64, len: usize) -> Result<Vec<u8>, ResultCode> {
        let f = self.files.get(&file_id).ok_or(ResultCode::ERR_INVALID_HANDLE)?;
        match &f.kind {
            OpenFileKind::RomFs { path, .. } => {
                let rfs = self.romfs.as_ref().ok_or(ResultCode(0xC880_4470))?;
                Ok(rfs.read_range(path, offset, len).unwrap_or_default())
            }
            OpenFileKind::MemFile { archive, path } => {
                let data = self
                    .mem_files
                    .get(&(*archive as u32, path.clone()))
                    .ok_or(ResultCode(0xC880_4470))?;
                let start = (offset as usize).min(data.len());
                let end = (start + len).min(data.len());
                Ok(data[start..end].to_vec())
            }
            OpenFileKind::HostFile { path } => {
                let data = fs::read(path).map_err(|_| ResultCode(0xC880_4470))?;
                let start = (offset as usize).min(data.len());
                let end = (start + len).min(data.len());
                Ok(data[start..end].to_vec())
            }
        }
    }

    pub fn write_file(&mut self, file_id: u32, offset: u64, data: &[u8]) -> Result<usize, ResultCode> {
        let f = self
            .files
            .get(&file_id)
            .ok_or(ResultCode::ERR_INVALID_HANDLE)?
            .clone();
        match f.kind {
            OpenFileKind::RomFs { .. } => Err(ResultCode(0xE0E0_46BE)),
            OpenFileKind::MemFile { archive, path } => {
                let buf = self
                    .mem_files
                    .entry((archive as u32, path))
                    .or_default();
                let start = offset as usize;
                if start + data.len() > buf.len() {
                    buf.resize(start + data.len(), 0);
                }
                buf[start..start + data.len()].copy_from_slice(data);
                Ok(data.len())
            }
            OpenFileKind::HostFile { path } => {
                let mut buf = fs::read(&path).unwrap_or_default();
                let start = offset as usize;
                if start + data.len() > buf.len() {
                    buf.resize(start + data.len(), 0);
                }
                buf[start..start + data.len()].copy_from_slice(data);
                fs::write(&path, &buf).map_err(|_| ResultCode(0xC880_4470))?;
                Ok(data.len())
            }
        }
    }

    pub fn file_size(&self, file_id: u32) -> Result<u64, ResultCode> {
        let f = self.files.get(&file_id).ok_or(ResultCode::ERR_INVALID_HANDLE)?;
        match &f.kind {
            OpenFileKind::RomFs { path, .. } => {
                let rfs = self.romfs.as_ref().ok_or(ResultCode(0xC880_4470))?;
                Ok(rfs.file_size(path).unwrap_or(0))
            }
            OpenFileKind::MemFile { archive, path } => Ok(self
                .mem_files
                .get(&(*archive as u32, path.clone()))
                .map_or(0, |v| v.len() as u64)),
            OpenFileKind::HostFile { path } => {
                Ok(fs::metadata(path).map_or(0, |m| m.len()))
            }
        }
    }

    pub fn delete_file(&mut self, archive: ArchiveId, raw_path: &str) -> Result<(), ResultCode> {
        if archive == ArchiveId::RomFs {
            return Err(ResultCode(0xE0E0_46BE));
        }
        let rel = Self::sanitize_rel_path(raw_path)?;
        if let Some(hp) = self.host_path(archive, &rel) {
            let _ = fs::remove_file(hp);
        } else {
            self.mem_files.remove(&(archive as u32, rel));
        }
        Ok(())
    }

    pub fn open_dir(&mut self, archive: ArchiveId, raw_path: &str) -> Result<u32, ResultCode> {
        let rel = Self::sanitize_rel_path(raw_path)?;
        let entries = if archive == ArchiveId::RomFs {
            let rfs = self.romfs.as_ref().ok_or(ResultCode(0xC880_4470))?;
            rfs.list_dir(&rel)
                .ok_or(ResultCode(0xC880_4470))?
                .into_iter()
                .map(|e| DirEntryInfo {
                    name: e.name,
                    is_dir: e.is_dir,
                    size: e.size,
                })
                .collect()
        } else if let Some(hp) = self.host_path(archive, &rel) {
            let mut out = Vec::new();
            if let Ok(rd) = fs::read_dir(hp) {
                for ent in rd.flatten() {
                    let meta = ent.metadata().ok();
                    out.push(DirEntryInfo {
                        name: ent.file_name().to_string_lossy().into_owned(),
                        is_dir: meta.as_ref().is_some_and(|m| m.is_dir()),
                        size: meta.as_ref().map_or(0, |m| m.len()),
                    });
                }
            }
            out
        } else {
            Vec::new()
        };
        let id = self.next_id;
        self.next_id += 1;
        self.dirs.insert(id, OpenDir { entries, cursor: 0 });
        Ok(id)
    }

    pub fn close_file(&mut self, file_id: u32) {
        self.files.remove(&file_id);
    }

    pub fn close_dir(&mut self, dir_id: u32) {
        self.dirs.remove(&dir_id);
    }
}
