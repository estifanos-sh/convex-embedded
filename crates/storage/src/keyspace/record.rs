//! A stored record's columns, written and read in one fixed order per table: an integer is a
//! zigzag varint, a real its eight little-endian bytes, text and bytes a varint length and the
//! bytes, and an optional column a presence byte before its value.

use crate::error::StorageError;

/// The layout identity's name for the bytes every record codec writes: a codec that writes other
/// bytes changes it, so a store an earlier codec wrote is refused.
pub(crate) const PINNED: u64 = 0xfa22_a858_0d33_f387;

/// A record being written, column by column.
#[derive(Default)]
pub(crate) struct Record(Vec<u8>);

impl Record {
    fn varint(&mut self, mut value: u64) {
        loop {
            let low = value.to_le_bytes()[0] & 0x7f;
            value >>= 7;
            if value == 0 {
                self.0.push(low);
                return;
            }
            self.0.push(low | 0x80);
        }
    }

    #[must_use]
    pub(crate) fn int(mut self, value: i64) -> Self {
        self.varint(((value << 1) ^ (value >> 63)).cast_unsigned());
        self
    }

    #[must_use]
    pub(crate) fn real(mut self, value: f64) -> Self {
        self.0.extend_from_slice(&value.to_le_bytes());
        self
    }

    #[must_use]
    pub(crate) fn bytes(mut self, value: &[u8]) -> Self {
        self.varint(value.len() as u64);
        self.0.extend_from_slice(value);
        self
    }

    #[must_use]
    pub(crate) fn text(self, value: &str) -> Self {
        self.bytes(value.as_bytes())
    }

    #[must_use]
    pub(crate) fn flag(mut self, value: bool) -> Self {
        self.0.push(u8::from(value));
        self
    }

    #[must_use]
    pub(crate) fn opt_text(self, value: Option<&str>) -> Self {
        match value {
            Some(text) => self.flag(true).text(text),
            None => self.flag(false),
        }
    }

    #[must_use]
    pub(crate) fn opt_bytes(self, value: Option<&[u8]>) -> Self {
        match value {
            Some(bytes) => self.flag(true).bytes(bytes),
            None => self.flag(false),
        }
    }

    #[must_use]
    pub(crate) fn opt_int(self, value: Option<i64>) -> Self {
        match value {
            Some(int) => self.flag(true).int(int),
            None => self.flag(false),
        }
    }

    /// A count of entries that follow.
    #[must_use]
    pub(crate) fn count(self, count: usize) -> Self {
        self.int(i64::try_from(count).unwrap_or(i64::MAX))
    }

    /// A Convex value in its canonical encoding.
    #[must_use]
    pub(crate) fn value(self, value: &value::Value) -> Self {
        self.bytes(&value.encode())
    }

    #[must_use]
    pub(crate) fn opt_value(self, value: Option<&value::Value>) -> Self {
        match value {
            Some(value) => self.flag(true).value(value),
            None => self.flag(false),
        }
    }

    pub(crate) fn into_bytes(self) -> Vec<u8> {
        self.0
    }
}

/// A stored record's columns, read in the order they were written.
pub(crate) struct Values<'a>(&'a [u8]);

#[cold]
#[inline(never)]
fn corrupt() -> StorageError {
    StorageError::Decode {
        expected: "stored record",
        index: 0,
        got: "a malformed record".to_owned(),
    }
}

impl<'a> Values<'a> {
    pub(crate) const fn new(bytes: &'a [u8]) -> Self {
        Self(bytes)
    }

    fn take(&mut self, width: usize) -> Result<&'a [u8], StorageError> {
        let taken = self.0.get(..width).ok_or_else(corrupt)?;
        self.0 = &self.0[width..];
        Ok(taken)
    }

    fn varint(&mut self) -> Result<u64, StorageError> {
        let mut value = 0u64;
        for shift in (0..64).step_by(7) {
            let byte = self.take(1)?[0];
            // Only the shortest spelling of a value is accepted, so a record has one encoding.
            if (shift > 0 && byte == 0) || (shift == 63 && byte > 1) {
                return Err(corrupt());
            }
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(corrupt())
    }

    pub(crate) fn int(&mut self) -> Result<i64, StorageError> {
        let raw = self.varint()?;
        Ok((raw >> 1).cast_signed() ^ -(raw & 1).cast_signed())
    }

    pub(crate) fn real(&mut self) -> Result<f64, StorageError> {
        let mut bytes = [0u8; 8];
        bytes.copy_from_slice(self.take(8)?);
        Ok(f64::from_le_bytes(bytes))
    }

    pub(crate) fn bytes(&mut self) -> Result<&'a [u8], StorageError> {
        let len = usize::try_from(self.varint()?).map_err(|_| corrupt())?;
        self.take(len)
    }

    pub(crate) fn text_ref(&mut self) -> Result<&'a str, StorageError> {
        std::str::from_utf8(self.bytes()?).map_err(|_| corrupt())
    }

    pub(crate) fn text(&mut self) -> Result<String, StorageError> {
        self.text_ref().map(str::to_owned)
    }

    pub(crate) fn flag(&mut self) -> Result<bool, StorageError> {
        match self.take(1)?[0] {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(corrupt()),
        }
    }

    pub(crate) fn opt_text(&mut self) -> Result<Option<String>, StorageError> {
        if self.flag()? {
            self.text().map(Some)
        } else {
            Ok(None)
        }
    }

    pub(crate) fn opt_bytes(&mut self) -> Result<Option<&'a [u8]>, StorageError> {
        if self.flag()? {
            self.bytes().map(Some)
        } else {
            Ok(None)
        }
    }

    /// A count of entries that follow, refused when the bytes left cannot hold that many.
    pub(crate) fn count(&mut self) -> Result<usize, StorageError> {
        usize::try_from(self.int()?)
            .ok()
            .filter(|count| *count <= self.remaining())
            .ok_or_else(corrupt)
    }

    pub(crate) fn value(&mut self) -> Result<value::Value, StorageError> {
        value::Value::decode(self.bytes()?).map_err(|_| corrupt())
    }

    pub(crate) fn opt_value(&mut self) -> Result<Option<value::Value>, StorageError> {
        if self.flag()? {
            self.value().map(Some)
        } else {
            Ok(None)
        }
    }

    /// The bytes left to read.
    pub(crate) const fn remaining(&self) -> usize {
        self.0.len()
    }

    /// Refuses bytes left after the last column.
    pub(crate) fn end(&self) -> Result<(), StorageError> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(corrupt())
        }
    }

    pub(crate) fn opt_int(&mut self) -> Result<Option<i64>, StorageError> {
        if self.flag()? {
            self.int().map(Some)
        } else {
            Ok(None)
        }
    }
}
