use std::collections::BTreeMap;

use sequence::v2::rope::Rope;
use sequence::{Edits, Entry, Kind, Own, Writer};
use value::Value;

use super::composite::Composite;
use super::meta::Meta;
use super::prefix::Prefix;
use super::records::Records;
use super::renames::Renames;
use super::shared::Shared;
use super::writes::Writes;
use super::Fed;
use crate::error::StorageError;
use crate::keyspace::search::Moved;
use crate::keyspace::Keys;

/// A field resident in the store, on the v2 engine: a text, plain or with marks, or any other
/// kind's field of containers.
pub(crate) enum Held {
    Text(Box<Shared>),
    Composite(Box<Composite>),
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
            Kind::Text | Kind::Rich => {
                Self::Text(Box::new(Shared::open(keys, prefix, meta, writer)?))
            }
            _ => Self::Composite(Box::new(Composite::open(keys, prefix, meta, writer)?)),
        })
    }

    pub(crate) const fn meta(&self) -> &Meta {
        match self {
            Self::Text(text) => &text.meta,
            Self::Composite(field) => &field.meta,
        }
    }

    pub(crate) const fn meta_mut(&mut self) -> &mut Meta {
        match self {
            Self::Text(text) => &mut text.meta,
            Self::Composite(field) => &mut field.meta,
        }
    }

    pub(crate) fn records(&self) -> &Records {
        match self {
            Self::Text(text) => &text.records,
            Self::Composite(field) => &field.records,
        }
    }

    /// What the field holds resident, as the store's one budget weighs it.
    pub(crate) fn weight(&mut self) -> usize {
        match self {
            Self::Text(text) => text.weight(),
            Self::Composite(field) => field.weight(),
        }
    }

    /// Whether a snapshot of the field is being installed, which only the field resident holds;
    /// every other field, its pending records included, is read again from the store.
    pub(crate) const fn installing(&self) -> bool {
        match self {
            Self::Text(text) => text.installing(),
            Self::Composite(field) => field.installing(),
        }
    }

    /// The writes an operation leaves once it succeeds: its meta.
    pub(crate) fn finish(&mut self, prefix: &Prefix, staged: &mut Writes) {
        match self {
            Self::Text(text) => text.finish(prefix, staged),
            Self::Composite(field) => field.finish(prefix, staged),
        }
    }

    /// The overlay as a handler reads it.
    pub(crate) fn overlay(&mut self) -> Result<Value, StorageError> {
        match self {
            Self::Text(text) => text.overlay(),
            Self::Composite(field) => field.overlay(),
        }
    }

    /// The canonical version as the deployment renders it at the field's seq, without the
    /// device's pending records.
    pub(crate) fn canonical(&self) -> Result<Value, StorageError> {
        match self {
            Self::Text(text) => text.canonical(),
            Self::Composite(field) => field.canonical(),
        }
    }

    /// The handler's write of `written` on the device, kept as pending record `counter`:
    /// answers its resolved edits (docs/laws/fields.md), none when it equals the overlay.
    pub(crate) fn edit(
        &mut self,
        prefix: &Prefix,
        staged: &mut Writes,
        counter: u64,
        written: &Value,
        writer: Writer,
        clock: u64,
    ) -> Result<Option<Edits>, StorageError> {
        match self {
            Self::Text(text) => Ok(text
                .edit(prefix, staged, counter, written, writer, clock)?
                .map(Edits::Resolved)),
            Self::Composite(field) => Ok(field
                .edit(prefix, staged, counter, written, writer, clock)?
                .map(Edits::Resolved)),
        }
    }

    /// [`Self::pin`] of a field not resident, from the seq its meta holds and its records alone.
    pub(crate) fn pin_stored(
        keys: &Keys<'_>,
        prefix: &Prefix,
        seq: u64,
    ) -> Result<u64, StorageError> {
        Ok(Records::open(keys, prefix)?
            .floor()
            .map_or(seq, |pin| pin.min(seq)))
    }

    /// The seq the replica's pin may hold the field at: the lowest floor of its pending records,
    /// else the seq it holds, never past either.
    pub(crate) fn pin(&self) -> u64 {
        let seq = self.meta().seq;
        self.records().floor().map_or(seq, |pin| pin.min(seq))
    }

    /// The seq pending record `counter` holds the field's pin at: its floor.
    pub(crate) fn floor(&self, counter: u64) -> Option<u64> {
        self.records().pending(counter).map(|held| held.pin)
    }

    /// Each pending record of `counters`' after-image, oldest first, as the device rendered the
    /// field once it wrote it: `None` for one the field holds no such pending record for.
    pub(crate) fn images(
        &mut self,
        (keys, prefix): (&Keys<'_>, &Prefix),
        writer: Option<Writer>,
        counters: &[u64],
    ) -> Result<Vec<Option<Value>>, StorageError> {
        match self {
            Self::Text(text) => text.images((keys, prefix), writer, counters),
            Self::Composite(field) => field.images((keys, prefix), writer, counters),
        }
    }

    /// A record that settled without merging leaves the field's pending set. Answers whether it
    /// was pending here.
    pub(crate) fn refuse(
        &mut self,
        prefix: &Prefix,
        staged: &mut Writes,
        writer: Option<Writer>,
        counter: u64,
    ) -> bool {
        match self {
            Self::Text(text) => text.refuse(prefix, staged, writer, counter),
            Self::Composite(field) => field.refuse(prefix, staged, writer, counter),
        }
    }

    /// Records `moved` mint from new clocks (each counter with its write's first clock), the
    /// ids they minted renamed by `renames`.
    pub(crate) fn reclock(
        &mut self,
        keys: &Keys<'_>,
        prefix: &Prefix,
        staged: &mut Writes,
        writer: Option<Writer>,
        moved: &[(u64, u64)],
        renames: &Renames,
    ) -> Result<(), StorageError> {
        match self {
            Self::Text(text) => text.reclock(keys, prefix, staged, writer, moved, renames),
            Self::Composite(field) => field.reclock(keys, prefix, staged, writer, moved, renames),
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
            Self::Text(text) => text.answer(keys, prefix, staged, author, entries, heads),
            Self::Composite(field) => field.answer(keys, prefix, staged, author, entries, heads),
        }
    }

    /// The tombstones the canonical version holds.
    pub(crate) fn tombstones(&self) -> u64 {
        match self {
            Self::Text(text) => text.tombstones(),
            Self::Composite(field) => field.tombstones(),
        }
    }

    /// The rendered text of a plain text or a text with marks, which a search index over it
    /// reads.
    pub(crate) fn text(&mut self) -> Result<Option<Rope>, StorageError> {
        match self {
            Self::Text(text) => text.rendered().map(Some),
            Self::Composite(_) => Ok(None),
        }
    }

    /// What the rendered text did since `before`, for the search indexes over it when
    /// `searched`: the window the edit changed.
    pub(crate) fn moved(
        &mut self,
        searched: bool,
        before: Option<&Rope>,
    ) -> Result<Option<Moved>, StorageError> {
        match self {
            Self::Text(text) if searched => text.moved(before),
            _ => Ok(None),
        }
    }
}
