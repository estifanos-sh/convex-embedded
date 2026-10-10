//! An exact signed integer of any width, as a count's sum and a canonical value's integer need:
//! decimal text in and out, big-endian magnitude bytes in and out, and addition.

use std::cmp::Ordering;
use std::fmt;

const BASE: u64 = 1 << 32;
const DECIMAL_CHUNK: u32 = 1_000_000_000;
const DECIMAL_DIGITS: usize = 9;

/// Sign and magnitude, the magnitude as little-endian 32-bit limbs with no high zero limb, so zero
/// has the one spelling of no limbs and no sign.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Integer {
    negative: bool,
    limbs: Vec<u32>,
}

impl Integer {
    /// A canonical decimal: an optional `-` and digits. `None` for anything else.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let (negative, digits) = text
            .strip_prefix('-')
            .map_or((false, text), |rest| (true, rest));
        if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let mut limbs = Vec::new();
        let head = digits.len() % DECIMAL_DIGITS;
        let mut chunks = if head == 0 {
            Vec::new()
        } else {
            vec![&digits[..head]]
        };
        chunks.extend(
            digits.as_bytes()[head..]
                .chunks(DECIMAL_DIGITS)
                .filter_map(|chunk| std::str::from_utf8(chunk).ok()),
        );
        for chunk in chunks {
            let value = chunk.parse::<u32>().ok()?;
            let scale = u32::try_from(10_u64.pow(u32::try_from(chunk.len()).ok()?)).ok()?;
            multiply_add(&mut limbs, scale, value);
        }
        Some(Self::of(negative, limbs))
    }

    /// The integer whose magnitude is `bytes`, big-endian.
    #[must_use]
    pub fn from_magnitude(negative: bool, bytes: &[u8]) -> Self {
        let mut limbs = Vec::with_capacity(bytes.len().div_ceil(4));
        for chunk in bytes.rchunks(4) {
            let mut limb = [0; 4];
            limb[4 - chunk.len()..].copy_from_slice(chunk);
            limbs.push(u32::from_be_bytes(limb));
        }
        Self::of(negative, limbs)
    }

    /// A signed magnitude as the wire and an image spell it, filling `bytes` exactly: a descriptor
    /// byte of sign and length, then that many big-endian bytes with no leading zero; zero is the
    /// descriptor alone, unsigned. `None` for any other spelling or a magnitude past `most` bytes.
    #[must_use]
    pub fn decode(bytes: &[u8], most: usize) -> Option<Self> {
        let (descriptor, magnitude) = bytes.split_first()?;
        let negative = descriptor & 0x80 != 0;
        let length = usize::from(descriptor & 0x7f);
        if length > most || magnitude.len() != length {
            return None;
        }
        match magnitude.first() {
            None if negative => None,
            Some(0) => None,
            _ => Some(Self::from_magnitude(negative, magnitude)),
        }
    }

    /// This integer as [`Self::decode`] reads it; `None` past the 127 bytes a descriptor spells.
    #[must_use]
    pub fn encode(&self) -> Option<Vec<u8>> {
        let magnitude = self.magnitude();
        let length = u8::try_from(magnitude.len())
            .ok()
            .filter(|length| *length <= 0x7f)?;
        let mut out = Vec::with_capacity(magnitude.len() + 1);
        out.push(if self.negative { 0x80 } else { 0x00 } | length);
        out.extend_from_slice(&magnitude);
        Some(out)
    }

    /// The magnitude as big-endian bytes with no leading zero byte: none for zero.
    #[must_use]
    pub fn magnitude(&self) -> Vec<u8> {
        let mut bytes: Vec<u8> = self
            .limbs
            .iter()
            .rev()
            .flat_map(|limb| limb.to_be_bytes())
            .collect();
        let leading = bytes.iter().take_while(|byte| **byte == 0).count();
        bytes.drain(..leading);
        bytes
    }

    /// The nearest `f64`, ties to even, as JavaScript's `Number` of a `BigInt` gives it: the
    /// number an application reads a count as.
    #[must_use]
    pub fn to_f64(&self) -> f64 {
        let bits = self.bits();
        let magnitude = if bits <= 64 {
            #[expect(clippy::cast_precision_loss, reason = "rounded to nearest, as wanted")]
            let rounded = self.window(0) as f64;
            rounded
        } else {
            // The top 64 bits, with any bit below them folded into the last so rounding to 53
            // bits sees it: the remaining bits only break a tie.
            let shift = bits - 64;
            let sticky = (0..shift).any(|bit| self.bit(bit));
            #[expect(clippy::cast_precision_loss, reason = "rounded to nearest, as wanted")]
            let top = (self.window(shift) | u64::from(sticky)) as f64;
            i32::try_from(shift)
                .ok()
                .filter(|shift| *shift < 1100)
                .map_or(f64::INFINITY, |shift| top * 2_f64.powi(shift))
        };
        if self.negative {
            -magnitude
        } else {
            magnitude
        }
    }

    /// The integer as an `i128`, when it fits.
    #[must_use]
    pub fn to_i128(&self) -> Option<i128> {
        if self.bits() > 128 {
            return None;
        }
        let magnitude = self
            .limbs
            .iter()
            .rev()
            .fold(0_u128, |value, limb| (value << 32) | u128::from(*limb));
        // A negative magnitude reaches one past `i128::MAX`: `-2^127` is `i128::MIN`.
        if self.negative {
            0_i128.checked_sub_unsigned(magnitude)
        } else {
            i128::try_from(magnitude).ok()
        }
    }

    fn bits(&self) -> usize {
        self.limbs.last().map_or(0, |last| {
            32 * (self.limbs.len() - 1) + 32 - usize::try_from(last.leading_zeros()).unwrap_or(0)
        })
    }

    fn bit(&self, at: usize) -> bool {
        self.limbs
            .get(at / 32)
            .is_some_and(|limb| (limb >> (at % 32)) & 1 == 1)
    }

    /// The 64 bits from bit `from` up.
    fn window(&self, from: usize) -> u64 {
        (0..64).fold(0, |value, at| {
            value | (u64::from(self.bit(from + at)) << at)
        })
    }

    #[must_use]
    pub const fn negative(&self) -> bool {
        self.negative
    }

    #[must_use]
    pub fn is_zero(&self) -> bool {
        self.limbs.is_empty()
    }

    /// `self + other`.
    pub fn add(&mut self, other: &Self) {
        if self.negative == other.negative {
            let sum = add_magnitudes(&self.limbs, &other.limbs);
            *self = Self::of(self.negative, sum);
            return;
        }
        match compare_magnitudes(&self.limbs, &other.limbs) {
            Ordering::Equal => *self = Self::default(),
            Ordering::Greater => {
                let difference = subtract_magnitudes(&self.limbs, &other.limbs);
                *self = Self::of(self.negative, difference);
            }
            Ordering::Less => {
                let difference = subtract_magnitudes(&other.limbs, &self.limbs);
                *self = Self::of(other.negative, difference);
            }
        }
    }

    /// `self - other`.
    pub fn subtract(&mut self, other: &Self) {
        let negated = Self::of(!other.negative, other.limbs.clone());
        self.add(&negated);
    }

    fn of(negative: bool, mut limbs: Vec<u32>) -> Self {
        while limbs.last() == Some(&0) {
            limbs.pop();
        }
        Self {
            negative: negative && !limbs.is_empty(),
            limbs,
        }
    }
}

impl From<i64> for Integer {
    fn from(value: i64) -> Self {
        let magnitude = value.unsigned_abs();
        Self::of(value < 0, vec![low(magnitude), low(magnitude >> 32)])
    }
}

impl fmt::Display for Integer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.limbs.is_empty() {
            return formatter.write_str("0");
        }
        let mut limbs = self.limbs.clone();
        let mut chunks = Vec::new();
        while !limbs.is_empty() {
            chunks.push(divide(&mut limbs, DECIMAL_CHUNK));
            while limbs.last() == Some(&0) {
                limbs.pop();
            }
        }
        if self.negative {
            formatter.write_str("-")?;
        }
        let mut chunks = chunks.into_iter().rev();
        if let Some(head) = chunks.next() {
            write!(formatter, "{head}")?;
        }
        for chunk in chunks {
            write!(formatter, "{chunk:09}")?;
        }
        Ok(())
    }
}

fn multiply_add(limbs: &mut Vec<u32>, scale: u32, add: u32) {
    let mut carry = u64::from(add);
    for limb in limbs.iter_mut() {
        let value = u64::from(*limb) * u64::from(scale) + carry;
        *limb = low(value);
        carry = value >> 32;
    }
    if carry > 0 {
        limbs.push(low(carry));
    }
}

/// Divide in place by `divisor`, answering the remainder.
fn divide(limbs: &mut [u32], divisor: u32) -> u32 {
    let mut remainder = 0_u64;
    for limb in limbs.iter_mut().rev() {
        let value = (remainder << 32) | u64::from(*limb);
        *limb = low(value / u64::from(divisor));
        remainder = value % u64::from(divisor);
    }
    low(remainder)
}

fn add_magnitudes(left: &[u32], right: &[u32]) -> Vec<u32> {
    let mut out = Vec::with_capacity(left.len().max(right.len()) + 1);
    let mut carry = 0_u64;
    for at in 0..left.len().max(right.len()) {
        let value = u64::from(left.get(at).copied().unwrap_or(0))
            + u64::from(right.get(at).copied().unwrap_or(0))
            + carry;
        out.push(low(value));
        carry = value >> 32;
    }
    if carry > 0 {
        out.push(low(carry));
    }
    out
}

/// `left - right` for `left` at least `right`.
fn subtract_magnitudes(left: &[u32], right: &[u32]) -> Vec<u32> {
    let mut out = Vec::with_capacity(left.len());
    let mut borrow = 0_u64;
    for (at, limb) in left.iter().enumerate() {
        let take = u64::from(right.get(at).copied().unwrap_or(0)) + borrow;
        let value = u64::from(*limb);
        if value >= take {
            out.push(low(value - take));
            borrow = 0;
        } else {
            out.push(low(value + BASE - take));
            borrow = 1;
        }
    }
    out
}

fn compare_magnitudes(left: &[u32], right: &[u32]) -> Ordering {
    left.len()
        .cmp(&right.len())
        .then_with(|| left.iter().rev().cmp(right.iter().rev()))
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "the low 32 bits of a limb product or quotient"
)]
const fn low(value: u64) -> u32 {
    value as u32
}
