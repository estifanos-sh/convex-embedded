use std::sync::Arc;

use crate::{Limits, Object, Reader, Refusal, Tag, Writer};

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
            Self::Null => out.byte(Tag::NULL),
            Self::Int64(value) => {
                out.byte(Tag::INT64);
                out.i64(*value);
            }
            Self::Float64(value) => {
                out.byte(Tag::FLOAT64);
                out.f64(if value.is_nan() {
                    f64::from_bits(Tag::NAN)
                } else {
                    *value
                });
            }
            Self::Boolean(value) => out.byte(if *value { Tag::TRUE } else { Tag::FALSE }),
            Self::String(value) => {
                out.byte(Tag::STRING);
                out.str(value);
            }
            Self::Bytes(value) => {
                out.byte(Tag::BYTES);
                out.bytes(value);
            }
            Self::Array(items) => {
                out.byte(Tag::ARRAY);
                out.list(items, &mut |out, item| item.write(out));
            }
            Self::Object(fields) => {
                out.byte(Tag::OBJECT);
                out.count(fields.len());
                for (name, value) in fields {
                    out.str(name);
                    value.write(out);
                }
            }
            Self::CommitTs => out.byte(Tag::COMMIT_TS),
        }
    }

    pub fn read(input: &mut Reader<'_>) -> Result<Self, Refusal> {
        Self::nested(input, 0)
    }

    /// Reads past one value of bytes already known canonical without building it: a caller that
    /// wants a few fields of a row skips the rest at the cost of their bytes, never of an
    /// allocation.
    pub fn skip(input: &mut Reader<'_>) -> Result<(), Refusal> {
        Self::walk(input, 0, false)
    }

    /// Reads past one value, answering its bytes unbuilt: a document crosses into the store as
    /// the encoding it arrived in, which [`crate::Entries`] checks as it reads it.
    pub fn span<'a>(input: &mut Reader<'a>) -> Result<&'a [u8], Refusal> {
        let start = input.at();
        Self::walk(input, 0, false)?;
        Ok(input.since(start))
    }

    /// The value `bytes` encode with every pending commit timestamp in it written as `timestamp`,
    /// copied off the encoding without building it.
    pub fn resolve(bytes: &[u8], timestamp: i64) -> Result<Vec<u8>, Refusal> {
        let mut input = Reader::new(bytes);
        let mut out = Writer::with_capacity(bytes.len());
        Self::resolved(&mut input, &mut out, timestamp, 0)?;
        input.finish()?;
        Ok(out.finish())
    }

    fn resolved(
        input: &mut Reader<'_>,
        out: &mut Writer,
        timestamp: i64,
        depth: usize,
    ) -> Result<(), Refusal> {
        let start = input.at();
        let tag = input.clone().byte()?;
        let named = match tag {
            Tag::COMMIT_TS => {
                input.byte()?;
                out.byte(Tag::INT64);
                out.i64(timestamp);
                return Ok(());
            }
            Tag::ARRAY | Tag::OBJECT if depth >= Limits::VALUE_NESTING => {
                return Err(input.refusal_at(start, "a value nested within the depth limit"));
            }
            Tag::ARRAY => false,
            Tag::OBJECT => true,
            _ => {
                Self::skip(input)?;
                out.raw(input.since(start));
                return Ok(());
            }
        };
        input.byte()?;
        let count = input.count()?;
        out.raw(input.since(start));
        for _ in 0..count {
            if named {
                let name = input.at();
                input.slice()?;
                out.raw(input.since(name));
            }
            Self::resolved(input, out, timestamp, depth + 1)?;
        }
        Ok(())
    }

    /// Reads past one value nested `depth` levels down; with `check`, refuses what
    /// [`Self::nested`] refuses.
    pub(crate) fn walk(input: &mut Reader<'_>, depth: usize, check: bool) -> Result<(), Refusal> {
        let at = input.at();
        match input.byte()? {
            Tag::NULL | Tag::FALSE | Tag::TRUE | Tag::COMMIT_TS => {}
            Tag::INT64 => {
                input.i64()?;
            }
            Tag::FLOAT64 => {
                let value = input.f64()?;
                if check && value.is_nan() && value.to_bits() != Tag::NAN {
                    return Err(input.refusal_at(at, "a canonical NaN"));
                }
            }
            Tag::STRING if check => {
                input.text()?;
            }
            Tag::STRING | Tag::BYTES => {
                input.slice()?;
            }
            Tag::ARRAY | Tag::OBJECT if depth >= Limits::VALUE_NESTING => {
                return Err(input.refusal_at(at, "a value nested within the depth limit"));
            }
            Tag::ARRAY => {
                for _ in 0..input.count()? {
                    Self::walk(input, depth + 1, check)?;
                }
            }
            Tag::OBJECT => {
                let mut last: Option<&[u8]> = None;
                for _ in 0..input.count()? {
                    let at = input.at();
                    let name = if check {
                        input.text()?.as_bytes()
                    } else {
                        input.slice()?
                    };
                    if check && last.is_some_and(|last| last >= name) {
                        return Err(input.refusal_at(at, "map keys in ascending order"));
                    }
                    last = Some(name);
                    Self::walk(input, depth + 1, check)?;
                }
            }
            _ => return Err(input.refusal_at(at, "a value tag")),
        }
        Ok(())
    }

    /// Reads past one value without building it, answering its [`Self::size`]: a row's Convex
    /// size is read off its bytes. Only an array or object allocates, for the containers it
    /// holds open.
    pub fn measure(input: &mut Reader<'_>) -> Result<usize, Refusal> {
        let mut bytes = 0;
        // Each open array or object below the value, with how many values it has left; an
        // object's values each follow their name.
        let mut open: Vec<(bool, usize)> = Vec::new();
        let mut top = true;
        loop {
            let named = match open.last_mut() {
                Some((_, 0)) => {
                    open.pop();
                    continue;
                }
                Some((named, left)) => {
                    *left -= 1;
                    *named
                }
                None if top => {
                    top = false;
                    false
                }
                None => return Ok(bytes),
            };
            if named {
                bytes += input.slice()?.len() + 1;
            }
            let at = input.at();
            bytes += match input.byte()? {
                Tag::NULL | Tag::FALSE | Tag::TRUE => 1,
                Tag::COMMIT_TS => 9,
                Tag::INT64 => {
                    input.i64()?;
                    9
                }
                Tag::FLOAT64 => {
                    input.f64()?;
                    9
                }
                Tag::STRING | Tag::BYTES => 2 + input.slice()?.len(),
                Tag::ARRAY => {
                    open.push((false, input.count()?));
                    2
                }
                Tag::OBJECT => {
                    open.push((true, input.count()?));
                    2
                }
                _ => return Err(input.refusal_at(at, "a value tag")),
            };
        }
    }

    fn nested(input: &mut Reader<'_>, depth: usize) -> Result<Self, Refusal> {
        let at = input.at();
        Ok(match input.byte()? {
            Tag::NULL => Self::Null,
            Tag::INT64 => Self::Int64(input.i64()?),
            Tag::FLOAT64 => {
                let value = input.f64()?;
                if value.is_nan() && value.to_bits() != Tag::NAN {
                    return Err(input.refusal_at(at, "a canonical NaN"));
                }
                Self::Float64(value)
            }
            Tag::FALSE => Self::Boolean(false),
            Tag::TRUE => Self::Boolean(true),
            Tag::STRING => Self::String(input.str()?),
            Tag::BYTES => Self::Bytes(input.bytes()?),
            // The decoder's stack bound, no second depth law: a row is verified at Convex's 16 levels
            // when the device writes it, and only an internal wrapper of a row nests past that.
            Tag::ARRAY | Tag::OBJECT if depth >= Limits::VALUE_NESTING => {
                return Err(input.refusal_at(at, "a value nested within the depth limit"));
            }
            Tag::ARRAY => Self::Array(input.list(&mut |input| Self::nested(input, depth + 1))?),
            Tag::OBJECT => Self::Object(Self::fields(input, depth + 1)?),
            Tag::COMMIT_TS => Self::CommitTs,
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
        Self::sum(vec![self])
    }

    /// The sizes of the values on `stack` and of everything they hold, summed.
    pub(crate) fn sum(mut stack: Vec<&Self>) -> usize {
        let mut bytes = 0;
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
                    fields.node()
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
