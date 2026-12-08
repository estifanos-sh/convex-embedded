use sha2::{Digest as _, Sha256};

use crate::{Fault, Message, Parts, Refusal};

/// The encoder of the call protocol: one buffer every value appends to, or, made by
/// [`Writer::measure`], only the count of the bytes it would hold, so an encoding can be sized
/// exactly before it is written, or, made by `Writer::hashing`, a hash fed the bytes as they are
/// written, so a digest never builds the encoding first, or, made by [`Writer::sipping`], a
/// [`crate::Sip`] hash fed them the same way, or, made by [`Writer::summing`], a 64-bit
/// FNV-1a sum of them, for an identity that never builds the encoding either, or, made by
/// [`Writer::filling`], a buffer the caller sized, so an encoding lands in its one home without a
/// buffer of its own first.
#[derive(Debug, Default)]
pub struct Writer<'a> {
    bytes: Vec<u8>,
    measured: Option<usize>,
    hashed: Option<Sha256>,
    sipped: Option<crate::sip::Feed>,
    summed: Option<u64>,
    filled: Option<(&'a mut [u8], usize)>,
    /// How many bytes a [`Self::filling`] writer was given past the end of its buffer.
    spilled: usize,
    /// Where among the bytes the pieces stand ([`Message`]).
    place: usize,
    pieces: Vec<Vec<u8>>,
    /// What a measure counted of its parts: their bytes, and at most how many pieces they leave.
    parted: (usize, usize),
}

impl<'a> Writer<'a> {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn with_capacity(bytes: usize) -> Self {
        Self {
            bytes: Vec::with_capacity(bytes),
            ..Self::default()
        }
    }

    /// A writer that writes after the bytes `bytes` holds, which [`Self::finish`] hands back with
    /// what it wrote: a caller's buffer, as a store transaction's, is encoded into in place.
    #[must_use]
    pub fn extending(bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            ..Self::default()
        }
    }

    /// Room for at least `additional` more bytes, and no more: a payload that dwarfs what the
    /// writer holds is not doubled into.
    pub fn reserve_exact(&mut self, additional: usize) {
        if self.measured.is_none() {
            self.bytes.reserve_exact(additional);
        }
    }

    /// Room for at least `additional` more bytes: the buffer doubles only when that is more, so
    /// a payload larger than what the writer holds is allocated once, at its size.
    pub fn reserve(&mut self, additional: usize) {
        if self.measured.is_none() {
            self.bytes.reserve(additional);
        }
    }

    /// A writer that holds nothing and counts what it is given.
    #[must_use]
    pub fn measure() -> Self {
        Self {
            measured: Some(0),
            ..Self::default()
        }
    }

    /// A writer that writes into `out`, front to back, so `out` is sized by a [`Self::measure`]
    /// first; what it is given past `out`'s end is refused by [`Self::filled`].
    #[must_use]
    pub fn filling(out: &'a mut [u8]) -> Self {
        Self {
            filled: Some((out, 0)),
            ..Self::default()
        }
    }

    /// A writer that holds nothing and feeds what it is given to `hash`.
    #[must_use]
    pub(crate) fn hashing(hash: Sha256) -> Self {
        Self {
            hashed: Some(hash),
            ..Self::default()
        }
    }

    /// A writer that holds nothing and feeds what it is given to `sip`'s hash.
    #[must_use]
    pub fn sipping(sip: &crate::Sip) -> Self {
        Self {
            sipped: Some(sip.feed()),
            ..Self::default()
        }
    }

    /// The hash a [`Self::sipping`] writer fed, as [`crate::Sip::hash`] of its bytes.
    #[must_use]
    pub fn sipped(self) -> [u8; 8] {
        self.sipped.map_or([0; 8], crate::sip::Feed::finish)
    }

    /// A writer that holds nothing and folds what it is given into a 64-bit FNV-1a sum.
    #[must_use]
    pub fn summing() -> Self {
        Self {
            summed: Some(0xcbf2_9ce4_8422_2325),
            ..Self::default()
        }
    }

    /// The sum a [`Self::summing`] writer folded.
    #[must_use]
    pub fn summed(&self) -> u64 {
        self.summed.unwrap_or_default()
    }

    /// How many bytes a [`Self::filling`] writer wrote, or `Overflow` when it was given more than
    /// its buffer holds.
    pub fn filled(self) -> Result<usize, Refusal> {
        match self.filled {
            Some((out, _)) if self.spilled > 0 => Err(Self::spill(out.len())),
            Some((_, at)) => Ok(at),
            None => Ok(self.bytes.len()),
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

    /// The hash a [`Self::hashing`] writer fed.
    #[must_use]
    pub(crate) fn hashed(self) -> Sha256 {
        self.hashed.unwrap_or_default()
    }

    /// The bytes written so far, held or counted.
    #[must_use]
    pub fn size(&self) -> usize {
        self.measured.unwrap_or(self.bytes.len())
    }

    /// The bytes a measured message holds itself: its size less its parts' pieces.
    #[must_use]
    pub const fn inline(&self) -> usize {
        match self.measured {
            Some(measured) => measured - self.parted.0,
            None => self.bytes.len(),
        }
    }

    /// At most how many pieces a measured message hands over.
    #[must_use]
    pub const fn parted(&self) -> usize {
        self.parted.1
    }

    /// The bytes as one buffer: a message that wrote parts is joined, once. Out of line, since
    /// every encoder finishes a writer and only a reply writes parts.
    #[must_use]
    #[inline(never)]
    pub fn finish(self) -> Vec<u8> {
        self.message().join()
    }

    /// The message as it was built: its bytes, and every part's pieces where it was written.
    #[must_use]
    pub fn message(self) -> Message {
        Message {
            bytes: self.bytes,
            place: self.place,
            pieces: self.pieces,
        }
    }

    /// `parts` as one bytes field, its pieces moved into the message rather than copied: a
    /// measure counts them apart from the bytes the writer holds ([`Self::inline`]). The first
    /// parts' pieces stand where they were written; a later one's follow the bytes written since,
    /// moved out to a piece before them.
    pub fn parts(&mut self, parts: &Parts) {
        self.count(parts.len());
        match &mut self.measured {
            Some(measured) => {
                *measured += parts.len();
                self.parted.0 += parts.len();
                self.parted.1 += 1 + parts.count();
            }
            None if self.pieces.is_empty() => {
                self.place = self.bytes.len();
                self.pieces = parts.take();
            }
            None => {
                let between = self.bytes.split_off(self.place);
                self.pieces.push(between);
                self.pieces.extend(parts.take());
            }
        }
    }

    fn push(&mut self, byte: u8) {
        self.extend(&[byte]);
    }

    fn extend(&mut self, bytes: &[u8]) {
        if let Some(hash) = &mut self.hashed {
            hash.update(bytes);
        } else if let Some(feed) = &mut self.sipped {
            feed.update(bytes);
        } else if let Some(sum) = &mut self.summed {
            for byte in bytes {
                *sum = (*sum ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
            }
        } else if let Some(measured) = &mut self.measured {
            *measured += bytes.len();
        } else if let Some((out, at)) = &mut self.filled {
            let end = *at + bytes.len();
            if let Some(room) = out.get_mut(*at..end) {
                room.copy_from_slice(bytes);
            } else {
                self.spilled += bytes.len();
            }
            *at = end;
        } else {
            self.bytes.extend_from_slice(bytes);
        }
    }

    pub fn bool(&mut self, value: bool) {
        self.push(u8::from(value));
    }

    pub fn byte(&mut self, value: u8) {
        self.push(value);
    }

    pub fn u64(&mut self, value: u64) {
        if let Some(measured) = &mut self.measured {
            *measured += Self::width(value);
        } else if self.hashed.is_none()
            && self.sipped.is_none()
            && self.summed.is_none()
            && self.filled.is_none()
        {
            Self::varint(&mut self.bytes, value);
        } else {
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

    /// The id `text`: one a device minted as `0`, its table and its sixteen bytes; any other as
    /// its length plus one and its bytes.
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
