//! docs/spec/runtime/pack/manifest.yaml, Layout, Engine; docs/spec/runtime/pack/signature.yaml, Trusted

use std::rc::Rc;

use crate::dat::Dat;
use ed25519_dalek::{Signature, Signer as _, SigningKey, VerifyingKey};
use sha2::{Digest as _, Sha256};

use crate::{Digest, Error, Lease, Name, Pack, Source};

/// docs/spec/runtime/pack/manifest.yaml, Digest
const SECTION: &str = ".sec";

/// docs/spec/runtime/pack/manifest.yaml, Layout
#[derive(Clone)]
pub struct Section {
    name: String,
    pub digest: Digest,
    pub size: u64,
}

impl Section {
    /// docs/spec/runtime/pack/manifest.yaml, Name, Layout
    #[must_use]
    pub fn new(name: &str, digest: Digest, size: u64) -> Option<Self> {
        (u8::try_from(name.len()).is_ok() && !name.contains('/') && Name::decode(name).is_some())
            .then(|| Self {
                name: name.to_owned(),
                digest,
                size,
            })
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// docs/spec/runtime/pack/manifest.yaml, Digest
    #[must_use]
    pub fn file(&self) -> String {
        let mut file = self.digest.hex();
        file.push_str(SECTION);
        file
    }
}

/// docs/spec/runtime/pack/signature.yaml, Signed
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Key(pub [u8; 32]);

impl Key {
    /// docs/spec/runtime/pack/signature.yaml, Trusted
    #[must_use]
    pub fn decode(hex: &str) -> Option<Self> {
        Digest::decode(hex).map(|digest| Self(digest.0))
    }
}

/// docs/spec/runtime/pack/manifest.yaml, Layout
struct Signed {
    key: Key,
    signature: [u8; 64],
}

/// docs/spec/runtime/pack/manifest.yaml, Layout
pub struct Manifest {
    pub engine: Digest,
    pub graph: Digest,
    pub schema: Digest,
    sections: Vec<Section>,
    signed: Option<Signed>,
}

impl Manifest {
    /// docs/spec/runtime/pack/manifest.yaml, Layout
    pub fn new(
        engine: Digest,
        graph: Digest,
        schema: Digest,
        mut sections: Vec<Section>,
    ) -> Result<Self, Error> {
        sections.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        if sections.is_empty() || sections.len() > usize::from(u8::MAX) || !ordered(&sections) {
            return Err(malformed());
        }
        Ok(Self {
            engine,
            graph,
            schema,
            sections,
            signed: None,
        })
    }

    /// docs/spec/runtime/pack/signature.yaml, Signed
    pub fn sign(&mut self, secret: &[u8; 32]) {
        let signing = SigningKey::from_bytes(secret);
        let key = Key(signing.verifying_key().to_bytes());
        let signature = signing.sign(&self.body(&key)).to_bytes();
        self.signed = Some(Signed { key, signature });
    }

    /// docs/spec/runtime/pack/signature.yaml, Signed, Unsigned
    #[must_use]
    pub fn key(&self) -> Option<&Key> {
        self.signed.as_ref().map(|signed| &signed.key)
    }

    /// docs/spec/runtime/pack/signature.yaml, Verify, Refused
    pub fn verify(&self, key: &Key) -> Result<(), Error> {
        let Some(signed) = self.signed.as_ref().filter(|signed| signed.key == *key) else {
            return Err(unsigned());
        };
        let verifying = VerifyingKey::from_bytes(&key.0).map_err(|_| unsigned())?;
        verifying
            .verify_strict(
                &self.body(&signed.key),
                &Signature::from_bytes(&signed.signature),
            )
            .map_err(|_| unsigned())
    }

    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        match &self.signed {
            None => {
                let mut out = self.listed();
                out.push(0);
                out
            }
            Some(signed) => {
                let mut out = self.body(&signed.key);
                out.extend_from_slice(&signed.signature);
                out
            }
        }
    }

    /// docs/spec/runtime/pack/signature.yaml, Signed
    fn body(&self, key: &Key) -> Vec<u8> {
        let mut out = self.listed();
        out.push(1);
        out.extend_from_slice(&key.0);
        out
    }

    /// docs/spec/runtime/pack/manifest.yaml, Layout
    fn listed(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(98 + self.sections.len() * 50 + 96);
        for digest in [&self.engine, &self.graph, &self.schema] {
            out.extend_from_slice(&digest.0);
        }
        out.push(u8::try_from(self.sections.len()).unwrap_or(u8::MAX));
        for section in &self.sections {
            out.push(u8::try_from(section.name.len()).unwrap_or(u8::MAX));
            out.extend_from_slice(section.name.as_bytes());
            out.extend_from_slice(&section.digest.0);
            out.extend_from_slice(&section.size.to_le_bytes());
        }
        out
    }

    /// docs/spec/runtime/pack/manifest.yaml, Digest
    #[must_use]
    pub fn digest(&self) -> Digest {
        Digest::of(&self.encode())
    }

    /// docs/spec/runtime/pack/manifest.yaml, Layout, Engine
    pub fn decode(bytes: &[u8], engine: &Digest) -> Result<Self, Error> {
        let mut reader = Reader(bytes);
        if Digest(reader.array().ok_or_else(malformed)?) != *engine {
            return Err(Error::Engine);
        }
        let mut read = || -> Option<Self> {
            let graph = Digest(reader.array()?);
            let schema = Digest(reader.array()?);
            let [count] = reader.array()?;
            let mut sections: Vec<Section> = Vec::with_capacity(usize::from(count));
            for _ in 0..count {
                let [length] = reader.array()?;
                let name = std::str::from_utf8(reader.take(usize::from(length))?).ok()?;
                let digest = Digest(reader.array()?);
                let size = u64::from_le_bytes(reader.array()?);
                sections.push(Section::new(name, digest, size)?);
            }
            let signed = match reader.array()? {
                [0] => None,
                [1] => Some(Signed {
                    key: Key(reader.array()?),
                    signature: reader.array()?,
                }),
                _ => return None,
            };
            (reader.0.is_empty() && !sections.is_empty() && ordered(&sections)).then_some(Self {
                engine: *engine,
                graph,
                schema,
                sections,
                signed,
            })
        };
        read().ok_or_else(malformed)
    }

    #[must_use]
    pub fn sections(&self) -> &[Section] {
        &self.sections
    }

    /// docs/spec/runtime/pack/manifest.yaml, Layout
    #[must_use]
    pub fn section(&self, name: &str) -> Option<&Section> {
        self.at(name).and_then(|at| self.sections.get(at))
    }

    fn at(&self, name: &str) -> Option<usize> {
        self.sections
            .binary_search_by(|section| section.name.as_str().cmp(name))
            .ok()
    }
}

/// docs/spec/runtime/pack/manifest.yaml, Layout
fn ordered(sections: &[Section]) -> bool {
    sections.array_windows().all(|[a, b]| a.name < b.name)
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn malformed() -> Error {
    Error::Malformed("the manifest".to_owned())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unsigned() -> Error {
    Error::Unsigned
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, length: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(length)?;
        self.0 = rest;
        Some(taken)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (taken, rest) = self.0.split_first_chunk()?;
        self.0 = rest;
        Some(*taken)
    }
}

/// docs/spec/runtime/pack/manifest.yaml, Opened
pub trait Place {
    /// docs/spec/runtime/pack/manifest.yaml, Opened
    fn read(&self, file: &str) -> Result<Vec<u8>, Error>;

    /// docs/spec/runtime/pack/manifest.yaml, Opened
    fn size(&self, file: &str) -> Result<u64, Error>;

    /// docs/spec/runtime/pack/manifest.yaml, Opened
    fn open(&self, file: &str, size: u64) -> Result<Box<dyn Source>, Error>;
}

impl Source for Box<dyn Source> {
    fn size(&self) -> Result<u64, Error> {
        (**self).size()
    }

    fn lease(&self, at: u64, length: usize) -> Result<Lease, Error> {
        (**self).lease(at, length)
    }
}

/// docs/spec/runtime/pack/place.yaml, Placed, Copied
pub struct Verifier {
    pub(crate) file: String,
    digest: Digest,
    hash: Sha256,
}

impl Verifier {
    /// docs/spec/runtime/pack/place.yaml, Copied
    pub fn new(file: &str) -> Result<Self, Error> {
        let stem = file.split('.').next().unwrap_or_default();
        let digest = Digest::decode(stem).ok_or_else(|| unverified(file))?;
        Ok(Self::expecting(file, digest))
    }

    pub(crate) fn expecting(file: &str, digest: Digest) -> Self {
        Self {
            file: file.to_owned(),
            digest,
            hash: Sha256::new(),
        }
    }

    /// docs/spec/runtime/pack/place.yaml, Copied
    pub fn update(&mut self, bytes: &[u8]) {
        self.hash.update(bytes);
    }

    /// docs/spec/runtime/pack/place.yaml, Copied
    pub fn finish(self) -> Result<(), Error> {
        self.verified()
    }

    pub(crate) fn verified(&self) -> Result<(), Error> {
        if Digest(self.hash.clone().finalize().into()) == self.digest {
            Ok(())
        } else {
            Err(unverified(&self.file))
        }
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unverified(file: &str) -> Error {
    Error::Malformed(format!("the placed file {file}"))
}

/// docs/spec/runtime/pack/manifest.yaml, Opened
pub struct Installed {
    manifest: Rc<Manifest>,
    place: Rc<dyn Place>,
    open: Vec<Option<Dat<Box<dyn Source>>>>,
}

impl Installed {
    /// docs/spec/runtime/pack/manifest.yaml, Opened
    pub fn open(place: Rc<dyn Place>, root: &str, engine: &Digest) -> Result<Self, Error> {
        let manifest = Manifest::decode(&place.read(root)?, engine)?;
        for section in manifest.sections() {
            let file = section.file();
            if place.size(&file)? != section.size {
                return Err(Error::Malformed(format!("section {}", section.name)));
            }
        }
        Ok(Self {
            open: manifest.sections().iter().map(|_| None).collect(),
            manifest: Rc::new(manifest),
            place,
        })
    }

    #[must_use]
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// docs/spec/runtime/pack/manifest.yaml, Opened
    #[must_use]
    pub fn fork(&self) -> Self {
        Self {
            manifest: Rc::clone(&self.manifest),
            place: Rc::clone(&self.place),
            open: self.manifest.sections().iter().map(|_| None).collect(),
        }
    }
}

impl Pack for Installed {
    fn read(&mut self, name: &Name) -> Result<Lease, Error> {
        let section = name.as_str().split('/').next().unwrap_or_default();
        let missing = || Error::Incomplete(format!("section of {name}"));
        let at = self.manifest.at(section).ok_or_else(missing)?;
        let (named, slot) = self
            .manifest
            .sections
            .get(at)
            .zip(self.open.get_mut(at))
            .ok_or_else(missing)?;
        if slot.is_none() {
            let source = self.place.open(&named.file(), named.size)?;
            *slot = Some(Dat::open(section, source)?);
        }
        let dat = slot.as_mut().ok_or_else(missing)?;
        dat.read(name)
    }
}

/// docs/spec/runtime/pack/manifest.yaml, Folder
#[cfg(unix)]
pub struct Folder {
    dir: Dir,
    outside: Option<(String, std::path::PathBuf)>,
}

#[cfg(unix)]
enum Dir {
    Files(std::path::PathBuf),
    Package(crate::archive::Archive),
}

/// docs/spec/runtime/pack/manifest.yaml, Folder
#[cfg(unix)]
pub const INSIDE: &str = "!/";

#[cfg(unix)]
impl Folder {
    /// docs/spec/runtime/pack/manifest.yaml, Folder
    pub fn of(root: &str) -> Result<(Self, String), Error> {
        let (package, inner) = root
            .split_once(INSIDE)
            .map_or((None, root), |(package, inner)| (Some(package), inner));
        let path = std::path::Path::new(inner);
        let file = path
            .file_name()
            .map_or_else(String::new, |file| file.to_string_lossy().into_owned());
        let parent = path
            .parent()
            .map_or_else(std::path::PathBuf::new, std::path::Path::to_path_buf);
        let dir = match package {
            Some(package) => Dir::Package(crate::archive::Archive::open(
                package,
                &parent.to_string_lossy(),
            )?),
            None => Dir::Files(parent),
        };
        Ok((Self { dir, outside: None }, file))
    }

    /// docs/spec/runtime/pack/manifest.yaml, Folder
    #[must_use]
    pub fn with(self, file: String, path: impl Into<std::path::PathBuf>) -> Self {
        Self {
            outside: Some((file, path.into())),
            ..self
        }
    }

    /// docs/spec/runtime/pack/manifest.yaml, Folder
    fn find(&self, file: &str) -> Result<(String, u64, Option<u64>), Error> {
        let text = |path: &std::path::Path| {
            path.to_str()
                .map(str::to_owned)
                .ok_or_else(|| Error::Incomplete(file.to_owned()))
        };
        match (&self.outside, &self.dir) {
            (Some((named, path)), _) if named == file => Ok((text(path)?, 0, None)),
            (_, Dir::Files(dir)) => Ok((text(&dir.join(file))?, 0, None)),
            (_, Dir::Package(archive)) => {
                let (at, length) = archive.find(file)?;
                Ok((archive.path.clone(), at, Some(length)))
            }
        }
    }
}

#[cfg(unix)]
impl Place for Folder {
    fn read(&self, file: &str) -> Result<Vec<u8>, Error> {
        match (&self.dir, self.find(file)?) {
            (Dir::Package(archive), (_, _, Some(_))) => archive.read(file),
            (_, (path, _, _)) => {
                std::fs::read(path).map_err(|_| Error::Incomplete(file.to_owned()))
            }
        }
    }

    fn size(&self, file: &str) -> Result<u64, Error> {
        match self.find(file)? {
            (_, _, Some(length)) => Ok(length),
            (path, _, None) => std::fs::metadata(path)
                .map(|metadata| metadata.len())
                .map_err(|_| Error::Incomplete(file.to_owned())),
        }
    }

    fn open(&self, file: &str, size: u64) -> Result<Box<dyn Source>, Error> {
        let (path, at, _) = self.find(file)?;
        Ok(Box::new(crate::Mapped::open(&path, at, size)?))
    }
}
