//! docs/spec/fields/kinds.yaml, Diff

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

struct Cursor<'a> {
    out: &'a mut [u8],
    at: usize,
}

impl Cursor<'_> {
    fn extend_from_slice(&mut self, bytes: &[u8]) {
        let end = self.at + bytes.len();
        if let Some(room) = self.out.get_mut(self.at..end) {
            room.copy_from_slice(bytes);
        }
        self.at = end;
    }

    fn push(&mut self, byte: u8) {
        self.extend_from_slice(&[byte]);
    }
}

impl Key {
    #[must_use]
    pub fn of(value: &Value) -> Vec<u8> {
        let mut out = vec![0; Self::len(value)];
        Self::fill(value, &mut out);
        out
    }

    pub fn fill(value: &Value, out: &mut [u8]) {
        Self::cursor(value, &mut Cursor { out, at: 0 });
    }

    #[must_use]
    pub fn decode(key: &[u8]) -> Option<Value> {
        let mut at = 0;
        let value = Self::read(key, &mut at)?;
        (at == key.len()).then_some(value)
    }

    pub fn write(value: &Value, out: &mut Vec<u8>) {
        let at = out.len();
        out.resize(at + Self::len(value), 0);
        if let Some(room) = out.get_mut(at..) {
            Self::fill(value, room);
        }
    }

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
                    if key.is_empty() {
                        out.push(ESCAPE);
                    }
                    Self::cursor(value, out);
                }
                out.push(TERMINATOR);
            }
        }
    }

    fn steps(value: i64) -> u8 {
        match value {
            -128..=127 => 1,
            -32_768..=32_767 => 2,
            -2_147_483_648..=2_147_483_647 => 3,
            _ => 4,
        }
    }

    fn integer(value: i64, out: &mut Cursor<'_>) {
        if value == 0 {
            out.push(ZERO);
            return;
        }
        let steps = Self::steps(value);
        out.push(if value < 0 {
            ZERO - steps
        } else {
            ZERO + steps
        });
        let width = 1_usize << (steps - 1);
        out.extend_from_slice(&value.to_be_bytes()[8 - width..]);
    }

    fn escaped(bytes: &[u8], out: &mut Cursor<'_>) {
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
                loop {
                    let name = if *key.get(*at)? == TERMINATOR {
                        if key.get(*at + 1) != Some(&ESCAPE) {
                            *at += 1;
                            break;
                        }
                        *at += 2;
                        String::new()
                    } else {
                        let name = String::from_utf8(Self::unescaped(key, at)?).ok()?;
                        if name.contains('\0') {
                            return None;
                        }
                        name
                    };
                    fields.insert(name, Self::read(key, at)?);
                }
                Value::Object(fields)
            }
            _ => Value::Int64(Self::integer_at(key, at, tag)?),
        })
    }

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
        let value = (wide << spare) >> spare;
        (value != 0 && Self::steps(value) == steps && (value < 0) == (tag < ZERO)).then_some(value)
    }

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
