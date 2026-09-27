//! Order-preserving keys, as in `FoundationDB`'s tuple layer: a key is a run of fields, and two keys
//! compare bytewise as their fields compare in turn. A byte string escapes `00` as `00 FF` and
//! ends with `00`, so no field is a prefix of a longer one; a small unsigned integer is one byte, or
//! a length byte and its big-endian bytes.

use crate::error::StorageError;

const SIGN: u64 = 0x8000_0000_0000_0000;

/// The first lead byte of a multi-byte [`Key::ordinal`].
const ORDINAL: u8 = 0xF8;

/// A key being built, field by field.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Key(Vec<u8>);

impl Key {
    /// A key in the keyspace named by `space`.
    pub(crate) fn new(space: u8) -> Self {
        Self(vec![space])
    }

    #[must_use]
    pub(crate) fn text(self, value: &str) -> Self {
        self.bytes(value.as_bytes())
    }

    #[must_use]
    pub(crate) fn bytes(mut self, value: &[u8]) -> Self {
        self.0.reserve(value.len() + 1);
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

    /// A small unsigned integer in order: one byte below `ORDINAL`, else a byte naming how many
    /// big-endian bytes follow.
    #[must_use]
    pub(crate) fn ordinal(mut self, value: u64) -> Self {
        if value < u64::from(ORDINAL) {
            self.0.push(value.to_le_bytes()[0]);
            return self;
        }
        let bytes = value.to_be_bytes();
        let skip = bytes.iter().take_while(|&&byte| byte == 0).count();
        self.0.push(ORDINAL + u8::try_from(7 - skip).unwrap_or(7));
        self.0.extend_from_slice(&bytes[skip..]);
        self
    }

    /// A signed integer in order: big-endian with its sign bit flipped.
    #[must_use]
    pub(crate) fn int(self, value: i64) -> Self {
        self.fixed(&(value.cast_unsigned() ^ SIGN).to_be_bytes())
    }

    /// A real in order: its IEEE bits, flipped so they order as numbers.
    #[must_use]
    pub(crate) fn real(self, value: f64) -> Self {
        let bits = value.to_bits();
        let ordered = if bits & SIGN == 0 { bits ^ SIGN } else { !bits };
        self.fixed(&ordered.to_be_bytes())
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

    /// Drops every field after the first `len` bytes, keeping the buffer for the next key.
    pub(crate) fn truncate(&mut self, len: usize) {
        self.0.truncate(len);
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

    /// A field [`Key::ordinal`] wrote.
    pub(crate) fn ordinal(&mut self) -> Result<u64, StorageError> {
        let lead = self.tag()?;
        if lead < ORDINAL {
            return Ok(u64::from(lead));
        }
        let width = usize::from(lead - ORDINAL) + 1;
        let mut bytes = [0u8; 8];
        bytes[8 - width..].copy_from_slice(self.fixed(width)?);
        Ok(u64::from_be_bytes(bytes))
    }

    /// A field [`Key::int`] wrote.
    pub(crate) fn int(&mut self) -> Result<i64, StorageError> {
        Ok((self.word()? ^ SIGN).cast_signed())
    }

    /// A field [`Key::real`] wrote.
    pub(crate) fn real(&mut self) -> Result<f64, StorageError> {
        let ordered = self.word()?;
        Ok(f64::from_bits(if ordered & SIGN == 0 {
            !ordered
        } else {
            ordered ^ SIGN
        }))
    }

    fn word(&mut self) -> Result<u64, StorageError> {
        let mut bytes = [0u8; 8];
        bytes.copy_from_slice(self.fixed(8)?);
        Ok(u64::from_be_bytes(bytes))
    }

    /// A text field [`Key::text`] wrote.
    pub(crate) fn text(&mut self) -> Result<String, StorageError> {
        String::from_utf8(self.bytes()?).map_err(|_| corrupt("a text key field"))
    }

    /// The bytes not read yet.
    #[cfg(feature = "testkit")]
    pub(crate) fn rest(&self) -> &'a [u8] {
        self.0
    }

    /// Whether every field has been read.
    pub(crate) fn done(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn tag(&mut self) -> Result<u8, StorageError> {
        Ok(self.fixed(1)?[0])
    }

    pub(crate) fn bytes(&mut self) -> Result<Vec<u8>, StorageError> {
        let (mut end, mut escapes) = (0, 0);
        loop {
            match self.0.get(end) {
                None => return Err(corrupt("a terminated key field")),
                Some(0) if self.0.get(end + 1) == Some(&0xFF) => {
                    escapes += 1;
                    end += 2;
                }
                Some(0) => break,
                Some(_) => end += 1,
            }
        }
        let (field, rest) = self.0.split_at(end);
        self.0 = &rest[1..];
        let mut out = Vec::with_capacity(end - escapes);
        let mut at = 0;
        while at < field.len() {
            out.push(field[at]);
            at += if field[at] == 0 { 2 } else { 1 };
        }
        Ok(out)
    }
}
