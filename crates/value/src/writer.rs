use sha2::{Digest as _, Sha256};

use crate::{Fault, Message, Parts, Refusal};

/// docs/spec/sync/contracts.yaml, Sink; docs/spec/runtime/value.yaml, Parted
#[derive(Debug, Default)]
pub struct Writer<'a> {
    sink: Sink<'a>,
}

/// docs/spec/sync/contracts.yaml, Sink
#[derive(Debug)]
enum Sink<'a> {
    /// docs/spec/sync/contracts.yaml, Sink
    Buffer {
        bytes: Vec<u8>,
        place: usize,
        pieces: Vec<Vec<u8>>,
    },
    /// docs/spec/sync/contracts.yaml, Sink
    Measure {
        size: usize,
        parted: (usize, usize),
    },
    Hash(Sha256),
    Sip(crate::sip::Feed),
    Sum(u64),
    /// docs/spec/sync/contracts.yaml, Sink
    Fill {
        out: &'a mut [u8],
        at: usize,
        spilled: usize,
    },
}

impl Default for Sink<'_> {
    fn default() -> Self {
        Self::held(Vec::new())
    }
}

impl Sink<'_> {
    const fn held(bytes: Vec<u8>) -> Self {
        Self::Buffer {
            bytes,
            place: 0,
            pieces: Vec::new(),
        }
    }
}

impl<'a> Writer<'a> {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn with_capacity(bytes: usize) -> Self {
        Self::extending(Vec::with_capacity(bytes))
    }

    /// docs/spec/runtime/value.yaml, Parted
    #[must_use]
    pub const fn extending(bytes: Vec<u8>) -> Self {
        Self {
            sink: Sink::held(bytes),
        }
    }

    /// docs/spec/runtime/value.yaml, Parted
    pub fn reserve_exact(&mut self, additional: usize) {
        if let Sink::Buffer { bytes, .. } = &mut self.sink {
            bytes.reserve_exact(additional);
        }
    }

    /// docs/spec/runtime/value.yaml, Parted
    pub fn reserve(&mut self, additional: usize) {
        if let Sink::Buffer { bytes, .. } = &mut self.sink {
            bytes.reserve(additional);
        }
    }

    /// docs/spec/sync/contracts.yaml, Sink
    #[must_use]
    pub const fn measure() -> Self {
        Self {
            sink: Sink::Measure {
                size: 0,
                parted: (0, 0),
            },
        }
    }

    /// docs/spec/sync/contracts.yaml, Sink
    #[must_use]
    pub const fn filling(out: &'a mut [u8]) -> Self {
        Self {
            sink: Sink::Fill {
                out,
                at: 0,
                spilled: 0,
            },
        }
    }

    /// docs/spec/sync/contracts.yaml, Sink
    #[must_use]
    pub(crate) const fn hashing(hash: Sha256) -> Self {
        Self {
            sink: Sink::Hash(hash),
        }
    }

    /// docs/spec/sync/contracts.yaml, Sink
    #[must_use]
    pub fn sipping(sip: &crate::Sip) -> Self {
        Self {
            sink: Sink::Sip(sip.feed()),
        }
    }

    /// docs/spec/sync/contracts.yaml, Sink
    #[must_use]
    pub fn sipped(self) -> [u8; 8] {
        match self.sink {
            Sink::Sip(feed) => feed.finish(),
            Sink::Buffer { .. }
            | Sink::Measure { .. }
            | Sink::Hash(_)
            | Sink::Sum(_)
            | Sink::Fill { .. } => [0; 8],
        }
    }

    /// docs/spec/sync/contracts.yaml, Sink
    #[must_use]
    pub const fn summing() -> Self {
        Self {
            sink: Sink::Sum(0xcbf2_9ce4_8422_2325),
        }
    }

    /// docs/spec/sync/contracts.yaml, Sink
    #[must_use]
    pub const fn summed(&self) -> u64 {
        match self.sink {
            Sink::Sum(sum) => sum,
            Sink::Buffer { .. }
            | Sink::Measure { .. }
            | Sink::Hash(_)
            | Sink::Sip(_)
            | Sink::Fill { .. } => 0,
        }
    }

    /// docs/spec/sync/contracts.yaml, Sink
    pub fn filled(self) -> Result<usize, Refusal> {
        match self.sink {
            Sink::Fill { out, spilled, .. } if spilled > 0 => Err(Self::spill(out.len())),
            Sink::Fill { at, .. } => Ok(at),
            Sink::Buffer { bytes, .. } => Ok(bytes.len()),
            Sink::Measure { .. } | Sink::Hash(_) | Sink::Sip(_) | Sink::Sum(_) => Ok(0),
        }
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn spill(at: usize) -> Refusal {
        Refusal {
            at,
            expected: "an encoding that fits its buffer",
            fault: Fault::Overflow,
        }
    }

    /// docs/spec/sync/contracts.yaml, Sink
    #[must_use]
    pub(crate) fn hashed(self) -> Sha256 {
        match self.sink {
            Sink::Hash(hash) => hash,
            Sink::Buffer { .. }
            | Sink::Measure { .. }
            | Sink::Sip(_)
            | Sink::Sum(_)
            | Sink::Fill { .. } => Sha256::default(),
        }
    }

    /// docs/spec/sync/contracts.yaml, Sink
    #[must_use]
    pub const fn size(&self) -> usize {
        match &self.sink {
            Sink::Buffer { bytes, .. } => bytes.len(),
            Sink::Measure { size, .. } => *size,
            Sink::Fill { at, .. } => *at,
            Sink::Hash(_) | Sink::Sip(_) | Sink::Sum(_) => 0,
        }
    }

    /// docs/spec/sync/contracts.yaml, Sink
    #[must_use]
    pub const fn inline(&self) -> usize {
        match &self.sink {
            Sink::Measure { size, parted } => *size - parted.0,
            Sink::Buffer { .. }
            | Sink::Hash(_)
            | Sink::Sip(_)
            | Sink::Sum(_)
            | Sink::Fill { .. } => self.size(),
        }
    }

    /// docs/spec/sync/contracts.yaml, Sink
    #[must_use]
    pub const fn parted(&self) -> usize {
        match &self.sink {
            Sink::Measure { parted, .. } => parted.1,
            Sink::Buffer { .. }
            | Sink::Hash(_)
            | Sink::Sip(_)
            | Sink::Sum(_)
            | Sink::Fill { .. } => 0,
        }
    }

    /// docs/spec/runtime/value.yaml, Parted
    #[must_use]
    #[inline(never)]
    pub fn finish(self) -> Vec<u8> {
        self.message().join()
    }

    /// docs/spec/runtime/value.yaml, Parted
    #[must_use]
    pub fn message(self) -> Message {
        match self.sink {
            Sink::Buffer {
                bytes,
                place,
                pieces,
            } => Message {
                bytes,
                place,
                pieces,
            },
            Sink::Measure { .. }
            | Sink::Hash(_)
            | Sink::Sip(_)
            | Sink::Sum(_)
            | Sink::Fill { .. } => Message {
                bytes: Vec::new(),
                place: 0,
                pieces: Vec::new(),
            },
        }
    }

    /// docs/spec/runtime/value.yaml, Parted
    pub fn parts(&mut self, parts: &Parts) {
        self.count(parts.len());
        match &mut self.sink {
            Sink::Measure { size, parted } => {
                *size += parts.len();
                parted.0 += parts.len();
                parted.1 += 1 + parts.count();
            }
            Sink::Buffer {
                bytes,
                place,
                pieces,
            } => {
                if pieces.is_empty() {
                    *place = bytes.len();
                    *pieces = parts.take();
                } else {
                    let between = bytes.split_off(*place);
                    pieces.push(between);
                    pieces.extend(parts.take());
                }
            }
            Sink::Hash(_) | Sink::Sip(_) | Sink::Sum(_) | Sink::Fill { .. } => {
                for piece in parts.pieces().iter() {
                    self.extend(piece);
                }
            }
        }
    }

    fn push(&mut self, byte: u8) {
        self.extend(&[byte]);
    }

    fn extend(&mut self, bytes: &[u8]) {
        match &mut self.sink {
            Sink::Buffer { bytes: held, .. } => held.extend_from_slice(bytes),
            Sink::Measure { size, .. } => *size += bytes.len(),
            Sink::Hash(hash) => hash.update(bytes),
            Sink::Sip(feed) => feed.update(bytes),
            Sink::Sum(sum) => {
                for byte in bytes {
                    *sum = (*sum ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
                }
            }
            Sink::Fill { out, at, spilled } => {
                let end = *at + bytes.len();
                if let Some(room) = out.get_mut(*at..end) {
                    room.copy_from_slice(bytes);
                } else {
                    *spilled += bytes.len();
                }
                *at = end;
            }
        }
    }

    pub fn bool(&mut self, value: bool) {
        self.push(u8::from(value));
    }

    pub fn byte(&mut self, value: u8) {
        self.push(value);
    }

    pub fn u64(&mut self, value: u64) {
        match &mut self.sink {
            Sink::Measure { size, .. } => *size += Self::width(value),
            Sink::Buffer { bytes, .. } => Self::varint(bytes, value),
            Sink::Hash(_) | Sink::Sip(_) | Sink::Sum(_) | Sink::Fill { .. } => {
                let mut spelled = [0u8; 10];
                let mut width = 0;
                let mut rest = value;
                loop {
                    let low = rest.to_le_bytes()[0] & 0x7f;
                    rest >>= 7;
                    spelled[width] = if rest == 0 { low } else { low | 0x80 };
                    width += 1;
                    if rest == 0 {
                        break;
                    }
                }
                self.extend(&spelled[..width]);
            }
        }
    }

    /// docs/spec/runtime/value.yaml, Integers; docs/spec/runtime/value.yaml, Lax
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

    /// docs/spec/runtime/value.yaml, Integers
    #[must_use]
    pub const fn width(value: u64) -> usize {
        (value | 1).bit_width().div_ceil(7) as usize
    }

    /// docs/spec/runtime/value.yaml, Encoded
    pub fn raw(&mut self, bytes: &[u8]) {
        self.extend(bytes);
    }

    pub fn u32(&mut self, value: u32) {
        self.u64(u64::from(value));
    }

    pub fn i64(&mut self, value: i64) {
        self.u64(Self::zigzag(value));
    }

    /// docs/spec/runtime/value.yaml, Integers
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

    /// docs/spec/runtime/value.yaml, Encoded; docs/spec/storage/ids.md, Minted
    pub fn id(&mut self, text: &str) {
        if let Some(minted) = crate::Minted::decode(text) {
            self.u64(0);
            self.str(minted.table);
            self.extend(&minted.bits);
        } else {
            self.count(text.len() + 1);
            self.extend(text.as_bytes());
        }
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
}
