//! Placing a pack: copying the files a build put where nothing maps them (an Android package's
//! assets, compressed or not, an application bundle, the bytes a JavaScript bundle carries) into a
//! directory of the device's own, where [`Folder`](crate::Folder) maps them. A section is hashed
//! as it is copied and refused unless it is the one the manifest names, so it is verified once,
//! here, and trusted by its digest-named file from then on (`docs/laws/engine.md`, "Pack"). The
//! manifest is written last, so a directory holding it holds every section it names.

use std::fs::File;
use std::io::{ErrorKind, Read, Write as _};
use std::path::{Path, PathBuf};

use sha2::{Digest as _, Sha256};

use crate::{Digest, Error, Manifest, Section};

/// The manifest's file name, in a build's output and in a placed directory.
const MANIFEST: &str = "manifest";

/// The suffix of a file being written, renamed away once whole.
const PART: &str = ".part";

/// What a copy reads and writes at a time, so placing a section holds this much of it.
const CHUNK: usize = 64 * 1024;

/// Where a build put a pack's files, each read once by its name in the packer's output: the
/// `manifest` and each section's `<digest>.sec`.
pub trait Origin {
    fn open(&self, file: &str) -> Result<Box<dyn Read + '_>, Error>;
}

/// A directory of the build's files: the packer's output, or an application bundle's resources.
pub struct Directory(PathBuf);

impl Directory {
    #[must_use]
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self(dir.into())
    }
}

impl Origin for Directory {
    fn open(&self, file: &str) -> Result<Box<dyn Read + '_>, Error> {
        File::open(self.0.join(file))
            .map(|opened| Box::new(opened) as Box<dyn Read>)
            .map_err(|_| Error::Missing(file.to_owned()))
    }
}

/// A section's bytes checked as they pass: a placer feeds it every byte it copies and asks, at the
/// end, whether they were the section's.
pub struct Verify {
    hash: Sha256,
    size: u64,
}

impl Default for Verify {
    fn default() -> Self {
        Self {
            hash: Sha256::new(),
            size: 0,
        }
    }
}

impl Verify {
    pub fn update(&mut self, bytes: &[u8]) {
        self.hash.update(bytes);
        self.size += bytes.len() as u64;
    }

    /// # Errors
    /// [`Error::Malformed`] unless the bytes were `section`'s, by length and digest.
    pub fn finish(self, section: &Section) -> Result<(), Error> {
        if self.size == section.size && Digest(self.hash.finalize().into()) == section.digest {
            Ok(())
        } else {
            Err(Error::Malformed(format!("section {}", section.name())))
        }
    }
}

/// The directory a pack is placed in, which holds the manifest, its sections and nothing else.
pub struct Install {
    dir: PathBuf,
}

impl Install {
    #[must_use]
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// The placed manifest's path: the root a core installs.
    #[must_use]
    pub fn root(&self) -> PathBuf {
        self.dir.join(MANIFEST)
    }

    /// Places the pack `origin` holds, built for `engine`, and answers its manifest. A section
    /// whose file is placed already is kept, since its name is its digest and it was verified when
    /// it was placed; a directory whose manifest is `origin`'s already is left as it is. Files the
    /// manifest does not name are deleted after it is written.
    ///
    /// # Errors
    /// [`Error::Engine`] for a pack of another engine, [`Error::Missing`] for a file `origin`
    /// lacks or cannot read whole, [`Error::Malformed`] for a manifest that is none or a section
    /// that is not the one it names, [`Error::Unwritten`] when the directory refuses a write.
    pub fn place(&self, origin: &dyn Origin, engine: &Digest) -> Result<Manifest, Error> {
        let mut bytes = Vec::new();
        origin
            .open(MANIFEST)?
            .read_to_end(&mut bytes)
            .map_err(|_| Error::Missing(MANIFEST.to_owned()))?;
        let manifest = Manifest::decode(&bytes, engine)?;
        std::fs::create_dir_all(&self.dir).map_err(|error| unwritten(&self.dir, &error))?;
        if std::fs::read(self.root()).ok().as_deref() != Some(bytes.as_slice()) {
            for section in manifest.sections() {
                let file = section.file();
                if !self.dir.join(&file).exists() {
                    self.write(&file, &mut *origin.open(&file)?, Some(section))?;
                }
            }
            self.write(MANIFEST, &mut bytes.as_slice(), None)?;
        }
        self.prune(&manifest);
        Ok(manifest)
    }

    /// Copies `from` into the file `file` through a sibling renamed over it once it is whole, on
    /// disk, and, for a section, its own.
    fn write(
        &self,
        file: &str,
        from: &mut dyn Read,
        section: Option<&Section>,
    ) -> Result<(), Error> {
        let path = self.dir.join(file);
        let mut part = path.clone().into_os_string();
        part.push(PART);
        let part = PathBuf::from(part);
        let copied = Self::copy(from, &part, file, section)
            .and_then(|()| std::fs::rename(&part, &path).map_err(|error| unwritten(&path, &error)));
        if copied.is_err() {
            std::fs::remove_file(&part).ok();
        }
        copied
    }

    fn copy(
        from: &mut dyn Read,
        part: &Path,
        file: &str,
        section: Option<&Section>,
    ) -> Result<(), Error> {
        let mut out = File::create(part).map_err(|error| unwritten(part, &error))?;
        let mut verify = Verify::default();
        let mut chunk = vec![0; CHUNK];
        loop {
            let read = match from.read(&mut chunk) {
                Ok(0) => break,
                Ok(read) => read,
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(_) => return Err(Error::Missing(file.to_owned())),
            };
            let piece = chunk.get(..read).unwrap_or_default();
            verify.update(piece);
            out.write_all(piece)
                .map_err(|error| unwritten(part, &error))?;
        }
        if let Some(section) = section {
            verify.finish(section)?;
        }
        out.sync_all().map_err(|error| unwritten(part, &error))
    }

    /// Deletes every file of the directory but the manifest and the sections it names: a section
    /// of an earlier build, or a copy a process ended before it was renamed. A file that will not
    /// go stays until the next placing, since nothing reads a file no manifest names.
    fn prune(&self, manifest: &Manifest) {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let named = name.to_str().is_some_and(|name| {
                name == MANIFEST
                    || manifest
                        .sections()
                        .iter()
                        .any(|section| section.file() == name)
            });
            if !named && entry.file_type().is_ok_and(|kind| kind.is_file()) {
                std::fs::remove_file(entry.path()).ok();
            }
        }
    }
}

#[cold]
#[inline(never)]
fn unwritten(path: &Path, error: &std::io::Error) -> Error {
    Error::Unwritten(format!("{}: {error}", path.display()))
}
