//! A device's pack: the immutable bytes its build installed beside the engine (the application's
//! bytecode and Convex's ICU data), each under a [`Name`], and the signed [`Manifest`] that names
//! them. Every file is one section in one container format, [`Dat`]. The host owns the bytes and
//! implements [`Pack`]; a primitive reads through it synchronously at the first use of an entry
//! and holds the [`Lease`] it answers for as long as it uses the bytes.
//!
//! A read is never lazy over the network: the build installed every section before the device
//! counts as ready (`docs/laws/engine.md`, "Pack"), so a read either answers the bytes, answers
//! that the installed section holds no such item ([`Error::Absent`]), or fails because no section
//! is the name's, which is a packaging bug.
//!
//! The port lives here, below every primitive that reads it, until the core crate holds it.

mod dat;

use std::fmt;
use std::ops::Deref;

#[cfg(unix)]
pub use dat::Mapped;
pub use dat::{encode, Dat, Memory, Source};

use ed25519_dalek::{Signature, VerifyingKey};
use sha2::{Digest as _, Sha256};

/// The name of an entry: `/`-separated segments of ASCII letters, digits, `_`, `-` and `.`, none
/// of them empty, `.` or `..` (`icu/coll/de.res`).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Name(String);

impl Name {
    #[must_use]
    pub fn decode(input: &str) -> Option<Self> {
        let segment = |part: &str| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_-.".contains(&byte))
        };
        input
            .split('/')
            .all(segment)
            .then(|| Self(input.to_owned()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Name {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(&self.0)
    }
}

/// A SHA-256 digest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Digest(pub [u8; 32]);

impl Digest {
    #[must_use]
    pub fn of(bytes: &[u8]) -> Self {
        Self(Sha256::digest(bytes).into())
    }
}

/// Bytes a [`Pack`] answered, which stay where they are until the lease drops: dropping it is
/// the event that releases them. Natively a lease is a range of the host's read-only mapping,
/// whose drop costs nothing; in the browser it is one allocation in the engine's linear memory,
/// which its drop frees. An item of ICU's data starts 16-byte aligned, as ICU requires, in its
/// file; an item of the application's section ([`encode`]) starts wherever the one before it
/// ends.
pub struct Lease {
    held: Box<dyn Held>,
}

/// What a [`Lease`] holds: bytes whose address never changes while it lives.
pub trait Held: Send + Sync {
    fn bytes(&self) -> &[u8];
}

impl Held for &'static [u8] {
    fn bytes(&self) -> &[u8] {
        self
    }
}

impl Lease {
    pub fn new(held: impl Held + 'static) -> Self {
        Self {
            held: Box::new(held),
        }
    }

    /// A lease of `length` bytes of its own, 16-byte aligned, which `fill` writes.
    pub fn filled<E>(
        length: usize,
        fill: impl FnOnce(&mut [u8]) -> Result<(), E>,
    ) -> Result<Self, E> {
        let mut words = vec![0_u128; length.div_ceil(16)].into_boxed_slice();
        let bytes: &mut [u8] = bytemuck(&mut words);
        fill(bytes.get_mut(..length).unwrap_or_default())?;
        Ok(Self::new(Owned { words, length }))
    }
}

/// Bytes a lease owns, in 16-byte words.
struct Owned {
    words: Box<[u128]>,
    length: usize,
}

impl Held for Owned {
    fn bytes(&self) -> &[u8] {
        // SAFETY: as in `bytemuck`, the words are as many initialized bytes.
        let (_, bytes, _) = unsafe { self.words.align_to::<u8>() };
        bytes.get(..self.length).unwrap_or_default()
    }
}

fn bytemuck(words: &mut [u128]) -> &mut [u8] {
    // SAFETY: a `u128` is 16 initialized bytes with no padding and any byte pattern is a valid
    // `u8`, so the words are as many bytes at the same address.
    let (_, bytes, _) = unsafe { words.align_to_mut::<u8>() };
    bytes
}

impl Deref for Lease {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        self.held.bytes()
    }
}

/// Why a [`Pack`] answered no bytes.
#[derive(Debug)]
pub enum Error {
    /// No section of the pack is the entry's: the build installed an incomplete pack.
    Missing(Name),
    /// The entry's section is installed and holds no such item: a dataset that lacks what its
    /// reader probes for (ICU's opening of a locale Convex's data does not have).
    Absent(Name),
    /// A name that is none, or an entry whose bytes are not what its reader's index says.
    Malformed(String),
}

impl Error {
    /// The code a caller sees: an incomplete pack is a bug in the build that made it, never a
    /// state a function can recover from (`docs/laws/errors.md`).
    #[must_use]
    pub const fn code(&self) -> &'static str {
        "EMBEDDED_INVARIANT"
    }
}

impl fmt::Display for Error {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing(name) => write!(out, "the device's pack has no entry {name}"),
            Self::Absent(name) => write!(out, "the device's pack holds no item {name}"),
            Self::Malformed(name) => write!(out, "the device's pack has a malformed entry {name}"),
        }
    }
}

/// The host's installed immutable bytes, read synchronously: mapped files natively, the
/// origin-private file system's synchronous access handle in the browser's worker.
pub trait Pack {
    fn read(&mut self, name: &Name) -> Result<Lease, Error>;
}

/// The key a manifest is signed with, baked into every build that reads one.
const KEY: [u8; 32] = [
    0xc8, 0xe7, 0x8b, 0xdc, 0xb8, 0x55, 0x68, 0x2b, 0x5e, 0x2b, 0xf3, 0x84, 0x51, 0x31, 0x2e, 0x61,
    0x51, 0x87, 0x99, 0x61, 0x2e, 0xc4, 0x2c, 0x31, 0xd0, 0x61, 0x6a, 0x6b, 0xe2, 0x16, 0xf6, 0x80,
];

/// What a pack holds, signed by the build: the engine and the application graph it was built
/// for, and each entry's digest. Its bytes are a 64-byte Ed25519 signature over the rest: the
/// engine's and the graph's digests, the entry count as a little-endian `u32`, then each entry in
/// ascending order of names as its name's length (`u16`, little-endian), its name and its digest.
pub struct Manifest {
    pub engine: Digest,
    pub graph: Digest,
    entries: Vec<(Name, Digest)>,
}

impl Manifest {
    /// The manifest `bytes` hold, or `None` for bytes the build's key did not sign or that are
    /// not a manifest.
    #[must_use]
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let (signature, body) = bytes.split_first_chunk::<64>()?;
        let key = VerifyingKey::from_bytes(&KEY).ok()?;
        key.verify_strict(body, &Signature::from_bytes(signature))
            .ok()?;
        let mut reader = Reader(body);
        let engine = Digest(reader.array()?);
        let graph = Digest(reader.array()?);
        let count = u32::from_le_bytes(reader.array()?);
        let mut entries: Vec<(Name, Digest)> = Vec::new();
        for _ in 0..count {
            let length = u16::from_le_bytes(reader.array()?);
            let name = Name::decode(std::str::from_utf8(reader.take(usize::from(length))?).ok()?)?;
            if entries.last().is_some_and(|(last, _)| *last >= name) {
                return None;
            }
            entries.push((name, Digest(reader.array()?)));
        }
        reader.0.is_empty().then_some(Self {
            engine,
            graph,
            entries,
        })
    }

    /// The digest the manifest names for `name`, or `None` when it names no such entry.
    #[must_use]
    pub fn digest(&self, name: &Name) -> Option<&Digest> {
        self.entries
            .binary_search_by(|(entry, _)| entry.cmp(name))
            .ok()
            .and_then(|at| self.entries.get(at))
            .map(|(_, digest)| digest)
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, length: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(length)?;
        self.0 = rest;
        Some(taken)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }
}
