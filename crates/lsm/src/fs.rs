use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use crate::{Error, File};

/// docs/spec/storage/lsm.yaml, Filed
pub struct FsIo {
    names: Arc<Names>,
}

/// docs/spec/storage/lsm.yaml, Filed
struct Names {
    dir: PathBuf,
    owed: AtomicBool,
}

/// docs/spec/storage/lsm.yaml, Filed
struct FsFile {
    name: String,
    file: OnceLock<fs::File>,
    names: Arc<Names>,
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn failed(name: &str, error: &std::io::Error) -> Error {
    Error::Io {
        file: name.to_owned(),
        detail: error.to_string(),
    }
}

impl FsIo {
    /// docs/spec/storage/lsm.yaml, Filed
    pub fn open(dir: impl Into<PathBuf>) -> Result<Self, Error> {
        let dir = dir.into();
        let made = !dir.exists();
        fs::create_dir_all(&dir).map_err(|error| failed(&dir.to_string_lossy(), &error))?;
        if made {
            let parent = dir
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            sync_dir(parent)?;
        }
        Ok(Self {
            names: Arc::new(Names {
                dir,
                owed: AtomicBool::new(false),
            }),
        })
    }

    /// docs/spec/storage/lsm.yaml, Filed
    pub fn files(&self, names: &[&str]) -> Result<Vec<Arc<dyn File>>, Error> {
        let mut created = false;
        let files = names
            .iter()
            .map(|name| {
                let file = FsFile {
                    name: (*name).to_owned(),
                    file: OnceLock::new(),
                    names: Arc::clone(&self.names),
                };
                match fs::metadata(self.names.dir.join(name)) {
                    Ok(held) => {
                        self.names.owed.store(true, Ordering::Relaxed);
                        if held.len() != 0 {
                            file.hold(false)?;
                        }
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        created = true;
                        file.hold(true)?;
                    }
                    Err(error) => return Err(failed(name, &error)),
                }
                Ok(Arc::new(file) as Arc<dyn File>)
            })
            .collect::<Result<Vec<_>, _>>()?;
        // docs/spec/storage/durability.md, Names
        if created {
            self.names.sync()?;
        }
        Ok(files)
    }

    /// docs/spec/storage/durability.md, Names
    pub fn named(&self) {
        self.names.owed.store(false, Ordering::Relaxed);
    }
}

impl Names {
    /// docs/spec/storage/lsm.yaml, Filed
    fn sync(&self) -> Result<(), Error> {
        sync_dir(&self.dir)?;
        self.owed.store(false, Ordering::Relaxed);
        Ok(())
    }
}

fn sync_dir(dir: &Path) -> Result<(), Error> {
    cfg_select! {
        unix => {
            fs::File::open(dir)
                .and_then(|dir| barrier(&dir))
                .map_err(|_| Error::Indeterminate)?;
        }
        _ => {
            let _ = dir;
        }
    }
    Ok(())
}

impl FsFile {
    /// docs/spec/storage/lsm.yaml, Filed
    fn opened(&self) -> Result<&fs::File, Error> {
        if self.names.owed.load(Ordering::Relaxed) {
            self.names.sync()?;
        }
        if let Some(file) = self.file.get() {
            return Ok(file);
        }
        self.hold(false)
    }

    /// docs/spec/storage/lsm.yaml, Filed
    fn hold(&self, create: bool) -> Result<&fs::File, Error> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(create)
            .truncate(false)
            .open(self.names.dir.join(&self.name))
            .map_err(|error| failed(&self.name, &error))?;
        Ok(self.file.get_or_init(|| file))
    }
}

/// docs/spec/storage/lsm.yaml, Filed
fn barrier(file: &fs::File) -> std::io::Result<()> {
    cfg_select! {
        target_vendor = "apple" => {
            use std::os::fd::AsRawFd;
            // SAFETY: docs/spec/storage/lsm.yaml, Filed
            if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_BARRIERFSYNC) } == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        }
        _ => file.sync_data(),
    }
}

/// docs/spec/storage/maintenance.md, Ordered
fn writeback(file: &fs::File, at: u64, len: u64) -> std::io::Result<()> {
    cfg_select! {
        all(
            any(target_os = "linux", target_os = "android"),
            any(target_arch = "x86_64", target_arch = "aarch64"),
        ) => {
            use std::os::fd::AsRawFd;
            /// docs/spec/storage/lsm.yaml, Filed
            const SYNC_FILE_RANGE_WRITE: libc::c_uint = 2;
            let (Ok(at), Ok(len)) = (libc::off64_t::try_from(at), libc::off64_t::try_from(len))
            else {
                return Ok(());
            };
            // SAFETY: docs/spec/storage/maintenance.md, Ordered
            if unsafe {
                libc::syscall(
                    libc::SYS_sync_file_range,
                    file.as_raw_fd(),
                    at,
                    len,
                    SYNC_FILE_RANGE_WRITE,
                )
            } == -1
            {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        }
        _ => {
            let _ = (file, at, len);
            Ok(())
        }
    }
}

impl File for FsFile {
    fn read(&self, at: u64, buffer: &mut [u8]) -> Result<usize, Error> {
        let Some(file) = self.file.get() else {
            return Ok(0);
        };
        let mut read = 0;
        while read < buffer.len() {
            let offset = at + read as u64;
            #[cfg(unix)]
            let got = std::os::unix::fs::FileExt::read_at(file, &mut buffer[read..], offset);
            #[cfg(windows)]
            let got = std::os::windows::fs::FileExt::seek_read(file, &mut buffer[read..], offset);
            match got.map_err(|error| failed(&self.name, &error))? {
                0 => break,
                count => read += count,
            }
        }
        Ok(read)
    }

    fn write(&self, at: u64, bytes: &[u8]) -> Result<(), Error> {
        let file = self.opened()?;
        #[cfg(unix)]
        let written = std::os::unix::fs::FileExt::write_all_at(file, bytes, at);
        #[cfg(windows)]
        let written = {
            let mut done = 0;
            let mut result = Ok(());
            while done < bytes.len() {
                match std::os::windows::fs::FileExt::seek_write(
                    file,
                    &bytes[done..],
                    at + done as u64,
                ) {
                    Ok(count) => done += count,
                    Err(error) => {
                        result = Err(error);
                        break;
                    }
                }
            }
            result
        };
        written.map_err(|error| failed(&self.name, &error))
    }

    fn sync(&self) -> Result<(), Error> {
        let Some(file) = self.file.get() else {
            return Ok(());
        };
        file.sync_data().map_err(|error| failed(&self.name, &error))
    }

    fn order(&self) -> Result<(), Error> {
        let Some(file) = self.file.get() else {
            return Ok(());
        };
        barrier(file).map_err(|error| failed(&self.name, &error))
    }

    fn start(&self, at: u64, len: u64) -> Result<(), Error> {
        let Some(file) = self.file.get() else {
            return Ok(());
        };
        writeback(file, at, len).map_err(|error| failed(&self.name, &error))
    }

    fn size(&self) -> Result<u64, Error> {
        let Some(file) = self.file.get() else {
            return Ok(0);
        };
        Ok(file
            .metadata()
            .map_err(|error| failed(&self.name, &error))?
            .len())
    }

    fn truncate(&self, size: u64) -> Result<(), Error> {
        if size == 0 && self.file.get().is_none() {
            return Ok(());
        }
        self.opened()?
            .set_len(size)
            .map_err(|error| failed(&self.name, &error))
    }
}
