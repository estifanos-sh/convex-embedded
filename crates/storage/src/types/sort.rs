//! convex-backend's sort key (`value/src/sorting.rs`), as [`sequence::Key`] writes it: the bytes
//! an index orders a value by, so `memcmp` over two keys is Convex's order over the values. A
//! column keys bytes, an array or an object as this key ([`super::ColValue::Compound`]), whose
//! tags sort above every scalar column tag, as those types sort above every scalar.

use value::Value;

const NULL: u8 = 0x03;
const ZERO: u8 = 0x08;
const FLOAT64: u8 = 0x0D;
const FALSE: u8 = 0x0E;
const TRUE: u8 = 0x0F;
const STRING: u8 = 0x10;
pub(super) const BYTES: u8 = 0x11;
pub(super) const ARRAY: u8 = 0x12;
pub(super) const OBJECT: u8 = 0x15;
const TERMINATOR: u8 = 0x00;
const ESCAPE: u8 = 0xFF;

/// The value whose sort key `input` starts with, `input` advanced past it.
pub(super) fn read(input: &mut &[u8]) -> Option<Value> {
    let (&tag, rest) = input.split_first()?;
    *input = rest;
    Some(match tag {
        NULL => Value::Null,
        ZERO => Value::Int64(0),
        0x04..=0x0C => {
            let width = 1usize << (tag.abs_diff(ZERO) - 1);
            let (bytes, rest) = input.split_at_checked(width)?;
            *input = rest;
            let mut full = [if tag < ZERO { 0xFF } else { 0 }; 8];
            full.get_mut(8 - width..)?.copy_from_slice(bytes);
            Value::Int64(i64::from_be_bytes(full))
        }
        FLOAT64 => {
            let (&bytes, rest) = input.split_first_chunk::<8>()?;
            *input = rest;
            let key = u64::from_be_bytes(bytes);
            let bits = if key >> 63 == 1 {
                key & !(1 << 63)
            } else {
                !key
            };
            Value::Float64(f64::from_bits(bits))
        }
        FALSE => Value::Boolean(false),
        TRUE => Value::Boolean(true),
        STRING => Value::String(String::from_utf8(unescaped(input)?).ok()?),
        BYTES => Value::Bytes(unescaped(input)?),
        ARRAY => {
            let mut items = Vec::new();
            while !ended(input) {
                items.push(read(input)?);
            }
            Value::Array(items)
        }
        OBJECT => {
            let mut fields = Vec::new();
            loop {
                let name = match *input {
                    [TERMINATOR, ESCAPE, ref rest @ ..] => {
                        *input = rest;
                        String::new()
                    }
                    [TERMINATOR, ref rest @ ..] => {
                        *input = rest;
                        break;
                    }
                    _ => String::from_utf8(unescaped(input)?).ok()?,
                };
                fields.push((name, read(input)?));
            }
            Value::Object(fields.into_iter().collect())
        }
        _ => return None,
    })
}

/// Whether `input` is at a compound's end, advanced past it when it is.
fn ended(input: &mut &[u8]) -> bool {
    match *input {
        [TERMINATOR, ref rest @ ..] => {
            *input = rest;
            true
        }
        _ => false,
    }
}

fn unescaped(input: &mut &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let at = input.iter().position(|&byte| byte == TERMINATOR)?;
        let (held, rest) = input.split_at_checked(at)?;
        out.extend_from_slice(held);
        match rest {
            [TERMINATOR, ESCAPE, past @ ..] => {
                out.push(TERMINATOR);
                *input = past;
            }
            [TERMINATOR, past @ ..] => {
                *input = past;
                return Some(out);
            }
            _ => return None,
        }
    }
}
