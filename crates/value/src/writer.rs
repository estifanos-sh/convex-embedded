use std::collections::BTreeMap;

/// The encoder of the call protocol: one buffer every value appends to, or, made by
/// [`Writer::measure`], only the count of the bytes it would hold, so an encoding can be sized
/// exactly before it is written.
#[derive(Debug, Default)]
pub struct Writer {
    bytes: Vec<u8>,
    measured: Option<usize>,
}

impl Writer {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn with_capacity(bytes: usize) -> Self {
        Self {
            bytes: Vec::with_capacity(bytes),
            measured: None,
        }
    }

    /// Room for at least `additional` more bytes, and no more: a payload that dwarfs what the
    /// writer holds is not doubled into.
    pub fn reserve_exact(&mut self, additional: usize) {
        if self.measured.is_none() {
            self.bytes.reserve_exact(additional);
        }
    }

    /// A writer that holds nothing and counts what it is given.
    #[must_use]
    pub fn measure() -> Self {
        Self {
            bytes: Vec::new(),
            measured: Some(0),
        }
    }

    /// The bytes written so far, held or counted.
    #[must_use]
    pub fn size(&self) -> usize {
        self.measured.unwrap_or(self.bytes.len())
    }

    #[must_use]
    pub fn finish(self) -> Vec<u8> {
        self.bytes
    }

    fn push(&mut self, byte: u8) {
        match &mut self.measured {
            Some(measured) => *measured += 1,
            None => self.bytes.push(byte),
        }
    }

    fn extend(&mut self, bytes: &[u8]) {
        match &mut self.measured {
            Some(measured) => *measured += bytes.len(),
            None => self.bytes.extend_from_slice(bytes),
        }
    }

    pub fn bool(&mut self, value: bool) {
        self.push(u8::from(value));
    }

    pub fn byte(&mut self, value: u8) {
        self.push(value);
    }

    pub fn u64(&mut self, value: u64) {
        match &mut self.measured {
            Some(measured) => *measured += Self::width(value),
            None => Self::varint(&mut self.bytes, value),
        }
    }

    /// Appends `value` as minimal LEB128 to a buffer a codec builds itself: the one varint
    /// spelling of the workspace, which every strict [`crate::Reader`] reads back.
    pub fn varint(out: &mut Vec<u8>, mut value: u64) {
        loop {
            let low = value.to_le_bytes()[0] & 0x7f;
            value >>= 7;
            if value == 0 {
                out.push(low);
                return;
            }
            out.push(low | 0x80);
        }
    }

    /// The bytes [`Self::varint`] spells `value` in.
    #[must_use]
    pub const fn width(value: u64) -> usize {
        (value | 1).bit_width().div_ceil(7) as usize
    }

    /// Bytes as they stand, with no length before them: a fixed-width field.
    pub fn raw(&mut self, bytes: &[u8]) {
        self.extend(bytes);
    }

    pub fn u32(&mut self, value: u32) {
        self.u64(u64::from(value));
    }

    pub fn i64(&mut self, value: i64) {
        self.u64(Self::zigzag(value));
    }

    /// `value` folded to the unsigned varint [`Self::i64`] writes: its sign in the low bit.
    #[must_use]
    pub const fn zigzag(value: i64) -> u64 {
        ((value << 1) ^ (value >> 63)).cast_unsigned()
    }

    pub fn f64(&mut self, value: f64) {
        self.extend(&value.to_le_bytes());
    }

    pub fn count(&mut self, count: usize) {
        self.u64(u64::try_from(count).unwrap_or(u64::MAX));
    }

    pub fn str(&mut self, value: &str) {
        self.bytes(value.as_bytes());
    }

    pub fn bytes(&mut self, value: &[u8]) {
        self.count(value.len());
        self.extend(value);
    }

    pub fn option<T>(&mut self, value: Option<&T>, write: &mut dyn FnMut(&mut Self, &T)) {
        match value {
            None => self.byte(0),
            Some(value) => {
                self.byte(1);
                write(self, value);
            }
        }
    }

    pub fn list<T>(&mut self, values: &[T], write: &mut dyn FnMut(&mut Self, &T)) {
        self.count(values.len());
        for value in values {
            write(self, value);
        }
    }

    pub fn map<T>(&mut self, values: &BTreeMap<String, T>, write: &mut dyn FnMut(&mut Self, &T)) {
        self.count(values.len());
        for (key, value) in values {
            self.str(key);
            write(self, value);
        }
    }
}
