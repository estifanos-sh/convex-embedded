//! The text and QR forms of a code and a fingerprint (docs/spec/sync/keys.yaml, Texts): a code's
//! text is its 128 bits after the spare bits `10`, so its first symbol is a letter from G to Q,
//! as 26 Crockford base32 symbols in groups of 7, 7, 6 and 6 joined by `-`; its QR payload is
//! `EMBEDDED-CODE:` and the 26 symbols. A fingerprint is an account root: its text is the first
//! 128 bits as 40 decimal digits in 8 groups of 5 joined by spaces; its QR payload is
//! `EMBEDDED-FINGERPRINT:` and all 256 bits as 52 symbols, the last 4 bits zero. A code's text
//! holds a letter and a fingerprint's none, and their prefixes differ, so a value decodes as one
//! of them alone.

use value::Digest;

use crate::code::{CODE, Code};

const SYMBOLS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const CODE_QR: &str = "EMBEDDED-CODE:";
const FINGERPRINT_QR: &str = "EMBEDDED-FINGERPRINT:";
/// A code's symbols, its groups, and the two spare bits before its 128.
const CODE_SYMBOLS: usize = 26;
const CODE_GROUPS: [usize; 4] = [7, 7, 6, 6];
const SPARE: u32 = 0b10;
const DIGITS: usize = 40;
const FINGERPRINT_SYMBOLS: usize = 52;

/// `bytes` after `lead`'s `bits` bits, as Crockford symbols, the last padded with zero bits.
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

/// A symbol's value, Crockford's aliases taken: `O` is 0, `I` and `L` are 1, either case.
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

/// The `N` bytes `symbols` carry after `bits` bits that must read `lead`, every padding bit zero.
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

/// `text` without the separators a person or a scanner adds: `-`, spaces and tabs.
fn compact(text: &str) -> Vec<u8> {
    text.bytes()
        .filter(|byte| !matches!(byte, b'-' | b' ' | b'\t'))
        .collect()
}

impl Code {
    /// This code's text: 26 symbols in groups of 7, 7, 6 and 6 joined by `-`.
    #[must_use]
    pub fn text(&self) -> String {
        let symbols = encode(SPARE, 2, self.bytes());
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
        text
    }

    /// This code's QR payload: `EMBEDDED-CODE:` and its 26 symbols.
    #[must_use]
    pub fn qr(&self) -> String {
        let mut qr = String::with_capacity(CODE_QR.len() + CODE_SYMBOLS);
        qr.push_str(CODE_QR);
        for each in encode(SPARE, 2, self.bytes()) {
            qr.push(char::from(each));
        }
        qr
    }

    /// The code `text` spells, as text or as a QR payload, none for anything else.
    #[must_use]
    pub fn decode(text: &str) -> Option<Self> {
        let text = text.trim();
        let symbols = compact(text.strip_prefix(CODE_QR).unwrap_or(text));
        if symbols.len() != CODE_SYMBOLS {
            return None;
        }
        decode::<CODE>(&symbols, SPARE, 2).map(Self::new)
    }
}

/// An account's fingerprint: its root, whole from a QR payload, or its first 128 bits alone from
/// the digits a person reads out.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Fingerprint {
    prefix: [u8; 16],
    rest: Option<[u8; 16]>,
}

impl Fingerprint {
    #[must_use]
    pub fn new(root: &Digest) -> Self {
        let (prefix, rest) = root.split_at(16);
        Self {
            prefix: prefix.try_into().unwrap_or_default(),
            rest: rest.try_into().ok(),
        }
    }

    /// Whether this is the fingerprint of the account rooted at `root`: its first 128 bits, and
    /// the rest where this one holds them.
    #[must_use]
    pub fn names(&self, root: &Digest) -> bool {
        let named = Self::new(root);
        named.prefix == self.prefix && self.rest.is_none_or(|rest| named.rest == Some(rest))
    }

    /// The 40 digits, in 8 groups of 5 joined by spaces.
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

    /// The QR payload: `EMBEDDED-FINGERPRINT:` and the root's 52 symbols, none from a fingerprint
    /// decoded from its digits, which hold only its first 128 bits.
    #[must_use]
    pub fn qr(&self) -> Option<String> {
        let rest = self.rest?;
        let mut root = [0; 32];
        root.get_mut(..16)?.copy_from_slice(&self.prefix);
        root.get_mut(16..)?.copy_from_slice(&rest);
        let mut qr = String::with_capacity(FINGERPRINT_QR.len() + FINGERPRINT_SYMBOLS);
        qr.push_str(FINGERPRINT_QR);
        for each in encode(0, 0, &root) {
            qr.push(char::from(each));
        }
        Some(qr)
    }

    /// The fingerprint `text` spells, as its 40 digits or as a QR payload, none for anything else.
    #[must_use]
    pub fn decode(text: &str) -> Option<Self> {
        let text = text.trim();
        if let Some(payload) = text.strip_prefix(FINGERPRINT_QR) {
            let symbols = compact(payload);
            return (symbols.len() == FINGERPRINT_SYMBOLS)
                .then(|| decode::<32>(&symbols, 0, 0))
                .flatten()
                .map(|root| Self::new(&root));
        }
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
            rest: None,
        })
    }
}
