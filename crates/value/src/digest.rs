//! The one hash: every digest the product derives is `H(domain, framed parts)` under a domain the
//! generated registry names (`domain.rs`, from `packages/embedded/src/contract/digest.ts`), so no
//! derivation can be spelled without registering it, and no two can share an input.

use std::ascii;

use sha2::{Digest as _, Sha256};
use zeroize::Zeroize as _;

use crate::{Tag, Value, Writer};

/// A SHA-256 digest.
pub type Digest = [u8; 32];

/// A SHA-256 domain: its spelling, written first into every hash under it, or nothing for a
/// content address of raw bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Domain(&'static [u8]);

impl Domain {
    pub(crate) const fn new(spelling: &'static [u8]) -> Self {
        Self(spelling)
    }

    /// The digest of one fixed-width part, or of raw bytes under a content domain.
    #[must_use]
    pub fn hash(self, bytes: &[u8]) -> Digest {
        let mut hasher = Hasher::new(self);
        hasher.fixed(bytes);
        hasher.finish()
    }
}

/// An HMAC-SHA256 domain, written first into every message keyed under it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Keyed(&'static [u8]);

impl Keyed {
    pub(crate) const fn new(spelling: &'static [u8]) -> Self {
        Self(spelling)
    }
}

/// A hash under one domain, fed its parts in order.
#[derive(Clone)]
pub struct Hasher {
    inner: Sha256,
    /// The key's outer pad, for a keyed hash.
    outer: Option<[u8; BLOCK]>,
}

const BLOCK: usize = 64;

impl Hasher {
    #[must_use]
    pub fn new(domain: Domain) -> Self {
        let mut inner = Sha256::new();
        inner.update(domain.0);
        Self { inner, outer: None }
    }

    /// HMAC-SHA256 under `secret` (RFC 2104), its message the domain and the parts. The pads are
    /// built in place and wiped, and the outer one with the hasher, so no copy of `secret` outlives
    /// it (docs/spec/sync/keys.yaml, Entropy).
    #[must_use]
    pub fn keyed(domain: Keyed, secret: &[u8]) -> Self {
        let mut key = [0; BLOCK];
        if secret.len() > BLOCK {
            key[..32].copy_from_slice(&Sha256::digest(secret));
        } else {
            key[..secret.len()].copy_from_slice(secret);
        }
        for byte in &mut key {
            *byte ^= 0x36;
        }
        let mut inner = Sha256::new();
        inner.update(key.as_slice());
        inner.update(domain.0);
        for byte in &mut key {
            *byte ^= 0x36 ^ 0x5c;
        }
        let hasher = Self {
            inner,
            outer: Some(key),
        };
        key.zeroize();
        hasher
    }

    /// A variable-length part: its length as a big-endian `u32`, then its bytes. Every part a
    /// product path frames is bounded by a Convex limit far below `u32::MAX`.
    pub fn bytes(&mut self, part: &[u8]) -> &mut Self {
        let length = u32::try_from(part.len()).unwrap_or(u32::MAX);
        self.inner.update(length.to_be_bytes());
        self.inner.update(part);
        self
    }

    /// A fixed-width part, or the next bytes of a stream: no length.
    pub fn fixed(&mut self, part: &[u8]) -> &mut Self {
        self.inner.update(part);
        self
    }

    /// The next bytes of a stream: the encoding of `value`, written straight into the hash.
    pub fn value(&mut self, value: &Value) -> &mut Self {
        let mut out = Writer::hashing(std::mem::take(&mut self.inner));
        value.write(&mut out);
        self.inner = out.hashed();
        self
    }

    /// The next bytes of a stream: the encoding of the object holding the `count` `fields`, as
    /// [`Self::value`] writes it, without building the object.
    pub fn object<'a>(
        &mut self,
        count: usize,
        fields: &mut dyn Iterator<Item = (&'a str, &'a Value)>,
    ) -> &mut Self {
        let mut out = Writer::hashing(std::mem::take(&mut self.inner));
        Value::object(&mut out, count, fields);
        self.inner = out.hashed();
        self
    }

    /// The next bytes of a stream: whatever `write` encodes, written straight into the hash.
    pub fn written(&mut self, write: &mut dyn FnMut(&mut Writer<'_>)) -> &mut Self {
        let mut out = Writer::hashing(std::mem::take(&mut self.inner));
        write(&mut out);
        self.inner = out.hashed();
        self
    }

    /// [`Self::object`] of fields each given as its value's own encoding.
    pub fn entries<'a>(
        &mut self,
        count: usize,
        fields: &mut dyn Iterator<Item = (&'a str, &'a [u8])>,
    ) -> &mut Self {
        let mut out = Writer::hashing(std::mem::take(&mut self.inner));
        out.byte(Tag::OBJECT);
        out.count(count);
        for (name, value) in fields {
            out.str(name);
            out.raw(value);
        }
        self.inner = out.hashed();
        self
    }

    #[must_use]
    pub fn finish(mut self) -> Digest {
        let mut inner: Digest = std::mem::take(&mut self.inner).finalize().into();
        let Some(outer) = &self.outer else {
            return inner;
        };
        let mut hash = Sha256::new();
        hash.update(outer);
        hash.update(inner);
        inner.zeroize();
        hash.finalize().into()
    }
}

impl Drop for Hasher {
    fn drop(&mut self) {
        self.outer.zeroize();
    }
}

/// Lowercase hex, the only spelling the product writes.
pub struct Hex;

impl Hex {
    const DIGITS: [ascii::Char; 16] = {
        use ascii::Char::{
            Digit0, Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9, SmallA,
            SmallB, SmallC, SmallD, SmallE, SmallF,
        };
        [
            Digit0, Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9, SmallA,
            SmallB, SmallC, SmallD, SmallE, SmallF,
        ]
    };

    /// Every byte's two digits, so a byte is one load: an id's sixteen bytes are read on every row
    /// a query returns.
    const PAIRS: [[ascii::Char; 2]; 256] = {
        let mut table = [[ascii::Char::Null; 2]; 256];
        let mut byte = 0;
        while byte < 256 {
            table[byte] = [Self::DIGITS[byte >> 4], Self::DIGITS[byte & 0x0f]];
            byte += 1;
        }
        table
    };

    #[must_use]
    pub fn encode(bytes: &[u8]) -> String {
        let mut out = String::with_capacity(bytes.len() * 2);
        for &byte in bytes {
            Self::push(&mut out, byte);
        }
        out
    }

    /// Appends `byte`'s two digits.
    pub fn push(out: &mut String, byte: u8) {
        out.push_str(Self::digits(&[byte]).as_flattened().as_str());
    }

    /// Each byte's two digits, high nibble first. ASCII, so a caller appends them as one `str`
    /// with neither a check nor a write per character.
    #[must_use]
    pub fn digits<const N: usize>(bytes: &[u8; N]) -> [[ascii::Char; 2]; N] {
        bytes.map(|byte| Self::PAIRS[usize::from(byte)])
    }

    /// Canonical lowercase hex as its bytes, or `None` for any other text.
    #[must_use]
    pub fn decode(text: &str) -> Option<Vec<u8>> {
        let (pairs, rest) = text.as_bytes().as_chunks::<2>();
        if !rest.is_empty() {
            return None;
        }
        pairs
            .iter()
            .map(|pair| Some((Self::nibble(pair[0])? << 4) | Self::nibble(pair[1])?))
            .collect()
    }

    /// Canonical lowercase hex of exactly `N` bytes.
    #[must_use]
    pub fn array<const N: usize>(text: &str) -> Option<[u8; N]> {
        let (pairs, rest) = text.as_bytes().as_chunks::<2>();
        if !rest.is_empty() || pairs.len() != N {
            return None;
        }
        let mut out = [0u8; N];
        let mut invalid = 0;
        for (byte, pair) in out.iter_mut().zip(pairs) {
            let (high, low) = (
                Self::NIBBLES[usize::from(pair[0])],
                Self::NIBBLES[usize::from(pair[1])],
            );
            invalid |= high | low;
            *byte = high << 4 | low;
        }
        (invalid & 0xF0 == 0).then_some(out)
    }

    /// Each byte's value as a lowercase hex digit, or `0xFF` for a byte that is none.
    const NIBBLES: [u8; 256] = {
        let mut table = [0xFF; 256];
        let mut digit = 0u8;
        while digit < 16 {
            table[Self::DIGITS[digit as usize].to_u8() as usize] = digit;
            digit += 1;
        }
        table
    };

    const fn nibble(digit: u8) -> Option<u8> {
        match Self::NIBBLES[digit as usize] {
            0xFF => None,
            nibble => Some(nibble),
        }
    }
}
