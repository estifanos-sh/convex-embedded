//! The one codec between the binary [`Value`] the store keeps and Convex JSON, whose tagged objects
//! carry what JSON cannot (`$integer`, `$float`, `$bytes`, `$commitTs`), and the one JSON reader
//! and writer: only the Convex sync protocol's frames speak JSON by contract. A value is read
//! from its text and written to it directly, never through a JSON tree, and written exactly as
//! JavaScript's `JSON.stringify(convexToJson(value))` writes it, byte for byte, so the device and
//! the deployment measure one value's JSON alike (`packages/embedded/src/sequence/fits.ts`).

use std::collections::BTreeMap;
use std::fmt::Write as _;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use serde::de::{self, DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
pub use serde_json::value::RawValue as Raw;
pub use serde_json::Value as Json;
use value::{Fault, Hex, Limits, Minted, Object, Reader, Refusal, Tag, Value};

use crate::StorageError;

#[cold]
#[inline(never)]
fn invalid(what: &str) -> StorageError {
    StorageError::Decode {
        expected: "Convex JSON",
        index: 0,
        got: what.to_owned(),
    }
}

fn eight(text: &str) -> Result<[u8; 8], &'static str> {
    STANDARD
        .decode(text)
        .ok()
        .and_then(|bytes| <[u8; 8]>::try_from(bytes).ok())
        .ok_or("a tagged number is not eight base64 bytes")
}

/// The JSON `text` spells, its Convex JSON tags left as they are: a small field of a sync frame's
/// envelope.
pub fn read(text: &str) -> Result<Json, StorageError> {
    serde_json::from_str(text).map_err(|_| invalid("not JSON"))
}

/// The fields of the JSON object `text` spells, each the text of its value: an envelope read
/// field by field, each value parsed only as what it is.
pub fn object(text: &str) -> Result<BTreeMap<String, &Raw>, StorageError> {
    serde_json::from_str(text).map_err(|_| invalid("not a JSON object"))
}

/// The items of the JSON array `text` spells, each the text of its value.
pub fn array(text: &str) -> Result<Vec<&Raw>, StorageError> {
    serde_json::from_str(text).map_err(|_| invalid("not a JSON array"))
}

/// The settled value the Convex JSON `text` spells, read straight into a [`Value`].
pub fn value(text: &str) -> Result<Value, StorageError> {
    let mut reader = serde_json::Deserializer::from_str(text);
    let value = Seed { depth: 0 }
        .deserialize(&mut reader)
        .map_err(|error| invalid(&error.to_string()))?;
    reader.end().map_err(|_| invalid("JSON past the value"))?;
    Ok(value)
}

/// Reads one value as the `depth`th container down: past [`value::Limits::VALUE_NESTING`] the store could
/// write it but never read it back, so it is refused here.
#[derive(Clone, Copy)]
struct Seed {
    depth: usize,
}

impl Seed {
    fn nested<E: de::Error>(self) -> Result<Self, E> {
        if self.depth >= value::Limits::VALUE_NESTING {
            return Err(E::custom("a value nests past the depth limit"));
        }
        Ok(Self {
            depth: self.depth + 1,
        })
    }

    /// An object of one tagged field is the value its tag spells; any other is an object.
    fn object(fields: ::value::Object) -> Result<Value, &'static str> {
        if fields.len() == 1 {
            if let Some((key, tagged)) = fields.iter().next() {
                match (key, tagged) {
                    ("$integer", Value::String(text)) => {
                        return Ok(Value::Int64(i64::from_le_bytes(eight(text)?)));
                    }
                    ("$float", Value::String(text)) => {
                        return Ok(Value::Float64(f64::from_le_bytes(eight(text)?)));
                    }
                    ("$bytes", Value::String(text)) => {
                        return STANDARD
                            .decode(text)
                            .map(Value::Bytes)
                            .map_err(|_| "bytes are not base64");
                    }
                    ("$commitTs", Value::Null) => {
                        return Err("a settled value holds a pending commit timestamp");
                    }
                    _ => {}
                }
            }
        }
        Ok(Value::Object(fields))
    }
}

impl<'de> DeserializeSeed<'de> for Seed {
    type Value = Value;

    fn deserialize<D: Deserializer<'de>>(self, reader: D) -> Result<Value, D::Error> {
        reader.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Seed {
    type Value = Value;

    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("Convex JSON")
    }

    fn visit_unit<E: de::Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_bool<E: de::Error>(self, value: bool) -> Result<Value, E> {
        Ok(Value::Boolean(value))
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "a JSON number is a double, as Number::as_f64 reads it"
    )]
    fn visit_i64<E: de::Error>(self, value: i64) -> Result<Value, E> {
        Ok(Value::Float64(value as f64))
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "a JSON number is a double, as Number::as_f64 reads it"
    )]
    fn visit_u64<E: de::Error>(self, value: u64) -> Result<Value, E> {
        Ok(Value::Float64(value as f64))
    }

    fn visit_f64<E: de::Error>(self, value: f64) -> Result<Value, E> {
        Ok(Value::Float64(value))
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<Value, E> {
        Ok(Value::String(text.to_owned()))
    }

    fn visit_string<E: de::Error>(self, text: String) -> Result<Value, E> {
        Ok(Value::String(text))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<Value, A::Error> {
        let nested = self.nested()?;
        let mut out = Vec::with_capacity(items.size_hint().unwrap_or(0));
        while let Some(item) = items.next_element_seed(nested)? {
            out.push(item);
        }
        Ok(Value::Array(out))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut entries: A) -> Result<Value, A::Error> {
        let nested = self.nested()?;
        let mut fields = Vec::with_capacity(entries.size_hint().unwrap_or(0));
        while let Some(key) = entries.next_key::<String>()? {
            let field = entries.next_value_seed(nested)?;
            fields.push((key, field));
        }
        Self::object(fields.into_iter().collect()).map_err(de::Error::custom)
    }
}

/// The length of `value`'s Convex JSON, as [`write()`] writes it.
#[must_use]
pub fn size(value: &Value) -> usize {
    node_size(value)
        + match value {
            Value::Array(items) => items.iter().map(size).sum(),
            Value::Object(fields) => fields.values().map(size).sum(),
            _ => 0,
        }
}

/// What `value` adds to its Convex JSON beside what its items' and fields' values add: a scalar
/// whole, an array its brackets and commas, an object its braces, commas and quoted keys.
#[must_use]
pub fn node_size(value: &Value) -> usize {
    match value {
        Value::Null | Value::Boolean(true) => 4,
        Value::Boolean(false) => 5,
        Value::Int64(_) => tagged_size("$integer", 8),
        Value::Float64(value) => float_size(*value),
        Value::String(text) => quoted(text),
        Value::Bytes(bytes) => tagged_size("$bytes", bytes.len()),
        Value::Array(items) => 2 + items.len().saturating_sub(1),
        Value::Object(fields) => {
            2 + fields.len().saturating_sub(1)
                + fields.keys().map(|key| quoted(key) + 1).sum::<usize>()
        }
        Value::CommitTs => 2 + quoted("$commitTs") + 1 + 4,
    }
}

/// The Convex JSON of `value`.
#[must_use]
pub fn text(value: &Value) -> String {
    let mut out = String::new();
    write(value, &mut out);
    out
}

/// Appends the Convex JSON of `value` to `out`.
pub fn write(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Boolean(true) => out.push_str("true"),
        Value::Boolean(false) => out.push_str("false"),
        Value::Int64(value) => tagged(out, "$integer", &value.to_le_bytes()),
        Value::Float64(value) => {
            if number(*value, out).is_none() {
                tagged(out, "$float", &value.to_le_bytes());
            }
        }
        Value::String(text) => string(out, text),
        Value::Bytes(bytes) => tagged(out, "$bytes", bytes),
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write(item, out);
            }
            out.push(']');
        }
        Value::Object(fields) => write_object(fields, out),
        Value::CommitTs => out.push_str(r#"{"$commitTs":null}"#),
    }
}

/// Appends the Convex JSON of the object `fields`, as [`write()`] writes an object value.
pub(crate) fn write_object(fields: &Object, out: &mut String) {
    out.push('{');
    for (index, (key, field)) in fields.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        string(out, key);
        out.push(':');
        write(field, out);
    }
    out.push('}');
}

/// The Convex JSON of the value `bytes` encode, as [`write()`] writes what [`Value::decode`] reads
/// of them, walked off the encoding once to size the text, each double at its longest, and once to
/// write it, so the text never grows. A run of records (`Tag::RECORDS`), which only a
/// collaborative field's write carries, is refused.
pub fn encoded(bytes: &[u8]) -> Result<String, Refusal> {
    let mut input = Reader::new(bytes);
    let size = sized(&mut input, 0)?;
    input.finish()?;
    let mut out = String::with_capacity(size);
    spelled(&mut Reader::new(bytes), &mut out)?;
    Ok(out)
}

const COMMIT_TS: &str = r#"{"$commitTs":null}"#;

/// The most bytes [`number`] writes or its `$float` tag takes: a sign, `0.`, five zeros and the
/// seventeen digits that round-trip any double.
const FLOAT_ROOM: usize = 25;

/// The length of the JSON of the value at `input`, nested `depth` down, each double at its
/// longest, refusing what [`Value::decode`] refuses.
fn sized(input: &mut Reader<'_>, depth: usize) -> Result<usize, Refusal> {
    let at = input.at();
    Ok(match input.byte()? {
        Tag::NULL | Tag::TRUE => 4,
        Tag::FALSE => 5,
        Tag::INT64 => {
            input.i64()?;
            tagged_size("$integer", 8)
        }
        Tag::FLOAT64 => {
            let value = input.f64()?;
            if value.is_nan() && value.to_bits() != Tag::NAN {
                return Err(input.refusal_at(at, "a canonical NaN"));
            }
            FLOAT_ROOM
        }
        Tag::STRING => {
            let text = input.text()?;
            if Minted::decode(text).is_some() {
                return Err(Refusal {
                    at,
                    expected: "a minted id behind its own tag",
                    fault: Fault::NonCanonical,
                });
            }
            quoted(text)
        }
        Tag::ID => {
            let id = Minted::read(input)?;
            quoted(id.table) + 1 + 2 * (id.bits.len() + id.check().len())
        }
        Tag::BYTES => tagged_size("$bytes", input.slice()?.len()),
        Tag::COMMIT_TS => COMMIT_TS.len(),
        Tag::ARRAY | Tag::OBJECT if depth >= Limits::VALUE_NESTING => {
            return Err(input.refusal_at(at, "a value nested within the depth limit"));
        }
        Tag::ARRAY => {
            let count = input.count()?;
            let mut size = 2 + count.saturating_sub(1);
            for _ in 0..count {
                size += sized(input, depth + 1)?;
            }
            size
        }
        Tag::OBJECT => {
            let count = input.count()?;
            let mut size = 2 + count.saturating_sub(1);
            let mut last: Option<&str> = None;
            for _ in 0..count {
                let at = input.at();
                let name = input.text()?;
                if last.is_some_and(|last| last >= name) {
                    return Err(input.refusal_at(at, "map keys in ascending order"));
                }
                last = Some(name);
                size += quoted(name) + 1 + sized(input, depth + 1)?;
            }
            size
        }
        _ => return Err(input.refusal_at(at, "a value tag")),
    })
}

fn spelled(input: &mut Reader<'_>, out: &mut String) -> Result<(), Refusal> {
    let at = input.at();
    match input.byte()? {
        Tag::NULL => out.push_str("null"),
        Tag::TRUE => out.push_str("true"),
        Tag::FALSE => out.push_str("false"),
        Tag::INT64 => tagged(out, "$integer", &input.i64()?.to_le_bytes()),
        Tag::FLOAT64 => {
            let value = input.f64()?;
            if number(value, out).is_none() {
                tagged(out, "$float", &value.to_le_bytes());
            }
        }
        Tag::STRING => string(out, input.text()?),
        Tag::ID => {
            let id = Minted::read(input)?;
            out.push('"');
            escaped(out, id.table);
            out.push('|');
            for byte in id.bits.iter().chain(&id.check()) {
                Hex::push(out, *byte);
            }
            out.push('"');
        }
        Tag::BYTES => tagged(out, "$bytes", input.slice()?),
        Tag::COMMIT_TS => out.push_str(COMMIT_TS),
        Tag::ARRAY => {
            out.push('[');
            for index in 0..input.count()? {
                if index > 0 {
                    out.push(',');
                }
                spelled(input, out)?;
            }
            out.push(']');
        }
        Tag::OBJECT => {
            out.push('{');
            for index in 0..input.count()? {
                if index > 0 {
                    out.push(',');
                }
                string(out, input.text()?);
                out.push(':');
                spelled(input, out)?;
            }
            out.push('}');
        }
        _ => return Err(input.refusal_at(at, "a value tag")),
    }
    Ok(())
}

/// Appends `text` as a JSON string, as [`write()`] writes a string value.
pub fn write_text(text: &str, out: &mut String) {
    string(out, text);
}

/// The length of `text` as a JSON string, as [`write_text`] writes it.
#[must_use]
pub fn text_size(text: &str) -> usize {
    quoted(text)
}

/// `{"<tag>":"<base64 of bytes>"}`.
fn tagged(out: &mut String, tag: &str, bytes: &[u8]) {
    out.push('{');
    string(out, tag);
    out.push_str(":\"");
    STANDARD.encode_string(bytes, out);
    out.push_str("\"}");
}

/// A JSON string literal, escaped as `serde_json` escapes it.
fn string(out: &mut String, text: &str) {
    out.push('"');
    escaped(out, text);
    out.push('"');
}

fn escaped(out: &mut String, text: &str) {
    let mut start = 0;
    for (at, byte) in text.bytes().enumerate() {
        let escape = match byte {
            b'"' => "\\\"",
            b'\\' => "\\\\",
            b'\n' => "\\n",
            b'\r' => "\\r",
            b'\t' => "\\t",
            0x08 => "\\b",
            0x0c => "\\f",
            0..0x20 => "",
            _ => continue,
        };
        out.push_str(&text[start..at]);
        if escape.is_empty() {
            out.push_str("\\u00");
            value::Hex::push(out, byte);
        } else {
            out.push_str(escape);
        }
        start = at + 1;
    }
    out.push_str(&text[start..]);
}

/// The length of a double as [`write()`] writes it: a JSON number, or `{"$float":…}` where JSON
/// has none.
fn float_size(value: f64) -> usize {
    if value == 0.0 && value.is_sign_positive() {
        return 1;
    }
    let Some((_, k, n)) = (value != 0.0).then(|| shortest(value)).flatten() else {
        return tagged_size("$float", 8);
    };
    let digits = if k <= n && n <= 21 {
        n
    } else if 0 < n && n <= 21 {
        k + 1
    } else if -6 < n && n <= 0 {
        2 - n + k
    } else {
        let exponent = (n - 1).unsigned_abs().checked_ilog10().unwrap_or(0) + 1;
        k + i32::from(k > 1) + 2 + exponent.cast_signed()
    };
    usize::from(value < 0.0) + digits.unsigned_abs() as usize
}

/// A double's text as `serde_json` writes it: its shortest round-tripping digits, the closest of
/// them where several are as short, in whichever notation it picks.
struct Digits {
    text: [u8; 32],
    len: usize,
}

impl std::fmt::Write for Digits {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        let end = self.len + text.len();
        self.text
            .get_mut(self.len..end)
            .ok_or(std::fmt::Error)?
            .copy_from_slice(text.as_bytes());
        self.len = end;
        Ok(())
    }
}

/// `{"<tag>":"<base64 of len bytes>"}`.
fn tagged_size(tag: &str, len: usize) -> usize {
    2 + quoted(tag) + 1 + len.div_ceil(3) * 4 + 2
}

/// A string's length as JSON: its UTF-8 bytes, its quotes, and each escape.
fn quoted(text: &str) -> usize {
    text.bytes()
        .map(|byte| match byte {
            b'"' | b'\\' | b'\n' | b'\r' | b'\t' | 0x08 | 0x0c => 2,
            0..0x20 => 6,
            _ => 1,
        })
        .sum::<usize>()
        + 2
}

/// Writes a double as JavaScript's `Number.prototype.toString` writes it (ECMA-262
/// `Number::toString`), which `JSON.stringify` writes: its shortest round-tripping digits, the
/// closest where several are as short, in plain decimal from 1e-7 up to 1e21 and with an exponent
/// beyond. `None`, writing nothing, for what JSON has no number for: a non-finite double and
/// negative zero.
fn number(value: f64, out: &mut impl std::fmt::Write) -> Option<()> {
    if value == 0.0 {
        return (!value.is_sign_negative()).then(|| out.write_char('0').ok())?;
    }
    let (digits, k, n) = shortest(value)?;
    let mut digit = digits
        .text
        .iter()
        .take(digits.len)
        .map(|byte| char::from(*byte));
    if value < 0.0 {
        out.write_char('-').ok()?;
    }
    let mut put = |out: &mut dyn std::fmt::Write, count: i32| -> Option<()> {
        (0..count)
            .try_for_each(|_| out.write_char(digit.next().unwrap_or('0')))
            .ok()
    };
    if k <= n && n <= 21 {
        put(out, n)
    } else if 0 < n && n <= 21 {
        put(out, n)?;
        out.write_char('.').ok()?;
        put(out, k - n)
    } else if -6 < n && n <= 0 {
        out.write_str("0.").ok()?;
        (0..-n).try_for_each(|_| out.write_char('0')).ok()?;
        put(out, k)
    } else {
        put(out, 1)?;
        if k > 1 {
            out.write_char('.').ok()?;
            put(out, k - 1)?;
        }
        let sign = if n > 0 { '+' } else { '-' };
        write!(out, "e{sign}{}", (n - 1).unsigned_abs()).ok()
    }
}

/// The shortest round-tripping digits of a nonzero finite double's magnitude, from the first
/// nonzero to the last, their count `k` and where the decimal point stands among them, `n`: the
/// value is 0.d1d2…dk × 10^n.
fn shortest(value: f64) -> Option<(Digits, i32, i32)> {
    let mut digits = Digits {
        text: [0; 32],
        len: 0,
    };
    write!(digits, "{}", serde_json::Number::from_f64(value.abs())?).ok()?;
    let written = std::str::from_utf8(digits.text.get(..digits.len)?).ok()?;
    let (mantissa, exponent) =
        written
            .split_once(['e', 'E'])
            .map_or((written, Some(0)), |(mantissa, exponent)| {
                (
                    mantissa,
                    exponent.trim_start_matches('+').parse::<i32>().ok(),
                )
            });
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let joined = || whole.bytes().chain(fraction.bytes());
    let leading = joined().take_while(|byte| *byte == b'0').count();
    let significant =
        joined().count() - leading - joined().rev().take_while(|byte| *byte == b'0').count();
    let k = i32::try_from(significant).ok()?;
    let n = i32::try_from(whole.len()).ok()? + exponent? - i32::try_from(leading).ok()?;
    let mut kept = Digits {
        text: [0; 32],
        len: significant,
    };
    for (at, byte) in joined().skip(leading).take(significant).enumerate() {
        *kept.text.get_mut(at)? = byte;
    }
    Some((kept, k, n))
}
