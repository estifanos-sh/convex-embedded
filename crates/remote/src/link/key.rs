//! Index sort keys as a lease's streams bound them (docs/spec/sync/peers.yaml, Projected), the
//! device's port of `packages/embedded/src/server/key.ts`'s `IndexKey`: a tuple of Convex values
//! encoded so that comparing the bytes orders the tuples as Convex's index does. A string or bytes
//! element escapes `0x00` as `0x00 0xff` and ends at `0x00`, below every tag, so a tuple sorts
//! before any tuple it prefixes.

use value::Value;

const END: u8 = 0x00;
const UNDEFINED: u8 = 0x01;
const NULL: u8 = 0x02;
const INT64: u8 = 0x03;
const FLOAT64: u8 = 0x04;
const BOOLEAN: u8 = 0x05;
const STRING: u8 = 0x06;
const BYTES: u8 = 0x07;
const ARRAY: u8 = 0x08;
const OBJECT: u8 = 0x09;
/// Above every tag, so a bound built from it sorts after each key that starts with its prefix.
const TOP: u8 = 0xff;
const SIGN: u64 = 1 << 63;

/// The key of a tuple of index field values, each `None` where the row holds no such field.
#[derive(Default)]
pub struct IndexKey {
    bytes: Vec<u8>,
}

impl IndexKey {
    #[must_use]
    pub const fn new() -> Self {
        Self { bytes: Vec::new() }
    }

    /// The key with `value` appended as its next element.
    pub fn push(&mut self, value: Option<&Value>) {
        match value {
            None => self.bytes.push(UNDEFINED),
            Some(value) => self.value(value),
        }
    }

    /// A bound above every key that starts with this one.
    #[must_use]
    pub fn above(&self) -> Vec<u8> {
        let mut bound = self.bytes.clone();
        bound.push(TOP);
        bound
    }

    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    fn value(&mut self, value: &Value) {
        match value {
            Value::Null => self.bytes.push(NULL),
            Value::Int64(number) => {
                self.bytes.push(INT64);
                self.bytes
                    .extend_from_slice(&(number.cast_unsigned() ^ SIGN).to_be_bytes());
            }
            Value::CommitTs => {
                self.bytes.push(INT64);
                self.bytes.extend_from_slice(&u64::MAX.to_be_bytes());
            }
            Value::Float64(number) => self.float(*number),
            Value::Boolean(flag) => self.bytes.extend_from_slice(&[BOOLEAN, u8::from(*flag)]),
            Value::String(text) => {
                self.bytes.push(STRING);
                self.escaped(text.as_bytes());
            }
            Value::Bytes(bytes) => {
                self.bytes.push(BYTES);
                self.escaped(bytes);
            }
            Value::Array(items) => {
                self.bytes.push(ARRAY);
                for item in items {
                    self.value(item);
                }
                self.bytes.push(END);
            }
            Value::Object(fields) => {
                self.bytes.push(OBJECT);
                let mut names: Vec<(&str, &Value)> = fields.iter().collect();
                // JavaScript's default sort, which `IndexKey` orders an object's keys by.
                names
                    .sort_by(|(left, _), (right, _)| left.encode_utf16().cmp(right.encode_utf16()));
                for (name, field) in names {
                    self.bytes.push(STRING);
                    self.escaped(name.as_bytes());
                    self.value(field);
                }
                self.bytes.push(END);
            }
        }
    }

    /// A float in IEEE total order (-0 below 0): every NaN is the positive one the codec writes,
    /// above every number.
    fn float(&mut self, number: f64) {
        if number.is_nan() {
            self.bytes.extend_from_slice(&[FLOAT64, 2]);
            return;
        }
        let bits = number.to_bits();
        let word = if bits & SIGN == 0 { bits ^ SIGN } else { !bits };
        self.bytes.extend_from_slice(&[FLOAT64, 1]);
        self.bytes.extend_from_slice(&word.to_be_bytes());
    }

    fn escaped(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.bytes.push(*byte);
            if *byte == END {
                self.bytes.push(TOP);
            }
        }
        self.bytes.push(END);
    }
}
