//! docs/spec/runtime/pack/manifest.yaml, Pack, Ready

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
pub use dat::{Dat, Memory, Source, encode};
#[cfg(unix)]
pub use install::{Directory, Install, Kept, Origin, Part, Renamed};
#[cfg(unix)]
pub use manifest::{Folder, INSIDE};
pub use manifest::{Installed, Key, Manifest, Place, Section, Verifier};

use sha2::{Digest as _, Sha256};

/// docs/spec/runtime/pack/manifest.yaml, Name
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

/// docs/spec/runtime/pack/manifest.yaml, Digest
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Digest(pub [u8; 32]);

impl Digest {
    #[must_use]
    pub fn of(bytes: &[u8]) -> Self {
        Self(Sha256::digest(bytes).into())
    }

    /// docs/spec/runtime/pack/manifest.yaml, Digest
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

    /// docs/spec/runtime/pack/manifest.yaml, Digest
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

    /// docs/spec/runtime/pack/manifest.yaml, Digest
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

/// docs/spec/runtime/pack/manifest.yaml, Lease; docs/engineering/lexicon.yaml, Pack
pub struct Lease {
    held: Box<dyn Held>,
}

/// docs/spec/runtime/pack/manifest.yaml, Lease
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

    /// docs/spec/runtime/pack/manifest.yaml, Lease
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

/// docs/spec/runtime/pack/manifest.yaml, Lease
struct Owned {
    words: Box<[u128]>,
    length: usize,
}

impl Held for Owned {
    fn bytes(&self) -> &[u8] {
        // SAFETY: docs/spec/runtime/pack/manifest.yaml, Lease
        let (_, bytes, _) = unsafe { self.words.align_to::<u8>() };
        bytes.get(..self.length).unwrap_or_default()
    }
}

fn bytemuck(words: &mut [u128]) -> &mut [u8] {
    // SAFETY: docs/spec/runtime/pack/manifest.yaml, Lease
    let (_, bytes, _) = unsafe { words.align_to_mut::<u8>() };
    bytes
}

impl Deref for Lease {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        self.held.bytes()
    }
}

/// docs/spec/runtime/pack/manifest.yaml, Errors
#[derive(Debug)]
pub enum Error {
    /// docs/spec/runtime/pack/manifest.yaml, Errors
    Incomplete(String),
    /// docs/spec/runtime/pack/manifest.yaml, Errors
    Engine,
    /// docs/spec/runtime/pack/manifest.yaml, Errors
    Absent(Name),
    /// docs/spec/runtime/pack/manifest.yaml, Errors
    Malformed(String),
    /// docs/spec/runtime/pack/manifest.yaml, Errors
    Unwritten(String),
    /// docs/spec/runtime/pack/manifest.yaml, Errors
    Unsigned,
}

impl Error {
    /// docs/spec/runtime/pack/manifest.yaml, Errors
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
            Self::Incomplete(name) => write!(out, "the device's pack has no {name}"),
            Self::Engine => out.write_str("the device's pack was built for another engine"),
            Self::Absent(name) => write!(out, "the device's pack holds no item {name}"),
            Self::Malformed(name) => write!(out, "the device's pack has a malformed entry {name}"),
            Self::Unwritten(why) => write!(out, "the device's pack could not be placed: {why}"),
            Self::Unsigned => out.write_str("the pack is not signed by the application's key"),
        }
    }
}

/// docs/spec/runtime/pack/manifest.yaml, Pack
pub trait Pack {
    fn read(&mut self, name: &Name) -> Result<Lease, Error>;
}
