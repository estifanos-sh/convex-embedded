//! A value's key as Convex orders it in an index (convex-backend `crates/value/src/sorting.rs`
//! `write_sort_key`, at 306d92ae7c6dd52069ada3cf191f3688895a34a9): bytes that compare as Convex
//! compares the values and are equal exactly when the values are. A set keys its members by it, a
//! plain-value list tells its values apart by it, and both render in its order.
//! `packages/embedded/src/sequence/key.ts` writes the same bytes.

use value::Value;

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

/// A fixed buffer a key is written into, front to back.
struct Cursor<'a> {
    out: &'a mut [u8],
    at: usize,
}

impl Cursor<'_> {
    fn push(&mut self, byte: u8) {
        self.extend_from_slice(&[byte]);
    }

    fn extend_from_slice(&mut self, bytes: &[u8]) {
        let end = self.at + bytes.len();
        if let Some(room) = self.out.get_mut(self.at..end) {
            room.copy_from_slice(bytes);
        }
        self.at = end;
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

    fn cursor(value: &Value, out: &mut Cursor<'_>) {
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
    fn integer(value: i64, out: &mut Cursor<'_>) {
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
    fn escaped(bytes: &[u8], out: &mut Cursor<'_>) {
        for &byte in bytes {
            out.push(byte);
            if byte == TERMINATOR {
                out.push(ESCAPE);
            }
        }
        out.push(TERMINATOR);
    }
}
