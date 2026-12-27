//! docs/spec/runtime/dispatch.yaml, Cursored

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

fn member(body: &mut String, name: &str) {
    if body.len() > 1 {
        body.push(',');
    }
    body.push('"');
    body.push_str(name);
    body.push_str("\":");
}

fn string_member(body: &mut String, name: &str, text: &str) {
    member(body, name);
    storage::json::write_text(text, body);
}

fn list<T>(
    body: &mut String,
    items: impl Iterator<Item = T>,
    write: &mut dyn FnMut(T, &mut String),
) {
    body.push('[');
    for (at, item) in items.enumerate() {
        body.push_str(if at == 0 { "[" } else { ",[" });
        write(item, body);
        body.push(']');
    }
    body.push(']');
}

fn value_of(col: &ColValue, before: &str, body: &mut String) {
    if let Some(held) = col.value() {
        body.push_str(before);
        storage::json::write(&held, body);
    }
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

    pub(crate) fn encode(&self) -> String {
        let mut body = String::from("{");
        match self {
            Self::End { scope, pin } => {
                string_member(&mut body, "s", scope);
                if let Some(pin) = pin {
                    string_member(&mut body, "p", pin);
                }
            }
            Self::At { scope, key, sealed } => {
                string_member(&mut body, "s", scope);
                member(&mut body, "k");
                list(&mut body, key.iter(), &mut |(field, col), body| {
                    storage::json::write_text(field, body);
                    value_of(col, ",", body);
                });
                if let Some(sealed) = sealed {
                    string_member(&mut body, "e", sealed);
                }
            }
            Self::SealedStart { scope, sealed } => {
                string_member(&mut body, "s", scope);
                string_member(&mut body, "e", sealed);
            }
            Self::Unplaced { scope, sealed } => {
                if let Some(scope) = scope {
                    string_member(&mut body, "s", scope);
                }
                member(&mut body, "k");
                body.push_str("null");
                string_member(&mut body, "e", sealed);
            }
            Self::Copied { sealed, stand } => {
                string_member(&mut body, "e", sealed);
                if !stand.is_empty() {
                    member(&mut body, "u");
                    list(&mut body, stand.iter(), &mut |col, body| {
                        value_of(col, "", body);
                    });
                }
            }
        }
        body.push('}');
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(body)
    }

    /// docs/spec/runtime/dispatch.yaml, Cursored, Copied
    pub(crate) fn decode(text: &str) -> Option<Self> {
        let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(text)
            .ok()?;
        let body = Body::read(std::str::from_utf8(&bytes).ok()?)?;
        let string = |raw: Option<&storage::json::Raw>| match raw {
            None => Some(None),
            Some(raw) => match storage::json::value(raw.get()).ok()? {
                Value::String(text) => Some(Some(text)),
                _ => None,
            },
        };
        let (scope, pin, sealed) = (string(body.scope)?, string(body.pin)?, string(body.sealed)?);
        let mut stand = Vec::new();
        match body.stand {
            None => {}
            Some(_) if scope.is_some() => return None,
            Some(held) => stands(held, &mut stand)?,
        }
        Some(match (scope, body.key, pin, sealed) {
            (Some(scope), None, pin, None) => Self::End { scope, pin },
            (Some(scope), None, None, Some(sealed)) => Self::SealedStart { scope, sealed },
            (None, None, None, Some(sealed)) => Self::Copied { sealed, stand },
            // docs/spec/sync/pages.yaml, Stand
            (scope, Some(key), None, Some(sealed)) if key.get() == "null" && stand.is_empty() => {
                Self::Unplaced { scope, sealed }
            }
            (Some(scope), Some(key), None, sealed) if key.get() != "null" => Self::At {
                scope,
                key: position(key)?,
                sealed,
            },
            _ => return None,
        })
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
fn position(entries: &storage::json::Raw) -> Option<Position> {
    let mut position = Vec::new();
    storage::json::items(entries.get(), &mut |entry| {
        let Some(([Some(first), second], 1 | 2)) = leading(entry) else {
            return false;
        };
        let field = match storage::json::value(first.get()) {
            Ok(Value::String(field)) => Some(field),
            _ => None,
        };
        field
            .zip(col(second))
            .map(|placed| position.push(placed))
            .is_some()
    })
    .ok()?;
    Some(position)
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
                _ => return true,
            };
            *slot = Some(raw);
            true
        })
        .ok()?;
        Some(body)
    }
}
