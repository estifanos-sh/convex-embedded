//! A device's pack: the immutable bytes its build installed beside the engine (the application's
//! bytecode, the shim's, and Convex's ICU data), each under a [`Name`], and the [`Manifest`] that
//! names them. Every section is one file in one container format, [`Dat`], named by its digest
//! beside the manifest ([`Installed`]). The host places the files and implements [`Place`]; a
//! primitive reads through [`Pack`] synchronously at the first use of an entry and holds the
//! [`Lease`] it answers for as long as it uses the bytes.
//!
//! A read is never lazy over the network: the host placed every section the manifest names before
//! the device counts as ready (docs/spec/runtime/pack/manifest.yaml, Ready), so a read either answers
//! the bytes, answers that the installed section holds no such item ([`Error::Absent`]), or fails
//! because no section is the name's, which is a packaging bug.
//!
//! Architecture: `docs/content/architecture/crates/pack/+page.md`.

#[cfg(unix)]
mod archive;
mod dat;
#[cfg(unix)]
mod install;
mod manifest;

use std::fmt;
use std::ops::Deref;

#[cfg(unix)]
pub use dat::Mapped;
pub use dat::{encode, Dat, Memory, Source};
#[cfg(unix)]
pub use install::{Directory, Install, Kept, Origin, Part, Renamed};
#[cfg(unix)]
pub use manifest::{Folder, INSIDE};
pub use manifest::{Installed, Key, Manifest, Place, Section, Verifier};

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

    /// The digest 64 lowercase hexadecimal digits spell, or `None` for any other text.
    #[must_use]
    pub fn decode(hex: &str) -> Option<Self> {
        let (pairs, rest) = hex.as_bytes().as_chunks::<2>();
        if pairs.len() != 32 || !rest.is_empty() {
            return None;
        }
        let mut out = [0_u8; 32];
        for (slot, [high, low]) in out.iter_mut().zip(pairs) {
            *slot = nibble(*high)? << 4 | nibble(*low)?;
        }
        Some(Self(out))
    }

    /// The digest a build constant spells in 64 lowercase hexadecimal digits, checked when the
    /// constant is evaluated, so a malformed one fails the build.
    #[must_use]
    pub const fn spelled(hex: &[u8]) -> Self {
        assert!(hex.len() == 64);
        let mut out = [0; 32];
        let mut at = 0;
        while at < 32 {
            let (high, low) = (nibble(hex[2 * at]), nibble(hex[2 * at + 1]));
            assert!(high.is_some() && low.is_some());
            if let (Some(high), Some(low)) = (high, low) {
                out[at] = high << 4 | low;
            }
            at += 1;
        }
        Self(out)
    }

    /// The digest as 64 lowercase hexadecimal digits.
    #[must_use]
    pub fn hex(&self) -> String {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        let mut out = String::with_capacity(64);
        for byte in self.0 {
            out.push(char::from(DIGITS[usize::from(byte >> 4)]));
            out.push(char::from(DIGITS[usize::from(byte & 15)]));
        }
        out
    }
}

const fn nibble(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        _ => None,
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
    /// No section of the pack is the entry's, or a file the manifest names is not in place: the
    /// host installed an incomplete pack.
    Missing(String),
    /// A manifest written for another engine, whose bytecode this engine must not read.
    Engine,
    /// The entry's section is installed and holds no such item: a dataset that lacks what its
    /// reader probes for (ICU's opening of a locale Convex's data does not have).
    Absent(Name),
    /// A name that is none, or an entry whose bytes are not what its reader's index says.
    Malformed(String),
    /// The directory a host places the pack in refused a write.
    Unwritten(String),
    /// A manifest the trusted key did not sign: none, another key's, or bytes changed since.
    Unsigned,
}

impl Error {
    /// The code a caller sees: an incomplete pack is a bug in the build that made it, never a
    /// state a function can recover from, a device that cannot write its files is a storage
    /// failure, and a pack its application's key did not sign is a definition the device refuses
    /// to run (docs/spec/errors/codes.yaml, Definition).
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Unwritten(_) => "EMBEDDED_STORAGE",
            Self::Unsigned => "EMBEDDED_DEFINITION",
            _ => "EMBEDDED_INVARIANT",
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing(name) => write!(out, "the device's pack has no {name}"),
            Self::Engine => out.write_str("the device's pack was built for another engine"),
            Self::Absent(name) => write!(out, "the device's pack holds no item {name}"),
            Self::Malformed(name) => write!(out, "the device's pack has a malformed entry {name}"),
            Self::Unwritten(why) => write!(out, "the device's pack could not be placed: {why}"),
            Self::Unsigned => out.write_str("the pack is not signed by the application's key"),
        }
    }
}

/// The host's installed immutable bytes, read synchronously: mapped files natively, the
/// origin-private file system's synchronous access handle in the browser's worker.
pub trait Pack {
    fn read(&mut self, name: &Name) -> Result<Lease, Error>;
}
