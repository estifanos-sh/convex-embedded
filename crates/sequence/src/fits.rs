//! Whether a field's written value fits a Convex document's bounds as it will render
//! (docs/spec/runtime/limits/fields.yaml, Fits): its Convex JSON at most `documentBytes`, measured as
//! `JSON.stringify(convexToJson(value))` writes it, each object at most `objectFields` fields and
//! each array at most `arrayItems` items. A list item or tree node the write places renders with
//! the `_id` it mints, and a node with its `children`, so both count where the written value leaves
//! them out. Walked without recursion and stopped at the first bound crossed, so an oversized value
//! costs the bound, not its size. A field's lists and trees together place at most `arrayItems`
//! items (docs/spec/runtime/limits/fields.yaml, Items), counted in the same walk. `packages/embedded/src/sequence/fits.ts` measures the same.

use std::fmt::Write as _;

use value::{Limits, Value};

use crate::error::Error;
use crate::schema::Kind;

/// `,"_id":"…"`: a comma, the quoted key and its colon, and 34 base64url characters quoted.
const ID: usize = 1 + 5 + 1 + 36;
/// `,"children":[]`.
const CHILDREN: usize = 1 + 10 + 1 + 2;

/// A double's shortest digits, written into a fixed buffer: sizing a value allocates nothing.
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

pub struct Fits {
    bytes: usize,
}

/// What is left to measure: a value and the kind its schema declares for it, when it declares
/// one; or an array's items not yet visited, `left` of them from its start, each under `kind`.
enum Visit<'v, 'k> {
    Value(&'v Value, Option<&'k Kind>),
    Items {
        items: &'v Vec<Value>,
        left: usize,
        kind: Option<&'k Kind>,
    },
}

impl Fits {
    /// Refuses `written` past a bound, `limitExceeded`, naming the bound.
    pub fn check(kind: &Kind, written: &Value) -> Result<(), Error> {
        let mut fits = Self { bytes: 0 };
        let mut placed = 0usize;
        let mut stack: Vec<Visit<'_, '_>> = Vec::new();
        let mut first = Some(Visit::Value(written, Some(kind)));
        while let Some(visit) = first.take().or_else(|| stack.pop()) {
            let (value, kind) = match visit {
                Visit::Value(value, kind) => (value, kind),
                Visit::Items { items, left, kind } => {
                    let Some(at) = left.checked_sub(1) else {
                        continue;
                    };
                    stack.push(Visit::Items {
                        items,
                        left: at,
                        kind,
                    });
                    (&items[at], kind)
                }
            };
            fits.bytes += Self::node(value);
            match value {
                Value::Array(items) => {
                    if items.len() > Limits::ARRAY_ITEMS {
                        return Err(Error::limit(format!(
                            "a field's array holds more than {} items",
                            Limits::ARRAY_ITEMS
                        )));
                    }
                    let item = kind.and_then(Kind::item);
                    let tree = matches!(kind, Some(Kind::Tree(_)));
                    if tree || matches!(kind, Some(Kind::List(_))) {
                        placed += items.len();
                        if placed > Limits::ARRAY_ITEMS {
                            return Err(Self::placed());
                        }
                    }
                    for value in items {
                        let mut fields = 0;
                        if let (Some(Kind::Map(_)), Value::Object(object)) = (item, value) {
                            if !object.contains_key("_id") {
                                fits.bytes += ID;
                                fields += 1;
                            }
                            if tree && !object.contains_key("children") {
                                fits.bytes += CHILDREN;
                                fields += 1;
                            }
                            if object.len() + fields > Limits::OBJECT_FIELDS {
                                return Err(Self::fields());
                            }
                        }
                    }
                    stack.push(Visit::Items {
                        items,
                        left: items.len(),
                        kind: if tree { kind } else { item },
                    });
                }
                Value::Object(object) => {
                    if object.len() > Limits::OBJECT_FIELDS {
                        return Err(Self::fields());
                    }
                    for (key, field) in object {
                        // A tree's node is visited under the tree's kind: its `children` are the tree's.
                        let nested = match kind {
                            Some(Kind::Tree(_)) if key == "children" => kind,
                            Some(Kind::Tree(item)) => item.field(key),
                            Some(kind) => kind.field(key),
                            None => None,
                        };
                        stack.push(Visit::Value(field, nested));
                    }
                }
                _ => {}
            }
            if fits.bytes > Limits::DOCUMENT_BYTES {
                return Err(Self::bytes());
            }
        }
        Ok(())
    }

    /// The length of `value`'s Convex JSON, as `JSON.stringify(convexToJson(value))` writes it in
    /// UTF-8, with nothing a kind renders beside it. Walked without recursion.
    #[must_use]
    pub fn json(value: &Value) -> usize {
        let mut bytes = 0;
        let mut stack = vec![value];
        while let Some(value) = stack.pop() {
            bytes += Self::node(value);
            match value {
                Value::Array(items) => stack.extend(items),
                Value::Object(fields) => stack.extend(fields.values()),
                _ => {}
            }
        }
        bytes
    }

    /// Refuses a plain text whose JSON is `json` bytes long past the document bound, as
    /// [`Self::check`] refuses it.
    pub fn text(json: usize) -> Result<(), Error> {
        if json > Limits::DOCUMENT_BYTES {
            return Err(Self::bytes());
        }
        Ok(())
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn bytes() -> Error {
        Error::limit(format!(
            "a field's value is more than {} bytes of JSON",
            Limits::DOCUMENT_BYTES
        ))
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn placed() -> Error {
        Error::limit(format!(
            "a field holds more than {} list items and tree nodes",
            Limits::ARRAY_ITEMS
        ))
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn fields() -> Error {
        Error::limit(format!(
            "a field's object holds more than {} fields",
            Limits::OBJECT_FIELDS
        ))
    }

    /// What `value` adds to its JSON beside its items' and fields' values.
    fn node(value: &Value) -> usize {
        match value {
            Value::Null | Value::Boolean(true) => 4,
            Value::Boolean(false) => 5,
            Value::Int64(_) => Self::tagged("$integer", 8),
            Value::Float64(number) => {
                Self::number(*number).unwrap_or_else(|| Self::tagged("$float", 8))
            }
            Value::String(text) => Self::quoted(text),
            Value::Bytes(bytes) => Self::tagged("$bytes", bytes.len()),
            Value::Array(items) => 2 + items.len().saturating_sub(1),
            Value::Object(fields) => {
                2 + fields.len().saturating_sub(1)
                    + fields
                        .keys()
                        .map(|key| Self::quoted(key) + 1)
                        .sum::<usize>()
            }
            Value::CommitTs => 2 + Self::quoted("$commitTs") + 1 + 4,
        }
    }

    /// `{"<tag>":"<base64 of len bytes>"}`.
    fn tagged(tag: &str, len: usize) -> usize {
        2 + Self::quoted(tag) + 1 + len.div_ceil(3) * 4 + 2
    }

    /// A string's length as JSON: its UTF-8 bytes, its quotes, and each escape.
    fn quoted(text: &str) -> usize {
        text.bytes().map(Self::byte).sum::<usize>() + 2
    }

    const fn byte(byte: u8) -> usize {
        match byte {
            b'"' | b'\\' | b'\n' | b'\r' | b'\t' | 0x08 | 0x0c => 2,
            0..0x20 => 6,
            _ => 1,
        }
    }

    /// What scalar `ch` adds to a string's JSON, as `quoted` counts its bytes.
    pub(crate) fn scalar(ch: char) -> usize {
        match u8::try_from(ch) {
            Ok(byte) if byte.is_ascii() => Self::byte(byte),
            _ => ch.len_utf8(),
        }
    }

    /// A double's length as JavaScript's `Number.prototype.toString` writes it (ECMA-262
    /// `Number::toString`): its shortest round-tripping digits `d₁…dₖ` and `n` with the value
    /// `0.d₁…dₖ × 10ⁿ`, in plain decimal from 1e-7 up to 1e21 and with an exponent beyond. `None`
    /// for what JSON has no number for: a non-finite double and negative zero.
    fn number(value: f64) -> Option<usize> {
        if value == 0.0 {
            return (!value.is_sign_negative()).then_some(1);
        }
        if !value.is_finite() {
            return None;
        }
        // An integer below 2^53 is written as its decimal digits, which need no formatting.
        if value.fract() == 0.0 && value.abs() < 9_007_199_254_740_992.0 {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a whole magnitude below 2^53"
            )]
            let whole = value.abs() as u64;
            return Some(usize::from(value < 0.0) + whole.ilog10() as usize + 1);
        }
        let mut digits = Digits {
            text: [0; 32],
            len: 0,
        };
        write!(digits, "{:e}", value.abs()).ok()?;
        let text = std::str::from_utf8(digits.text.get(..digits.len)?).ok()?;
        let (mantissa, exponent) = text.split_once('e')?;
        let k = i64::try_from(mantissa.bytes().filter(u8::is_ascii_digit).count()).ok()?;
        let n = exponent.parse::<i64>().ok()? + 1;
        let sign = usize::from(value < 0.0);
        let digits = |value: i64| {
            usize::try_from(value.unsigned_abs().checked_ilog10().unwrap_or(0)).unwrap_or(0) + 1
        };
        let length = if k <= n && n <= 21 {
            n
        } else if 0 < n && n <= 21 {
            k + 1
        } else if -6 < n && n <= 0 {
            2 - n + k
        } else {
            let exponent = i64::try_from(2 + digits(n - 1)).ok()?;
            if k == 1 {
                1 + exponent
            } else {
                k + 1 + exponent
            }
        };
        Some(sign + usize::try_from(length).ok()?)
    }
}
