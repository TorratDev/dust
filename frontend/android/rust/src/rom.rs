use dust_core::{
    ds_slot::rom::{self, Contents},
    utils::{mem_prelude::*, zeroed_box},
    Model,
};
use std::{any::Any, fs::File, io, sync::Arc};

#[cfg(unix)]
use std::os::unix::fs::FileExt;
#[cfg(unix)]
use std::os::unix::io::FromRawFd;

/// Zero-heap-copy DS ROM backed by an open file descriptor (`pread64` on Unix/Android).
/// Even 512 MB `.nds` ROMs use <64 KB of heap memory, preventing LMK kills on 2–4 GB phones.
pub struct FdRom {
    file: File,
    len: u64,
    game_code: u32,
    header_bytes: Box<Bytes<0x170>>,
    secure_area_start: u32,
    secure_area_end: u64,
    secure_area: Option<Option<Box<Bytes<0x800>>>>,
    dldi_area_start: u32,
    dldi_area_end: u64,
    dldi_area: Option<Option<BoxedByteSlice>>,
}

#[derive(Debug)]
pub enum RomError {
    InvalidFileSize(u64),
    Io(io::Error),
}

impl From<io::Error> for RomError {
    fn from(value: io::Error) -> Self {
        RomError::Io(value)
    }
}

impl FdRom {
    #[cfg(unix)]
    pub fn from_raw_fd(raw_fd: i32, model: Model) -> Result<Self, RomError> {
        let file = unsafe { File::from_raw_fd(raw_fd) };
        Self::from_file(file, model)
    }

    pub fn from_file(file: File, model: Model) -> Result<Self, RomError> {
        let len = file.metadata()?.len();
        if !rom::is_valid_size(len.next_power_of_two(), model) {
            return Err(RomError::InvalidFileSize(len));
        }

        let mut header_bytes = zeroed_box::<Bytes<0x170>>();
        Self::read_exact_at_file(&file, &mut **header_bytes, 0)?;

        let game_code = header_bytes.read_le::<u32>(0x0C);
        let secure_area_start = header_bytes.read_le::<u32>(0x20);

        Ok(FdRom {
            file,
            len,
            game_code,
            header_bytes,
            secure_area_start,
            secure_area_end: secure_area_start as u64 + 0x800,
            secure_area: None,
            dldi_area_start: 0,
            dldi_area_end: 0,
            dldi_area: None,
        })
    }

    #[cfg(unix)]
    fn read_exact_at_file(file: &File, buf: &mut [u8], offset: u64) -> io::Result<()> {
        file.read_exact_at(buf, offset)
    }

    #[cfg(not(unix))]
    fn read_exact_at_file(_file: &File, _buf: &mut [u8], _offset: u64) -> io::Result<()> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "FdRom random access requires Unix pread",
        ))
    }
}

impl Contents for FdRom {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn len(&self) -> u64 {
        self.len.next_power_of_two()
    }

    fn game_code(&self) -> u32 {
        self.game_code
    }

    fn secure_area_mut(&mut self) -> Option<&mut [u8]> {
        self.secure_area
            .get_or_insert_with(|| {
                let mut buf = zeroed_box::<Bytes<0x800>>();
                Self::read_exact_at_file(&self.file, &mut **buf, self.secure_area_start as u64)
                    .ok()
                    .map(|_| buf)
            })
            .as_mut()
            .map(|bytes| bytes.as_mut_slice())
    }

    fn dldi_area_mut(&mut self, addr: u32, len: usize) -> Option<&mut [u8]> {
        self.dldi_area
            .get_or_insert_with(|| {
                self.dldi_area_start = addr;
                self.dldi_area_end = (addr as u64) + len as u64;
                let mut buf = BoxedByteSlice::new_zeroed(len);
                Self::read_exact_at_file(&self.file, &mut buf, self.dldi_area_start as u64)
                    .ok()
                    .map(|_| buf)
            })
            .as_mut()
            .map(|dldi_area| &mut **dldi_area)
    }

    fn read_header(&self, output: &mut Bytes<0x170>) {
        output.copy_from_slice(&**self.header_bytes);
    }

    fn read_slice(&self, addr: u32, output: &mut [u8]) {
        let read_len = (output.len() as u64).min(self.len.saturating_sub(addr as u64)) as usize;
        output[read_len..].fill(0);
        if read_len > 0 {
            if let Err(err) = Self::read_exact_at_file(&self.file, &mut output[..read_len], addr as u64) {
                log::error!("FdRom read error at 0x{addr:08X}: {err}");
                output[..read_len].fill(0);
            }
        }

        macro_rules! apply_overlay {
            ($bytes: expr, $start: expr, $end: expr) => {
                if let Some(Some(bytes)) = $bytes {
                    if (addr as u64) < $end && addr as u64 + output.len() as u64 > $start as u64 {
                        let (start_src_i, start_dst_i) = if addr < $start {
                            (0, ($start - addr) as usize)
                        } else {
                            ((addr - $start) as usize, 0)
                        };
                        let len = output
                            .len()
                            .min(($end - $start as u64) as usize - start_src_i);
                        output[start_dst_i..start_dst_i + len]
                            .copy_from_slice(&bytes[start_src_i..start_src_i + len]);
                    }
                }
            };
        }
        apply_overlay!(
            &self.secure_area,
            self.secure_area_start,
            self.secure_area_end
        );
        apply_overlay!(&self.dldi_area, self.dldi_area_start, self.dldi_area_end);
    }
}

pub struct ArcFdRom(pub Arc<FdRom>);

impl Contents for ArcFdRom {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn len(&self) -> u64 {
        self.0.len()
    }

    fn game_code(&self) -> u32 {
        self.0.game_code()
    }

    fn secure_area_mut(&mut self) -> Option<&mut [u8]> {
        Arc::get_mut(&mut self.0)?.secure_area_mut()
    }

    fn dldi_area_mut(&mut self, addr: u32, len: usize) -> Option<&mut [u8]> {
        Arc::get_mut(&mut self.0)?.dldi_area_mut(addr, len)
    }

    fn read_header(&self, output: &mut Bytes<0x170>) {
        self.0.read_header(output);
    }

    fn read_slice(&self, addr: u32, output: &mut [u8]) {
        self.0.read_slice(addr, output);
    }
}

impl From<FdRom> for Box<dyn Contents> {
    fn from(rom: FdRom) -> Self {
        Box::new(ArcFdRom(Arc::new(rom)))
    }
}
