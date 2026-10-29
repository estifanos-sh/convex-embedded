use std::fs::{self, OpenOptions};
use std::path::PathBuf;
use std::sync::Arc;

use crate::{Error, File, Io};

/// The engine's files as files of one directory.
pub struct FsIo {
    dir: PathBuf,
}

struct FsFile {
    name: String,
    file: fs::File,
}

#[cold]
#[inline(never)]
fn failed(name: &str, error: &std::io::Error) -> Error {
    Error::Io {
        file: name.to_owned(),
        detail: error.to_string(),
    }
}

impl FsIo {
    /// The files of `dir`, which is created when absent.
    pub fn open(dir: impl Into<PathBuf>) -> Result<Self, Error> {
        let dir = dir.into();
        fs::create_dir_all(&dir).map_err(|error| failed(&dir.to_string_lossy(), &error))?;
        Ok(Self { dir })
    }
}

impl FsIo {
    /// The files `names`, each created when absent, their names made durable by one sync of the
    /// directory: a store's first open creates its whole pool at once.
    pub fn files(&self, names: &[&str]) -> Result<Vec<Arc<dyn File>>, Error> {
        let mut created = false;
        let files = names
            .iter()
            .map(|name| {
                created |= !self.has(name)?;
                self.file(name)
            })
            .collect::<Result<Vec<_>, _>>()?;
        // A new file's name is durable only once its directory syncs; a manifest can name a
        // segment only after that segment's sync, which would otherwise not cover its name.
        if created {
            self.names_sync()?;
        }
        Ok(files)
    }

    /// Orders the names of every file of the directory before every later write, as a sync
    /// orders a file's bytes: one barrier of the directory.
    pub fn names_sync(&self) -> Result<(), Error> {
        #[cfg(feature = "bench")]
        crate::counted::DIRECTORY.synced();
        #[cfg(unix)]
        fs::File::open(&self.dir)
            .and_then(|dir| barrier(&dir))
            .map_err(|_| Error::Indeterminate)?;
        Ok(())
    }

    fn file(&self, name: &str) -> Result<Arc<dyn File>, Error> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.dir.join(name))
            .map_err(|error| failed(name, &error))?;
        #[cfg(feature = "bench")]
        crate::counted::DIRECTORY.opened();
        Ok(Arc::new(FsFile {
            name: name.to_owned(),
            file,
        }))
    }
}

impl Io for FsIo {
    fn open(&self, name: &str) -> Result<Arc<dyn File>, Error> {
        self.files(&[name])?
            .pop()
            .ok_or_else(|| failed(name, &std::io::ErrorKind::NotFound.into()))
    }

    fn delete(&self, name: &str) -> Result<(), Error> {
        match fs::remove_file(self.dir.join(name)) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(failed(name, &error)),
            _ => Ok(()),
        }
    }

    fn names(&self) -> Result<Vec<String>, Error> {
        std::fs::read_dir(&self.dir)
            .map_err(|error| failed(&self.dir.to_string_lossy(), &error))?
            .map(|entry| {
                let entry = entry.map_err(|error| failed(&self.dir.to_string_lossy(), &error))?;
                Ok(entry.file_name().to_string_lossy().into_owned())
            })
            .collect()
    }

    fn has(&self, name: &str) -> Result<bool, Error> {
        self.dir
            .join(name)
            .try_exists()
            .map_err(|error| failed(name, &error))
    }
}

/// Orders `file`'s writes before every later one. On Apple, where a sync is `F_FULLFSYNC`, a whole
/// device cache flush, it is `F_BARRIERFSYNC`: the file's writes go to the device ordered before
/// every later one, and the next full sync of any file makes them durable. Elsewhere the sync a
/// fence makes (`sync_data`, which keeps the file's length with its data).
#[cfg(target_vendor = "apple")]
fn barrier(file: &fs::File) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    // SAFETY: `fcntl` with `F_BARRIERFSYNC` reads only the descriptor, which `file` holds open
    // for the call.
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_BARRIERFSYNC) } == -1 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(target_vendor = "apple"))]
fn barrier(file: &fs::File) -> std::io::Result<()> {
    file.sync_data()
}

impl File for FsFile {
    fn read(&self, at: u64, buffer: &mut [u8]) -> Result<usize, Error> {
        let mut read = 0;
        while read < buffer.len() {
            let offset = at + read as u64;
            #[cfg(unix)]
            let got = std::os::unix::fs::FileExt::read_at(&self.file, &mut buffer[read..], offset);
            #[cfg(windows)]
            let got =
                std::os::windows::fs::FileExt::seek_read(&self.file, &mut buffer[read..], offset);
            match got.map_err(|error| failed(&self.name, &error))? {
                0 => break,
                count => read += count,
            }
        }
        Ok(read)
    }

    fn write(&self, at: u64, bytes: &[u8]) -> Result<(), Error> {
        #[cfg(unix)]
        let written = std::os::unix::fs::FileExt::write_all_at(&self.file, bytes, at);
        #[cfg(windows)]
        let written = {
            let mut done = 0;
            let mut result = Ok(());
            while done < bytes.len() {
                match std::os::windows::fs::FileExt::seek_write(
                    &self.file,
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
        self.file
            .sync_data()
            .map_err(|error| failed(&self.name, &error))
    }

    fn order(&self) -> Result<(), Error> {
        barrier(&self.file).map_err(|error| failed(&self.name, &error))
    }

    fn size(&self) -> Result<u64, Error> {
        Ok(self
            .file
            .metadata()
            .map_err(|error| failed(&self.name, &error))?
            .len())
    }

    fn truncate(&self, size: u64) -> Result<(), Error> {
        self.file
            .set_len(size)
            .map_err(|error| failed(&self.name, &error))
    }
}
