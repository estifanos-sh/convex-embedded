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
            _ => Self::Composite(Box::new(Composite::open(meta, writer)?)),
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

    fn records(&self) -> &Records {
        match self {
            Self::Text(text) => &text.records,
            Self::Composite(field) => &field.records,
        }
    }

    fn records_mut(&mut self) -> &mut Records {
        match self {
            Self::Text(text) => &mut text.records,
            Self::Composite(field) => &mut field.records,
        }
    }

    /// How many of this replica's records are pending in the field: its own, and those whose
    /// Head's entry it waits for (`Meta::heads`).
    pub(crate) fn pending(&self) -> u64 {
        self.records().count() + self.meta().heads.len() as u64
    }

    /// Whether the field holds a record of this replica's own write its feed has not brought back.
    pub(crate) fn ahead(&self) -> bool {
        self.records().count() > 0
    }

    /// The counters of this replica's records pending in the field, oldest first: a walk of
    /// all of them, and those whose Head's entry it waits for.
    pub(crate) fn counters(
        &mut self,
        (keys, prefix): (&Keys<'_>, &Prefix),
    ) -> Result<Vec<u64>, StorageError> {
        let mut counters = self.records_mut().counters(keys, prefix)?;
        counters.extend_from_slice(&self.meta().heads);
        counters.sort_unstable();
        Ok(counters)
    }

    /// Whether a snapshot of the field is being installed: its staged pages stand on the stage
    /// the field holds between answer pages.
    pub(crate) const fn installing(&self) -> bool {
        match self {
            Self::Text(text) => text.installing(),
            Self::Composite(field) => field.installing(),
        }
    }

    /// The writes an operation leaves once it succeeds: the overlay's pages it changed, and its
    /// meta.
    pub(crate) fn finish(
        &mut self,
        (keys, prefix): (&Keys<'_>, &Prefix),
        staged: &mut Writes,
    ) -> Result<(), StorageError> {
        match self {
            Self::Text(text) => text.finish((keys, prefix), staged),
            Self::Composite(field) => field.finish((keys, prefix), staged),
        }
    }

    /// The overlay as a handler reads it.
    pub(crate) fn overlay(
        &mut self,
        (keys, prefix): (&Keys<'_>, &Prefix),
    ) -> Result<Value, StorageError> {
        match self {
            Self::Text(text) => text.overlay((keys, prefix)),
            Self::Composite(field) => field.overlay((keys, prefix)),
        }
    }

    /// The overlay as the field holds it and as a fold of every pending record gives it again.
    #[cfg(feature = "bench")]
    pub(crate) fn parity(
        &mut self,
        (keys, prefix): (&Keys<'_>, &Prefix),
        writer: Option<Writer>,
    ) -> Result<super::Parity, StorageError> {
        match self {
            Self::Text(text) => text.parity((keys, prefix), writer),
            Self::Composite(field) => field.parity((keys, prefix), writer),
        }
    }

    /// The canonical version as the deployment renders it at the field's seq, without the
    /// device's pending records.
    pub(crate) fn canonical(
        &mut self,
        (keys, prefix): (&Keys<'_>, &Prefix),
    ) -> Result<Value, StorageError> {
        match self {
            Self::Text(text) => text.canonical((keys, prefix)),
            Self::Composite(field) => field.canonical((keys, prefix)),
        }
    }

    /// The handler's write of `written` on the device, kept as pending record `counter`:
    /// answers its resolved edits (docs/spec/fields/kinds.yaml, Diff), none when it equals the
    /// overlay.
    pub(crate) fn edit(
        &mut self,
        place: (&Keys<'_>, &Prefix, &mut Writes),
        counter: u64,
        written: &Value,
        writer: Writer,
        clock: u64,
    ) -> Result<Option<Edits>, StorageError> {
        match self {
            Self::Text(text) => Ok(text
                .edit(place, counter, written, writer, clock)?
                .map(Edits::Resolved)),
            Self::Composite(field) => Ok(field
                .edit(place, counter, written, writer, clock)?
                .map(Edits::Resolved)),
        }
    }

    /// [`Self::pin`] of a field not opened, from its meta alone.
    pub(crate) fn pin_stored(meta: &Meta) -> u64 {
        meta.tally
            .newest
            .map_or(meta.seq, |(_, pin)| pin.min(meta.seq))
    }

    /// The seq the replica's pin may hold the field at: the lowest floor of its pending records,
    /// else the seq it holds, never past either.
    pub(crate) fn pin(&self) -> u64 {
        let seq = self.meta().seq;
        self.records().floor().map_or(seq, |pin| pin.min(seq))
    }

    /// The seq pending record `counter` holds the field's pin at: its floor.
    pub(crate) fn floor(
        &mut self,
        (keys, prefix): (&Keys<'_>, &Prefix),
        counter: u64,
    ) -> Result<Option<u64>, StorageError> {
        Ok(self
            .records_mut()
            .pending(keys, prefix, counter)?
            .map(|held| held.pin))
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
        place: (&Keys<'_>, &Prefix, &mut Writes),
        writer: Option<Writer>,
        counter: u64,
    ) -> Result<bool, StorageError> {
        match self {
            Self::Text(text) => text.refuse(place, writer, counter),
            Self::Composite(field) => field.refuse(place, writer, counter),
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

    /// The rendered text of a plain text or a text with marks, which a search index over it
    /// reads.
    pub(crate) fn text(
        &mut self,
        (keys, prefix): (&Keys<'_>, &Prefix),
    ) -> Result<Option<Rope>, StorageError> {
        match self {
            Self::Text(text) => text.rendered((keys, prefix)).map(Some),
            Self::Composite(_) => Ok(None),
        }
    }

    /// What the rendered text did since `before`, for the search indexes over it when
    /// `searched`: the window the edit changed.
    pub(crate) fn moved(
        &mut self,
        (keys, prefix): (&Keys<'_>, &Prefix),
        searched: bool,
        before: Option<&Rope>,
    ) -> Result<Option<Moved>, StorageError> {
        match self {
            Self::Text(text) if searched => text.moved((keys, prefix), before),
            _ => Ok(None),
        }
    }
}
