//! Placing a pack: copying the files a build put where nothing maps them (an Android package's
//! assets, compressed or not, an application bundle, a development server's URLs) into a directory
//! of the device's own, where [`crate::Folder`] maps them. Each file streams into a sibling `.part`, is
//! verified as it streams against the digest its name spells ([`Verifier`]) and only then renamed
//! to that name, so a file under a trusted name is always whole and its own
//! (docs/spec/runtime/pack/placing.yaml, Placed). The manifest is written last, so a directory holding
//! it holds every section it names.

use std::fs::File;
use std::io::{ErrorKind, Read, Write as _};
use std::path::{Path, PathBuf};

use crate::{Digest, Error, Manifest, Verifier};

/// The manifest's file name in a build's output and in a directory placed from one.
const MANIFEST: &str = "manifest";

/// The suffix of a manifest named by its digest, as every pack but the bundled one is placed.
const MANIFESTS: &str = ".manifest";

/// The suffix of a file being written, renamed away once whole and verified.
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
            .map_err(|_| Error::Incomplete(file.to_owned()))
    }
}

/// The directory a native build put a pack in, each file the caller renames read under its name
/// there (Convex's ICU data, which a package ships as `icu.dat`; a manifest a JavaScript bundle's
/// build named by its digest) and every other under its name in the packer's output.
pub struct Renamed {
    pub files: Vec<(String, String)>,
    pub rest: Box<dyn Origin + Send>,
}

impl Origin for Renamed {
    fn open(&self, file: &str) -> Result<Box<dyn Read + '_>, Error> {
        match self.files.iter().find(|(name, _)| name == file) {
            Some((_, from)) => self.rest.open(from),
            None => self.rest.open(file),
        }
    }
}

/// A file being placed: its bytes are appended as they arrive, and it is removed unless
/// [`Install::seal`] takes it.
pub struct Part {
    file: String,
    path: PathBuf,
    out: Option<File>,
    verifier: Option<Verifier>,
}

impl Part {
    /// # Errors
    /// [`Error::Unwritten`] when the directory refuses the write.
    pub fn write(&mut self, piece: &[u8]) -> Result<(), Error> {
        let Some(out) = self.out.as_mut() else {
            return Err(unwritten(&self.path, &ErrorKind::NotFound.into()));
        };
        out.write_all(piece)
            .map_err(|error| unwritten(&self.path, &error))?;
        if let Some(verifier) = self.verifier.as_mut() {
            verifier.update(piece);
        }
        Ok(())
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        if self.out.take().is_some() {
            #[expect(
                clippy::unused_result_ok,
                reason = "an unfinished part left behind is never read as whole, and the next \
                    install replaces it"
            )]
            std::fs::remove_file(&self.path).ok();
        }
    }
}

/// The directory a pack is placed in, which holds the manifest, its sections and nothing else.
pub struct Install {
    dir: PathBuf,
}

impl Install {
    /// # Errors
    /// [`Error::Unwritten`] when the directory cannot be made.
    pub fn open(dir: impl Into<PathBuf>) -> Result<Self, Error> {
        let dir = dir.into();
        std::fs::create_dir_all(&dir).map_err(|error| unwritten(&dir, &error))?;
        Ok(Self { dir })
    }

    /// The manifest's path when it was placed from a build's output: the root a core installs.
    #[must_use]
    pub fn root(&self) -> PathBuf {
        self.dir.join(MANIFEST)
    }

    /// Whether `file` is placed already: a name that spells a digest was verified when it was
    /// placed, so it is trusted as it stands.
    #[must_use]
    pub fn holds(&self, file: &str) -> bool {
        self.dir.join(file).is_file()
    }

    /// Begins placing `file`, whose name spells the digest of its bytes.
    ///
    /// # Errors
    /// [`Error::Malformed`] for a name that is no digest's, [`Error::Unwritten`] when the directory
    /// refuses the file.
    pub fn part(&self, file: &str) -> Result<Part, Error> {
        self.begin(file, Some(Verifier::new(file)?))
    }

    fn begin(&self, file: &str, verifier: Option<Verifier>) -> Result<Part, Error> {
        let mut path = self.dir.join(file).into_os_string();
        path.push(PART);
        let path = PathBuf::from(path);
        let out = File::create(&path).map_err(|error| unwritten(&path, &error))?;
        Ok(Part {
            file: file.to_owned(),
            path,
            out: Some(out),
            verifier,
        })
    }

    /// Puts `part` on disk, verifies it against the digest its name spells and renames it to that
    /// name.
    ///
    /// # Errors
    /// [`Error::Malformed`] for bytes that are not the file's, [`Error::Unwritten`] when the
    /// directory refuses the write; the part is removed either way.
    pub fn seal(&self, mut part: Part) -> Result<(), Error> {
        let Some(out) = part.out.as_ref() else {
            return Err(unwritten(&part.path, &ErrorKind::NotFound.into()));
        };
        out.sync_all()
            .map_err(|error| unwritten(&part.path, &error))?;
        if let Some(verifier) = part.verifier.take() {
            verifier.finish()?;
        }
        let path = self.dir.join(&part.file);
        std::fs::rename(&part.path, &path).map_err(|error| unwritten(&path, &error))?;
        part.out = None;
        Ok(())
    }

    /// Places the pack `origin` holds, built for `engine`, and answers its manifest. A section
    /// whose file is placed already is kept; a directory whose manifest is `origin`'s already is
    /// left as it is. After the manifest is written, the directory keeps what [`Kept`] keeps of
    /// the new pack, which is bundled and current, and of the one it replaced.
    ///
    /// # Errors
    /// [`Error::Engine`] for a pack of another engine, [`Error::Incomplete`] for a file `origin`
    /// lacks or cannot read whole, [`Error::Malformed`] for a manifest that is none or a section
    /// that is not the one it names, [`Error::Unwritten`] when the directory refuses a write.
    pub fn place(&self, origin: &dyn Origin, engine: &Digest) -> Result<Manifest, Error> {
        let mut bytes = Vec::new();
        origin
            .open(MANIFEST)?
            .read_to_end(&mut bytes)
            .map_err(|_| Error::Incomplete(MANIFEST.to_owned()))?;
        let manifest = Manifest::decode(&bytes, engine)?;
        let held = std::fs::read(self.root()).ok();
        let previous = held
            .as_deref()
            .filter(|held| *held != bytes.as_slice())
            .and_then(|held| Manifest::decode(held, engine).ok());
        if held.as_deref() != Some(bytes.as_slice()) {
            for section in manifest.sections() {
                let file = section.file();
                if !self.holds(&file) {
                    let mut part = self.part(&file)?;
                    copy(&mut *origin.open(&file)?, &mut part)?;
                    self.seal(part)?;
                }
            }
            let mut part = self.begin(MANIFEST, None)?;
            part.write(&bytes)?;
            self.seal(part)?;
        }
        let kept = Kept::new(&manifest, &manifest, previous.as_ref());
        self.prune(&|file| kept.holds(file));
        Ok(manifest)
    }

    /// Deletes every file of the directory `kept` refuses: a section of an earlier build, or a
    /// part a process ended before it was sealed. A file that will not go stays until the next
    /// placing, since nothing reads a file no manifest names.
    pub fn prune(&self, kept: &dyn Fn(&str) -> bool) {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return;
        };
        for entry in entries.flatten() {
            let keep = entry.file_name().to_str().is_some_and(kept);
            if !keep && entry.file_type().is_ok_and(|kind| kind.is_file()) {
                #[expect(
                    clippy::unused_result_ok,
                    reason = "a stale file left behind is never read: only the manifest's entries \
                        are"
                )]
                std::fs::remove_file(entry.path()).ok();
            }
        }
    }
}

/// The files a directory of packs keeps when it prunes: the pack the application bundled, which
/// is the floor a device that never connects runs; the current one; and the one before it, so a
/// deployment that names it again (a rollback) needs no download
/// (docs/spec/runtime/pack/placing.yaml, Kept).
/// Each pack keeps its sections and its manifest, the bundled one under `manifest` and every
/// other under `<digest>.manifest`.
pub struct Kept {
    files: Vec<String>,
}

impl Kept {
    #[must_use]
    pub fn new(bundled: &Manifest, current: &Manifest, previous: Option<&Manifest>) -> Self {
        let mut files = vec![MANIFEST.to_owned()];
        for manifest in [Some(bundled), Some(current), previous]
            .into_iter()
            .flatten()
        {
            let mut named = manifest.digest().hex();
            named.push_str(MANIFESTS);
            files.push(named);
            files.extend(manifest.sections().iter().map(crate::Section::file));
        }
        files.sort_unstable();
        files.dedup();
        Self { files }
    }

    /// Whether the file `file` of the directory is one a kept pack names.
    #[must_use]
    pub fn holds(&self, file: &str) -> bool {
        self.files
            .binary_search_by(|kept| kept.as_str().cmp(file))
            .is_ok()
    }
}

fn copy(from: &mut dyn Read, part: &mut Part) -> Result<(), Error> {
    let mut chunk = vec![0; CHUNK];
    loop {
        let read = match from.read(&mut chunk) {
            Ok(0) => return Ok(()),
            Ok(read) => read,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(_) => return Err(Error::Incomplete(part.file.clone())),
        };
        part.write(chunk.get(..read).unwrap_or_default())?;
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unwritten(path: &Path, error: &std::io::Error) -> Error {
    Error::Unwritten(format!("{}: {error}", path.display()))
}
