//! docs/spec/fields/base.yaml, Device

pub(crate) mod view;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::MutexGuard;

use sequence::Kind;
use value::Value;

use super::Txn;
use super::batch::BatchRows;
use super::fields::Stored;
use super::replaced::{Kept, Named, Replaced};
use crate::error::StorageError;
use crate::fields::Kinds;
use crate::held::{Basis, Field, Mutation, Phase, Rendition, SHOWN, Shows, Unkeyed};
use crate::keyspace::fields::{FieldPlace, Place};
use crate::push::HeldRow;
use crate::store::codec::push_seq;
use crate::types::{
    CommitResult, DeleteIn, FieldWrite, MergeFieldDef, OriginKind, Rejection, RetainedRevision,
    RowKey, WriteBatch,
};

/// docs/spec/sync/peers.yaml, Enrolled
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlacedHeld {
    pub field: String,
    pub dot: crate::held::Dot,
    pub writer: sequence::Writer,
}

/// docs/spec/sync/peers.yaml, Dropped
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeftHeld {
    pub field: String,
    pub dot: crate::held::Dot,
    pub landed: bool,
}

/// docs/spec/sync/peers.yaml, Committed, Enrolled, Dropped
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rendered {
    pub moved: bool,
    pub placed: Vec<PlacedHeld>,
    pub left: Vec<LeftHeld>,
    /// docs/spec/sync/peers.yaml, Placed
    pub unlanded: Vec<(String, String)>,
    /// docs/spec/sync/pages.yaml, Rewritten
    pub unprinted: Vec<(String, [u8; 8])>,
}

/// docs/spec/sync/peers.yaml, Placed
#[derive(Default)]
pub(super) struct Placement {
    pub(super) moved: bool,
    pub(super) waits: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeldPlace {
    pub table: String,
    pub row: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Moved {
    pub field: String,
    pub place: HeldPlace,
    pub view: Value,
    pub presence: Presence,
}

/// docs/spec/fields/log.yaml, Removed
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presence {
    Written,
    Rowed,
    Withdrawn,
}

/// docs/spec/mutations/revisions.yaml, Archive, Sequenced
#[derive(Clone, Debug, PartialEq)]
pub enum Archived {
    /// docs/spec/errors/redaction.yaml, Settlement
    Refused(Rejection, Option<std::sync::Arc<Value>>),
    Replaced,
}

/// docs/spec/fields/log.yaml, Settled; docs/spec/mutations/revisions.yaml, Archive
#[derive(Clone, Debug)]
pub struct Rejected {
    pub field: String,
    pub shown: Value,
    pub mutation_id: String,
    pub time: f64,
    pub archived: Archived,
}

// docs/spec/mutations/revisions.yaml, AfterImage
pub(crate) type CutImages = rustc_hash::FxHashMap<String, Vec<((String, String, String), Value)>>;

/// docs/spec/fields/log.yaml, Prepared
pub trait RemoteVerdicts {
    fn names(&mut self) -> Vec<String>;
    fn answer(
        &mut self,
        holds: &mut Holds,
    ) -> Result<(std::collections::BTreeSet<String>, Vec<Rejected>), StorageError>;
}

/// docs/spec/fields/held.yaml, Unborn
#[derive(Debug, Default)]
pub struct Passed {
    /// docs/spec/fields/log.yaml, Settled
    pub rejected: Vec<Rejected>,
    /// docs/spec/fields/held.yaml, Unborn
    pub unborn: BTreeSet<String>,
    /// docs/spec/fields/log.yaml, Removed
    pub withdrawn: BTreeSet<String>,
}

impl Passed {
    /// docs/spec/fields/log.yaml, Removed
    fn withdrawn<'b>(&self, mut began: BTreeMap<&'b str, bool>) -> BTreeMap<&'b str, bool> {
        let refused: BTreeSet<&str> = self
            .rejected
            .iter()
            .filter(|rejected| matches!(rejected.archived, Archived::Refused(..)))
            .map(|rejected| rejected.field.as_str())
            .collect();
        began.retain(|name, began| {
            refused.contains(name) || (*began && self.withdrawn.contains(*name))
        });
        began
    }
}

#[derive(Debug, Default)]
pub struct Written {
    pub committed: Vec<CommitResult>,
    pub kept: Vec<RetainedRevision>,
}

/// docs/spec/storage/durability.md, Cached
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Cache {
    #[default]
    Unread,
    Loaded,
}

#[derive(Default)]
pub struct Holds {
    /// docs/spec/storage/fields/cost.md, Resident
    pub fields: BTreeMap<String, Field>,
    pub places: BTreeMap<String, HeldPlace>,
    /// docs/spec/storage/fields/cost.md, Resident
    written: BTreeSet<String>,
    /// docs/spec/storage/fields/cost.md, Rendered
    renderings: BTreeMap<String, Rendition>,
    /// docs/spec/fields/base.yaml, Restart
    landings: BTreeMap<String, Vec<(u64, Landed)>>,
    /// docs/spec/fields/base.yaml, Unwritten
    replaced: Replaced,
    /// docs/spec/fields/floor.yaml, Retained
    trailing: BTreeSet<String>,
    cache: Cache,
    /// docs/spec/fields/sequencer.yaml, Lag
    fallen: BTreeSet<String>,
    /// docs/spec/storage/durability.md, Cached
    unread: BTreeSet<String>,
    /// docs/spec/storage/durability.md, Cached
    journal: Option<(Mark, Vec<Undo>)>,
}

/// docs/spec/fields/base.yaml, Landed, Trailed
#[derive(Clone, Copy, Debug)]
enum Landed {
    Fold(u64),
    Page {
        /// docs/spec/fields/base.yaml, Unwritten
        written: bool,
    },
}

enum Undo {
    Loaded,
    Replaced(u64),
    Dropped(Vec<(u64, Kept)>),
    Touched {
        name: String,
        landings: usize,
        trailing: bool,
    },
    Retired {
        name: String,
        retired: Vec<(u64, Landed)>,
    },
    Out {
        name: String,
        landings: Vec<(u64, Landed)>,
    },
    Fell(String),
}

#[derive(Clone, Copy, Default)]
pub(super) struct Mark {
    undone: usize,
}

impl Holds {
    pub(super) fn forget(&mut self) {
        let replaced = std::mem::take(&mut self.replaced).renamed();
        *self = Self {
            replaced,
            ..Self::default()
        };
    }

    /// docs/spec/storage/durability.md, Cached
    pub(super) fn begin(&mut self) {
        let begun = Mark { undone: 0 };
        self.journal = Some((begun, Vec::new()));
    }

    /// docs/spec/fields/base.yaml, Restart
    fn hold(&mut self, name: &str, from: u64, field: Field) {
        self.landings.insert(
            name.to_owned(),
            vec![(from, Landed::Fold(field.sequence()))],
        );
        self.fields.insert(name.to_owned(), field);
    }

    pub(super) fn committed(&mut self) {
        self.journal = None;
    }

    pub(super) fn mark(&self) -> Option<Mark> {
        self.journal.as_ref().map(|(_, undone)| Mark {
            undone: undone.len(),
        })
    }

    fn touch(&mut self, name: &str) {
        self.renderings.remove(name);
        let landings = self.landings.get(name).map_or_default(Vec::len);
        let trailing = self.trailing.contains(name);
        if let Some((_, undone)) = &mut self.journal {
            undone.push(Undo::Touched {
                name: name.to_owned(),
                landings,
                trailing,
            });
        }
    }

    fn note(&mut self, undo: Undo) {
        if let Some((_, undone)) = &mut self.journal {
            undone.push(undo);
        }
    }

    /// docs/spec/storage/durability.md, Cached
    pub(super) fn undo(&mut self, to: Option<Mark>) {
        let Some((begun, mut undone)) = self.journal.take() else {
            return;
        };
        self.renderings.clear();
        let mark = to.unwrap_or(begun);
        let taken = undone.split_off(mark.undone.min(undone.len()));
        if to.is_some() {
            self.journal = Some((begun, undone));
        }
        let mut unread = BTreeSet::new();
        for undo in taken.into_iter().rev() {
            match undo {
                Undo::Loaded => {
                    let journal = self.journal.take();
                    self.forget();
                    self.journal = journal;
                    return;
                }
                Undo::Replaced(landing) => {
                    self.replaced.lift(landing);
                }
                Undo::Dropped(dropped) => {
                    for (landing, kept) in dropped {
                        self.replaced.keep(landing, kept);
                    }
                }
                Undo::Touched {
                    name,
                    landings,
                    trailing,
                } => {
                    if let Some(kept) = self.landings.get_mut(&name) {
                        kept.truncate(landings);
                        if kept.is_empty() {
                            self.landings.remove(&name);
                        }
                    }
                    if trailing {
                        self.trailing.insert(name.clone());
                    } else {
                        self.trailing.remove(&name);
                    }
                    unread.insert(name);
                }
                Undo::Retired { name, retired } => {
                    let kept = self.landings.remove(&name).unwrap_or_default();
                    let mut landings = retired;
                    landings.extend(kept);
                    self.landings.insert(name, landings);
                }
                Undo::Out { name, landings } => {
                    if !landings.is_empty() {
                        self.landings.insert(name.clone(), landings);
                    }
                    unread.insert(name);
                }
                Undo::Fell(name) => {
                    self.fallen.remove(&name);
                }
            }
        }
        for name in unread {
            self.fields.remove(&name);
            self.unread.insert(name);
        }
    }

    /// docs/spec/storage/fields/cost.md, Resident
    fn put_out<'n>(&mut self, names: impl IntoIterator<Item = &'n String>) {
        for name in names {
            if self.written.contains(name)
                || self.trailing.contains(name)
                || self.unread.contains(name)
            {
                continue;
            }
            let Some(field) = self.fields.get(name) else {
                continue;
            };
            if field.holding()
                || field.trailing() != 0
                || field.stands().at().is_some()
                || !field.flushed()
            {
                continue;
            }
            self.fields.remove(name);
            self.renderings.remove(name);
            let landings = self.landings.remove(name).unwrap_or_default();
            self.note(Undo::Out {
                name: name.clone(),
                landings,
            });
        }
    }

    fn unwrite(&mut self, written: &[(String, i64)]) -> Result<(), StorageError> {
        let mut by: BTreeMap<&str, Vec<i64>> = BTreeMap::new();
        for (name, counter) in written {
            by.entry(name.as_str()).or_default().push(*counter);
        }
        for (name, counters) in by {
            if let Some(field) = self.fields.get_mut(name) {
                field.refuse(&counters)?;
            }
        }
        Ok(())
    }

    /// docs/spec/fields/base.yaml, Restart
    #[must_use]
    pub fn version(&self, name: &str, handed: Option<u64>) -> Option<u64> {
        let older = self
            .fields
            .get(name)
            .zip(handed)
            .is_some_and(|(field, handed)| handed < field.opened())
            || handed
                .zip(self.landings.get(name).and_then(|kept| kept.first()))
                .is_some_and(|(handed, (first, _))| *first != 0 && handed < *first);
        if older {
            return None;
        }
        self.sequence_at(name, handed)
    }

    /// docs/spec/fields/base.yaml, Landed, Trailed
    fn sequence_at(&self, name: &str, handed: Option<u64>) -> Option<u64> {
        let Some(field) = self.fields.get(name) else {
            return Some(0);
        };
        if let Some(since) = field.stands().since()
            && handed.is_none_or(|handed| since <= handed)
        {
            return None;
        }
        let Some(handed) = handed else {
            return Some(field.sequence());
        };
        match self.landing_at(name, handed).first() {
            Some((_, Landed::Fold(sequence))) => Some(*sequence),
            Some((_, Landed::Page { .. })) => None,
            None => Some(0),
        }
    }

    /// docs/spec/fields/base.yaml, Landed, Trailed
    fn landing_at(&self, name: &str, token: u64) -> &[(u64, Landed)] {
        self.landings
            .get(name)
            .and_then(|landings| {
                let at = landings.partition_point(|(at, _)| *at <= token);
                landings.get(at.checked_sub(1)?..)
            })
            .unwrap_or_default()
    }

    /// docs/spec/fields/base.yaml, Trailed
    fn floored(&self, name: &str, floor: u64) -> u64 {
        let landings = self.landing_at(name, floor);
        let next = landings.iter().find_map(|(_, landing)| match landing {
            Landed::Fold(sequence) => Some(*sequence),
            Landed::Page { .. } => None,
        });
        match next {
            Some(sequence) => sequence,
            None if landings.is_empty() => 0,
            None => self.fields.get(name).map_or_default(Field::sequence),
        }
    }

    /// docs/spec/fields/base.yaml, Restart, Trailed, Unwritten
    #[must_use]
    pub fn rewound(&self, name: &str, handed: Option<u64>) -> bool {
        let Some(handed) = handed else {
            return false;
        };
        match self.fields.get(name) {
            Some(field) => {
                handed < field.opened()
                    || (self.landings.get(name).and_then(|kept| kept.first()))
                        .is_some_and(|(first, _)| handed < *first)
                    || matches!(
                        self.landing_at(name, handed).first(),
                        Some((_, Landed::Page { written: true }))
                    )
                    || (self.version(name, Some(handed)))
                        .is_some_and(|version| field.rekeyed_past(version))
            }
            None => !self.replaced.named(handed),
        }
    }

    fn dropped(&mut self, dropped: Vec<(u64, Kept)>) {
        if !dropped.is_empty() {
            self.note(Undo::Dropped(dropped));
        }
    }

    /// docs/spec/fields/base.yaml, Landed
    #[must_use]
    pub fn based(&self, name: &str, handed: Option<u64>) -> Option<(u64, Option<u64>)> {
        let version = self.version(name, handed)?;
        let shown = self.fields.get(name).and_then(|field| field.stands().at());
        Some((shown.map_or(version, |shown| version.min(shown)), shown))
    }

    fn collect(&mut self, names: &[&String]) -> Result<(), StorageError> {
        for name in names {
            self.retire(name);
            let version = self.replaced.floor().map(|floor| self.floored(name, floor));
            let Some(field) = self.fields.get_mut(*name) else {
                continue;
            };
            match version {
                Some(version) => field.ack(0, version)?,
                None => field.leave(0)?,
            }
            if field.trailing() == 0 {
                self.trailing.remove(*name);
            } else {
                self.trailing.insert((*name).clone());
            }
        }
        Ok(())
    }

    fn retire(&mut self, name: &str) {
        let Some(floor) = self.replaced.floor() else {
            return;
        };
        let Some(landings) = self.landings.get_mut(name) else {
            return;
        };
        let passed = landings.partition_point(|(token, _)| *token <= floor);
        if passed < 2 {
            return;
        }
        let retired: Vec<(u64, Landed)> = landings.drain(..passed - 1).collect();
        self.note(Undo::Retired {
            name: name.to_owned(),
            retired,
        });
    }

    /// docs/spec/fields/log.yaml, Unrendered
    fn showing(&mut self, before: &BTreeMap<String, u64>) -> Result<(), StorageError> {
        for (name, sequence) in before {
            if let Some(field) = self.fields.get_mut(name) {
                let shown = field.stands().at().unwrap_or(*sequence);
                field.ack(SHOWN, shown)?;
            }
        }
        Ok(())
    }

    fn states(&self, names: &[String]) -> BTreeMap<String, u64> {
        names
            .iter()
            .filter_map(|name| Some((name.clone(), self.fields.get(name)?.sequence())))
            .collect()
    }

    /// docs/spec/fields/log.yaml, Removed
    fn began<'b>(&self, before: &'b BTreeMap<String, u64>) -> BTreeMap<&'b str, bool> {
        before
            .keys()
            .filter_map(|name| Some((name.as_str(), self.fields.get(name)?.began()?)))
            .collect()
    }

    /// docs/spec/fields/held.yaml, Unborn
    fn moved(
        &mut self,
        before: &BTreeMap<String, u64>,
        unborn: &BTreeSet<String>,
        withdrawn: &BTreeMap<&str, bool>,
    ) -> Result<(Vec<Moved>, Vec<String>), StorageError> {
        let mut moved = Vec::new();
        let mut filed = Vec::new();
        for (name, sequence) in before {
            let (Some(field), Some(place)) = (self.fields.get_mut(name), self.places.get(name))
            else {
                continue;
            };
            if !field.moved(*sequence)? {
                continue;
            }
            #[cfg(feature = "counters")]
            crate::COMPARED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if unborn.contains(name) {
                filed.push(name.clone());
            } else {
                let view = field.read()?;
                moved.push(Moved {
                    field: name.clone(),
                    place: place.clone(),
                    presence: match withdrawn.get(name.as_str()) {
                        _ if !field.rowed(&view) => Presence::Written,
                        Some(true) if view == field.empty() => Presence::Withdrawn,
                        Some(false) => Presence::Written,
                        Some(true) | None => Presence::Rowed,
                    },
                    view,
                });
            }
        }
        Ok((moved, filed))
    }
}

/// docs/spec/fields/merge.yaml, Holds
#[must_use]
pub(super) fn holds(kind: &Kind) -> bool {
    !matches!(kind, Kind::Cell | Kind::Value)
}

impl MergeFieldDef {
    pub(crate) fn held(&self) -> Result<bool, StorageError> {
        let shape = self
            .shape
            .as_ref()
            .map(value::Encoded::value)
            .transpose()
            .map_err(|refusal| StorageError::unread("a held validator", &refusal))?;
        Ok(holds(&Kinds::of(self.kind, shape.as_ref())))
    }
}

impl Txn<'_> {
    fn held_named(
        &self,
        held: &mut Field,
        (table, row, field): (&str, &str, &str),
        value: Value,
    ) -> Result<(Value, Option<bool>), StorageError> {
        let (read, keyed) = if held.pending() {
            (None, None)
        } else {
            let read = self
                .doc_before(table, row)?
                .and_then(|mut doc| doc.remove(field));
            let keyed = read.is_some();
            (read, Some(keyed))
        };
        let value = match read {
            Some(read) => held.named(&value, &read)?.unwrap_or(value),
            None => value,
        };
        Ok((self.held_spelled(held, (table, field), value)?, keyed))
    }

    /// docs/spec/fields/lineage.yaml, Held
    fn held_spelled(
        &self,
        held: &mut Field,
        (table, field): (&str, &str),
        mut value: Value,
    ) -> Result<Value, StorageError> {
        let runtime = self.store().runtime(table)?;
        let Some(walk) = runtime.walk.as_ref().and_then(|walk| walk.field(field)) else {
            return Ok(value);
        };
        let mut spelling = None;
        walk.rewrite(&mut value, &mut |tables, id| {
            let Some(pair) = self.held_pair(tables, id)? else {
                return Ok(None);
            };
            let spelling = match &mut spelling {
                Some(spelling) => spelling,
                None => spelling.insert(held.spelling()?),
            };
            Ok(spelling.spelled(id, &pair, value::Minted::decode(id).is_some()))
        })?;
        Ok(value)
    }

    /// docs/spec/fields/lineage.yaml, Pair; docs/spec/storage/ids.md, Settled
    fn held_pair(&self, tables: &[String], id: &str) -> Result<Option<String>, StorageError> {
        if let Some(minted) = value::Minted::decode(id) {
            if !tables.iter().any(|table| table == minted.table) {
                return Ok(None);
            }
            return self.pair_read(minted.table, id);
        }
        if value::Hosted::decode(id).is_none() {
            return Ok(None);
        }
        for table in tables {
            if let Some(pair) = self.pair_read(table, id)? {
                return Ok(Some(pair));
            }
        }
        Ok(None)
    }

    pub(super) fn held_split(
        &self,
        writes: Vec<FieldWrite>,
    ) -> Result<(Vec<FieldWrite>, Vec<FieldWrite>), StorageError> {
        let mut held = Vec::new();
        let mut logged = Vec::with_capacity(writes.len());
        for write in writes {
            if holds(&self.fields_kind(&write.row.table, &write.field)?) {
                held.push(write);
            } else {
                logged.push(write);
            }
        }
        Ok((held, logged))
    }

    /// docs/spec/fields/base.yaml, Restart
    fn held_landed(
        &self,
        holds: &mut Holds,
        before: &BTreeMap<String, u64>,
        head: bool,
    ) -> Result<(), StorageError> {
        let moved: Vec<(String, u64, bool)> = before
            .iter()
            .filter_map(|(name, sequence)| {
                let field = holds.fields.get(name)?;
                (field.sequence() != *sequence)
                    .then(|| (name.clone(), field.sequence(), field.carried(*sequence)))
            })
            .collect();
        for (name, sequence, carried) in moved {
            // docs/spec/fields/base.yaml, Trailed
            if (holds.fields.get(&name)).is_some_and(|field| field.stands().since().is_some()) {
                continue;
            }
            let token = self.fields_landed_next()?;
            if head
                && carried
                && let Some(field) = holds.fields.get_mut(&name)
            {
                field.landed_at(token);
            }
            holds
                .landings
                .entry(name)
                .or_default()
                .push((token, Landed::Fold(sequence)));
        }
        Ok(())
    }

    /// docs/spec/fields/base.yaml, Trailed
    fn held_folded(
        &self,
        holds: &mut Holds,
        name: &String,
        written: bool,
    ) -> Result<(), StorageError> {
        let Some(field) = holds.fields.get_mut(name) else {
            return Ok(());
        };
        let Some(since) = field.stands().since() else {
            return Ok(());
        };
        let token = self.fields_landed_next()?;
        field.show(field.stands().folded())?;
        field.landed_at(token);
        let fold = Landed::Fold(field.sequence());
        holds
            .landings
            .entry(name.clone())
            .or_default()
            .extend([(since, Landed::Page { written }), (token, fold)]);
        Ok(())
    }

    /// docs/spec/fields/merge.yaml, Assigned
    fn held_born(
        &self,
        rendered: &mut Vec<(FieldPlace, Value)>,
        (table, document_id, field): (&str, &str, &str),
        value: &Value,
    ) -> Result<(), StorageError> {
        let kind = self.fields_kind(table, field)?;
        if crate::fields::Names::unnamed(&kind, value) {
            let shown = Field::seed(&kind, Some(value))?.read()?;
            if shown != *value {
                let place = (table.to_owned(), document_id.to_owned(), field.to_owned());
                rendered.push((place, shown));
            }
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Enrolled; docs/spec/fields/log.yaml, Followed
    pub(crate) fn held_prepare(
        &self,
        rows: &[(String, String)],
    ) -> Result<Vec<String>, StorageError> {
        let mut names = Vec::new();
        let mut held = self.holds()?;
        for (table, row) in rows {
            let runtime = self.store().runtime(table)?;
            let mut doc = None;
            for (def, kind) in runtime.def.merge_fields.iter().zip(&runtime.kinds) {
                if !holds(kind) || self.fields_grant(table, row, &def.field)?.is_none() {
                    continue;
                }
                // docs/spec/fields/sealed.yaml, Unindexed
                if doc.is_none() {
                    doc = Some(self.doc_before(table, row)?);
                }
                let stored = doc.as_ref().and_then(Option::as_ref);
                if super::run::veiled(stored.and_then(|doc| doc.get(&def.field))) {
                    continue;
                }
                let name = super::reference(table, row, &def.field);
                self.held_open(&mut held, [&name])?;
                if !held.fields.contains_key(&name) {
                    self.held_seeded(&mut held, &name, (table, row, &def.field), None)?;
                }
                names.push(name);
            }
        }
        self.held_flush(&mut held, &names)?;
        // docs/spec/storage/fields/cost.md, Resident
        held.put_out(&names);
        Ok(names)
    }

    /// docs/spec/fields/base.yaml, Unwritten
    fn held_seeded(
        &self,
        holds: &mut Holds,
        name: &str,
        (table, row, field): (&str, &str, &str),
        handed: Option<u64>,
    ) -> Result<(), StorageError> {
        let kind = self.fields_kind(table, field)?;
        let gone = self.fields_replica()?.gone;
        let (from, since) = holds.replaced.shown(name, handed, gone);
        let identity = self.identity_key.read();
        let at = Place {
            identity: &identity,
            table,
            row,
            field,
        };
        let (seed, stands) = if let Some(since) = since {
            (
                (self.driver).keys(&mut |keys| keys.held_replaced_read(at, since))?,
                Shows::Ahead { since, fold: None },
            )
        } else {
            let mut doc = self.doc_before(table, row)?;
            (doc.as_mut().and_then(|doc| doc.remove(field)), Shows::Head)
        };
        drop(identity);
        let kept = holds.replaced.field(name);
        self.held_replaced_drop(&kept)?;
        holds.dropped(kept);
        let mut seeded = Field::seed(&kind, seed.as_ref())?;
        seeded.landed_at(from);
        seeded.show(stands)?;
        holds.hold(name, from, seeded);
        holds.places.insert(
            name.to_owned(),
            HeldPlace {
                table: table.to_owned(),
                row: row.to_owned(),
                name: field.to_owned(),
            },
        );
        Ok(())
    }

    /// docs/spec/fields/base.yaml, Restart
    fn held_stands(
        &self,
        (table, row, field): (&str, &str, &str),
        value: &Value,
    ) -> Result<bool, StorageError> {
        let held = self.doc_before(table, row)?;
        Ok(held.and_then(|mut doc| doc.remove(field)).as_ref() == Some(value))
    }

    /// docs/spec/mutations/scheduler.yaml, Unreplicated; docs/spec/fields/merge.yaml, Assigned
    pub(super) fn held_commit(
        &self,
        batch: &mut WriteBatch<'_>,
        writes: Vec<FieldWrite>,
        mutation: Option<&Mutation>,
        handed: crate::Handed,
        args: &Value,
        declared: &[(String, String)],
    ) -> Result<Vec<HeldRow>, StorageError> {
        let mut rows = Vec::with_capacity(writes.len());
        let mut rendered = Vec::new();
        let replica = (*self.store().replica_id.lock()).map(|replica| replica.writer());
        let mut holds = self.holds()?;
        let mut before = BTreeMap::new();
        let mut commands = 0;
        let mut written = Vec::new();
        let fresh = BatchRows::new(batch);
        let named = |w: &FieldWrite| argument(args, declared, (&w.field, &w.value)).is_some();
        let typed = writes.iter().any(named);
        for FieldWrite { row, field, value } in writes {
            let RowKey { table, document_id } = row;
            if fresh.fresh(&table, &document_id) {
                self.held_born(&mut rendered, (&table, &document_id, &field), &value)?;
                continue;
            }
            let name = super::reference(&table, &document_id, &field);
            self.held_open(&mut holds, [&name])?;
            let argument = argument(args, declared, (&field, &value));
            // docs/spec/fields/base.yaml, Restart, Unwritten
            let stale = argument.is_some()
                && (handed == crate::Handed::Lost || holds.rewound(&name, handed.at()));
            if stale && !self.held_stands((&table, &document_id, &field), &value)? {
                holds.unwrite(&written)?;
                return Err(rewound(&table, &document_id, &field));
            }
            let handed = handed.at().filter(|_| argument.is_some() && !stale);
            if !holds.fields.contains_key(&name) {
                self.held_seeded(&mut holds, &name, (&table, &document_id, &field), handed)?;
            }
            let Some((version, at)) = holds.based(&name, handed) else {
                // docs/spec/fields/base.yaml, Trailed
                if argument.is_none() && typed {
                    continue;
                }
                holds.unwrite(&written)?;
                return Err(super::fields::pending(&table, &document_id, &field));
            };
            if !before.contains_key(&name) {
                holds.touch(&name);
                let sequence = holds.fields.get(&name).map_or_default(Field::sequence);
                before.insert(name.clone(), sequence);
            }
            let Some(held) = holds.fields.get_mut(&name) else {
                return Err(unheld());
            };
            if let Some(replica) = replica {
                held.write_as(replica)?;
            }
            let (value, keyed) = self.held_named(held, (&table, &document_id, &field), value)?;
            let rendered_as_written = at.is_none() && held.writes_view(&value, version);
            let counter = held.write(
                &value,
                (version, argument.is_some() && mutation.is_some()),
                (0, mutation.cloned().unwrap_or_default()),
                &mut || keyed.map_or_else(|| self.held_keyed(&table, &document_id, &field), Ok),
            )?;
            if let Some(counter) = counter {
                commands += held.commands(counter);
                written.push((name.clone(), counter));
            }
            // docs/spec/fields/kinds.yaml, Commands
            if commands > value::Limits::RECORD_COMMANDS {
                holds.unwrite(&written)?;
                return Err(StorageError::crowded());
            }
            let Some(held) = holds.fields.get_mut(&name) else {
                return Err(unheld());
            };
            held.moved(held.sequence())?;
            // docs/spec/storage/fields/cost.md, Rendered
            if !rendered_as_written {
                let shown = held.view(at)?;
                if shown != value {
                    rendered.push(((table.clone(), document_id.clone(), field.clone()), shown));
                }
            }
            if let (Some(counter), Some(_)) = (counter, mutation) {
                rows.push(HeldRow {
                    table,
                    row_id: document_id,
                    name: field,
                    field: name,
                    counter,
                    argument: argument.map(str::to_owned),
                });
            }
        }
        for (name, counter) in written.into_iter().filter(|_| mutation.is_none()) {
            if let Some(held) = holds.fields.get_mut(&name) {
                held.fold(counter)?;
            }
        }
        for name in before.keys() {
            self.held_folded(&mut holds, name, true)?;
        }
        self.held_landed(&mut holds, &before, mutation.is_none())?;
        holds.collect(&before.keys().collect::<Vec<_>>())?;
        self.held_flush(&mut holds, before.keys())?;
        // docs/spec/storage/fields/cost.md, Resident
        let left = std::mem::replace(&mut holds.written, before.into_keys().collect());
        holds.put_out(&left);
        drop(holds);
        Self::fields_rendered(batch, &rendered)?;
        Ok(rows)
    }
}

/// docs/spec/fields/base.yaml, Declared
fn argument<'a>(
    args: &Value,
    declared: &'a [(String, String)],
    (field, written): (&str, &Value),
) -> Option<&'a str> {
    let equal = |arg: &str| args.get(arg) == Some(written);
    let mut named = declared.iter().map(|(arg, _)| arg.as_str());
    named
        .clone()
        .find(|arg| *arg == field && equal(arg))
        .or_else(|| named.find(|arg| equal(arg)))
}

/// docs/spec/fields/log.yaml, Prepared
enum Shown {
    Every,
    Answered(BTreeSet<String>),
}

/// docs/spec/fields/log.yaml, Prepared
type Worked = (Shown, Passed);

impl Shown {
    fn answering(&self, before: &BTreeMap<String, u64>) -> BTreeMap<String, u64> {
        match self {
            Self::Every => before.clone(),
            Self::Answered(shown) => before
                .iter()
                .filter(|(name, _)| {
                    #[cfg(feature = "counters")]
                    crate::COMPARED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    shown.contains(*name)
                })
                .map(|(name, sequence)| (name.clone(), *sequence))
                .collect(),
        }
    }
}

/// docs/spec/fields/merge.yaml, Holds
#[derive(Clone, Copy)]
enum Pass {
    Taken { ts: i64 },
    Untaken,
}

impl Pass {
    const fn ts(self) -> Option<i64> {
        match self {
            Self::Taken { ts } => Some(ts),
            Self::Untaken => None,
        }
    }
}

/// docs/spec/sync/reclaim.yaml, Rotate
#[derive(Debug, Default)]
pub struct Retaken {
    /// docs/spec/fields/merge.yaml, Assigned
    pub unkeyed: Vec<(String, i64)>,
    pub written: Written,
}

type Unkey<'a> = dyn FnMut(&String, &mut Field) -> Result<Vec<Unkeyed>, StorageError> + 'a;

/// docs/spec/fields/merge.yaml, Assigned
type Respelled = (Written, Vec<Rejection>, Vec<(String, i64)>);

#[cold]
#[optimize(size)]
#[inline(never)]
fn unheld() -> StorageError {
    StorageError::Invariant("a held field its commit seeded is gone".to_owned())
}

impl Txn<'_> {
    /// docs/spec/fields/log.yaml, Unrendered
    pub(crate) fn held_with(
        &self,
        names: &[String],
        work: &mut dyn FnMut(&mut Holds) -> Result<(), StorageError>,
    ) -> Result<Written, StorageError> {
        self.held_pass(names, Pass::Untaken, &mut |holds| {
            work(holds)?;
            Ok((Shown::Every, Passed::default()))
        })
    }

    /// docs/spec/fields/log.yaml, Settled
    pub(crate) fn held_settled(
        &self,
        names: &[String],
        work: &mut dyn FnMut(&mut Holds) -> Result<Vec<Rejected>, StorageError>,
    ) -> Result<Written, StorageError> {
        self.held_pass(names, Pass::Untaken, &mut |holds| {
            let rejected = work(holds)?;
            Ok((
                Shown::Every,
                Passed {
                    rejected,
                    ..Passed::default()
                },
            ))
        })
    }

    /// docs/spec/fields/merge.yaml, Holds
    pub(crate) fn held_taken(
        &self,
        names: &[String],
        ts: i64,
        work: &mut dyn FnMut(&mut Holds) -> Result<Passed, StorageError>,
    ) -> Result<Written, StorageError> {
        self.held_pass(names, Pass::Taken { ts }, &mut |holds| {
            Ok((Shown::Every, work(holds)?))
        })
    }

    #[inline(never)]
    fn held_pass(
        &self,
        names: &[String],
        pass: Pass,
        work: &mut dyn FnMut(&mut Holds) -> Result<Worked, StorageError>,
    ) -> Result<Written, StorageError> {
        #[cfg(feature = "counters")]
        let _phase = crate::Phase::enter("held pass");
        let mut holds = self.holds()?;
        self.held_open(&mut holds, names)?;
        for name in names {
            holds.touch(name);
        }
        let before = holds.states(names);
        holds.showing(&before)?;
        let began = holds.began(&before);
        let (shown, passed) = work(&mut holds)?;
        let withdrawn = passed.withdrawn(began);
        let Passed {
            rejected, unborn, ..
        } = passed;
        self.held_landed(&mut holds, &before, true)?;
        holds.collect(&before.keys().collect::<Vec<_>>())?;
        let answered = shown.answering(&before);
        let (moved, mut filed) = holds.moved(&answered, &unborn, &withdrawn)?;
        #[cfg(feature = "counters")]
        let refused = rejected
            .iter()
            .any(|rejected| matches!(rejected.archived, Archived::Refused(..)));
        let places: Vec<Option<HeldPlace>> = rejected
            .iter()
            .map(|rejected| holds.places.get(&rejected.field).cloned())
            .collect();
        drop(holds);
        let mut written = Written::default();
        for (rejected, place) in rejected.into_iter().zip(places) {
            let Some(HeldPlace { table, row, name }) = place else {
                continue;
            };
            let deferred = crate::fields::Deferred {
                mutation_id: rejected.mutation_id,
                time: rejected.time,
            };
            written.committed.extend(self.fields_refused_archive(
                &(table, row, name),
                super::fields::stays(rejected.shown),
                &deferred,
                &rejected.archived,
                &mut written.kept,
            )?);
        }
        let committed = &mut written.committed;
        let mut rows: BTreeMap<(String, String), bool> = BTreeMap::new();
        let mut rendered = Vec::new();
        for Moved {
            field,
            place,
            mut view,
            presence,
        } in moved
        {
            match presence {
                Presence::Rowed if self.held_unkeyed(&place)? => continue,
                Presence::Withdrawn => view = Value::Null,
                Presence::Rowed | Presence::Written => {}
            }
            if self.held_holding(&mut rows, &place, pass.ts())? {
                filed.push(field);
                continue;
            }
            rendered.push(field);
            let runtime = self.store().runtime(&place.table)?;
            // docs/spec/storage/ids.md, First
            self.localize_ids(&runtime.def, &place.name, &mut view)?;
            let Some(Some(write)) = self.doc_patched(
                &runtime,
                &place.row,
                &place.name,
                super::fields::stays(view),
            )?
            else {
                continue;
            };
            committed.push(self.commit_rendered(write)?);
        }
        self.held_filed(names, &before, &filed, &rendered)?;
        self.store().held.lock().put_out(answered.keys());
        #[cfg(feature = "counters")]
        if refused && crate::FAIL.swap(false, std::sync::atomic::Ordering::Relaxed) {
            return Err(StorageError::withdrawn());
        }
        Ok(written)
    }

    /// docs/spec/fields/base.yaml, Restart
    fn held_filed(
        &self,
        names: &[String],
        before: &BTreeMap<String, u64>,
        filed: &[String],
        rendered: &[String],
    ) -> Result<(), StorageError> {
        let mut holds = self.holds()?;
        for name in filed {
            let Some(field) = holds.fields.get_mut(name) else {
                continue;
            };
            field.stale();
            if field.stands().at().is_none()
                && let Some(sequence) = before.get(name)
            {
                field.show(field.stands().behind(*sequence))?;
            }
        }
        for name in rendered {
            self.held_folded(&mut holds, name, false)?;
            if let Some(field) = holds.fields.get_mut(name) {
                field.show(Shows::Head)?;
            }
        }
        for name in before.keys() {
            if let Some(field) = holds.fields.get_mut(name) {
                field.leave(SHOWN)?;
            }
        }
        self.held_flush(&mut holds, names)
    }

    fn held_holding(
        &self,
        rows: &mut BTreeMap<(String, String), bool>,
        place: &HeldPlace,
        at: Option<i64>,
    ) -> Result<bool, StorageError> {
        let row = (place.table.clone(), place.row.clone());
        if let Some(holding) = rows.get(&row) {
            return Ok(*holding);
        }
        let holding = self.fields_holding(&row.0, &row.1, at)?;
        rows.insert(row, holding);
        Ok(holding)
    }
}

impl Txn<'_> {
    /// docs/spec/storage/migration.md, Policy
    // docs/spec/mutations/revisions.yaml, AfterImage
    pub(crate) fn held_cut(&self, cut: &[String]) -> Result<CutImages, StorageError> {
        let cut: rustc_hash::FxHashSet<&str> = cut.iter().map(String::as_str).collect();
        let holding: Vec<(String, HeldPlace)> = {
            let holds = self.holds()?;
            holds
                .fields
                .iter()
                .filter(|(_, field)| {
                    field
                        .recorded()
                        .any(|record| cut.contains(record.mutation.id.as_str()))
                })
                .filter_map(|(name, _)| Some((name.clone(), holds.places.get(name)?.clone())))
                .collect()
        };
        let mut names = Vec::with_capacity(holding.len());
        for (name, place) in holding {
            if self
                .fields_kind(&place.table, &place.name)
                .is_ok_and(|kind| holds(&kind))
            {
                names.push(name);
            }
        }
        let mut shows = CutImages::default();
        if names.is_empty() {
            return Ok(shows);
        }
        self.held_with(&names, &mut |holds| {
            for name in &names {
                let Some((field, place)) = holds.fields.get_mut(name).zip(holds.places.get(name))
                else {
                    continue;
                };
                let mut counters = Vec::new();
                let mut last = BTreeMap::new();
                for record in field.recorded() {
                    if cut.contains(record.mutation.id.as_str()) {
                        counters.push(record.counter);
                        last.insert(record.mutation.id.clone(), record.counter);
                    }
                }
                let mut last: Vec<(i64, String)> = last
                    .into_iter()
                    .map(|(mutation_id, counter)| (counter, mutation_id))
                    .collect();
                last.sort_unstable();
                let ascending: Vec<i64> = last.iter().map(|(counter, _)| *counter).collect();
                let images = field.images(&ascending)?;
                for ((_, mutation_id), image) in last.into_iter().zip(images) {
                    let at = (place.table.clone(), place.row.clone(), place.name.clone());
                    shows.entry(mutation_id).or_default().push((at, image));
                }
                field.refuse(&counters)?;
            }
            Ok(())
        })?;
        Ok(shows)
    }

    /// docs/spec/fields/sequencer.yaml, Lag
    pub(super) fn held_fell(&self, deletes: &[DeleteIn]) -> Result<(), StorageError> {
        self.held_moved(
            &mut deletes
                .iter()
                .map(|delete| (delete.table.as_str(), delete.id.as_str())),
        )
    }

    /// docs/spec/fields/sequencer.yaml, Lag
    pub(super) fn held_stood(
        &self,
        targets: &[crate::types::RemoteRowTarget],
    ) -> Result<(), StorageError> {
        self.held_moved(
            &mut targets
                .iter()
                .map(|target| (target.table, &*target.local_document_id)),
        )
    }

    #[inline(never)]
    fn held_moved(&self, rows: &mut dyn Iterator<Item = (&str, &str)>) -> Result<(), StorageError> {
        let mut rows = rows.peekable();
        if rows.peek().is_none() {
            return Ok(());
        }
        let mut held = self.store().held.lock();
        if held.cache == Cache::Unread {
            return Ok(());
        }
        for (table, id) in rows {
            let runtime = self.store().runtime(table)?;
            for (def, kind) in runtime.def.merge_fields.iter().zip(&runtime.kinds) {
                if !holds(kind) {
                    continue;
                }
                let name = super::spelled_reference(table, id, &def.field);
                if held.places.contains_key(&*name) && held.fallen.insert(name.to_string()) {
                    held.note(Undo::Fell(name.to_string()));
                }
            }
        }
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Prepared
    pub(crate) fn held_unfolded(
        &self,
        rows: &[(String, String)],
    ) -> Result<Vec<(String, String, String)>, StorageError> {
        let mut out = Vec::new();
        if rows.is_empty() {
            return Ok(out);
        }
        let held = self.holds()?;
        for (table, id) in rows {
            let runtime = self.store().runtime(table)?;
            for (def, kind) in runtime.def.merge_fields.iter().zip(&runtime.kinds) {
                if holds(kind)
                    && held
                        .fields
                        .get(&super::reference(table, id, &def.field))
                        .is_some_and(Field::pending)
                {
                    out.push((table.clone(), id.clone(), def.field.clone()));
                }
            }
        }
        Ok(out)
    }

    /// docs/spec/fields/merge.yaml, Assigned; docs/spec/fields/log.yaml, Unstarted;
    /// docs/spec/storage/ids.md, First
    pub(super) fn held_respelled(
        &self,
        settled: &[super::refs::Settled<'_>],
    ) -> Result<Respelled, StorageError> {
        let mut names = Vec::new();
        for row in settled {
            let runtime = match self.store().runtime(row.table) {
                Ok(runtime) => runtime,
                Err(StorageError::InvalidIdent(_)) => continue,
                Err(error) => return Err(error),
            };
            for (def, kind) in runtime.def.merge_fields.iter().zip(&runtime.kinds) {
                if holds(kind) && !matches!(kind, Kind::Text) {
                    names.push(super::reference(row.table, row.minted, &def.field));
                }
            }
        }
        if names.is_empty() {
            return Ok((Written::default(), Vec::new(), Vec::new()));
        }
        let renamed: rustc_hash::FxHashMap<&str, &str> =
            settled.iter().map(|row| (row.minted, row.hosted)).collect();
        let rename = |text: &str| renamed.get(text).map(|hosted| (*hosted).to_owned());
        self.held_unkeying(&names, &mut |_, field| match field {
            Field::Kinds(containers) => containers.respelled(&rename),
            Field::Text(_) => Ok(Vec::new()),
        })
    }

    /// docs/spec/fields/merge.yaml, Assigned
    fn held_unkeying(
        &self,
        names: &[String],
        unkey: &mut Unkey<'_>,
    ) -> Result<Respelled, StorageError> {
        let mut refused = Vec::new();
        let mut unsent = Vec::new();
        let written = self.held_settled(names, &mut |holds| {
            let mut rejected = Vec::new();
            for name in names {
                let Some(field) = holds.fields.get_mut(name) else {
                    continue;
                };
                for unkeyed in unkey(name, field)? {
                    let rejection = refusing(&unkeyed.refusal);
                    unsent.push((name.clone(), unkeyed.counter));
                    rejected.push(Rejected {
                        field: name.clone(),
                        shown: unkeyed.shown,
                        mutation_id: unkeyed.mutation.id,
                        time: unkeyed.mutation.time,
                        archived: Archived::Refused(rejection, None),
                    });
                    refused.push(rejection);
                }
            }
            Ok(rejected)
        })?;
        Ok((written, refused, unsent))
    }

    /// docs/spec/fields/log.yaml, Prepared
    pub(crate) fn held_verdicts(
        &self,
        verdicts: &mut dyn RemoteVerdicts,
    ) -> Result<Written, StorageError> {
        let names = verdicts.names();
        self.held_pass(&names, Pass::Untaken, &mut |holds| {
            let (shown, rejected) = verdicts.answer(holds)?;
            Ok((
                Shown::Answered(shown),
                Passed {
                    rejected,
                    ..Passed::default()
                },
            ))
        })
    }

    pub(crate) fn held_fallen(&self) -> Vec<String> {
        std::mem::take(&mut self.store().held.lock().fallen)
            .into_iter()
            .collect()
    }

    fn held_places(&self, names: &[String]) -> Result<Vec<Option<HeldPlace>>, StorageError> {
        let holds = self.holds()?;
        Ok(names
            .iter()
            .map(|name| holds.places.get(name).cloned())
            .collect())
    }

    /// docs/spec/sync/driver.yaml, Heard; docs/spec/sync/pages.yaml, Closed
    pub(crate) fn held_listed(&self, names: Vec<String>) -> Result<Vec<String>, StorageError> {
        let places = self.held_places(&names)?;
        let mut disclosed = Vec::new();
        for (name, place) in names.into_iter().zip(places) {
            if let Some(place) = place
                && !self.fields_disclosers(&place.table, &place.row)?.is_empty()
            {
                disclosed.push(name);
            }
        }
        Ok(disclosed)
    }

    /// docs/spec/fields/sequencer.yaml, Lag
    pub(crate) fn held_standing(&self, names: &[String]) -> Result<Vec<bool>, StorageError> {
        let places = self.held_places(names)?;
        let mut standing = Vec::with_capacity(places.len());
        for place in places {
            standing.push(match place {
                Some(place) => self.doc_has(&place.table, &place.row)?,
                None => false,
            });
        }
        Ok(standing)
    }

    /// docs/spec/fields/merge.yaml, Holds
    pub(crate) fn held_waiting(
        &self,
        names: &[String],
        ts: i64,
    ) -> Result<BTreeSet<String>, StorageError> {
        let places: Vec<(String, HeldPlace)> = {
            let holds = self.holds()?;
            names
                .iter()
                .filter_map(|name| Some((name.clone(), holds.places.get(name)?.clone())))
                .collect()
        };
        let mut rows: BTreeMap<(String, String), bool> = BTreeMap::new();
        let mut waiting = BTreeSet::new();
        for (name, HeldPlace { table, row, .. }) in places {
            let key = (table, row);
            let waits = if let Some(waits) = rows.get(&key) {
                *waits
            } else {
                let waits = self.fields_pinned(&key.0, &key.1, ts)?;
                rows.insert(key, waits);
                waits
            };
            if waits {
                waiting.insert(name);
            }
        }
        Ok(waiting)
    }

    /// docs/spec/storage/fields/cost.md, Resident
    fn holds(&self) -> Result<MutexGuard<'_, Holds>, StorageError> {
        let mut holds = self.store().held.lock();
        if holds.cache == Cache::Loaded {
            if !holds.unread.is_empty() {
                self.held_reread(&mut holds)?;
            }
            return Ok(holds);
        }
        let identity = self.identity_key.read();
        let places = self.driver.keys(&mut |keys| keys.held_places(&identity))?;
        for (table, row, name) in places {
            let reference = super::reference(&table, &row, &name);
            holds
                .places
                .insert(reference, HeldPlace { table, row, name });
        }
        let mut recorded = Vec::new();
        self.driver.keys(&mut |keys| {
            keys.held_recorded(&identity, &mut |(table, row, name), _| {
                recorded.push(super::reference(&table, &row, &name));
            })
        })?;
        drop(identity);
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.held_replaced(&identity, &mut |(table, row, name), landing, _| {
                holds.replaced.load(landing, HeldPlace { table, row, name });
            })
        })?;
        drop(identity);
        holds.cache = Cache::Loaded;
        holds.note(Undo::Loaded);
        self.held_open(&mut holds, &recorded)?;
        Ok(holds)
    }

    /// docs/spec/storage/fields/cost.md, Reopen
    fn held_open<'n>(
        &self,
        holds: &mut Holds,
        names: impl IntoIterator<Item = &'n String>,
    ) -> Result<Vec<String>, StorageError> {
        let mut opened = Vec::new();
        let identity = self.identity_key.read();
        for name in names {
            if holds.fields.contains_key(name) {
                continue;
            }
            let Some(place) = holds.places.get(name) else {
                continue;
            };
            let Some(field) = self.held_opened(&identity, place)? else {
                continue;
            };
            holds.hold(name, 0, field);
            opened.push(name.clone());
        }
        Ok(opened)
    }

    fn held_reread(&self, holds: &mut Holds) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        while let Some(name) = holds.unread.first().cloned() {
            let field = match holds.places.get(&name) {
                Some(place) => self.held_opened(&identity, place)?,
                None => None,
            };
            holds.unread.remove(&name);
            if let Some(field) = field {
                field.stale();
                holds
                    .landings
                    .entry(name.clone())
                    .or_insert_with(|| vec![(0, Landed::Fold(field.sequence()))]);
                holds.fields.insert(name, field);
            } else {
                holds.places.remove(&name);
                holds.landings.remove(&name);
                holds.trailing.remove(&name);
            }
        }
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Removed; docs/spec/sync/peers.yaml, Indexed
    fn held_opened(
        &self,
        identity: &str,
        place: &HeldPlace,
    ) -> Result<Option<Field>, StorageError> {
        let at = Place {
            identity,
            table: &place.table,
            row: &place.row,
            field: &place.name,
        };
        let Some(stored) = self.driver.keys(&mut |keys| keys.held_read(at))? else {
            return Ok(None);
        };
        let mut field = Field::open(&self.fields_kind(&place.table, &place.name)?, &stored)?;
        let sent: Vec<(i64, String)> = field
            .recorded()
            .filter(|record| record.stage.phase() != Phase::Local)
            .map(|record| (record.counter, record.mutation.id.clone()))
            .collect();
        for (counter, id) in sent {
            let queued = self.driver.keys(&mut |keys| {
                let Some(bytes) = keys.origin_bytes_read(
                    identity,
                    OriginKind::PushEnvelope as i64,
                    id.as_bytes(),
                )?
                else {
                    return Ok(false);
                };
                Ok(keys
                    .remote_read(identity, push_seq(&bytes)?)?
                    .is_some_and(|header| header.mutation_id == id))
            })?;
            if !queued {
                field.answered(counter);
            }
        }
        let own = (*self.store().replica_id.lock()).map(|replica| replica.writer());
        if let Some(own) = own {
            // docs/spec/sync/reclaim.yaml, Rotate
            let sealed = match field.owners().writer {
                Some(writer) if writer != own => {
                    Some(self.held_sealed()?).filter(|sealed| sealed.binary_search(&writer).is_ok())
                }
                _ => None,
            };
            match sealed {
                Some(sealed) if !field.pending() => {
                    field.retaken(own, &sealed, &|_| false)?;
                }
                Some(_) => {}
                None => field.write_as(own)?,
            }
        }
        Ok(Some(field))
    }

    /// docs/spec/sync/reclaim.yaml, Rotate
    fn held_sealed(&self) -> Result<Vec<sequence::Writer>, StorageError> {
        let mut sealed: Vec<sequence::Writer> = self
            .replica_record()?
            .retired
            .iter()
            .filter(|retired| retired.sealed)
            .map(|retired| retired.replica().writer())
            .collect();
        sealed.sort_unstable();
        Ok(sealed)
    }

    /// docs/spec/sync/reclaim.yaml, Rotate; docs/spec/fields/log.yaml, Unlanded
    // docs/spec/principles.yaml, NoLoss
    pub(crate) fn held_retake(&self, own: sequence::Writer) -> Result<Retaken, StorageError> {
        let sealed = self.held_sealed()?;
        if sealed.is_empty() {
            return Ok(Retaken::default());
        }
        let names: Vec<String> =
            self.holds()?
                .fields
                .iter()
                .filter(|(_, field)| {
                    field.owners().writer.is_some_and(|writer| {
                        writer != own && sealed.binary_search(&writer).is_ok()
                    }) || !field.stranded(&sealed).is_empty()
                })
                .map(|(name, _)| name.clone())
                .collect();
        if names.is_empty() {
            return Ok(Retaken::default());
        }
        let queued = self.held_queued()?;
        let (written, _, unsent) = self.held_unkeying(&names, &mut |name, field| {
            let carried = queued.get(name);
            let (_, refused) = field.retaken(own, &sealed, &|counter| {
                carried.is_some_and(|carried| carried.contains(&counter))
            })?;
            Ok(refused)
        })?;
        Ok(Retaken {
            unkeyed: unsent,
            written,
        })
    }

    fn held_queued(&self) -> Result<BTreeMap<String, BTreeSet<i64>>, StorageError> {
        let identity = self.identity_key.read();
        let queue = self.driver.keys(&mut |keys| {
            keys.remote_queued(&identity, std::ops::Bound::Unbounded, usize::MAX)
        })?;
        drop(identity);
        let mut queued: BTreeMap<String, BTreeSet<i64>> = BTreeMap::new();
        for (_, id) in queue {
            let Some(push) = self.queued_push_held(&id)? else {
                continue;
            };
            for row in push.held {
                queued.entry(row.field).or_default().insert(row.counter);
            }
        }
        Ok(queued)
    }

    /// docs/spec/sync/peers.yaml, Folded
    pub(super) fn held_framed(&self, rows: &[HeldRow]) -> Result<Vec<Vec<u8>>, StorageError> {
        let mut holds = self.holds()?;
        self.held_open(&mut holds, rows.iter().map(|row| &row.field))?;
        for row in rows {
            holds.touch(&row.field);
        }
        let framed = rows
            .iter()
            .map(|row| {
                Ok(holds
                    .fields
                    .get_mut(&row.field)
                    .map(|field| field.framed(row.counter))
                    .transpose()?
                    .flatten()
                    .unwrap_or_default())
            })
            .collect::<Result<Vec<_>, StorageError>>()?;
        self.held_flush(&mut holds, rows.iter().map(|row| &row.field))?;
        Ok(framed)
    }

    /// docs/spec/sync/peers.yaml, Folded
    pub(super) fn held_room_ranked(
        &self,
        held: &[HeldRow],
        room: crate::held::Roomed,
    ) -> Result<Vec<(String, String)>, StorageError> {
        let mut counters: BTreeMap<String, Vec<i64>> = BTreeMap::new();
        for row in held {
            counters
                .entry(row.field.clone())
                .or_default()
                .push(row.counter);
        }
        let names: Vec<String> = counters.keys().cloned().collect();
        let written = self.held_with(&names, &mut |holds| {
            for (name, counters) in &counters {
                if let Some(field) = holds.fields.get_mut(name) {
                    field.room_ranked(counters, room)?;
                }
            }
            Ok(())
        })?;
        Ok(written
            .committed
            .iter()
            .flat_map(|commit| commit.rows.iter())
            .map(|row| (row.table.clone(), row.document_id.clone()))
            .collect())
    }

    /// docs/spec/sync/peers.yaml, Enrolled
    pub(super) fn held_roomed(
        &self,
        held: &[HeldRow],
    ) -> Result<Vec<crate::room::Framed>, StorageError> {
        let writer = self.replica_own()?.writer();
        let framed = self.held_framed(held)?;
        let holds = self.holds()?;
        Ok(held
            .iter()
            .zip(framed)
            .map(|(row, rows)| {
                let field = holds.fields.get(&row.field);
                let index = field.and_then(|field| field.dictionary_of(row.counter));
                (writer, index, rows, field.and_then(Field::origin))
            })
            .collect())
    }

    /// docs/spec/sync/peers.yaml, Enrolled, Placed
    pub(super) fn held_room(
        &self,
        (table, id, field): (&str, &str, &str),
        (principal, inserted): ([u8; sequence::chunk::rank::PRINCIPAL], bool),
        placed: &[crate::room::Placed],
        (taken, dropped): (&[Left], &[Left]),
        rendered: &mut Rendered,
    ) -> Result<Placement, StorageError> {
        let name = super::reference(table, id, field);
        let (stands, began) = {
            let mut holds = self.holds()?;
            self.held_open(&mut holds, [&name])?;
            holds.touch(&name);
            let began = if holds.fields.contains_key(&name) {
                match holds.fields.get(&name).and_then(Field::began) {
                    Some(began) => began,
                    None if placed.is_empty() => false,
                    None => !self.held_keyed(table, id, field)?,
                }
            } else {
                if placed.is_empty() {
                    return Ok(Placement::default());
                }
                let kind = self.fields_kind(table, field)?;
                if !self::holds(&kind) {
                    return Ok(Placement::default());
                }
                let seed = self
                    .doc_before(table, id)?
                    .and_then(|mut doc| doc.remove(field));
                // docs/spec/fields/sealed.yaml, Unindexed
                if super::run::veiled(seed.as_ref()) {
                    return Ok(Placement::default());
                }
                let began = seed.is_none();
                let seeded = Field::seed(&kind, seed.as_ref())?;
                let named = seeded.origin();
                if !inserted
                    && !placed
                        .iter()
                        .any(|record| record.seed.is_some() && record.seed == named)
                {
                    return Ok(Placement {
                        moved: false,
                        waits: true,
                    });
                }
                holds.hold(&name, 0, seeded);
                holds.places.insert(
                    name.clone(),
                    HeldPlace {
                        table: table.to_owned(),
                        row: id.to_owned(),
                        name: field.to_owned(),
                    },
                );
                began
            };
            (holds.fields.get(&name).and_then(Field::origin), began)
        };
        // docs/spec/sync/peers.yaml, Placed
        let files =
            |record: &&crate::room::Placed| inserted || stands.is_none() || record.seed == stands;
        let written = self.held_pass(std::slice::from_ref(&name), Pass::Untaken, &mut |holds| {
            let mut passed = Passed::default();
            let Some(held) = holds.fields.get_mut(&name) else {
                return Ok((Shown::Every, passed));
            };
            let dropped = dropped.iter().map(|gone| (gone, false));
            for ((writer, counter), landed) in dropped.chain(taken.iter().map(|gone| (gone, true)))
            {
                let Some(dot) = held.room_dot(*writer, *counter) else {
                    continue;
                };
                if landed {
                    held.landed_room(dot);
                } else {
                    held.forget(dot)?;
                    passed.withdrawn.insert(name.clone());
                }
                rendered.left.push(LeftHeld {
                    field: name.clone(),
                    dot,
                    landed,
                });
            }
            for record in placed.iter().filter(files) {
                if let Some(dot) = held.place_room(
                    record.writer,
                    record.counter,
                    (principal, record.rank),
                    (&record.rows, record.index),
                )? {
                    held.begun(dot, began);
                }
                if let Some(dot) = held.room_dot(record.writer, record.counter) {
                    rendered.placed.push(PlacedHeld {
                        field: name.clone(),
                        dot,
                        writer: record.writer,
                    });
                }
            }
            Ok((Shown::Every, passed))
        })?;
        Ok(Placement {
            moved: !written.committed.is_empty(),
            waits: !placed.iter().all(|record| files(&record)),
        })
    }

    pub(crate) fn held_minted<T>(
        &self,
        name: &String,
        work: impl FnOnce(&mut Holds) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let mut holds = self.holds()?;
        self.held_open(&mut holds, [name])?;
        holds.touch(name);
        let out = work(&mut holds)?;
        self.held_flush(&mut holds, [name])?;
        Ok(out)
    }

    fn held_flush<'n>(
        &self,
        holds: &mut Holds,
        names: impl IntoIterator<Item = &'n String>,
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        let Holds { fields, places, .. } = holds;
        for reference in names {
            let (Some(field), Some(place)) = (fields.get_mut(reference), places.get(reference))
            else {
                continue;
            };
            if field.flushed() {
                continue;
            }
            let flush = field.flush()?;
            let at = Place {
                identity: &identity,
                table: &place.table,
                row: &place.row,
                field: &place.name,
            };
            self.driver.keys(&mut |keys| keys.held_write(at, &flush))?;
        }
        Ok(())
    }

    fn held_keyed(&self, table: &str, row: &str, name: &str) -> Result<bool, StorageError> {
        Ok(self
            .doc_before(table, row)?
            .is_some_and(|doc| doc.get(name).is_some()))
    }

    /// docs/spec/fields/log.yaml, Removed; docs/spec/fields/base.yaml, Device
    fn held_unkeyed(&self, place: &HeldPlace) -> Result<bool, StorageError> {
        Ok(self
            .doc_before(&place.table, &place.row)?
            .is_some_and(|doc| doc.get(&place.name).is_none()))
    }

    pub(super) fn held_view(
        &self,
        (table, row, field): (&str, &str, &str),
        value: Option<&Value>,
        stored: Stored,
    ) -> Result<Option<Value>, StorageError> {
        let name = super::reference(table, row, field);
        let runtime = self.store().runtime(table)?;
        let mut holds = self.holds()?;
        let opened = self.held_open(&mut holds, [&name])?;
        let mut rendering = holds.renderings.remove(&name);
        let (shows, stands) = if let Some(held) = holds.fields.get_mut(&name) {
            let at = held.stands().at();
            let mut local = |view: &mut Value| self.localize_ids(&runtime.def, field, view);
            (
                held.shows(value, at, (&mut rendering, &mut local))?,
                held.stands(),
            )
        } else {
            let filed = match stored {
                Stored::Maybe => self.doc_at(table, row, field)?,
                Stored::Never => None,
            };
            if let Some(was) = filed
                && was.as_ref() != value
            {
                self.held_replace(&mut holds, (table, row, field), was.as_ref())?;
            }
            (Basis::Seed, Shows::Head)
        };
        // docs/spec/fields/base.yaml, Trailed
        match (&shows, stands) {
            (Basis::Page, Shows::Head | Shows::Behind(_)) => {
                holds.touch(&name);
                let since = self.fields_landed_next()?;
                if let Some(held) = holds.fields.get_mut(&name) {
                    held.show(Shows::Ahead {
                        since,
                        fold: stands.at(),
                    })?;
                }
                self.held_flush(&mut holds, [&name])?;
            }
            (Basis::Fold(_), Shows::Ahead { .. }) => {
                holds.touch(&name);
                self.held_folded(&mut holds, &name, false)?;
                self.held_flush(&mut holds, [&name])?;
            }
            _ => {}
        }
        if let Some(rendering) = rendering {
            holds.renderings.insert(name, rendering);
        }
        holds.put_out(&opened);
        Ok(match shows {
            Basis::Fold(view) => view,
            Basis::Page | Basis::Seed => None,
        })
    }

    /// docs/spec/fields/base.yaml, Unwritten
    #[cfg(feature = "counters")]
    pub(crate) fn held_replaced(&self) -> Result<usize, StorageError> {
        Ok(self.holds()?.replaced.len())
    }

    /// docs/spec/fields/base.yaml, Unwritten
    fn held_replace(
        &self,
        holds: &mut Holds,
        (table, row, field): (&str, &str, &str),
        was: Option<&Value>,
    ) -> Result<(), StorageError> {
        let landing = self.fields_landed_next()?;
        let place = HeldPlace {
            table: table.to_owned(),
            row: row.to_owned(),
            name: field.to_owned(),
        };
        let Some(pages) = holds.replaced.file(landing, place) else {
            return self.fields_gone(landing);
        };
        holds.note(Undo::Replaced(landing));
        let identity = self.identity_key.read();
        let at = Place {
            identity: &identity,
            table,
            row,
            field,
        };
        self.driver
            .keys(&mut |keys| keys.held_replaced_write(at, landing, (&pages, was)))
    }

    fn held_replaced_drop(&self, dropped: &[(u64, Kept)]) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            dropped.iter().try_for_each(|(landing, kept)| {
                let at = Place {
                    identity: &identity,
                    table: &kept.place.table,
                    row: &kept.place.row,
                    field: &kept.place.name,
                };
                keys.held_replaced_delete(at, *landing)
            })
        })
    }

    /// docs/spec/runtime/kernel.yaml, Acked
    pub(crate) fn held_awaited(&self) -> Result<Vec<(u64, Vec<String>)>, StorageError> {
        let identity = self.identity_key.read();
        let mut awaited = Vec::new();
        self.driver.keys(&mut |keys| {
            keys.held_replaced(&identity, &mut |_, landing, pages| {
                awaited.push((landing.saturating_sub(1), pages));
            })
        })?;
        Ok(awaited)
    }

    /// docs/spec/fields/base.yaml, Restart
    pub(crate) fn landing_named(&self, landing: i64) -> Result<bool, StorageError> {
        let holds = self.holds()?;
        Ok(u64::try_from(landing).is_ok_and(|landing| holds.replaced.named(landing)))
    }

    /// docs/spec/runtime/kernel.yaml, Acked; docs/spec/fields/base.yaml, Restart
    pub(crate) fn held_names(&self, told: &[Named]) -> Result<(), StorageError> {
        let gone = self.fields_replica()?.gone;
        let names: Vec<String> = {
            let mut holds = self.holds()?;
            let floor = holds.replaced.floor();
            for Named { landing, by } in told {
                if let Some(by) = by
                    && (by.held || gone <= *landing || holds.replaced.named(*landing))
                {
                    holds.replaced.name(*landing, by.pages.clone());
                }
            }
            let mut dropped = Vec::new();
            for named in told.iter().filter(|named| named.by.is_none()) {
                dropped.extend(holds.replaced.unname(named.landing));
            }
            if let Some(last) = dropped.iter().map(|(landing, _)| *landing).max() {
                self.held_replaced_drop(&dropped)?;
                self.fields_gone(last)?;
            }
            holds.dropped(dropped);
            if holds.replaced.floor() == floor {
                return Ok(());
            }
            holds.trailing.iter().cloned().collect()
        };
        if names.is_empty() {
            return Ok(());
        }
        self.held_with(&names, &mut |_| Ok(())).map(drop)
    }
}

type Left = (sequence::Writer, i64);

const fn refusing(refusal: &StorageError) -> Rejection {
    match refusal {
        StorageError::Inadmissible(crate::Refusal::LimitExceeded, _) => {
            Rejection::Inadmissible(crate::Refusal::LimitExceeded)
        }
        _ => Rejection::Rejected,
    }
}

/// docs/spec/fields/base.yaml, Restart
#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn rewound(table: &str, row: &str, field: &str) -> StorageError {
    StorageError::Rewound(format!("{table}.{field} of {row}"))
}
