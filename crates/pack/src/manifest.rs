//! The root of an installed pack: the manifest, the one small file a host names, and the sections
//! it names, each a [`Dat`] file placed beside it under its digest (`<digest>.sec`).
//!
//! A manifest's bytes, little-endian:
//!
//! ```text
//! engine   32 bytes   the `runtime` contract the bytecode was compiled under
//! graph    32 bytes   the application's module graph hash
//! schema   32 bytes   the application's store schema hash
//! count     1 byte    the number of sections
//! section             for each, in ascending order of names:
//!   name    1 byte length, then the name (one segment of a `Name`)
//!   digest  32 bytes  the SHA-256 of the section's file
//!   size    8 bytes   the file's length
//! signed    1 byte    0 when nothing follows, 1 when the key and signature do
//! key      32 bytes   the Ed25519 public key of the developer who built the pack
//! signature 64 bytes  the key's Ed25519 signature of every byte before it, the key's included
//! ```
//!
//! The engine digest comes first and is the format's version: a reader refuses a manifest of any
//! other engine before it reads on, since QuickJS reads bytecode unchecked and a change to this
//! layout rotates the contract (docs/spec/runtime/pack/manifest.yaml, Engine). A section is verified
//! whole once, when the host places it; reads never hash.
//!
//! The signature binds a pack to the application: a device built with a key installs a pack only
//! when [`Manifest::verify`] accepts it under the public key its build wrote into the application's
//! own code, never one read from a pack (docs/spec/runtime/pack/signature.yaml, Trusted).

use std::rc::Rc;

use crate::dat::Dat;
use ed25519_dalek::{Signature, Signer as _, SigningKey, VerifyingKey};
use sha2::{Digest as _, Sha256};

use crate::{Digest, Error, Lease, Name, Pack, Source};

/// The extension of a section's file, whose stem is its digest in hexadecimal.
const SECTION: &str = ".sec";

/// One section a manifest names: the pack's entries `<name>/<item>`.
#[derive(Clone)]
pub struct Section {
    name: String,
    pub digest: Digest,
    pub size: u64,
}

impl Section {
    /// The section `name` (one segment of a [`Name`], at most 255 bytes) of the file whose digest
    /// and length are given, or `None` for a name that is none.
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

    /// The name of the section's file beside the manifest.
    #[must_use]
    pub fn file(&self) -> String {
        let mut file = self.digest.hex();
        file.push_str(SECTION);
        file
    }
}

/// An Ed25519 public key, the half of a developer's signing key a bundled manifest carries.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Key(pub [u8; 32]);

impl Key {
    /// The key 64 lowercase hexadecimal digits spell, as a build writes it into the application,
    /// or `None` for any other text.
    #[must_use]
    pub fn decode(hex: &str) -> Option<Self> {
        Digest::decode(hex).map(|digest| Self(digest.0))
    }
}

/// The key a manifest names and its signature of the bytes before it.
struct Signed {
    key: Key,
    signature: [u8; 64],
}

/// What an installed pack holds: the engine and the application it was built for, each
/// section's digest and length, and the developer's signature when the build was given a key.
pub struct Manifest {
    pub engine: Digest,
    pub graph: Digest,
    pub schema: Digest,
    sections: Vec<Section>,
    signed: Option<Signed>,
}

impl Manifest {
    /// The manifest of `sections`, in any order.
    ///
    /// # Errors
    /// [`Error::Malformed`] for no section, more than 255, or a name twice.
    pub fn new(
        engine: Digest,
        graph: Digest,
        schema: Digest,
        mut sections: Vec<Section>,
    ) -> Result<Self, Error> {
        sections.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        let twice = sections.array_windows().any(|[a, b]| a.name == b.name);
        if sections.is_empty() || sections.len() > usize::from(u8::MAX) || twice {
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

    /// Signs the manifest with the Ed25519 signing key whose 32-byte seed is `secret`, naming its
    /// public half beside the signature.
    pub fn sign(&mut self, secret: &[u8; 32]) {
        let signing = SigningKey::from_bytes(secret);
        let key = Key(signing.verifying_key().to_bytes());
        self.signed = None;
        let mut body = self.encode();
        if let Some(flag) = body.last_mut() {
            *flag = 1;
        }
        body.extend_from_slice(&key.0);
        let signature = signing.sign(&body).to_bytes();
        self.signed = Some(Signed { key, signature });
    }

    /// The public key the manifest is signed with, `None` for a manifest built with no key.
    #[must_use]
    pub fn key(&self) -> Option<&Key> {
        self.signed.as_ref().map(|signed| &signed.key)
    }

    /// Whether `key` signed the manifest: the check every pack of an application built with a key
    /// passes before any of its bytes runs.
    ///
    /// # Errors
    /// [`Error::Unsigned`] for a manifest with no signature, one signed with another key, or a
    /// signature that is not the key's over these bytes.
    pub fn verify(&self, key: &Key) -> Result<(), Error> {
        let Some(signed) = self.signed.as_ref().filter(|signed| signed.key == *key) else {
            return Err(unsigned());
        };
        let verifying = VerifyingKey::from_bytes(&key.0).map_err(|_| unsigned())?;
        let mut body = self.encode();
        body.truncate(body.len().saturating_sub(signed.signature.len()));
        verifying
            .verify_strict(&body, &Signature::from_bytes(&signed.signature))
            .map_err(|_| unsigned())
    }

    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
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
        match &self.signed {
            None => out.push(0),
            Some(signed) => {
                out.push(1);
                out.extend_from_slice(&signed.key.0);
                out.extend_from_slice(&signed.signature);
            }
        }
        out
    }

    /// The digest of the manifest's bytes, which names the pack: its file beside the sections is
    /// `<digest>.manifest`.
    #[must_use]
    pub fn digest(&self) -> Digest {
        Digest::of(&self.encode())
    }

    /// The manifest `bytes` hold for `engine`.
    ///
    /// # Errors
    /// [`Error::Engine`] for a manifest of another engine, read no further; [`Error::Malformed`]
    /// for bytes that are no manifest.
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
                let section = Section::new(name, digest, size)?;
                if sections
                    .last()
                    .is_some_and(|last| last.name >= section.name)
                {
                    return None;
                }
                sections.push(section);
            }
            let signed = match reader.array()? {
                [0] => None,
                [1] => Some(Signed {
                    key: Key(reader.array()?),
                    signature: reader.array()?,
                }),
                _ => return None,
            };
            (reader.0.is_empty() && !sections.is_empty()).then_some(Self {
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

    /// The section named `name`, or `None` when the manifest names none.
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

/// Where a host placed a pack's files: the directory its root names, read by file name.
pub trait Place {
    /// The whole of the small file `file` (the manifest).
    fn read(&self, file: &str) -> Result<Vec<u8>, Error>;

    /// The length of the file `file`.
    fn size(&self, file: &str) -> Result<u64, Error>;

    /// The file `file`, of `size` bytes, read by range.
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

/// The verification of a file the host is placing, taken over its bytes as they arrive, so the
/// placed file is never read back: the one hash a placed file gets, after which its name is
/// trusted. The file's name's stem is the hexadecimal SHA-256 of its bytes (a section's
/// `<digest>.sec`, a manifest's `<digest>.manifest`).
pub struct Verifier {
    file: String,
    digest: Digest,
    hash: Sha256,
}

impl Verifier {
    /// The verification of the file `file`, before any of its bytes.
    ///
    /// # Errors
    /// [`Error::Malformed`] for a name that is no digest's.
    pub fn new(file: &str) -> Result<Self, Error> {
        let stem = file.split('.').next().unwrap_or_default();
        let digest = Digest::decode(stem).ok_or_else(|| unverified(file))?;
        Ok(Self {
            file: file.to_owned(),
            digest,
            hash: Sha256::new(),
        })
    }

    /// The file's next bytes, in order.
    pub fn update(&mut self, bytes: &[u8]) {
        self.hash.update(bytes);
    }

    /// Whether the bytes, all of them handed over, are the ones the name spells.
    ///
    /// # Errors
    /// [`Error::Malformed`] for bytes that hash to another digest.
    pub fn finish(self) -> Result<(), Error> {
        if Digest(self.hash.finalize().into()) == self.digest {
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

/// The pack a manifest roots: an entry `<section>/<item>` is read from the section's file, opened
/// at the first read of any of its entries and never before, so an engine that never touches
/// `Intl` opens none of ICU's data.
pub struct Installed {
    manifest: Rc<Manifest>,
    place: Rc<dyn Place>,
    open: Vec<Option<Dat<Box<dyn Source>>>>,
}

impl Installed {
    /// The pack whose manifest is the file `root` of `place`, written for `engine`. Every section
    /// it names must be in place at its length; none is opened yet.
    ///
    /// # Errors
    /// [`Error::Engine`] for a pack built for another engine, [`Error::Incomplete`] for a file not in
    /// place, [`Error::Malformed`] for a manifest that is none or a section of another length.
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

    /// A second reader of the same pack, which opens the sections it reads on its own.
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
        let at = self
            .manifest
            .at(section)
            .ok_or_else(|| Error::Incomplete(format!("section of {name}")))?;
        let slot = self
            .open
            .get_mut(at)
            .ok_or_else(|| Error::Incomplete(format!("section of {name}")))?;
        if slot.is_none() {
            let named = self
                .manifest
                .sections()
                .get(at)
                .ok_or_else(|| Error::Incomplete(format!("section of {name}")))?;
            let source = self.place.open(&named.file(), named.size)?;
            *slot = Some(Dat::open(section, source)?);
        }
        let dat = slot
            .as_mut()
            .ok_or_else(|| Error::Incomplete(format!("section of {name}")))?;
        dat.read(name)
    }
}

/// A directory of the host's file system, or of an Android package: a section is mapped
/// read-only where it lies, so a lease is a range of the mapping and the operating system pages in
/// only what a read touches. A file the host holds outside the directory (the package's ICU data,
/// which every application on Node and Bun shares) is read from its own path.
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

/// What separates a package's path from the path of a root inside it
/// (`/data/app/…/base.apk!/assets/convex-embedded.pack/manifest`).
#[cfg(unix)]
pub const INSIDE: &str = "!/";

#[cfg(unix)]
impl Folder {
    /// The directory a root's path names its files in, and the root's own file name. A root
    /// inside a package names the package's path, [`INSIDE`], and the root's path within it.
    ///
    /// # Errors
    /// The package's refusal: [`Error::Incomplete`] for one that cannot be read,
    /// [`Error::Malformed`] for one that is not a zip archive or holds the pack compressed.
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

    /// The folder with the file `file` read from `path` rather than from the directory.
    #[must_use]
    pub fn with(self, file: String, path: impl Into<std::path::PathBuf>) -> Self {
        Self {
            outside: Some((file, path.into())),
            ..self
        }
    }

    /// Where `file` lies: its path, the offset of its bytes there and, inside a package, their
    /// length.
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
