use std::collections::BTreeMap;

use sequence::{Change, Edit, Entry, Kind, Own, Writer};
use value::Value;

use super::meta::Meta;
use super::records::Records;
use super::renames::Renames;
use super::text::{Prefix, Text};
use super::whole::Whole;
use super::writes::Writes;
use super::Fed;
use crate::error::StorageError;
use crate::keyspace::search::Moved;
use crate::keyspace::Keys;

#[cold]
#[inline(never)]
fn invalid(what: &str) -> StorageError {
    StorageError::InvalidArgument(what.to_owned())
}

/// A field resident in the store: a plain text, paged; any other kind, whole.
pub(crate) enum Held {
    Text(Box<Text>),
    Whole(Box<Whole>),
}

impl Held {
    /// The field `meta` describes, read from the store.
    pub(crate) fn open(
        keys: &Keys<'_>,
        prefix: &Prefix,
        meta: Meta,
        writer: Option<Writer>,
    ) -> Result<Self, StorageError> {
        Ok(match meta.kind {
            Kind::Text => Self::Text(Box::new(Text::open(keys, prefix, meta)?)),
            _ => Self::Whole(Box::new(Whole::open(keys, prefix, meta, writer)?)),
        })
    }

    pub(crate) const fn meta(&self) -> &Meta {
        match self {
            Self::Text(text) => &text.meta,
            Self::Whole(whole) => &whole.meta,
        }
    }

    pub(crate) const fn meta_mut(&mut self) -> &mut Meta {
        match self {
            Self::Text(text) => &mut text.meta,
            Self::Whole(whole) => &mut whole.meta,
        }
    }

    pub(crate) fn records(&self) -> &Records {
        match self {
            Self::Text(text) => &text.records,
            Self::Whole(whole) => &whole.records,
        }
    }

    /// The writes an operation leaves once it succeeds: its meta.
    pub(crate) fn finish(&mut self, prefix: &Prefix, staged: &mut Writes) {
        match self {
            Self::Text(text) => text.finish(prefix, staged),
            Self::Whole(whole) => staged.put(prefix.meta.clone(), whole.meta.encode()),
        }
    }

    /// The overlay as a handler reads it.
    pub(crate) fn overlay(&self) -> Value {
        match self {
            Self::Text(text) => Value::String(text.overlay().to_owned()),
            Self::Whole(whole) => whole.overlay(),
        }
    }

    pub(crate) fn canonical(&self, keys: &Keys<'_>) -> Result<Value, StorageError> {
        Ok(match self {
            Self::Text(text) => Value::String(text.canonical(keys)?),
            Self::Whole(whole) => whole.canonical(),
        })
    }

    pub(crate) fn root(&self) -> [u8; 32] {
        match self {
            Self::Text(text) => text.root(),
            Self::Whole(whole) => whole.root(),
        }
    }

    /// The elements a text holds, or a value's top-level items.
    pub(crate) fn len(&self) -> usize {
        match self {
            Self::Text(text) => text.len(),
            Self::Whole(whole) => match whole.overlay() {
                Value::Array(items) => items.len(),
                _ => 0,
            },
        }
    }

    /// The handler's write of `written` on the device, kept as pending record `counter`:
    /// answers its edits, none when it equals the overlay.
    #[expect(clippy::too_many_arguments, reason = "an authoring's whole place")]
    pub(crate) fn edit(
        &mut self,
        keys: &Keys<'_>,
        prefix: &Prefix,
        staged: &mut Writes,
        counter: u64,
        written: &Value,
        writer: Writer,
        clock: u64,
    ) -> Result<Option<Vec<Edit>>, StorageError> {
        match self {
            Self::Text(text) => {
                let Value::String(written) = written else {
                    return Err(invalid("a text field's value is a string"));
                };
                Ok(text
                    .edit(keys, prefix, staged, counter, written, clock)?
                    .map(Self::edits))
            }
            Self::Whole(whole) => whole.edit(prefix, staged, counter, written, writer, clock),
        }
    }

    /// The root of the view a record authored now stands on, which it carries (§4.4).
    pub(crate) fn view(
        &mut self,
        keys: &Keys<'_>,
        prefix: &Prefix,
        writer: Writer,
    ) -> Result<[u8; 32], StorageError> {
        match self {
            Self::Text(text) => text.view(keys, prefix, writer),
            Self::Whole(whole) => Ok(whole.view()),
        }
    }

    /// A plain text's changes as its record's edits, at the field's root.
    pub(crate) fn edits(changes: Vec<Change>) -> Vec<Edit> {
        changes
            .into_iter()
            .map(|change| Edit {
                path: Vec::new(),
                change,
            })
            .collect()
    }

    /// A record that settled without merging: its after-image archived. Answers whether it was
    /// pending here.
    pub(crate) fn refuse(
        &mut self,
        keys: &Keys<'_>,
        prefix: &Prefix,
        staged: &mut Writes,
        writer: Option<Writer>,
        counter: u64,
    ) -> Result<bool, StorageError> {
        match self {
            Self::Text(text) => text.refuse(keys, prefix, staged, counter),
            Self::Whole(whole) => whole.refuse(prefix, staged, writer, counter),
        }
    }

    /// Records `moved` mint from new clocks (each counter with its write's first clock), the
    /// ids they minted renamed by `renames`. A plain text's records name no id, so only its
    /// records' clocks move.
    pub(crate) fn reclock(
        &mut self,
        prefix: &Prefix,
        staged: &mut Writes,
        writer: Option<Writer>,
        moved: &[(u64, u64)],
        renames: &Renames,
    ) -> Result<(), StorageError> {
        match self {
            Self::Text(text) => {
                text.reclock(prefix, staged, moved);
                Ok(())
            }
            Self::Whole(whole) => whole.reclock(prefix, staged, writer, moved, renames),
        }
    }

    /// One feed answer page.
    pub(crate) fn answer(
        &mut self,
        keys: &Keys<'_>,
        prefix: &Prefix,
        staged: &mut Writes,
        author: Option<Writer>,
        entries: &[Entry],
        heads: &BTreeMap<u64, Own>,
    ) -> Result<Fed, StorageError> {
        match self {
            Self::Text(text) => text.answer(keys, prefix, staged, author, entries),
            Self::Whole(whole) => whole.answer(prefix, staged, author, entries, heads),
        }
    }

    /// Whether a snapshot authored pending record `counter` again.
    pub(crate) fn reauthored(&self, counter: u64) -> bool {
        self.records()
            .pending(counter)
            .is_some_and(|held| held.reauthored)
    }

    /// The rendered text of a text with marks, which a search index over it reads whole.
    pub(crate) fn rich(&self) -> Option<String> {
        let Self::Whole(whole) = self else {
            return None;
        };
        if !matches!(whole.meta.kind, Kind::Rich) {
            return None;
        }
        match whole.overlay() {
            Value::Object(fields) => match fields.get("text") {
                Some(Value::String(text)) => Some(text.clone()),
                _ => Some(String::new()),
            },
            _ => Some(String::new()),
        }
    }

    /// What the rendered text did since the last call, for the search indexes over it when
    /// `searched`: a plain text's windows, or a text with marks whole once it is no longer
    /// `before`. A plain text's windows are taken either way.
    pub(crate) fn moved(&mut self, searched: bool, before: Option<&str>) -> Option<Moved> {
        match self {
            Self::Text(text) => text.moved().filter(|_| searched),
            Self::Whole(_) if searched => {
                let after = self.rich()?;
                (before != Some(after.as_str())).then_some(Moved::Whole(after))
            }
            Self::Whole(_) => None,
        }
    }

    pub(crate) fn divergences(&self) -> u64 {
        match self {
            Self::Text(text) => text.divergences,
            Self::Whole(_) => 0,
        }
    }
}
