use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use crate::{Error, File};

/// The engine's files as files of one directory.
pub struct FsIo {
    names: Arc<Names>,
}

/// The directory, and whether a file it holds may have a name no sync ordered: any that existed
/// when it was opened, unless the caller proved otherwise (`FsIo::named`), which a restore or a
/// run cut short may have made without the sync.
struct Names {
    dir: PathBuf,
    owed: AtomicBool,
}

/// A file of the directory. One that held no bytes is opened only by its first write, which a
/// sync of the directory's names precedes: a file that holds bytes was named durably before them,
/// so an open that writes nothing syncs no directory and opens no empty file.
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

/// A read that failed: corrupt when the device answers its bytes unreadable, which no later read
/// mends (docs/spec/storage/end.md, Corrupt), else as any failed operation.
#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn unread(name: &str, error: &std::io::Error) -> Error {
    #[cfg(unix)]
    if error.raw_os_error() == Some(libc::EIO) {
        return Error::corrupt("a file's bytes", format!("{name}: {error}"));
    }
    failed(name, error)
}

impl FsIo {
    /// The files of `dir`, which is created when absent.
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

    /// The files `names`, each created when absent, the names of those created made durable by
    /// one sync of the directory: a store's first open creates its whole pool at once.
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
        // A new file's name is durable only once its directory syncs; a manifest can name a
        // segment only after that segment's sync, which would otherwise not cover its name.
        if created {
            self.names.sync()?;
        }
        Ok(files)
    }

    /// Takes the caller's proof that every file of the directory is named by a sync that ran
    /// before the store's manifest (docs/spec/storage/durability.md, Names), so a first write
    /// syncs no names.
    pub fn named(&self) {
        self.names.owed.store(false, Ordering::Relaxed);
    }
}

impl Names {
    /// Orders the names of every file of the directory before every later write, as a sync
    /// orders a file's bytes: one barrier of the directory.
    fn sync(&self) -> Result<(), Error> {
        sync_dir(&self.dir)?;
        self.owed.store(false, Ordering::Relaxed);
        Ok(())
    }
}

fn sync_dir(dir: &Path) -> Result<(), Error> {
    #[cfg(feature = "bench")]
    crate::counted::DIRECTORY.synced();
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
    /// The file, opened by the first operation that writes it, once the names owed are ordered.
    fn opened(&self) -> Result<&fs::File, Error> {
        if self.names.owed.load(Ordering::Relaxed) {
            self.names.sync()?;
        }
        if let Some(file) = self.file.get() {
            return Ok(file);
        }
        self.hold(false)
    }

    /// Opens the file, creating it only when `create`: a file unlinked after the open is an error,
    /// never a new one whose name no sync ordered.
    fn hold(&self, create: bool) -> Result<&fs::File, Error> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(create)
            .truncate(false)
            .open(self.names.dir.join(&self.name))
            .map_err(|error| failed(&self.name, &error))?;
        #[cfg(feature = "bench")]
        crate::counted::DIRECTORY.opened();
        Ok(self.file.get_or_init(|| file))
    }
}

/// Orders `file`'s writes before every later one. On Apple, where a sync is `F_FULLFSYNC`, a whole
/// device cache flush, it is `F_BARRIERFSYNC`: the file's writes go to the device ordered before
/// every later one, and the next full sync of any file makes them durable. Elsewhere the sync a
/// fence makes (`sync_data`, which keeps the file's length with its data).
fn barrier(file: &fs::File) -> std::io::Result<()> {
    cfg_select! {
        target_vendor = "apple" => {
            use std::os::fd::AsRawFd;
            // SAFETY: `fcntl` with `F_BARRIERFSYNC` reads only the descriptor, which `file` holds
            // open for the call.
            if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_BARRIERFSYNC) } == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        }
        _ => file.sync_data(),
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
            match got.map_err(|error| unread(&self.name, &error))? {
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
