//! docs/spec/storage/layout.md, Json

use std::fmt::{NumBuffer, Write as _};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use value::Value;

trait Out {
    fn put(&mut self, text: &str);
    fn base64(&mut self, bytes: &[u8]);
}

impl Out for String {
    fn put(&mut self, text: &str) {
        self.push_str(text);
    }

    fn base64(&mut self, bytes: &[u8]) {
        STANDARD.encode_string(bytes, self);
    }
}

struct Length(usize);

impl Out for Length {
    fn put(&mut self, text: &str) {
        self.0 += text.len();
    }

    fn base64(&mut self, bytes: &[u8]) {
        self.0 += bytes.len().div_ceil(3) * 4;
    }
}

type Child = dyn FnMut(&Value, &mut dyn Out);

#[must_use]
pub fn size(value: &Value) -> usize {
    let mut length = Length(0);
    whole(value, &mut length);
    length.0
}

#[must_use]
pub fn node_size(value: &Value) -> usize {
    let mut length = Length(0);
    node(value, &mut length, &mut |_, _| {});
    length.0
}

#[must_use]
pub fn text(value: &Value) -> String {
    let mut out = String::new();
    write(value, &mut out);
    out
}

pub fn write(value: &Value, out: &mut String) {
    whole(value, out);
}

pub fn write_text(text: &str, out: &mut String) {
    string(out, text);
}

#[must_use]
pub fn text_size(text: &str) -> usize {
    let mut length = Length(0);
    string(&mut length, text);
    length.0
}

fn whole(value: &Value, out: &mut dyn Out) {
    node(value, out, &mut |held, out| whole(held, out));
}

fn node(value: &Value, out: &mut dyn Out, child: &mut Child) {
    match value {
        Value::Null => out.put("null"),
        Value::Boolean(value) => out.put(["false", "true"][usize::from(*value)]),
        Value::Int64(value) => tagged(out, "$integer", &value.to_le_bytes()),
        Value::Float64(value) => {
            if number(*value, out).is_none() {
                tagged(out, "$float", &value.to_le_bytes());
            }
        }
        Value::String(text) => string(out, text),
        Value::Bytes(bytes) => tagged(out, "$bytes", bytes),
        Value::Array(items) => listed(out, ["[", "]"], items.iter(), &mut |out, item| {
            child(item, out);
        }),
        Value::Object(fields) => listed(out, ["{", "}"], fields.iter(), &mut |out, (key, held)| {
            string(out, key);
            out.put(":");
            child(held, out);
        }),
        Value::CommitTs => out.put(r#"{"$commitTs":null}"#),
    }
}

fn listed<T>(
    out: &mut dyn Out,
    [open, close]: [&str; 2],
    items: impl Iterator<Item = T>,
    write: &mut dyn FnMut(&mut dyn Out, T),
) {
    out.put(open);
    for (index, item) in items.enumerate() {
        out.put(["", ","][usize::from(index > 0)]);
        write(out, item);
    }
    out.put(close);
}

fn tagged(out: &mut dyn Out, tag: &str, bytes: &[u8]) {
    out.put("{");
    string(out, tag);
    out.put(":\"");
    out.base64(bytes);
    out.put("\"}");
}

const fn escapes(held: char) -> bool {
    matches!(held, '"' | '\\' | '\0'..'\u{20}')
}

const SHORT: [(char, &str); 7] = [
    ('"', "\\\""),
    ('\\', "\\\\"),
    ('\n', "\\n"),
    ('\r', "\\r"),
    ('\t', "\\t"),
    ('\u{8}', "\\b"),
    ('\u{c}', "\\f"),
];

fn string(out: &mut dyn Out, text: &str) {
    out.put("\"");
    for chunk in text.split_inclusive(escapes) {
        let Some(last) = chunk.chars().next_back().filter(|&last| escapes(last)) else {
            out.put(chunk);
            continue;
        };
        out.put(&chunk[..chunk.len() - 1]);
        if let Some((_, short)) = SHORT.iter().find(|(held, _)| *held == last) {
            out.put(short);
        } else {
            out.put("\\u00");
            out.put(&value::Hex::encode(&[
                u8::try_from(last).unwrap_or_default()
            ]));
        }
    }
    out.put("\"");
}

#[must_use]
pub fn numeral(value: f64) -> String {
    let mut out = String::new();
    if number(value, &mut out).is_none() {
        out.push_str(match value {
            value if value.is_nan() => "NaN",
            0.0 => "0",
            value if value > 0.0 => "Infinity",
            _ => "-Infinity",
        });
    }
    out
}

fn number(value: f64, out: &mut dyn Out) -> Option<()> {
    if value == 0.0 {
        return (!value.is_sign_negative()).then(|| out.put("0"));
    }
    let mut written = Digits::default();
    let (digits, point) = written.shortest(value)?;
    let count = i32::try_from(digits.len()).ok()?;
    if value < 0.0 {
        out.put("-");
    }
    let zeros = |out: &mut dyn Out, count: i32| {
        for _ in 0..count {
            out.put("0");
        }
    };
    if count <= point && point <= 21 {
        out.put(digits);
        zeros(out, point - count);
    } else if 0 < point && point <= 21 {
        let (whole, fraction) = digits.split_at_checked(usize::try_from(point).ok()?)?;
        out.put(whole);
        out.put(".");
        out.put(fraction);
    } else if -6 < point && point <= 0 {
        out.put("0.");
        zeros(out, -point);
        out.put(digits);
    } else {
        let (first, rest) = digits.split_at_checked(1)?;
        out.put(first);
        if !rest.is_empty() {
            out.put(".");
            out.put(rest);
        }
        out.put(if point > 0 { "e+" } else { "e-" });
        out.put(
            (point - 1)
                .unsigned_abs()
                .format_into(&mut NumBuffer::new()),
        );
    }
    Some(())
}

#[derive(Default)]
struct Digits {
    text: [u8; 32],
    len: usize,
}

impl Digits {
    fn as_str(&self) -> Option<&str> {
        std::str::from_utf8(self.text.get(..self.len)?).ok()
    }

    fn shortest(&mut self, value: f64) -> Option<(&str, i32)> {
        let mut spelled = Self::default();
        write!(spelled, "{}", serde_json::Number::from_f64(value.abs())?).ok()?;
        let spelled = spelled.as_str()?;
        let (mantissa, exponent) = spelled.split_once(['e', 'E']).unwrap_or((spelled, "0"));
        let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        self.write_str(whole).ok()?;
        self.write_str(fraction).ok()?;
        let joined = self.as_str()?;
        let significant = joined.trim_start_matches('0');
        let leading = i32::try_from(joined.len() - significant.len()).ok()?;
        let point = i32::try_from(whole.len()).ok()? + exponent.parse::<i32>().ok()? - leading;
        Some((significant.trim_end_matches('0'), point))
    }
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
