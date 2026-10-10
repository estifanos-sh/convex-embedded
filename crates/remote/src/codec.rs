use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

use crate::{sync::Value, ConvexArgs};

/// A wire number: JSON and JavaScript carry every number as a double.
pub struct Number;

impl Number {
    /// The integer an `f64` holds exactly, or `None`: a fraction or a magnitude past `i64` is
    /// not an integer at all.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the value is finite, integral, and inside i64's range on the line above"
    )]
    #[must_use]
    pub fn decode(value: f64) -> Option<i64> {
        const LIMIT: f64 = 9_223_372_036_854_775_808.0;
        (value.fract() == 0.0 && (-LIMIT..LIMIT).contains(&value)).then_some(value as i64)
    }

    /// A count as the double the wire carries; every count here is far below 2^53.
    #[expect(
        clippy::cast_precision_loss,
        reason = "ordinals, byte sizes, and milliseconds all sit far below 2^53"
    )]
    #[must_use]
    pub fn encode(value: i64) -> f64 {
        value as f64
    }
}

/// A Convex object built a field at a time, as a request's arguments carry it.
#[derive(Default)]
pub(crate) struct Object(BTreeMap<String, Value>);

impl Object {
    #[must_use]
    pub(crate) fn value(mut self, name: &str, value: Value) -> Self {
        self.0.insert(name.to_owned(), value);
        self
    }

    #[must_use]
    pub(crate) fn text(self, name: &str, text: &str) -> Self {
        self.value(name, Value::String(text.to_owned()))
    }

    #[must_use]
    pub(crate) fn bytes(self, name: &str, bytes: &[u8]) -> Self {
        self.value(name, Value::Bytes(bytes.to_vec()))
    }

    /// A count or millisecond time, as the double JavaScript reads it.
    #[must_use]
    pub(crate) fn number(self, name: &str, number: i64) -> Self {
        self.value(name, Value::Float64(Number::encode(number)))
    }

    /// Text, or `null` when there is none.
    #[must_use]
    pub(crate) fn nullable(self, name: &str, text: Option<&str>) -> Self {
        self.value(
            name,
            text.map_or(Value::Null, |text| Value::String(text.to_owned())),
        )
    }

    #[must_use]
    pub(crate) fn finish(self) -> Value {
        Value::Object(self.0)
    }

    /// This object as a function's arguments.
    #[must_use]
    pub(crate) fn args(self) -> ConvexArgs {
        self.0
    }

    /// The arguments `{ request }` that send this object.
    #[must_use]
    pub(crate) fn request(self) -> ConvexArgs {
        BTreeMap::from([("request".to_owned(), self.finish())])
    }
}

#[must_use]
pub(crate) fn sha256(bytes: &[u8]) -> storage::Digest {
    Sha256::digest(bytes).into()
}

#[must_use]
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}
