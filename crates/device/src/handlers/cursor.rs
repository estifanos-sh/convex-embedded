//! A paginated read's cursors and answer, on the device as on the deployment
//! (`packages/embedded/src/lib/cursor.ts`, `answer.ts`, `runtime/scan.ts`): a cursor is the base64url
//! of a JSON record naming the read it continues (its scope) and a place in its order or its end,
//! and a page answers as Convex's `queryPage` does.

use base64::Engine as _;
use storage::ColValue;
use value::{Domain, Hasher, Hex, Limits, Value};

use super::convert;

/// One value of a cursor's position: a field of the order its read walks and the column it holds,
/// `Undefined` when the row lacks the field.
pub(crate) type Position = Vec<(String, ColValue)>;

#[derive(Clone, PartialEq)]
pub(crate) struct Cursor {
    pub(crate) scope: String,
    /// `None` is the end of the read's range.
    pub(crate) position: Option<Position>,
    /// The page whose pinned end this end stands at, until it pins.
    pub(crate) pin: Option<String>,
}

/// A read's scope: what a cursor of it stands for, so another read cannot use it.
pub(crate) fn scope(kind: &str, read: &str) -> String {
    let mut hash = Hasher::new(Domain::CURSOR_SCOPE);
    hash.bytes(kind.as_bytes()).bytes(read.as_bytes());
    let mut text = Hex::encode(&hash.finish());
    text.truncate(32);
    text
}

/// The name a paginated read's end is pinned under, wherever a cursor names it.
pub(crate) fn pin(key: &str) -> String {
    let mut hash = Hasher::new(Domain::QUERY_KEY);
    hash.bytes(key.as_bytes());
    Hex::encode(&hash.finish())
}

fn column(json: &serde_json::Value) -> Option<ColValue> {
    Some(match json {
        serde_json::Value::Null => ColValue::Null,
        serde_json::Value::Bool(flag) => ColValue::Bool(*flag),
        serde_json::Value::Number(number) => ColValue::Real(number.as_f64()?),
        serde_json::Value::String(text) => ColValue::Text(text.clone()),
        serde_json::Value::Object(fields) if fields.len() == 1 => {
            let (key, held) = fields.iter().next()?;
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(held.as_str()?)
                .ok()?;
            let bytes: [u8; 8] = bytes.try_into().ok()?;
            match key.as_str() {
                "$integer" => ColValue::Integer(i64::from_le_bytes(bytes)),
                "$float" => ColValue::Real(f64::from_le_bytes(bytes)),
                _ => return None,
            }
        }
        _ => return None,
    })
}

pub(crate) fn value(col: &ColValue) -> Option<Value> {
    Some(match col {
        ColValue::Undefined => return None,
        ColValue::Null => Value::Null,
        ColValue::Text(text) => Value::String(text.clone()),
        ColValue::Real(number) => Value::Float64(*number),
        ColValue::Integer(number) => Value::Int64(*number),
        ColValue::Bool(flag) => Value::Boolean(*flag),
        ColValue::PendingCommitTs => Value::CommitTs,
    })
}

impl Cursor {
    pub(crate) fn at(scope: &str, position: Position) -> Self {
        Self {
            scope: scope.to_owned(),
            position: Some(position),
            pin: None,
        }
    }

    /// The end of the read's range; `pin` names the page whose end it stands at, until it pins.
    pub(crate) fn end(scope: &str, pin: Option<String>) -> Self {
        Self {
            scope: scope.to_owned(),
            position: None,
            pin,
        }
    }

    pub(crate) const fn is_end(&self) -> bool {
        self.position.is_none()
    }

    /// The position's columns in order.
    pub(crate) fn key(&self) -> Option<Vec<ColValue>> {
        self.position
            .as_ref()
            .map(|position| position.iter().map(|(_, col)| col.clone()).collect())
    }

    pub(crate) fn encode(&self) -> String {
        let mut body = String::from("{\"s\":");
        convert::text_json(&self.scope, &mut body);
        if let Some(position) = &self.position {
            body.push_str(",\"k\":[");
            for (at, (field, col)) in position.iter().enumerate() {
                if at > 0 {
                    body.push(',');
                }
                body.push('[');
                convert::text_json(field, &mut body);
                if let Some(held) = value(col) {
                    body.push(',');
                    convert::json(&held, &mut body);
                }
                body.push(']');
            }
            body.push(']');
        }
        if let Some(pin) = &self.pin {
            body.push_str(",\"p\":");
            convert::text_json(pin, &mut body);
        }
        body.push('}');
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(body)
    }

    /// The cursor `text` spells, or `None` for anything that is not one.
    pub(crate) fn decode(text: &str) -> Option<Self> {
        let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(text)
            .ok()?;
        let body: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
        let body = body.as_object()?;
        let scope = body.get("s")?.as_str()?.to_owned();
        let pin = match body.get("p") {
            None => None,
            Some(held) => Some(held.as_str()?.to_owned()),
        };
        let Some(entries) = body.get("k") else {
            return Some(Self {
                scope,
                position: None,
                pin,
            });
        };
        if pin.is_some() {
            return None;
        }
        let mut position = Vec::new();
        for entry in entries.as_array()? {
            let entry = entry.as_array()?;
            let field = entry.first()?.as_str()?.to_owned();
            if entry.len() > 2 {
                return None;
            }
            let col = match entry.get(1) {
                None => ColValue::Undefined,
                Some(json) => column(json)?,
            };
            position.push((field, col));
        }
        Some(Self {
            scope,
            position: Some(position),
            pin: None,
        })
    }

    /// The cursor a request for a read of `scope` carries: one that is not a cursor, or that
    /// another read minted, is refused with Convex's own text.
    pub(crate) fn read(text: Option<&str>, scope: &str) -> Result<Option<Self>, String> {
        let Some(text) = text else {
            return Ok(None);
        };
        let Some(cursor) = Self::decode(text) else {
            return Err(format!("invalid pagination cursor: {text}"));
        };
        if cursor.scope != scope {
            return Err("Tried to run a query starting from a cursor, but it looks like this cursor is from a different query.".to_owned());
        }
        Ok(Some(cursor))
    }
}

/// A page longer than this is recommended split: 3/4 of a Convex array's 8,192 items.
const SOFT_PAGE_ROWS: usize = 6_144;

/// A page's options as `queryPage` takes them.
#[derive(Clone, Copy, Default)]
pub(crate) struct Options {
    pub(crate) rows: Option<usize>,
    pub(crate) bytes: Option<usize>,
}

impl Options {
    /// A page's status: cut by a limit, past three quarters of one, or neither.
    pub(crate) fn status(
        self,
        cut: bool,
        rows: usize,
        bytes: usize,
        returned: usize,
    ) -> Option<&'static str> {
        let limit = |limit: Option<usize>, cap: usize| limit.unwrap_or(usize::MAX).min(cap);
        let recommended = rows * 4 > limit(self.rows, Limits::DOCUMENTS_READ) * 3
            || bytes * 4 > limit(self.bytes, Limits::BYTES_READ) * 3
            || returned > SOFT_PAGE_ROWS;
        if cut {
            Some("SplitRequired")
        } else if recommended {
            Some("SplitRecommended")
        } else {
            None
        }
    }
}

/// One paginated read as Convex's `paginate` answers it.
pub(crate) struct Answer {
    pub(crate) scope: String,
    /// The read's range and start cursor, which a watch pins its end under.
    pub(crate) key: String,
    pub(crate) start: Option<Cursor>,
    pub(crate) end: Option<Cursor>,
    pub(crate) end_cursor: Option<String>,
}

/// What a watch's journal holds of a paginated read.
pub(crate) trait Journal {
    fn pinned(&self, key: &str) -> Option<String>;
    fn anchor(&mut self, pin: &str) -> Option<String>;
}

impl Answer {
    pub(crate) fn open(
        cursor: Option<&str>,
        end_cursor: Option<&str>,
        scope: &str,
        journal: &mut dyn Journal,
    ) -> Result<Self, String> {
        let cursor_read = Cursor::read(cursor, scope)?;
        let anchor = cursor_read
            .as_ref()
            .and_then(|read| read.pin.as_deref())
            .and_then(|pin| journal.anchor(pin));
        let start = match anchor {
            None => cursor_read,
            Some(anchor) => Cursor::read(Some(&anchor), scope)?,
        };
        let key = format!("{scope}\0{}", cursor.unwrap_or(""));
        let end_cursor = end_cursor
            .map(str::to_owned)
            .or_else(|| journal.pinned(&key));
        let end = Cursor::read(end_cursor.as_deref(), scope)?;
        Ok(Self {
            scope: scope.to_owned(),
            key,
            start,
            end,
            end_cursor,
        })
    }

    /// Whether the page runs to a fixed end.
    pub(crate) const fn pinned(&self) -> bool {
        self.end.is_some()
    }

    /// The end of a done page `key` of a read of `scope`, wherever that page first pins.
    pub(crate) fn provisional(scope: &str, key: &str) -> String {
        Cursor::end(scope, Some(pin(key))).encode()
    }

    /// The continue cursor of a page that ended where `last` is, or at the range's end.
    pub(crate) fn continued(&self, exhausted: bool, last: Option<Position>) -> String {
        if let Some(end) = &self.end_cursor {
            return end.clone();
        }
        match (exhausted, last) {
            (false, Some(last)) => Cursor::at(&self.scope, last).encode(),
            _ => Self::provisional(&self.scope, &self.key),
        }
    }

    pub(crate) fn is_done(&self, exhausted: bool) -> bool {
        match &self.end {
            None => exhausted,
            Some(end) => end.is_end() && exhausted,
        }
    }
}
