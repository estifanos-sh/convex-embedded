use std::collections::BTreeMap;

use crate::{Reader, Refusal, Writer};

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

#[cfg(feature = "testkit")]
thread_local! {
    /// Every value and row this thread has materialized, for the gates that a read path makes
    /// none. Per thread, as `testkit::Heap` counts, so a gate counts its own reads beside the
    /// tests a harness runs on other threads.
    pub(crate) static MATERIALIZED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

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
    Object(BTreeMap<String, Value>),
    CommitTs,
}

impl Value {
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Writer::new();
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
                out.map(fields, &mut |out, field| field.write(out));
            }
            Self::CommitTs => out.byte(COMMIT_TS),
        }
    }

    pub fn read(input: &mut Reader<'_>) -> Result<Self, Refusal> {
        #[cfg(feature = "testkit")]
        MATERIALIZED.with(|count| count.set(count.get() + 1));
        Self::nested(input, 0)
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
            OBJECT => Self::Object(input.map(&mut |input| Self::nested(input, depth + 1))?),
            COMMIT_TS => Self::CommitTs,
            _ => return Err(input.refusal_at(at, "a value tag")),
        })
    }
}
