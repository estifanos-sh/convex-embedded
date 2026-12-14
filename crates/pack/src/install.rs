//! docs/spec/runtime/pack/place.yaml, Placed, Copied

use std::fs::File;
use std::io::{ErrorKind, Read, Write as _};
use std::path::{Path, PathBuf};

use crate::{Digest, Error, Manifest, Verifier};

/// docs/spec/runtime/pack/place.yaml, Origin
const MANIFEST: &str = "manifest";

/// docs/spec/runtime/pack/manifest.yaml, Digest
const MANIFESTS: &str = ".manifest";

/// docs/spec/runtime/pack/place.yaml, Copied
const PART: &str = ".part";

/// docs/spec/runtime/pack/place.yaml, Copied
const CHUNK: usize = 64 * 1024;

/// docs/spec/runtime/pack/place.yaml, Origin
pub trait Origin {
    fn open(&self, file: &str) -> Result<Box<dyn Read + '_>, Error>;
}

/// docs/spec/runtime/pack/place.yaml, Origin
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

/// docs/spec/runtime/pack/place.yaml, Origin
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

/// docs/spec/runtime/pack/place.yaml, Copied
pub struct Part {
    file: String,
    path: PathBuf,
    out: File,
    verifier: Option<Verifier>,
}

impl Part {
    /// docs/spec/runtime/pack/place.yaml, Copied
    pub fn write(&mut self, piece: &[u8]) -> Result<(), Error> {
        self.out
            .write_all(piece)
            .map_err(|error| unwritten(&self.path, &error))?;
        if let Some(verifier) = self.verifier.as_mut() {
            verifier.update(piece);
        }
        Ok(())
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        #[expect(
            clippy::unused_result_ok,
            reason = "an unfinished part left behind is never read as whole, and the next \
                install replaces it; a sealed one was renamed away"
        )]
        std::fs::remove_file(&self.path).ok();
    }
}

/// docs/spec/runtime/pack/place.yaml, Copied
pub struct Install {
    dir: PathBuf,
}

impl Install {
    /// docs/spec/runtime/pack/place.yaml, Copied
    pub fn open(dir: impl Into<PathBuf>) -> Result<Self, Error> {
        let dir = dir.into();
        std::fs::create_dir_all(&dir).map_err(|error| unwritten(&dir, &error))?;
        Ok(Self { dir })
    }

    /// docs/spec/runtime/pack/place.yaml, Origin
    #[must_use]
    pub fn root(&self) -> PathBuf {
        self.dir.join(MANIFEST)
    }

    /// docs/spec/runtime/pack/place.yaml, Copied
    #[must_use]
    pub fn holds(&self, file: &str) -> bool {
        self.dir.join(file).is_file()
    }

    /// docs/spec/runtime/pack/place.yaml, Copied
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
            out,
            verifier,
        })
    }

    /// docs/spec/runtime/pack/place.yaml, Copied
    pub fn seal(&self, mut part: Part) -> Result<(), Error> {
        part.out
            .sync_all()
            .map_err(|error| unwritten(&part.path, &error))?;
        if let Some(verifier) = part.verifier.take() {
            verifier.finish()?;
        }
        let path = self.dir.join(&part.file);
        std::fs::rename(&part.path, &path).map_err(|error| unwritten(&path, &error))
    }

    /// docs/spec/runtime/pack/place.yaml, Origin, Bundled
    pub fn place(&self, origin: &dyn Origin, engine: &Digest) -> Result<Manifest, Error> {
        let mut bytes = Vec::new();
        origin
            .open(MANIFEST)?
            .read_to_end(&mut bytes)
            .map_err(|_| Error::Incomplete(MANIFEST.to_owned()))?;
        let manifest = Manifest::decode(&bytes, engine)?;
        let root = self.root();
        let held = match std::fs::read(&root) {
            Ok(held) => Some(held),
            Err(error) if error.kind() == ErrorKind::NotFound => None,
            Err(error) => return Err(unwritten(&root, &error)),
        };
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
        let kept = Kept::new(Some(&manifest), &manifest, previous.as_ref());
        self.prune(&|file| kept.holds(file));
        Ok(manifest)
    }

    /// docs/spec/runtime/pack/place.yaml, Kept, Pruned
    pub fn kept(
        &self,
        current: &str,
        previous: Option<&str>,
        engine: &Digest,
    ) -> Result<Kept, Error> {
        let read = |file: &str| {
            let path = self.dir.join(file);
            match std::fs::read(&path) {
                Ok(bytes) => Ok(Some(bytes)),
                Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
                Err(error) => Err(unwritten(&path, &error)),
            }
        };
        let other = |file: &str| match read(file)? {
            Some(bytes) => match Manifest::decode(&bytes, engine) {
                Ok(manifest) => Ok(Some(manifest)),
                Err(Error::Engine) => Ok(None),
                Err(error) => Err(error),
            },
            None => Ok(None),
        };
        let bundled = other(MANIFEST)?;
        let placed = match read(current)? {
            Some(bytes) => Manifest::decode(&bytes, engine)?,
            None => return Err(Error::Incomplete(current.to_owned())),
        };
        let previous = match previous {
            Some(file) => other(file)?,
            None => None,
        };
        Ok(Kept::new(bundled.as_ref(), &placed, previous.as_ref()))
    }

    /// docs/spec/runtime/pack/place.yaml, Pruned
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

/// docs/spec/runtime/pack/place.yaml, Kept, Pruned
pub struct Kept {
    files: Vec<String>,
}

impl Kept {
    #[must_use]
    pub fn new(
        bundled: Option<&Manifest>,
        current: &Manifest,
        previous: Option<&Manifest>,
    ) -> Self {
        let mut files = Vec::new();
        if bundled.is_some() {
            files.push(MANIFEST.to_owned());
        }
        for manifest in [bundled, Some(current), previous].into_iter().flatten() {
            let mut named = manifest.digest().hex();
            named.push_str(MANIFESTS);
            files.push(named);
            files.extend(manifest.sections().iter().map(crate::Section::file));
        }
        files.sort_unstable();
        files.dedup();
        Self { files }
    }

    /// docs/spec/runtime/pack/place.yaml, Pruned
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
