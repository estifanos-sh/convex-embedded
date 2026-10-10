use std::sync::Arc;

use crate::{Object, Reader, Refusal, Writer};

const NULL: u8 = 0;
const INT64: u8 = 1;
const FLOAT64: u8 = 2;
const FALSE: u8 = 3;
const TRUE: u8 = 4;
const STRING: u8 = 5;
const BYTES: u8 = 6;
const ARRAY: u8 = 7;
const OBJECT: u8 = 8;
const COMMIT_TS: u8 = 9;

/// The one NaN a value encodes: every NaN reads back as this one, so equal values have equal bytes.
const NAN: u64 = 0x7ff8_0000_0000_0000;

/// How deep a value may nest, which bounds the decoder's stack. It is no second depth law: a row
/// is verified at Convex's 16 levels when the device writes it and arrives at 16 from Convex, and
/// only an internal wrapper of a row (a revision's value, say) nests past that.
pub const MAX_DEPTH: usize = 64;

/// A Convex value, and the one encoding the product carries it in: a tag byte, then the payload.
///
/// An integer is a zigzag varint, a float its eight little-endian bytes (every NaN as one), text
/// and bytes their length then themselves, an array its count then its items, and an object its
/// count then its fields in ascending UTF-8 order of their names, each name once. `CommitTs` is
/// the placeholder a pending commit timestamp stands in as until its commit resolves it. The
/// decoder admits only these bytes, so a value has exactly one encoding.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Int64(i64),
    Float64(f64),
    Boolean(bool),
    String(String),
    Bytes(Vec<u8>),
    Array(Vec<Value>),
    Object(Object),
    CommitTs,
}

impl Value {
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Writer::with_capacity(self.size());
        self.write(&mut out);
        out.finish()
    }

    /// The value `bytes` encode, or where they stop being its canonical encoding.
    pub fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut input = Reader::new(bytes);
        let value = Self::read(&mut input)?;
        input.finish()?;
        Ok(value)
    }

    pub fn write(&self, out: &mut Writer) {
        match self {
            Self::Null => out.byte(NULL),
            Self::Int64(value) => {
                out.byte(INT64);
                out.i64(*value);
            }
            Self::Float64(value) => {
                out.byte(FLOAT64);
                out.f64(if value.is_nan() {
                    f64::from_bits(NAN)
                } else {
                    *value
                });
            }
            Self::Boolean(value) => out.byte(if *value { TRUE } else { FALSE }),
            Self::String(value) => {
                out.byte(STRING);
                out.str(value);
            }
            Self::Bytes(value) => {
                out.byte(BYTES);
                out.bytes(value);
            }
            Self::Array(items) => {
                out.byte(ARRAY);
                out.list(items, &mut |out, item| item.write(out));
            }
            Self::Object(fields) => {
                out.byte(OBJECT);
                out.count(fields.len());
                for (name, value) in fields {
                    out.str(name);
                    value.write(out);
                }
            }
            Self::CommitTs => out.byte(COMMIT_TS),
        }
    }

    pub fn read(input: &mut Reader<'_>) -> Result<Self, Refusal> {
        Self::nested(input, 0)
    }

    /// Reads past one value without building it: a caller that wants a few fields of a row skips
    /// the rest at the cost of their bytes, never of their allocations.
    pub fn skip(input: &mut Reader<'_>) -> Result<(), Refusal> {
        // Each open array or object, with how many values it has left; an object's values each
        // follow their name.
        let mut open: Vec<(bool, usize)> = vec![(false, 1)];
        while let Some((named, left)) = open.last_mut() {
            if *left == 0 {
                open.pop();
                continue;
            }
            *left -= 1;
            if *named {
                input.slice()?;
            }
            let at = input.at();
            match input.byte()? {
                NULL | FALSE | TRUE | COMMIT_TS => {}
                INT64 => {
                    input.i64()?;
                }
                FLOAT64 => {
                    input.f64()?;
                }
                STRING | BYTES => {
                    input.slice()?;
                }
                ARRAY => {
                    let count = input.count()?;
                    open.push((false, count));
                }
                OBJECT => {
                    let count = input.count()?;
                    open.push((true, count));
                }
                _ => return Err(input.refusal_at(at, "a value tag")),
            }
        }
        Ok(())
    }

    fn nested(input: &mut Reader<'_>, depth: usize) -> Result<Self, Refusal> {
        let at = input.at();
        Ok(match input.byte()? {
            NULL => Self::Null,
            INT64 => Self::Int64(input.i64()?),
            FLOAT64 => {
                let value = input.f64()?;
                if value.is_nan() && value.to_bits() != NAN {
                    return Err(input.refusal_at(at, "a canonical NaN"));
                }
                Self::Float64(value)
            }
            FALSE => Self::Boolean(false),
            TRUE => Self::Boolean(true),
            STRING => Self::String(input.str()?),
            BYTES => Self::Bytes(input.bytes()?),
            ARRAY | OBJECT if depth >= MAX_DEPTH => {
                return Err(input.refusal_at(at, "a value nested within the depth limit"));
            }
            ARRAY => Self::Array(input.list(&mut |input| Self::nested(input, depth + 1))?),
            OBJECT => Self::Object(Self::fields(input, depth + 1)?),
            COMMIT_TS => Self::CommitTs,
            _ => return Err(input.refusal_at(at, "a value tag")),
        })
    }

    /// An object's fields: a count, then each name, strictly ascending, and its value.
    fn fields(input: &mut Reader<'_>, depth: usize) -> Result<Object, Refusal> {
        let count = input.count()?;
        let mut fields: Vec<(Arc<str>, Value)> = Vec::with_capacity(count);
        for _ in 0..count {
            let at = input.at();
            let name = input.text()?;
            if fields.last().is_some_and(|(last, _)| **last >= *name) {
                return Err(input.refusal_at(at, "map keys in ascending order"));
            }
            fields.push((Arc::from(name), Self::nested(input, depth)?));
        }
        Ok(Object::sorted(fields))
    }

    /// The value's size as Convex measures a document (convex-backend `crates/value/src/size.rs`):
    /// a scalar's marker, eight bytes more for a number, text and bytes between a marker and a
    /// terminator, and each object field its name and a separator. Walked without recursion.
    #[must_use]
    pub fn size(&self) -> usize {
        let mut bytes = 0;
        let mut stack = vec![self];
        while let Some(next) = stack.pop() {
            bytes += match next {
                Self::Null | Self::Boolean(_) => 1,
                Self::Int64(_) | Self::Float64(_) | Self::CommitTs => 9,
                Self::String(text) => 2 + text.len(),
                Self::Bytes(data) => 2 + data.len(),
                Self::Array(items) => {
                    stack.extend(items);
                    2
                }
                Self::Object(fields) => {
                    stack.extend(fields.values());
                    2 + fields.keys().map(|name| name.len() + 1).sum::<usize>()
                }
            };
        }
        bytes
    }

    /// How deep the value nests as Convex counts it (convex-backend `crates/value/src/lib.rs`
    /// `nesting`): one level for each array or object on the deepest path. Walked without
    /// recursion.
    #[must_use]
    pub fn nesting(&self) -> usize {
        let mut deepest = 0;
        let mut stack = vec![(self, 0)];
        while let Some((next, depth)) = stack.pop() {
            match next {
                Self::Array(items) => stack.extend(items.iter().map(|item| (item, depth + 1))),
                Self::Object(fields) => stack.extend(fields.values().map(|item| (item, depth + 1))),
                _ => continue,
            }
            deepest = deepest.max(depth + 1);
        }
        deepest
    }

    /// The field `name` of an object.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Self> {
        match self {
            Self::Object(fields) => fields.get(name),
            _ => None,
        }
    }

    /// The field `name` of an object, to change in place.
    pub fn get_mut(&mut self, name: &str) -> Option<&mut Self> {
        match self {
            Self::Object(fields) => fields.get_mut(name),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(text) => Some(text),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Boolean(value) => Some(*value),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_array(&self) -> Option<&[Self]> {
        match self {
            Self::Array(items) => Some(items),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_object(&self) -> Option<&Object> {
        match self {
            Self::Object(fields) => Some(fields),
            _ => None,
        }
    }

    /// The value an RFC 6901 JSON Pointer names: `""` the whole value, else `/`-separated
    /// tokens, `~1` spelling `/` and `~0` spelling `~`, an array token a decimal index with no
    /// leading zero.
    #[must_use]
    pub fn pointer(&self, path: &str) -> Option<&Self> {
        if path.is_empty() {
            return Some(self);
        }
        path.strip_prefix('/')?
            .split('/')
            .try_fold(self, |target, token| match target {
                Self::Object(fields) => fields.get(&unescape(token)),
                Self::Array(items) => items.get(index(token)?),
                _ => None,
            })
    }

    /// The value an RFC 6901 JSON Pointer names, to change in place.
    pub fn pointer_mut(&mut self, path: &str) -> Option<&mut Self> {
        if path.is_empty() {
            return Some(self);
        }
        path.strip_prefix('/')?
            .split('/')
            .try_fold(self, |target, token| match target {
                Self::Object(fields) => fields.get_mut(&unescape(token)),
                Self::Array(items) => items.get_mut(index(token)?),
                _ => None,
            })
    }
}

fn unescape(token: &str) -> String {
    token.replace("~1", "/").replace("~0", "~")
}

fn index(token: &str) -> Option<usize> {
    let digits = token.bytes().all(|byte| byte.is_ascii_digit());
    (digits && !token.is_empty() && (token == "0" || !token.starts_with('0')))
        .then(|| token.parse().ok())
        .flatten()
}
