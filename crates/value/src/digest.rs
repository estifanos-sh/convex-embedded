//! The one hash: every digest the product derives is `H(domain, framed parts)` under a domain the
//! generated registry names (`domain.rs`, from `packages/embedded/src/contract/digest.ts`), so no
//! derivation can be spelled without registering it, and no two can share an input.

use sha2::{Digest as _, Sha256};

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

/// An XXH3-64 domain, its seed drawn from its spelling: a device-only draw that no other party
/// computes and no collision can corrupt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Local(u64);

impl Local {
    pub(crate) const fn new(seed: u64) -> Self {
        Self(seed)
    }

    /// The hash of fixed-width `bytes`.
    #[must_use]
    pub fn fixed(self, bytes: &[u8]) -> u64 {
        xxhash_rust::xxh3::xxh3_64_with_seed(bytes, self.0)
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

    /// HMAC-SHA256 under `secret` (RFC 2104), its message the domain and the parts.
    #[must_use]
    pub fn keyed(domain: Keyed, secret: &[u8]) -> Self {
        let mut key = [0; BLOCK];
        if secret.len() > BLOCK {
            key[..32].copy_from_slice(&Sha256::digest(secret));
        } else {
            key[..secret.len()].copy_from_slice(secret);
        }
        let mut inner = Sha256::new();
        inner.update(key.map(|byte| byte ^ 0x36));
        inner.update(domain.0);
        Self {
            inner,
            outer: Some(key.map(|byte| byte ^ 0x5c)),
        }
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

    #[must_use]
    pub fn finish(self) -> Digest {
        let inner: Digest = self.inner.finalize().into();
        match self.outer {
            None => inner,
            Some(outer) => {
                let mut hash = Sha256::new();
                hash.update(outer);
                hash.update(inner);
                hash.finalize().into()
            }
        }
    }
}

/// Lowercase hex, the only spelling the product writes.
pub struct Hex;

impl Hex {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";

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
        out.push(char::from(Self::DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(Self::DIGITS[usize::from(byte & 0x0f)]));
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
        Self::decode(text)?.try_into().ok()
    }

    const fn nibble(digit: u8) -> Option<u8> {
        match digit {
            b'0'..=b'9' => Some(digit - b'0'),
            b'a'..=b'f' => Some(digit - b'a' + 10),
            _ => None,
        }
    }
}
