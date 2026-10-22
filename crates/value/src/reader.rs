use std::collections::BTreeMap;

use crate::{Fault, Lax, Refusal, Writer};

/// The decoder of the call protocol over one message. It admits only the canonical encoding: a
/// varint without trailing zero groups, booleans and tags in range, UTF-8 text, map keys in
/// ascending order, and no byte after the value, so every message it reads is the one its value
/// encodes to.
#[derive(Clone, Debug)]
pub struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    #[must_use]
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    /// The refusal of what starts at byte `at`.
    #[cold]
    #[inline(never)]
    #[must_use]
    pub fn refusal_at(&self, at: usize, expected: &'static str) -> Refusal {
        Refusal {
            at,
            expected,
            fault: Fault::Malformed,
        }
    }

    #[cold]
    #[inline(never)]
    fn fault<T>(&self, fault: Fault, expected: &'static str) -> Result<T, Refusal> {
        Err(Refusal {
            at: self.at,
            expected,
            fault,
        })
    }

    /// The offset of the next byte to read.
    #[must_use]
    pub fn at(&self) -> usize {
        self.at
    }

    fn refuse<T>(&self, expected: &'static str) -> Result<T, Refusal> {
        self.fault(Fault::Malformed, expected)
    }

    /// The bytes read since offset `start`.
    #[must_use]
    pub fn since(&self, start: usize) -> &'a [u8] {
        self.bytes.get(start..self.at).unwrap_or_default()
    }

    /// The bytes not yet read.
    #[must_use]
    pub fn rest(&self) -> &'a [u8] {
        &self.bytes[self.at..]
    }

    /// The next `count` bytes, as a view of the message.
    pub fn take(&mut self, count: usize) -> Result<&'a [u8], Refusal> {
        let Some(taken) = self
            .at
            .checked_add(count)
            .and_then(|end| self.bytes.get(self.at..end))
        else {
            return self.fault(Fault::Truncated, "the bytes a field declares");
        };
        self.at += count;
        Ok(taken)
    }

    /// The next `N` bytes, a fixed-width field.
    pub fn array<const N: usize>(&mut self) -> Result<[u8; N], Refusal> {
        let mut array = [0; N];
        array.copy_from_slice(self.take(N)?);
        Ok(array)
    }

    pub fn finish(&self) -> Result<(), Refusal> {
        if self.at == self.bytes.len() {
            Ok(())
        } else {
            self.fault(Fault::Trailing, "the end of the message")
        }
    }

    pub fn byte(&mut self) -> Result<u8, Refusal> {
        let Some(&byte) = self.bytes.get(self.at) else {
            return self.fault(Fault::Truncated, "a byte");
        };
        self.at += 1;
        Ok(byte)
    }

    pub fn bool(&mut self) -> Result<bool, Refusal> {
        match self.byte()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => self.refuse("a boolean"),
        }
    }

    /// Minimal LEB128 within 64 bits: a group past the value's last is a second spelling of it,
    /// so it is refused rather than read.
    pub fn u64(&mut self) -> Result<u64, Refusal> {
        let start = self.at;
        let value = Lax::varint(self.bytes, &mut self.at)
            .or_else(|(fault, expected)| self.fault(fault, expected))?;
        if self.at - start > Writer::width(value) {
            self.at = start;
            return self.fault(Fault::NonCanonical, "a varint without trailing zero groups");
        }
        Ok(value)
    }

    pub fn u32(&mut self) -> Result<u32, Refusal> {
        let start = self.at;
        let value = self.u64()?;
        u32::try_from(value).or_else(|_| {
            self.at = start;
            self.fault(Fault::Overflow, "a 32-bit unsigned integer")
        })
    }

    pub fn i64(&mut self) -> Result<i64, Refusal> {
        let value = self.u64()?;
        Ok((value >> 1).cast_signed() ^ -(value & 1).cast_signed())
    }

    pub fn f64(&mut self) -> Result<f64, Refusal> {
        let Some(chunk) = self.bytes.get(self.at..self.at + 8) else {
            return self.fault(Fault::Truncated, "an 8-byte float");
        };
        let mut raw = [0u8; 8];
        raw.copy_from_slice(chunk);
        self.at += 8;
        Ok(f64::from_le_bytes(raw))
    }

    pub fn count(&mut self) -> Result<usize, Refusal> {
        let count = self.u64()?;
        match usize::try_from(count) {
            // Every counted item takes at least one byte, so a count past the bytes left is a
            // truncation, refused before anything is reserved for it.
            Ok(count) if count <= self.bytes.len() - self.at => Ok(count),
            _ => self.fault(Fault::Truncated, "a count within the message"),
        }
    }

    pub fn slice(&mut self) -> Result<&'a [u8], Refusal> {
        let len = self.count()?;
        let slice = &self.bytes[self.at..self.at + len];
        self.at += len;
        Ok(slice)
    }

    pub fn bytes(&mut self) -> Result<Vec<u8>, Refusal> {
        self.slice().map(<[u8]>::to_vec)
    }

    pub fn text(&mut self) -> Result<&'a str, Refusal> {
        let start = self.at;
        let slice = self.slice()?;
        std::str::from_utf8(slice).or_else(|_| {
            self.at = start;
            self.refuse("UTF-8 text")
        })
    }

    pub fn str(&mut self) -> Result<String, Refusal> {
        self.text().map(str::to_owned)
    }

    /// An id [`Writer::id`] wrote.
    pub fn id(&mut self) -> Result<String, Refusal> {
        let start = self.at;
        let Some(length) = self.u64()?.checked_sub(1) else {
            let table = self.text()?;
            let bits = self.take(16)?;
            let minted = <[u8; 16]>::try_from(bits)
                .ok()
                .filter(|_| !table.is_empty() && !table.contains('|'))
                .map(|bits| crate::Minted { table, bits }.text());
            return minted.map_or_else(|| self.refuse("a minted id's table"), Ok);
        };
        let length = usize::try_from(length).unwrap_or(usize::MAX);
        let bytes = self.take(length)?;
        std::str::from_utf8(bytes).map(str::to_owned).or_else(|_| {
            self.at = start;
            self.refuse("UTF-8 text")
        })
    }

    pub fn tag(&mut self, variants: u64) -> Result<u64, Refusal> {
        let tag = self.u64()?;
        if tag < variants {
            Ok(tag)
        } else {
            self.refuse("a declared variant")
        }
    }

    pub fn option<T>(
        &mut self,
        read: &mut dyn FnMut(&mut Self) -> Result<T, Refusal>,
    ) -> Result<Option<T>, Refusal> {
        if self.bool()? {
            read(self).map(Some)
        } else {
            Ok(None)
        }
    }

    pub fn list<T>(
        &mut self,
        read: &mut dyn FnMut(&mut Self) -> Result<T, Refusal>,
    ) -> Result<Vec<T>, Refusal> {
        let count = self.count()?;
        let mut values = Vec::with_capacity(count);
        for _ in 0..count {
            values.push(read(self)?);
        }
        Ok(values)
    }

    pub fn map<T>(
        &mut self,
        read: &mut dyn FnMut(&mut Self) -> Result<T, Refusal>,
    ) -> Result<BTreeMap<String, T>, Refusal> {
        let count = self.count()?;
        let mut values = BTreeMap::new();
        let mut last: Option<&'a str> = None;
        for _ in 0..count {
            let start = self.at;
            let key = self.text()?;
            if last.is_some_and(|last| last >= key) {
                self.at = start;
                return self.fault(Fault::NonCanonical, "map keys in ascending order");
            }
            last = Some(key);
            values.insert(key.to_owned(), read(self)?);
        }
        Ok(values)
    }
}
