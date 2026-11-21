//! A value's key as Convex orders it in an index (convex-backend `crates/value/src/sorting.rs`
//! `write_sort_key`, at 306d92ae7c6dd52069ada3cf191f3688895a34a9): bytes that compare as Convex
//! compares the values and are equal exactly when the values are. A set keys its members by it, a
//! plain-value list tells its values apart by it, and both render in its order.
//! `packages/embedded/src/sequence/key.ts` writes the same bytes.

use std::cmp::Ordering;

use value::{Object, Value};

const NULL: u8 = 0x03;
const ZERO: u8 = 0x08;
const FLOAT: u8 = 0x0d;
const FALSE: u8 = 0x0e;
const TRUE: u8 = 0x0f;
const STRING: u8 = 0x10;
const BYTES: u8 = 0x11;
const ARRAY: u8 = 0x12;
const OBJECT: u8 = 0x15;
const TERMINATOR: u8 = 0x00;
const ESCAPE: u8 = 0xff;

pub struct Key;

/// Where a key's bytes go as they are spelled.
trait Sink {
    fn extend_from_slice(&mut self, bytes: &[u8]);

    fn push(&mut self, byte: u8) {
        self.extend_from_slice(&[byte]);
    }
}

/// A fixed buffer a key is written into, front to back.
struct Cursor<'a> {
    out: &'a mut [u8],
    at: usize,
}

impl Sink for Cursor<'_> {
    fn extend_from_slice(&mut self, bytes: &[u8]) {
        let end = self.at + bytes.len();
        if let Some(room) = self.out.get_mut(self.at..end) {
            room.copy_from_slice(bytes);
        }
        self.at = end;
    }
}

/// A key compared with another's bytes as it is spelled, so no copy of it is made.
struct Against<'a> {
    other: &'a [u8],
    at: usize,
    order: Ordering,
}

impl Sink for Against<'_> {
    fn extend_from_slice(&mut self, bytes: &[u8]) {
        if self.order != Ordering::Equal {
            return;
        }
        let rest = self.other.get(self.at..).unwrap_or_default();
        let shared = bytes.len().min(rest.len());
        self.order = bytes
            .get(..shared)
            .cmp(&rest.get(..shared))
            .then(bytes.len().cmp(&shared));
        self.at += bytes.len();
    }
}

impl Key {
    #[must_use]
    pub fn of(value: &Value) -> Vec<u8> {
        let mut out = vec![0; Self::len(value)];
        Self::fill(value, &mut out);
        out
    }

    /// `value`'s key written into `out`, which holds [`Self::len`] bytes.
    pub fn fill(value: &Value, out: &mut [u8]) {
        Self::cursor(value, &mut Cursor { out, at: 0 });
    }

    /// How `value`'s key orders against `key`, spelled and compared as it goes.
    #[must_use]
    pub fn order(value: &Value, key: &[u8]) -> Ordering {
        let mut against = Against {
            other: key,
            at: 0,
            order: Ordering::Equal,
        };
        Self::cursor(value, &mut against);
        match against.order {
            Ordering::Equal if against.at < key.len() => Ordering::Less,
            order => order,
        }
    }

    /// The value `key` spells, none where no value's key is `key`. A commit timestamp's key is a
    /// null's, so it decodes as a null.
    #[must_use]
    pub fn decode(key: &[u8]) -> Option<Value> {
        let mut at = 0;
        let value = Self::read(key, &mut at)?;
        (at == key.len()).then_some(value)
    }

    /// `value`'s key appended to `out`.
    pub fn write(value: &Value, out: &mut Vec<u8>) {
        let at = out.len();
        out.resize(at + Self::len(value), 0);
        if let Some(room) = out.get_mut(at..) {
            Self::fill(value, room);
        }
    }

    /// The byte length of `value`'s key, so a key is allocated once at its size.
    #[must_use]
    pub fn len(value: &Value) -> usize {
        match value {
            Value::Null | Value::CommitTs | Value::Boolean(_) | Value::Int64(0) => 1,
            Value::Int64(value) => {
                1 + match value {
                    -128..=127 => 1,
                    -32_768..=32_767 => 2,
                    -2_147_483_648..=2_147_483_647 => 4,
                    _ => 8,
                }
            }
            Value::Float64(_) => 9,
            Value::String(value) => 2 + Self::escaped_len(value.as_bytes()),
            Value::Bytes(value) => 2 + Self::escaped_len(value),
            Value::Array(items) => 2 + items.iter().map(Self::len).sum::<usize>(),
            Value::Object(fields) => {
                2 + fields
                    .iter()
                    .map(|(key, value)| {
                        1 + Self::escaped_len(key.as_bytes())
                            + usize::from(key.is_empty())
                            + Self::len(value)
                    })
                    .sum::<usize>()
            }
        }
    }

    fn escaped_len(bytes: &[u8]) -> usize {
        bytes.iter().fold(bytes.len(), |len, &byte| {
            len + usize::from(byte == TERMINATOR)
        })
    }

    fn cursor(value: &Value, out: &mut dyn Sink) {
        match value {
            Value::Null | Value::CommitTs => out.push(NULL),
            Value::Boolean(value) => out.push(if *value { TRUE } else { FALSE }),
            Value::Int64(value) => Self::integer(*value, out),
            Value::Float64(value) => {
                let bits = if value.is_nan() {
                    f64::NAN.to_bits()
                } else {
                    value.to_bits()
                };
                let ordered = if bits >> 63 == 1 {
                    !bits
                } else {
                    bits | 1 << 63
                };
                out.push(FLOAT);
                out.extend_from_slice(&ordered.to_be_bytes());
            }
            Value::String(value) => {
                out.push(STRING);
                Self::escaped(value.as_bytes(), out);
            }
            Value::Bytes(value) => {
                out.push(BYTES);
                Self::escaped(value, out);
            }
            Value::Array(items) => {
                out.push(ARRAY);
                for item in items {
                    Self::cursor(item, out);
                }
                out.push(TERMINATOR);
            }
            Value::Object(fields) => {
                out.push(OBJECT);
                for (key, value) in fields {
                    Self::escaped(key.as_bytes(), out);
                    // An empty field name is told apart from the object's end.
                    if key.is_empty() {
                        out.push(ESCAPE);
                    }
                    Self::cursor(value, out);
                }
                out.push(TERMINATOR);
            }
        }
    }

    /// An int64 in the fewest of 1, 2, 4 or 8 big-endian bytes, its tag that many steps from zero's.
    fn integer(value: i64, out: &mut dyn Sink) {
        let steps: u8 = match value {
            0 => {
                out.push(ZERO);
                return;
            }
            -128..=127 => 1,
            -32_768..=32_767 => 2,
            -2_147_483_648..=2_147_483_647 => 3,
            _ => 4,
        };
        out.push(if value < 0 {
            ZERO - steps
        } else {
            ZERO + steps
        });
        let width = 1_usize << (steps - 1);
        out.extend_from_slice(&value.to_be_bytes()[8 - width..]);
    }

    /// `bytes` with every terminator escaped, then a terminator.
    fn escaped(bytes: &[u8], out: &mut dyn Sink) {
        for (at, part) in bytes.split(|&byte| byte == TERMINATOR).enumerate() {
            if at > 0 {
                out.extend_from_slice(&[TERMINATOR, ESCAPE]);
            }
            out.extend_from_slice(part);
        }
        out.push(TERMINATOR);
    }

    fn read(key: &[u8], at: &mut usize) -> Option<Value> {
        let tag = *key.get(*at)?;
        *at += 1;
        Some(match tag {
            NULL => Value::Null,
            FALSE => Value::Boolean(false),
            TRUE => Value::Boolean(true),
            ZERO => Value::Int64(0),
            FLOAT => {
                let body = key.get(*at..*at + 8)?.try_into().ok()?;
                *at += 8;
                let ordered = u64::from_be_bytes(body);
                Value::Float64(f64::from_bits(if ordered >> 63 == 1 {
                    ordered ^ (1 << 63)
                } else {
                    !ordered
                }))
            }
            STRING => Value::String(String::from_utf8(Self::unescaped(key, at)?).ok()?),
            BYTES => Value::Bytes(Self::unescaped(key, at)?),
            ARRAY => {
                let mut items = Vec::new();
                while *key.get(*at)? != TERMINATOR {
                    items.push(Self::read(key, at)?);
                }
                *at += 1;
                Value::Array(items)
            }
            OBJECT => {
                let mut fields = Object::new();
                while *key.get(*at)? != TERMINATOR {
                    let name = String::from_utf8(Self::unescaped(key, at)?).ok()?;
                    if name.is_empty() || name.contains('\0') {
                        return None;
                    }
                    fields.insert(name, Self::read(key, at)?);
                }
                *at += 1;
                Value::Object(fields)
            }
            _ => Value::Int64(Self::integer_at(key, at, tag)?),
        })
    }

    /// The int64 whose tag is `tag`, its bytes following at `at`.
    fn integer_at(key: &[u8], at: &mut usize, tag: u8) -> Option<i64> {
        let steps = tag.abs_diff(ZERO);
        if !(1..=4).contains(&steps) || tag == FLOAT {
            return None;
        }
        let width = 1_usize << (steps - 1);
        let body = key.get(*at..*at + width)?;
        *at += width;
        let mut bytes = [0; 8];
        bytes.get_mut(8 - width..)?.copy_from_slice(body);
        let wide = i64::from_be_bytes(bytes);
        let spare = 64 - 8 * u32::try_from(width).ok()?;
        Some((wide << spare) >> spare)
    }

    /// The bytes up to their terminator, each escaped terminator one zero byte.
    fn unescaped(key: &[u8], at: &mut usize) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        loop {
            let rest = key.get(*at..)?;
            let end = rest.iter().position(|&byte| byte == TERMINATOR)?;
            out.extend_from_slice(rest.get(..end)?);
            *at += end + 1;
            if key.get(*at) != Some(&ESCAPE) {
                return Some(out);
            }
            *at += 1;
            out.push(TERMINATOR);
        }
    }
}
