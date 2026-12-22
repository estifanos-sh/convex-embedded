//! docs/spec/sync/contracts.yaml, Hasher; docs/spec/runtime/value.yaml, Hashed

use std::ascii;

use sha2::{Digest as _, Sha256};
use zeroize::Zeroize as _;

use crate::{Tag, Value, Writer};

/// docs/spec/runtime/value.yaml, Hashed
pub type Digest = [u8; 32];

/// docs/spec/sync/contracts.yaml, Hasher; docs/spec/runtime/value.yaml, Hashed
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Domain(&'static [u8]);

impl Domain {
    pub(crate) const fn new(spelling: &'static [u8]) -> Self {
        Self(spelling)
    }

    /// docs/spec/sync/contracts.yaml, Hasher; docs/spec/runtime/value.yaml, Hashed
    #[must_use]
    pub fn hash(self, bytes: &[u8]) -> Digest {
        let mut hasher = Hasher::new(self);
        hasher.fixed(bytes);
        hasher.finish()
    }
}

/// docs/spec/sync/contracts.yaml, Hasher; docs/spec/runtime/value.yaml, Hashed
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Keyed(&'static [u8]);

impl Keyed {
    pub(crate) const fn new(spelling: &'static [u8]) -> Self {
        Self(spelling)
    }
}

/// docs/spec/sync/contracts.yaml, Hasher; docs/spec/runtime/value.yaml, Hashed
#[derive(Clone)]
pub struct Hasher {
    inner: Sha256,
    /// docs/spec/sync/contracts.yaml, Hasher; docs/spec/runtime/value.yaml, Hashed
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

    /// docs/spec/runtime/value.yaml, Hashed; docs/spec/sync/keys.yaml, Entropy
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

    /// docs/spec/sync/contracts.yaml, Hasher
    pub fn bytes(&mut self, part: &[u8]) -> &mut Self {
        let length = u32::try_from(part.len()).unwrap_or(u32::MAX);
        self.inner.update(length.to_be_bytes());
        self.inner.update(part);
        self
    }

    /// docs/spec/sync/contracts.yaml, Hasher
    pub fn fixed(&mut self, part: &[u8]) -> &mut Self {
        self.inner.update(part);
        self
    }

    /// docs/spec/runtime/value.yaml, Unbuilt
    pub fn value(&mut self, value: &Value) -> &mut Self {
        let mut out = Writer::hashing(std::mem::take(&mut self.inner));
        value.write(&mut out);
        self.inner = out.hashed();
        self
    }

    /// docs/spec/runtime/value.yaml, Unbuilt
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

    /// docs/spec/runtime/value.yaml, Unbuilt
    pub fn written(&mut self, write: &mut dyn FnMut(&mut Writer<'_>)) -> &mut Self {
        let mut out = Writer::hashing(std::mem::take(&mut self.inner));
        write(&mut out);
        self.inner = out.hashed();
        self
    }

    /// docs/spec/runtime/value.yaml, Unbuilt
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

/// docs/spec/runtime/value.yaml, Hashed
pub struct Hex;

/// docs/spec/runtime/value.yaml, Hashed
pub struct Spelled<const N: usize = 32>([[ascii::Char; 2]; N]);

impl<const N: usize> std::ops::Deref for Spelled<N> {
    type Target = str;

    fn deref(&self) -> &str {
        self.0.as_flattened().as_str()
    }
}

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

    /// docs/spec/runtime/value.yaml, Hashed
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

    /// docs/spec/runtime/value.yaml, Hashed
    pub fn push(out: &mut String, byte: u8) {
        out.push_str(Self::digits(&[byte]).as_flattened().as_str());
    }

    /// docs/spec/runtime/value.yaml, Hashed
    #[must_use]
    pub fn digits<const N: usize>(bytes: &[u8; N]) -> [[ascii::Char; 2]; N] {
        bytes.map(|byte| Self::PAIRS[usize::from(byte)])
    }

    /// docs/spec/runtime/value.yaml, Hashed
    #[must_use]
    pub fn spelled<const N: usize>(bytes: &[u8; N]) -> Spelled<N> {
        Spelled(Self::digits(bytes))
    }

    /// docs/spec/runtime/value.yaml, Hashed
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

    /// docs/spec/runtime/value.yaml, Hashed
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

    /// docs/spec/runtime/value.yaml, Hashed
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
