//! docs/spec/sync/seal.yaml, Spelled; docs/spec/sync/keys.yaml, Texts

use value::Digest;
use zeroize::Zeroize as _;

use crate::code::{CODE, Code};
use crate::invite::{INVITE, Invitation};
use crate::request::{REQUEST, Request};

const SYMBOLS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// docs/spec/sync/seal.yaml, Spelled
const CODE_SYMBOLS: usize = 26;
const CODE_GROUPS: [usize; 4] = [7, 7, 6, 6];
const SPARE: u32 = 0b10;
const DIGITS: usize = 40;
/// docs/spec/sync/seal.yaml, Spelled
const REQUEST_SYMBOLS: usize = 2051;
const REQUEST_SPARE: u32 = 0b000;
/// docs/spec/sync/seal.yaml, Spelled
const INVITE_SYMBOLS: usize = 52;
const INVITE_SPARE: u32 = 0b001;
const INVITE_BYTES: usize = 16 + INVITE;

/// docs/spec/sync/seal.yaml, Spelled
fn encode(lead: u32, bits: u32, bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity((bytes.len() * 8).div_ceil(5) + 1);
    let mut held = lead;
    let mut count = bits;
    for byte in bytes {
        held = (held << 8) | u32::from(*byte);
        count += 8;
        while count >= 5 {
            count -= 5;
            out.push(symbol(held >> count));
        }
        held &= (1 << count) - 1;
    }
    if count > 0 {
        out.push(symbol(held << (5 - count)));
    }
    out
}

fn symbol(value: u32) -> u8 {
    usize::try_from(value & 31)
        .ok()
        .and_then(|at| SYMBOLS.get(at))
        .copied()
        .unwrap_or(b'0')
}

/// docs/spec/sync/seal.yaml, Spelled
fn value(symbol: u8) -> Option<u32> {
    let symbol = match symbol.to_ascii_uppercase() {
        b'O' => b'0',
        b'I' | b'L' => b'1',
        other => other,
    };
    SYMBOLS
        .iter()
        .position(|each| *each == symbol)
        .and_then(|at| u32::try_from(at).ok())
}

/// docs/spec/sync/seal.yaml, Spelled
fn decode<const N: usize>(symbols: &[u8], lead: u32, bits: u32) -> Option<[u8; N]> {
    let mut out = [0; N];
    let mut written = 0;
    let mut held: u32 = 0;
    let mut count: u32 = 0;
    let mut leading = bits;
    for each in symbols {
        held = (held << 5) | value(*each)?;
        count += 5;
        if leading > 0 && count >= leading {
            count -= leading;
            if held >> count != lead {
                return None;
            }
            held &= (1 << count) - 1;
            leading = 0;
        }
        if leading == 0 && count >= 8 {
            count -= 8;
            *out.get_mut(written)? = u8::try_from(held >> count).ok()?;
            written += 1;
            held &= (1 << count) - 1;
        }
    }
    (written == N && held == 0 && count < 5).then_some(out)
}

/// docs/spec/sync/seal.yaml, Spelled
fn compact(text: &str) -> Vec<u8> {
    text.bytes()
        .filter(|byte| *byte != b'-' && !byte.is_ascii_whitespace())
        .collect()
}

impl Code {
    /// docs/spec/sync/seal.yaml, Spelled
    #[must_use]
    pub fn text(&self) -> String {
        let mut symbols = encode(SPARE, 2, self.bytes());
        let mut text = String::with_capacity(CODE_SYMBOLS + CODE_GROUPS.len() - 1);
        let mut at = 0;
        for (place, group) in CODE_GROUPS.iter().enumerate() {
            if place > 0 {
                text.push('-');
            }
            for each in symbols.get(at..at + group).unwrap_or_default() {
                text.push(char::from(*each));
            }
            at += group;
        }
        symbols.zeroize();
        text
    }

    /// docs/spec/sync/seal.yaml, Spelled
    #[must_use]
    pub fn decode(text: &str) -> Option<Self> {
        let mut symbols = compact(text);
        let mut decoded = (symbols.len() == CODE_SYMBOLS)
            .then(|| decode::<CODE>(&symbols, SPARE, 2))
            .flatten();
        symbols.zeroize();
        let code = decoded.map(Self::new);
        decoded.zeroize();
        code
    }
}

impl Request {
    /// docs/spec/sync/seal.yaml, Spelled
    #[must_use]
    pub fn text(&self) -> String {
        let mut bytes = self.bytes();
        let mut symbols = encode(REQUEST_SPARE, 3, &bytes);
        bytes.zeroize();
        let text = symbols.iter().copied().map(char::from).collect();
        symbols.zeroize();
        text
    }

    /// docs/spec/sync/seal.yaml, Spelled
    #[must_use]
    pub fn decode(text: &str) -> Option<Self> {
        let mut symbols = compact(text);
        let mut decoded = (symbols.len() == REQUEST_SYMBOLS)
            .then(|| decode::<REQUEST>(&symbols, REQUEST_SPARE, 3))
            .flatten();
        symbols.zeroize();
        let request = decoded.as_ref().and_then(Self::from_bytes);
        decoded.zeroize();
        request
    }
}

impl Invitation {
    /// docs/spec/sync/seal.yaml, Spelled; docs/spec/sync/keys.yaml, Texts
    #[must_use]
    pub fn text(&self, inviter: &Digest) -> String {
        let mut bytes = [0; INVITE_BYTES];
        bytes[..16].copy_from_slice(inviter.get(..16).unwrap_or(&[0; 16]));
        bytes[16..].copy_from_slice(self.seed());
        let mut symbols = encode(INVITE_SPARE, 3, &bytes);
        bytes.zeroize();
        let text = symbols.iter().copied().map(char::from).collect();
        symbols.zeroize();
        text
    }

    /// docs/spec/sync/seal.yaml, Spelled
    #[must_use]
    pub fn decode(text: &str) -> Option<(Fingerprint, Self)> {
        let mut symbols = compact(text);
        let mut decoded = (symbols.len() == INVITE_SYMBOLS)
            .then(|| decode::<INVITE_BYTES>(&symbols, INVITE_SPARE, 3))
            .flatten();
        symbols.zeroize();
        let invite = decoded.as_ref().map(|bytes| {
            let mut prefix = [0; 16];
            let mut seed = [0; INVITE];
            prefix.copy_from_slice(&bytes[..16]);
            seed.copy_from_slice(&bytes[16..]);
            (Fingerprint { prefix }, Self::new(seed))
        });
        decoded.zeroize();
        invite
    }
}

/// docs/spec/sync/seal.yaml, Spelled
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Fingerprint {
    prefix: [u8; 16],
}

impl Fingerprint {
    #[must_use]
    pub fn new(root: &Digest) -> Self {
        let mut prefix = [0; 16];
        prefix.copy_from_slice(root.get(..16).unwrap_or(&[0; 16]));
        Self { prefix }
    }

    /// docs/spec/sync/seal.yaml, Spelled
    #[must_use]
    pub fn names(&self, root: &Digest) -> bool {
        root.get(..16) == Some(&self.prefix[..])
    }

    /// docs/spec/sync/seal.yaml, Spelled
    #[must_use]
    pub fn text(&self) -> String {
        let mut number = u128::from_be_bytes(self.prefix);
        let mut digits = [b'0'; DIGITS];
        for place in digits.iter_mut().rev() {
            *place = b'0' + u8::try_from(number % 10).unwrap_or(0);
            number /= 10;
        }
        let mut text = String::with_capacity(DIGITS + DIGITS / 5 - 1);
        for (at, digit) in digits.iter().enumerate() {
            if at > 0 && at % 5 == 0 {
                text.push(' ');
            }
            text.push(char::from(*digit));
        }
        text
    }

    /// docs/spec/sync/seal.yaml, Spelled
    #[must_use]
    pub fn decode(text: &str) -> Option<Self> {
        let digits = compact(text);
        if digits.len() != DIGITS {
            return None;
        }
        let mut number: u128 = 0;
        for digit in digits {
            if !digit.is_ascii_digit() {
                return None;
            }
            number = number
                .checked_mul(10)?
                .checked_add(u128::from(digit - b'0'))?;
        }
        Some(Self {
            prefix: number.to_be_bytes(),
        })
    }
}
