//! docs/spec/storage/layout.md, Pinned

use super::hosted::Hosted;
use crate::error::StorageError;

pub(crate) const PINNED: u64 = digest(include_str!("records.txt"));

const fn digest(generated: &str) -> u64 {
    let bytes = generated.as_bytes();
    let mut start = 0;
    let mut at = 0;
    while at + 5 <= bytes.len() {
        if bytes[at] == b'\n'
            && bytes[at + 1] == b'-'
            && bytes[at + 2] == b'-'
            && bytes[at + 3] == b'-'
            && bytes[at + 4] == b'\n'
        {
            start = at + 5;
            break;
        }
        at += 1;
    }
    let mut end = bytes.len();
    while end > start && bytes[end - 1] == b'\n' {
        end -= 1;
    }
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    while start < end {
        hash ^= bytes[start] as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
        start += 1;
    }
    hash
}

#[derive(Default)]
pub(crate) struct Record(value::Writer<'static>);

impl Record {
    pub(crate) fn exact(build: &dyn Fn(Self) -> Self) -> Vec<u8> {
        let size = build(Self::measure()).size();
        build(Self::with_capacity(size)).into_bytes()
    }

    #[must_use]
    pub(crate) fn with_capacity(bytes: usize) -> Self {
        Self(value::Writer::with_capacity(bytes))
    }

    #[must_use]
    pub(crate) fn measure() -> Self {
        Self(value::Writer::measure())
    }

    pub(crate) fn size(&self) -> usize {
        self.0.size()
    }

    #[must_use]
    pub(crate) fn int(mut self, value: i64) -> Self {
        self.0.i64(value);
        self
    }

    #[must_use]
    pub(crate) fn bytes(mut self, value: &[u8]) -> Self {
        if value.len() >= self.0.size() {
            self.0
                .reserve_exact(value::Writer::width(value.len() as u64) + value.len());
        }
        self.0.bytes(value);
        self
    }

    #[must_use]
    pub(crate) fn text(self, value: &str) -> Self {
        self.bytes(value.as_bytes())
    }

    #[must_use]
    pub(crate) fn text_after(self, previous: &str, value: &str) -> Self {
        let mut shared = previous
            .bytes()
            .zip(value.bytes())
            .take_while(|(left, right)| left == right)
            .count();
        while !value.is_char_boundary(shared) {
            shared -= 1;
        }
        self.count(shared).text(&value[shared..])
    }

    #[must_use]
    pub(crate) fn packed(mut self, value: &str) -> Self {
        if let Some((bytes, len)) = Hosted::fixed(value) {
            return self.bytes(&bytes[..len]);
        }
        self.0.count(1 + value.len());
        self.0.byte(super::hosted::TEXT);
        self.0.raw(value.as_bytes());
        self
    }

    #[must_use]
    pub(crate) fn opt_packed(self, value: Option<&str>) -> Self {
        match value {
            Some(text) => self.flag(true).packed(text),
            None => self.flag(false),
        }
    }

    #[must_use]
    pub(crate) fn flag(mut self, value: bool) -> Self {
        self.0.bool(value);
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

    #[must_use]
    pub(crate) fn count(self, count: usize) -> Self {
        self.int(i64::try_from(count).unwrap_or(i64::MAX))
    }

    #[must_use]
    pub(crate) fn value(mut self, value: &value::Value) -> Self {
        let mut measured = value::Writer::measure();
        value.write(&mut measured);
        self.0.count(measured.size());
        self.0.reserve_exact(measured.size());
        value.write(&mut self.0);
        self
    }

    #[must_use]
    pub(crate) fn opt_value(self, value: Option<&value::Value>) -> Self {
        match value {
            Some(value) => self.flag(true).value(value),
            None => self.flag(false),
        }
    }

    #[must_use]
    pub(crate) fn nested(mut self, build: &dyn Fn(Self) -> Self) -> Self {
        let size = build(Self::measure()).size();
        self.0.count(size);
        build(self)
    }

    #[must_use]
    pub(crate) fn written(mut self, write: &dyn Fn(&mut value::Writer<'static>)) -> Self {
        write(&mut self.0);
        self
    }

    #[must_use]
    pub(crate) fn raw(mut self, bytes: &[u8]) -> Self {
        self.0.raw(bytes);
        self
    }

    #[must_use]
    pub(crate) fn extending(bytes: Vec<u8>) -> Self {
        Self(value::Writer::extending(bytes))
    }

    pub(crate) fn into_bytes(self) -> Vec<u8> {
        self.0.finish()
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn packed_corrupt() -> StorageError {
    StorageError::corrupt("a packed column", "a malformed packed column".to_owned())
}

pub(crate) struct Values<'a>(value::Reader<'a>);

#[cold]
#[optimize(size)]
#[inline(never)]
fn unshared() -> StorageError {
    StorageError::corrupt(
        "a text column's shared prefix",
        "a prefix the text before it does not hold".to_owned(),
    )
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn corrupt(_: value::Refusal) -> StorageError {
    StorageError::corrupt("stored record", "a malformed record".to_owned())
}

impl<'a> Values<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Self {
        Self(value::Reader::new(bytes))
    }

    pub(crate) fn int(&mut self) -> Result<i64, StorageError> {
        self.0.i64().map_err(corrupt)
    }

    pub(crate) fn bytes(&mut self) -> Result<&'a [u8], StorageError> {
        self.0.slice().map_err(corrupt)
    }

    pub(crate) fn text_ref(&mut self) -> Result<&'a str, StorageError> {
        self.0.text().map_err(corrupt)
    }

    pub(crate) fn text(&mut self) -> Result<String, StorageError> {
        self.text_ref().map(str::to_owned)
    }

    pub(crate) fn text_after(&mut self, previous: &str) -> Result<String, StorageError> {
        let shared = usize::try_from(self.int()?).map_err(|_| unshared())?;
        let head = previous.get(..shared).ok_or_else(unshared)?;
        let rest = self.text_ref()?;
        let mut text = String::with_capacity(shared + rest.len());
        text.push_str(head);
        text.push_str(rest);
        Ok(text)
    }

    pub(crate) fn flag(&mut self) -> Result<bool, StorageError> {
        self.0.bool().map_err(corrupt)
    }

    pub(crate) fn packed(&mut self) -> Result<String, StorageError> {
        Hosted::uncolumn(self.bytes()?).ok_or_else(packed_corrupt)
    }

    pub(crate) fn opt_packed(&mut self) -> Result<Option<String>, StorageError> {
        if self.flag()? {
            self.packed().map(Some)
        } else {
            Ok(None)
        }
    }

    pub(crate) fn opt_packed_ref(&mut self) -> Result<Option<&'a [u8]>, StorageError> {
        if self.flag()? {
            Hosted::columned(self.bytes()?)
                .ok_or_else(packed_corrupt)
                .map(Some)
        } else {
            Ok(None)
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

    pub(crate) fn count(&mut self) -> Result<usize, StorageError> {
        let count = self.int()?;
        usize::try_from(count)
            .ok()
            .filter(|count| *count <= self.remaining())
            .ok_or_else(|| corrupt(self.0.refusal_at(self.0.at(), "a count within the record")))
    }

    pub(crate) fn value(&mut self) -> Result<value::Value, StorageError> {
        value::Value::decode(self.bytes()?).map_err(corrupt)
    }

    pub(crate) fn opt_value(&mut self) -> Result<Option<value::Value>, StorageError> {
        if self.flag()? {
            self.value().map(Some)
        } else {
            Ok(None)
        }
    }

    pub(crate) fn remaining(&self) -> usize {
        self.0.rest().len()
    }

    pub(crate) fn end(&self) -> Result<(), StorageError> {
        self.0.finish().map_err(corrupt)
    }

    pub(crate) fn opt_int(&mut self) -> Result<Option<i64>, StorageError> {
        if self.flag()? {
            self.int().map(Some)
        } else {
            Ok(None)
        }
    }
}
