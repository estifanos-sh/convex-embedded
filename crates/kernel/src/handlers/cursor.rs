//! docs/spec/runtime/dispatch.yaml, Cursored

use base64::Engine as _;
use storage::ColValue;
use value::{Digest, Domain, Hasher, Hex, Limits, Value};

/// docs/spec/runtime/dispatch.yaml, Cursored
pub(crate) type Position = Vec<(String, ColValue)>;

/// docs/spec/runtime/dispatch.yaml, Cursored; docs/spec/sync/pages.yaml, Stand
#[derive(Clone, PartialEq)]
pub(crate) enum Place {
    /// docs/spec/runtime/dispatch.yaml, Cursored
    Start,
    At(Position),
    /// docs/spec/sync/pages.yaml, Stand
    Unplaced,
}

#[derive(Clone, PartialEq)]
pub(crate) struct Cursor {
    /// docs/spec/runtime/dispatch.yaml, Copied
    pub(crate) scope: Option<String>,
    /// docs/spec/runtime/dispatch.yaml, Cursored
    pub(crate) position: Place,
    /// docs/spec/runtime/dispatch.yaml, Cursored, Pinned
    pub(crate) pin: Option<String>,
    /// docs/spec/sync/pages.yaml, Stand
    pub(crate) sealed: Option<String>,
    /// docs/spec/sync/pages.yaml, Stand
    pub(crate) past: Vec<String>,
    /// docs/spec/runtime/dispatch.yaml, Copied
    pub(crate) stand: Vec<ColValue>,
}

/// docs/spec/runtime/dispatch.yaml, Cursored
pub(crate) fn scope(kind: &str, read: &str) -> String {
    let mut hash = Hasher::new(Domain::CURSOR_SCOPE);
    hash.bytes(kind.as_bytes()).bytes(read.as_bytes());
    let mut text = Hex::encode(&hash.finish());
    text.truncate(32);
    text
}

/// docs/spec/runtime/dispatch.yaml, Cursored, Pinned
pub(crate) fn digest(key: &str) -> Digest {
    let mut hash = Hasher::new(Domain::QUERY_KEY);
    hash.bytes(key.as_bytes());
    hash.finish()
}

impl Cursor {
    pub(crate) fn at(scope: &str, position: Position) -> Self {
        Self {
            scope: Some(scope.to_owned()),
            position: Place::At(position),
            pin: None,
            sealed: None,
            past: Vec::new(),
            stand: Vec::new(),
        }
    }

    pub(crate) fn sealed(scope: &str, position: Place, sealed: String) -> Self {
        Self {
            scope: Some(scope.to_owned()),
            position,
            pin: None,
            sealed: Some(sealed),
            past: Vec::new(),
            stand: Vec::new(),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Copied
    pub(crate) const fn copied(sealed: String, past: Vec<String>, stand: Vec<ColValue>) -> Self {
        Self {
            scope: None,
            position: Place::Start,
            pin: None,
            sealed: Some(sealed),
            past,
            stand,
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Copied
    pub(crate) fn named(mut self, scope: &str, fields: &[String], equal: &[ColValue]) -> Self {
        if self.scope.is_some() {
            return self;
        }
        self.scope = Some(scope.to_owned());
        let stand = std::mem::take(&mut self.stand);
        if !stand.is_empty() && equal.len() + stand.len() == fields.len() {
            let values = equal.iter().cloned().chain(stand);
            self.position = Place::At(fields.iter().cloned().zip(values).collect());
        }
        self
    }

    /// docs/spec/runtime/dispatch.yaml, Cursored, Pinned
    pub(crate) fn end(scope: &str, pin: Option<String>) -> Self {
        Self {
            scope: Some(scope.to_owned()),
            position: Place::Start,
            pin,
            sealed: None,
            past: Vec::new(),
            stand: Vec::new(),
        }
    }

    pub(crate) const fn is_end(&self) -> bool {
        matches!(self.position, Place::Start) && self.sealed.is_none()
    }

    pub(crate) const fn is_start(&self) -> bool {
        matches!(self.position, Place::Start) && self.sealed.is_some()
    }

    /// docs/spec/sync/pages.yaml, Stand
    pub(crate) const fn is_unplaced(&self) -> bool {
        matches!(self.position, Place::Unplaced)
    }

    /// docs/spec/runtime/dispatch.yaml, Cursored
    pub(crate) fn key(&self) -> Option<Vec<ColValue>> {
        match &self.position {
            Place::At(position) => Some(position.iter().map(|(_, col)| col.clone()).collect()),
            Place::Start | Place::Unplaced => None,
        }
    }

    pub(crate) fn encode(&self) -> String {
        let mut body = String::from("{");
        if let Some(scope) = &self.scope {
            body.push_str("\"s\":");
            storage::json::write_text(scope, &mut body);
        }
        if self.is_unplaced() {
            body.push_str(if self.scope.is_some() {
                ",\"k\":null"
            } else {
                "\"k\":null"
            });
        }
        if let Place::At(position) = &self.position {
            body.push_str(if self.scope.is_some() { "," } else { "" });
            body.push_str("\"k\":[");
            for (at, (field, col)) in position.iter().enumerate() {
                if at > 0 {
                    body.push(',');
                }
                body.push('[');
                storage::json::write_text(field, &mut body);
                if let Some(held) = col.value() {
                    body.push(',');
                    storage::json::write(&held, &mut body);
                }
                body.push(']');
            }
            body.push(']');
        }
        if let Some(pin) = &self.pin {
            body.push_str(",\"p\":");
            storage::json::write_text(pin, &mut body);
        }
        if let Some(sealed) = &self.sealed {
            body.push_str(if body.len() > 1 { ",\"e\":" } else { "\"e\":" });
            storage::json::write_text(sealed, &mut body);
        }
        for (at, id) in self.past.iter().enumerate() {
            body.push_str(if at == 0 { ",\"w\":[" } else { "," });
            storage::json::write_text(id, &mut body);
        }
        if !self.past.is_empty() {
            body.push(']');
        }
        for (at, col) in self.stand.iter().enumerate() {
            body.push_str(if at == 0 { ",\"u\":[[" } else { ",[" });
            if let Some(held) = col.value() {
                storage::json::write(&held, &mut body);
            }
            body.push(']');
        }
        if !self.stand.is_empty() {
            body.push(']');
        }
        body.push('}');
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(body)
    }

    /// docs/spec/runtime/dispatch.yaml, Cursored
    pub(crate) fn decode(text: &str) -> Option<Self> {
        let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(text)
            .ok()?;
        let text = std::str::from_utf8(&bytes).ok()?;
        let body = Body::read(text)?;
        let string = |raw: &storage::json::Raw| match storage::json::value(raw.get()).ok()? {
            Value::String(text) => Some(text),
            _ => None,
        };
        let scope = match body.scope {
            None => None,
            Some(held) => Some(string(held)?),
        };
        let pin = match body.pin {
            None => None,
            Some(held) => Some(string(held)?),
        };
        let sealed = match body.sealed {
            None => None,
            Some(held) => Some(string(held)?),
        };
        if pin.is_some() && sealed.is_some() {
            return None;
        }
        // docs/spec/runtime/dispatch.yaml, Copied
        let unplaced = body.key.is_some_and(|key| key.get() == "null");
        if scope.is_none() && (sealed.is_none() || (body.key.is_some() && !unplaced)) {
            return None;
        }
        let mut stand = Vec::new();
        if let Some(held) = body.stand {
            if scope.is_some() {
                return None;
            }
            stands(held, &mut stand)?;
        }
        let mut past = Vec::new();
        if let Some(held) = body.past {
            sealed.as_ref()?;
            storage::json::items(held.get(), &mut |id| {
                string(id).map(|id| past.push(id)).is_some()
            })
            .ok()?;
        }
        let Some(entries) = body.key else {
            return Some(Self {
                scope,
                position: Place::Start,
                pin,
                sealed,
                past,
                stand,
            });
        };
        if pin.is_some() {
            return None;
        }
        // docs/spec/sync/pages.yaml, Stand
        if unplaced {
            if !stand.is_empty() {
                return None;
            }
            return Some(Self {
                scope,
                position: Place::Unplaced,
                pin: None,
                sealed: Some(sealed?),
                past,
                stand,
            });
        }
        let mut position = Vec::new();
        storage::json::items(entries.get(), &mut |entry| {
            let Some(([Some(first), second], 1 | 2)) = leading(entry) else {
                return false;
            };
            string(first)
                .zip(col(second))
                .map(|placed| position.push(placed))
                .is_some()
        })
        .ok()?;
        Some(Self {
            scope,
            position: Place::At(position),
            pin: None,
            sealed,
            past,
            stand,
        })
    }

    /// docs/spec/runtime/dispatch.yaml, Cursored
    pub(crate) fn read(text: Option<&str>, scope: &str) -> Result<Option<Self>, String> {
        let Some(text) = text else {
            return Ok(None);
        };
        let Some(cursor) = Self::decode(text) else {
            return Err("Failed to parse cursor".to_owned());
        };
        // docs/spec/runtime/dispatch.yaml, Copied
        if cursor
            .scope
            .as_deref()
            .is_some_and(|minted| minted != scope)
        {
            return Err("InvalidCursor: Tried to run a query starting from a cursor, but it looks like this cursor is from a different query.".to_owned());
        }
        Ok(Some(cursor))
    }
}

/// docs/spec/runtime/dispatch.yaml, Cursored
const SOFT_PAGE_ROWS: usize = 6_144;

/// docs/spec/runtime/dispatch.yaml, Cursored
#[derive(Clone, Copy, Default)]
pub(crate) struct Options {
    pub(crate) rows: Option<usize>,
    pub(crate) bytes: Option<usize>,
}

impl Options {
    /// docs/spec/runtime/dispatch.yaml, Cursored
    pub(crate) fn status(
        self,
        limited: bool,
        cut: bool,
        rows: usize,
        bytes: usize,
        returned: usize,
    ) -> Option<&'static str> {
        let limit = |limit: Option<usize>, cap: usize| {
            limit
                .unwrap_or(usize::MAX)
                .min(if limited { cap } else { usize::MAX })
        };
        let past = |used: usize, limit: usize| used.saturating_mul(4) > limit.saturating_mul(3);
        let recommended = past(rows, limit(self.rows, Limits::DOCUMENTS_READ))
            || past(bytes, limit(self.bytes, Limits::BYTES_READ))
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

/// docs/spec/runtime/dispatch.yaml, Cursored
pub(crate) struct Answer {
    pub(crate) scope: String,
    /// docs/spec/runtime/dispatch.yaml, Cursored, Pinned
    pub(crate) key: String,
    pub(crate) start: Option<Cursor>,
    pub(crate) end: Option<Cursor>,
    pub(crate) end_cursor: Option<String>,
}

/// docs/spec/runtime/dispatch.yaml, Cursored, Pinned
pub(crate) trait Journal {
    fn pinned(&self, key: &str) -> Option<String>;
    fn anchor(&self, pin: &str) -> Option<String>;
}

impl Answer {
    pub(crate) fn open(
        cursor: Option<&str>,
        end_cursor: Option<&str>,
        scope: &str,
        journal: &dyn Journal,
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

    /// docs/spec/runtime/dispatch.yaml, Cursored, Pinned
    pub(crate) const fn pinned(&self) -> bool {
        self.end.is_some()
    }

    /// docs/spec/runtime/dispatch.yaml, Cursored, Pinned
    pub(crate) fn provisional(scope: &str, key: &str) -> String {
        Cursor::end(scope, Some(Hex::encode(&digest(key)))).encode()
    }

    /// docs/spec/runtime/dispatch.yaml, Cursored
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

/// docs/spec/sync/pages.yaml, Stand
pub(crate) fn hosted(ended: &str) -> Option<(String, Option<&storage::json::Raw>)> {
    let body = storage::json::object(ended).ok()?;
    let Value::String(sealed) = storage::json::value(body.get("e")?.get()).ok()? else {
        return None;
    };
    Some((sealed, body.get("k").copied()))
}

/// docs/spec/sync/pages.yaml, Stand
pub(crate) fn stands(held: &storage::json::Raw, into: &mut Vec<ColValue>) -> Option<()> {
    storage::json::items(held.get(), &mut |entry| {
        leading(entry)
            .and_then(|([first, _], _)| col(first))
            .map(|col| into.push(col))
            .is_some()
    })
    .ok()
}

/// docs/spec/runtime/dispatch.yaml, Cursored
fn col(raw: Option<&storage::json::Raw>) -> Option<ColValue> {
    match raw {
        None => Some(ColValue::Undefined),
        Some(raw) => Some(ColValue::from(Some(storage::json::value(raw.get()).ok()?))),
    }
}

/// docs/spec/runtime/dispatch.yaml, Cursored
fn leading(raw: &storage::json::Raw) -> Option<([Option<&storage::json::Raw>; 2], usize)> {
    let (mut lead, mut count) = ([None; 2], 0usize);
    storage::json::items(raw.get(), &mut |item| {
        if let Some(slot) = lead.get_mut(count) {
            *slot = Some(item);
        }
        count += 1;
        true
    })
    .ok()?;
    Some((lead, count))
}

/// docs/spec/runtime/dispatch.yaml, Cursored
#[derive(Default)]
struct Body<'t> {
    scope: Option<&'t storage::json::Raw>,
    pin: Option<&'t storage::json::Raw>,
    sealed: Option<&'t storage::json::Raw>,
    key: Option<&'t storage::json::Raw>,
    stand: Option<&'t storage::json::Raw>,
    past: Option<&'t storage::json::Raw>,
}

impl<'t> Body<'t> {
    fn read(text: &'t str) -> Option<Self> {
        let mut body = Self::default();
        storage::json::fields(text, &mut |name, raw| {
            let slot = match name {
                "s" => &mut body.scope,
                "p" => &mut body.pin,
                "e" => &mut body.sealed,
                "k" => &mut body.key,
                "u" => &mut body.stand,
                "w" => &mut body.past,
                _ => return true,
            };
            *slot = Some(raw);
            true
        })
        .ok()?;
        Some(body)
    }
}
