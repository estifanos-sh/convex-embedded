//! docs/spec/storage/layout.md, Tagged

use std::cmp::Ordering;

use value::Value;

use super::id_key::Placed;
use crate::query::Ranked;

/// docs/spec/storage/layout.md, Tagged
#[derive(Debug, Clone, PartialEq)]
pub enum ColValue {
    Undefined,
    Null,
    Text(String),
    Real(f64),
    Integer(i64),
    /// docs/spec/mutations/commit/timestamps.yaml, Written
    PendingCommitTs,
    Bool(bool),
    // docs/spec/storage/layout.md, SortKey
    Compound(Value),
}

const UNDEFINED: u8 = 0x00;
const NULL: u8 = 0x01;
const INTEGER: u8 = 0x02;
const REAL: u8 = 0x03;
const BOOL: u8 = 0x04;
const TEXT: u8 = 0x05;
const MINTED: u8 = 0x06;
const ABOVE: u8 = 0x07;
const COMPOUND: u8 = 0x11;
const BETWEEN: u8 = 0x01;
const SIGN: u64 = 1 << 63;

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Parts<'a> {
    tag: u8,
    width: usize,
    word: u64,
    text: Option<&'a str>,
    compound: Option<Ranked<'a>>,
}

fn ordered_integer(value: i64) -> u64 {
    u64::from_be_bytes(value.to_be_bytes()) ^ SIGN
}

const fn ordered_real(value: f64) -> u64 {
    let bits = value.to_bits();
    bits ^ (((bits >> 63) * u64::MAX) | SIGN)
}

const fn unordered_real(key: u64) -> f64 {
    f64::from_bits(key ^ (((1 - (key >> 63)) * u64::MAX) | SIGN))
}

impl ColValue {
    #[must_use]
    pub fn of(value: Option<&Value>) -> Self {
        Self::from(value.cloned())
    }

    #[must_use]
    pub fn value(&self) -> Option<Value> {
        match self {
            Self::Undefined => None,
            Self::Null => Some(Value::Null),
            Self::Text(text) => Some(Value::String(text.clone())),
            Self::Real(number) => Some(Value::Float64(*number)),
            Self::Integer(number) => Some(Value::Int64(*number)),
            Self::Bool(flag) => Some(Value::Boolean(*flag)),
            Self::PendingCommitTs => Some(Value::CommitTs),
            Self::Compound(value) => Some(value.clone()),
        }
    }

    fn parts(&self) -> Parts<'_> {
        let word = |tag, width, word| Parts {
            tag,
            width,
            word,
            text: None,
            compound: None,
        };
        match self {
            Self::Undefined => word(UNDEFINED, 0, 0),
            Self::Null => word(NULL, 0, 0),
            Self::Integer(number) => word(INTEGER, 8, ordered_integer(*number)),
            Self::PendingCommitTs => word(INTEGER, 8, ordered_integer(i64::MAX)),
            Self::Real(number) => word(REAL, 8, ordered_real(*number)),
            Self::Bool(flag) => word(BOOL, 1, u64::from(*flag)),
            Self::Text(text) => Parts {
                text: Some(text),
                ..word(TEXT, 0, 0)
            },
            Self::Compound(value) => Parts {
                compound: Some(Ranked(value)),
                ..word(COMPOUND, 0, 0)
            },
        }
    }

    #[must_use]
    pub fn compare(&self, other: &Self) -> Ordering {
        self.parts().cmp(&other.parts())
    }

    /// docs/spec/storage/layout.md, Tagged
    #[must_use]
    pub fn encode_key(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(9);
        self.write_key(&mut out);
        out
    }

    /// docs/spec/storage/layout.md, Tagged
    pub fn write_key(&self, out: &mut Vec<u8>) {
        self.write_key_in(out, None);
    }

    pub(crate) fn write_key_in(&self, out: &mut Vec<u8>, ids: Option<&str>) {
        let parts = self.parts();
        if let Some(Ranked(value)) = parts.compound {
            return sequence::Key::write(value, out);
        }
        if let Some(text) = parts.text {
            return Self::write_text_in(out, text.as_bytes(), ids);
        }
        out.push(parts.tag);
        out.extend_from_slice(&parts.word.to_be_bytes()[8 - parts.width..]);
    }

    pub(crate) fn write_text(out: &mut Vec<u8>, text: &[u8]) {
        out.push(TEXT);
        out.extend_from_slice(text);
    }

    pub(crate) fn write_minted(out: &mut Vec<u8>, bits: &[u8; 16]) {
        out.push(MINTED);
        out.extend_from_slice(bits);
    }

    /// docs/spec/storage/layout.md, Documents
    pub(crate) fn write_text_in(out: &mut Vec<u8>, text: &[u8], ids: Option<&str>) {
        let Some(table) = ids else {
            return Self::write_text(out, text);
        };
        let Some(rest) =
            (text.strip_prefix(table.as_bytes())).and_then(|rest| rest.strip_prefix(b"|"))
        else {
            let prefix = table.bytes().chain(std::iter::once(b'|'));
            let below = text.iter().copied().lt(prefix);
            out.push(if below { TEXT } else { ABOVE });
            out.extend_from_slice(text);
            return;
        };
        match Placed::below(table, rest) {
            Some(Placed::Id(bits)) => Self::write_minted(out, &bits.to_be_bytes()),
            Some(Placed::After(bits)) => {
                Self::write_minted(out, &bits.to_be_bytes());
                out.push(BETWEEN);
                out.extend_from_slice(rest);
            }
            None => Self::write_text(out, text),
        }
    }

    #[must_use]
    pub fn decode_key(bytes: &[u8]) -> Option<Self> {
        Self::decode_key_in(bytes, None)
    }

    #[must_use]
    pub fn decode_key_in(bytes: &[u8], ids: Option<&str>) -> Option<Self> {
        let (&tag, rest) = bytes.split_first()?;
        if let (Some(table), MINTED | ABOVE) = (ids, tag) {
            return Self::decode_id(tag, rest, table).map(Self::Text);
        }
        let word = || rest.first_chunk().copied().map(u64::from_be_bytes);
        Some(match tag {
            UNDEFINED => Self::Undefined,
            NULL => Self::Null,
            INTEGER => Self::Integer(i64::from_be_bytes((word()? ^ SIGN).to_be_bytes())),
            REAL => Self::Real(unordered_real(word()?)),
            BOOL => Self::Bool(*rest.first()? != 0),
            TEXT => Self::Text(std::str::from_utf8(rest).ok()?.to_owned()),
            super::sort::BYTES | super::sort::ARRAY | super::sort::OBJECT => {
                let mut input = bytes;
                let value = super::sort::read(&mut input)?;
                return input.is_empty().then_some(Self::Compound(value));
            }
            _ => return None,
        })
    }

    /// docs/spec/storage/layout.md, Documents
    pub(crate) fn rekey(key: &mut Vec<u8>, ids: Option<&str>) -> Option<()> {
        match (ids, *key.first()?) {
            (_, UNDEFINED..=TEXT) => Some(()),
            (None, MINTED | ABOVE) => None,
            _ => {
                let value = Self::decode_key_in(key, ids)?;
                key.clear();
                value.write_key(key);
                Some(())
            }
        }
    }

    fn decode_id(tag: u8, rest: &[u8], table: &str) -> Option<String> {
        if tag == ABOVE {
            return std::str::from_utf8(rest).ok().map(str::to_owned);
        }
        let (&bits, past) = rest.split_first_chunk::<16>()?;
        match past.split_first() {
            None => Some(value::Minted { table, bits }.text()),
            Some((&BETWEEN, tail)) => Some([table, "|", std::str::from_utf8(tail).ok()?].concat()),
            Some(_) => None,
        }
    }
}

impl From<Option<Value>> for ColValue {
    /// docs/spec/storage/layout.md, Tagged
    fn from(value: Option<Value>) -> Self {
        match value {
            None => Self::Undefined,
            Some(Value::Null) => Self::Null,
            Some(Value::String(text)) => Self::Text(text),
            Some(Value::Float64(number)) => Self::Real(number),
            Some(Value::Int64(number)) => Self::Integer(number),
            Some(Value::Boolean(flag)) => Self::Bool(flag),
            Some(Value::CommitTs) => Self::PendingCommitTs,
            Some(compound @ (Value::Bytes(_) | Value::Array(_) | Value::Object(_))) => {
                Self::Compound(compound)
            }
        }
    }
}
