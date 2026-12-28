//! docs/spec/runtime/dispatch.yaml, Cursored

use std::borrow::Cow;

use base64::Engine as _;
use storage::ColValue;
use value::{Domain, Hasher, Hex, Value};

use super::state::Ends;

/// docs/spec/runtime/dispatch.yaml, Cursored
pub(crate) type Position = Vec<(String, ColValue)>;

/// docs/spec/runtime/dispatch.yaml, Cursored, Copied; docs/spec/sync/pages.yaml, Stand
#[derive(Clone, PartialEq)]
pub(crate) enum Cursor {
    /// docs/spec/runtime/dispatch.yaml, Cursored, Pinned
    End { scope: String, pin: Option<String> },
    /// docs/spec/runtime/dispatch.yaml, Cursored
    At {
        scope: String,
        key: Position,
        sealed: Option<String>,
    },
    /// docs/spec/sync/pages.yaml, Stand
    SealedStart { scope: String, sealed: String },
    /// docs/spec/sync/pages.yaml, Stand
    Unplaced {
        scope: Option<String>,
        sealed: String,
    },
    /// docs/spec/runtime/dispatch.yaml, Copied
    Copied {
        sealed: String,
        stand: Vec<ColValue>,
    },
}

/// docs/spec/runtime/dispatch.yaml, Cursored
pub(crate) fn scope(kind: &str, read: &str) -> String {
    let mut hash = Hasher::new(Domain::CURSOR_SCOPE);
    hash.bytes(kind.as_bytes()).bytes(read.as_bytes());
    let mut text = Hex::encode(&hash.finish());
    text.truncate(32);
    text
}

fn list<T>(items: impl Iterator<Item = T>, write: &mut dyn FnMut(T, &mut String)) -> String {
    let mut body = String::from("[");
    for (at, item) in items.enumerate() {
        body.push_str(if at == 0 { "[" } else { ",[" });
        write(item, &mut body);
        body.push(']');
    }
    body.push(']');
    body
}

fn value_of(col: &ColValue, before: &str, body: &mut String) {
    if let Some(held) = col.value() {
        body.push_str(before);
        storage::json::write(&held, body);
    }
}

fn quoted(text: &str) -> String {
    let mut body = String::new();
    storage::json::write_text(text, &mut body);
    body
}

impl Cursor {
    pub(crate) const fn is_end(&self) -> bool {
        matches!(self, Self::End { .. })
    }

    /// docs/spec/sync/pages.yaml, Stand
    pub(crate) fn sealed(self) -> Option<String> {
        match self {
            Self::End { .. } => None,
            Self::At { sealed, .. } => sealed,
            Self::SealedStart { sealed, .. }
            | Self::Unplaced { sealed, .. }
            | Self::Copied { sealed, .. } => Some(sealed),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Copied
    fn named(self, scope: &str, fields: &[String], equal: &[ColValue]) -> Self {
        let scope = scope.to_owned();
        match self {
            Self::Copied { sealed, stand }
                if !stand.is_empty() && equal.len() + stand.len() == fields.len() =>
            {
                let values = equal.iter().cloned().chain(stand);
                Self::At {
                    scope,
                    key: fields.iter().cloned().zip(values).collect(),
                    sealed: Some(sealed),
                }
            }
            Self::Copied { sealed, .. } => Self::SealedStart { scope, sealed },
            Self::Unplaced {
                scope: None,
                sealed,
            } => Self::Unplaced {
                scope: Some(scope),
                sealed,
            },
            scoped => scoped,
        }
    }

    fn wire(&self) -> Wire<'_> {
        match self {
            Self::End { scope, pin } => Wire {
                scope: Some(scope.into()),
                pin: pin.as_deref().map(Cow::Borrowed),
                ..Wire::default()
            },
            Self::At { scope, key, sealed } => Wire {
                scope: Some(scope.into()),
                key: Some(Key::At(key.into())),
                sealed: sealed.as_deref().map(Cow::Borrowed),
                ..Wire::default()
            },
            Self::SealedStart { scope, sealed } => Wire {
                scope: Some(scope.into()),
                sealed: Some(sealed.into()),
                ..Wire::default()
            },
            Self::Unplaced { scope, sealed } => Wire {
                scope: scope.as_deref().map(Cow::Borrowed),
                key: Some(Key::Unplaced),
                sealed: Some(sealed.into()),
                ..Wire::default()
            },
            Self::Copied { sealed, stand } => Wire {
                sealed: Some(sealed.into()),
                stand: (!stand.is_empty()).then(|| stand.into()),
                ..Wire::default()
            },
        }
    }

    pub(crate) fn encode(&self) -> String {
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(self.wire().text())
    }

    /// docs/spec/runtime/dispatch.yaml, Cursored, Copied
    pub(crate) fn decode(text: &str) -> Option<Self> {
        let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(text)
            .ok()?;
        Wire::read(std::str::from_utf8(&bytes).ok()?)?.cursor()
    }

    /// docs/spec/runtime/dispatch.yaml, Cursored, Copied
    fn read(text: Option<&str>, scope: &str) -> Result<Option<Self>, String> {
        let Some(text) = text else {
            return Ok(None);
        };
        match Self::decode(text) {
            None => Err("Failed to parse cursor".to_owned()),
            Some(
                Self::End { scope: minted, .. }
                | Self::At { scope: minted, .. }
                | Self::SealedStart { scope: minted, .. }
                | Self::Unplaced {
                    scope: Some(minted),
                    ..
                },
            ) if minted != scope => Err("InvalidCursor: Tried to run a query starting from a cursor, but it looks like this cursor is from a different query.".to_owned()),
            Some(cursor) => Ok(Some(cursor)),
        }
    }
}

/// docs/spec/runtime/dispatch.yaml, Cursored
pub(crate) struct Answer {
    pub(crate) scope: String,
    /// docs/spec/runtime/dispatch.yaml, Cursored, Pinned
    key: String,
    pub(crate) start: Option<Cursor>,
    /// docs/spec/runtime/dispatch.yaml, Cursored, Pinned
    pub(crate) end: Option<(String, Cursor)>,
}

impl Answer {
    /// docs/spec/runtime/dispatch.yaml, Cursored, Pinned
    pub(crate) fn open(
        cursor: Option<&str>,
        end_cursor: Option<&str>,
        scope: String,
        ends: &Ends,
    ) -> Result<Self, String> {
        let start = Cursor::read(cursor, &scope)?;
        let key = format!("{scope}\0{}", cursor.unwrap_or(""));
        let end_cursor = end_cursor.map(str::to_owned).or_else(|| match ends {
            Ends::Unpinned => None,
            Ends::Copied(end) => Some((**end).to_owned()),
            Ends::Range => Some(
                Cursor::End {
                    scope: scope.clone(),
                    pin: None,
                }
                .encode(),
            ),
        });
        let read = Cursor::read(end_cursor.as_deref(), &scope)?;
        Ok(Self {
            scope,
            key,
            start,
            end: end_cursor.zip(read),
        })
    }

    /// docs/spec/runtime/dispatch.yaml, Copied
    pub(crate) fn name(&mut self, fields: &[String], equal: &[ColValue]) {
        let scope = &self.scope;
        self.start = self
            .start
            .take()
            .map(|start| start.named(scope, fields, equal));
        self.end = self.end.take().map(|(text, end)| {
            let text = match end {
                Cursor::Copied { .. } | Cursor::Unplaced { scope: None, .. } => None,
                _ => Some(text),
            };
            let end = end.named(scope, fields, equal);
            (text.unwrap_or_else(|| end.encode()), end)
        });
    }

    /// docs/spec/queries/pagination.yaml, Provisional
    fn provisional(&self) -> String {
        let mut hash = Hasher::new(Domain::QUERY_KEY);
        hash.bytes(self.key.as_bytes());
        Cursor::End {
            scope: self.scope.clone(),
            pin: Some(Hex::encode(&hash.finish())),
        }
        .encode()
    }

    /// docs/spec/runtime/dispatch.yaml, Cursored
    pub(crate) fn continued(&self, last: Option<Position>) -> String {
        match (&self.end, last) {
            (Some((end, _)), _) => end.clone(),
            (None, Some(key)) => Cursor::At {
                scope: self.scope.clone(),
                key,
                sealed: None,
            }
            .encode(),
            (None, None) => self.provisional(),
        }
    }

    pub(crate) fn is_done(&self, exhausted: bool) -> bool {
        exhausted && self.end.as_ref().is_none_or(|(_, end)| end.is_end())
    }
}

/// docs/spec/sync/pages.yaml, Stand
pub(crate) fn hosted(ended: &str) -> Option<(String, Option<Vec<ColValue>>)> {
    let body = storage::json::object(ended).ok()?;
    let sealed = string(body.get("e")?)?;
    let stand = body
        .get("k")
        .map_or(Some(None), |key| stands(key).map(Some))?;
    Some((sealed, stand))
}

/// docs/spec/sync/pages.yaml, Stand
fn stands(held: &storage::json::Raw) -> Option<Vec<ColValue>> {
    entries(held, &mut |entry| {
        let ([first, _], _) = leading(entry)?;
        col(first)
    })
}

/// docs/spec/runtime/dispatch.yaml, Cursored
fn position(held: &storage::json::Raw) -> Option<Position> {
    entries(held, &mut |entry| {
        let ([Some(first), second], 1 | 2) = leading(entry)? else {
            return None;
        };
        Some((string(first)?, col(second)?))
    })
}

fn entries<T>(
    held: &storage::json::Raw,
    read: &mut dyn FnMut(&storage::json::Raw) -> Option<T>,
) -> Option<Vec<T>> {
    let mut entries = Vec::new();
    storage::json::items(held.get(), &mut |entry| {
        read(entry).map(|entry| entries.push(entry)).is_some()
    })
    .ok()?;
    Some(entries)
}

fn string(raw: &storage::json::Raw) -> Option<String> {
    match storage::json::value(raw.get()) {
        Ok(Value::String(text)) => Some(text),
        _ => None,
    }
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
const MEMBERS: [&str; 5] = ["s", "p", "k", "e", "u"];

/// docs/spec/runtime/dispatch.yaml, Cursored
enum Key<'a> {
    Unplaced,
    At(Cow<'a, [(String, ColValue)]>),
}

/// docs/spec/runtime/dispatch.yaml, Cursored, Copied
#[derive(Default)]
struct Wire<'a> {
    scope: Option<Cow<'a, str>>,
    pin: Option<Cow<'a, str>>,
    key: Option<Key<'a>>,
    sealed: Option<Cow<'a, str>>,
    stand: Option<Cow<'a, [ColValue]>>,
}

impl Key<'_> {
    fn text(&self) -> String {
        match self {
            Self::Unplaced => "null".to_owned(),
            Self::At(key) => list(key.iter(), &mut |(field, col), body| {
                storage::json::write_text(field, body);
                value_of(col, ",", body);
            }),
        }
    }

    fn read(raw: &storage::json::Raw) -> Option<Self> {
        if raw.get() == "null" {
            return Some(Self::Unplaced);
        }
        position(raw).map(|key| Self::At(key.into()))
    }
}

impl Wire<'_> {
    fn text(&self) -> String {
        let members = [
            self.scope.as_deref().map(quoted),
            self.pin.as_deref().map(quoted),
            self.key.as_ref().map(Key::text),
            self.sealed.as_deref().map(quoted),
            self.stand
                .as_deref()
                .map(|stand| list(stand.iter(), &mut |col, body| value_of(col, "", body))),
        ];
        let mut body = String::from("{");
        let mut before = "\"";
        for (name, member) in MEMBERS.iter().zip(members) {
            if let Some(member) = member {
                body.push_str(before);
                body.push_str(name);
                body.push_str("\":");
                body.push_str(&member);
                before = ",\"";
            }
        }
        body.push('}');
        body
    }

    fn read(text: &str) -> Option<Self> {
        let mut members = [None; MEMBERS.len()];
        storage::json::fields(text, &mut |name, raw| {
            if let Some(at) = MEMBERS.iter().position(|member| *member == name) {
                members[at] = Some(raw);
            }
            true
        })
        .ok()?;
        let [scope, pin, key, sealed, stand] = members;
        let optional = |raw: Option<&storage::json::Raw>| {
            raw.map_or(Some(None), |raw| string(raw).map(|text| Some(text.into())))
        };
        Some(Self {
            scope: optional(scope)?,
            pin: optional(pin)?,
            key: key.map_or(Some(None), |key| Key::read(key).map(Some))?,
            sealed: optional(sealed)?,
            stand: stand.map_or(Some(None), |held| {
                stands(held).map(|held| Some(held.into()))
            })?,
        })
    }

    /// docs/spec/runtime/dispatch.yaml, Cursored, Copied
    fn cursor(self) -> Option<Cursor> {
        if self.scope.is_some() && self.stand.is_some() {
            return None;
        }
        let stand = self.stand.map_or_default(Cow::into_owned);
        let scope = self.scope.map(Cow::into_owned);
        let pin = self.pin.map(Cow::into_owned);
        let sealed = self.sealed.map(Cow::into_owned);
        Some(match (scope, self.key, pin, sealed) {
            (Some(scope), None, pin, None) => Cursor::End { scope, pin },
            (Some(scope), None, None, Some(sealed)) => Cursor::SealedStart { scope, sealed },
            (None, None, None, Some(sealed)) => Cursor::Copied { sealed, stand },
            // docs/spec/sync/pages.yaml, Stand
            (scope, Some(Key::Unplaced), None, Some(sealed)) if stand.is_empty() => {
                Cursor::Unplaced { scope, sealed }
            }
            (Some(scope), Some(Key::At(key)), None, sealed) => Cursor::At {
                scope,
                key: key.into_owned(),
                sealed,
            },
            _ => return None,
        })
    }
}
