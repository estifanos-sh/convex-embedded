//! Order-preserving keys, as in `FoundationDB`'s tuple layer: a key is a run of fields, and two keys
//! compare bytewise as their fields compare in turn. A byte string escapes `00` as `00 FF` and
//! ends with `00`, so no field is a prefix of a longer one; an integer is big-endian with its sign
//! bit flipped.

use crate::error::StorageError;

const SIGN: u64 = 0x8000_0000_0000_0000;

/// A key being built, field by field.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Key(Vec<u8>);

impl Key {
    /// A key in the keyspace named by `space`.
    pub(crate) fn new(space: u8) -> Self {
        Self(vec![space])
    }

    #[must_use]
    pub(crate) fn int(mut self, value: i64) -> Self {
        self.0
            .extend_from_slice(&(u64::from_be_bytes(value.to_be_bytes()) ^ SIGN).to_be_bytes());
        self
    }

    #[must_use]
    pub(crate) fn text(self, value: &str) -> Self {
        self.bytes(value.as_bytes())
    }

    #[must_use]
    pub(crate) fn bytes(mut self, value: &[u8]) -> Self {
        for &byte in value {
            self.0.push(byte);
            if byte == 0 {
                self.0.push(0xFF);
            }
        }
        self.0.push(0);
        self
    }

    /// Bytes of a field whose width every key of its keyspace shares, so it needs no terminator.
    #[must_use]
    pub(crate) fn fixed(mut self, value: &[u8]) -> Self {
        self.0.extend_from_slice(value);
        self
    }

    /// One tag byte, for a field whose values are few and fixed.
    #[must_use]
    pub(crate) fn tag(mut self, tag: u8) -> Self {
        self.0.push(tag);
        self
    }

    pub(crate) fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    pub(crate) fn into_bytes(self) -> Vec<u8> {
        self.0
    }

    /// The first key after every key that starts with this one.
    pub(crate) fn end(&self) -> Vec<u8> {
        let mut out = self.0.clone();
        while let Some(last) = out.pop() {
            if last < 0xFF {
                out.push(last + 1);
                return out;
            }
        }
        vec![0xFF; self.0.len() + 1]
    }
}

/// The fields of a stored key, read in order.
pub(crate) struct Fields<'a>(&'a [u8]);

#[cold]
fn corrupt(what: &'static str) -> StorageError {
    StorageError::Decode {
        expected: what,
        index: 0,
        got: "a malformed key".to_owned(),
    }
}

impl<'a> Fields<'a> {
    /// The fields of `key` after its first `skip` bytes.
    pub(crate) fn new(key: &'a [u8], skip: usize) -> Self {
        Self(key.get(skip..).unwrap_or_default())
    }

    /// The next `width` bytes, a field [`Key::fixed`] wrote.
    pub(crate) fn fixed(&mut self, width: usize) -> Result<&'a [u8], StorageError> {
        let field = self
            .0
            .get(..width)
            .ok_or_else(|| corrupt("a fixed key field"))?;
        self.0 = &self.0[width..];
        Ok(field)
    }

    pub(crate) fn tag(&mut self) -> Result<u8, StorageError> {
        Ok(self.fixed(1)?[0])
    }

    pub(crate) fn bytes(&mut self) -> Result<Vec<u8>, StorageError> {
        let mut out = Vec::new();
        let mut at = 0;
        loop {
            match self.0.get(at) {
                None => return Err(corrupt("a terminated key field")),
                Some(0) if self.0.get(at + 1) == Some(&0xFF) => {
                    out.push(0);
                    at += 2;
                }
                Some(0) => {
                    self.0 = &self.0[at + 1..];
                    return Ok(out);
                }
                Some(&byte) => {
                    out.push(byte);
                    at += 1;
                }
            }
        }
    }
}
