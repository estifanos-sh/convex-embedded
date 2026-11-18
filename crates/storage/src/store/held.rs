//! The held fields this store owns: each collaborative field of a kind the held store holds, by
//! its wire reference, as `held::Field` keeps it, with the place it renders into. A pushed
//! mutation's write of one is a record of the field in the commit that queues the push
//! (`Push.held`); the driver mints, sends and lands them through [`Holds`]. Every held landing
//! takes the store's next landing token, as a field log's row does, and each field maps those
//! tokens to its own sequence, so a declared write diffs against the field as its client was
//! handed it (docs/spec/fields/base.yaml, Device).

use std::collections::BTreeMap;
use std::sync::MutexGuard;

use sequence::Kind;
use value::Value;

use super::Txn;
use crate::error::StorageError;
use crate::fields::Kinds;
use crate::held::{Field, Mutation, Saved};
use crate::keyspace::fields::Place;
use crate::push::HeldRow;
use crate::types::{
    CommitChanges, CommitOptions, CommitResult, CommitSource, DocWrite, FieldWrite, MergeFieldDef,
    Rejection, RetainedRevision, RowKey, WriteBatch,
};

/// Where a held field renders: its row's table and id on this device, and its name there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeldPlace {
    pub table: String,
    pub row: String,
    pub name: String,
}

/// A held field a change moved: its reference, where it renders, and its view now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Moved {
    pub field: String,
    pub place: HeldPlace,
    pub view: String,
}

/// A held record the deployment refused, which its transaction keeps as a `rejected` revision of
/// its row (docs/spec/fields/log.yaml, Settled): its field, the field's view while it held the
/// record, and the mutation that wrote it.
#[derive(Clone, Debug)]
pub struct Rejected {
    pub field: String,
    pub shown: String,
    pub mutation_id: String,
    pub time: f64,
    pub rejection: Rejection,
}

/// What a held transaction wrote: the commits that showed the views it moved or listed the
/// revisions it kept, and those revisions.
#[derive(Debug, Default)]
pub struct Written {
    pub committed: Vec<CommitResult>,
    pub kept: Vec<RetainedRevision>,
}

/// The store's held fields, by reference.
#[derive(Default)]
pub struct Holds {
    pub fields: BTreeMap<String, Field>,
    pub places: BTreeMap<String, HeldPlace>,
    /// Each field's landings as (the store's landing token, the field's own sequence), in order.
    landings: BTreeMap<String, Vec<(u64, u64)>>,
    /// The least landing token a live client of the core acknowledged (build5.md §9.2), none with
    /// no client: a field keeps no landing below it, and takes it up as it is next touched.
    pub floor: Option<u64>,
    /// Whether the fields the store keeps were read in: once, at the first touch after open.
    loaded: bool,
    /// The refusals the transaction under way keeps, which it takes before it commits.
    rejected: Vec<Rejected>,
}

impl Holds {
    /// The partition the fields were read from is left: the next touch reads the one the store
    /// stands in. The floor is the core's clients', which a move keeps.
    pub(super) fn forget(&mut self) {
        let floor = self.floor;
        *self = Self {
            floor,
            ..Self::default()
        };
    }

    /// The refused record `rejected` is kept by the transaction under way.
    pub fn reject(&mut self, rejected: Rejected) {
        self.rejected.push(rejected);
    }

    /// The field's own sequence at the store's token `handed`: none of its landings past it.
    #[must_use]
    pub fn version(&self, name: &str, handed: Option<u64>) -> u64 {
        let Some(field) = self.fields.get(name) else {
            return 0;
        };
        let Some(handed) = handed else {
            return field.sequence;
        };
        self.landings
            .get(name)
            .and_then(|landings| {
                let at = landings.partition_point(|(token, _)| *token <= handed);
                at.checked_sub(1).and_then(|at| landings.get(at))
            })
            .map_or_default(|(_, sequence)| *sequence)
    }

    /// The fields `names` keep no landing below the floor: the device acknowledges each under one
    /// client, at its sequence at the floor's token, for the core's clients' tokens are store
    /// tokens and one floor covers them all.
    fn collect(&mut self, names: &[&String]) -> Result<(), StorageError> {
        for name in names {
            let version = self.floor.map(|floor| self.version(name, Some(floor)));
            let Some(field) = self.fields.get_mut(*name) else {
                continue;
            };
            match version {
                Some(version) => field.ack(0, version)?,
                None => field.leave(0)?,
            }
        }
        Ok(())
    }

    /// The sequence and view of each of the fields `names` the store holds.
    fn states(&self, names: &[String]) -> BTreeMap<String, (u64, String)> {
        names
            .iter()
            .filter_map(|name| {
                let field = self.fields.get(name)?;
                Some((name.clone(), (field.sequence, field.render())))
            })
            .collect()
    }

    /// Each of the fields `before` names whose view moved since, with where it renders and its
    /// view now.
    fn moved(&self, before: &BTreeMap<String, (u64, String)>) -> Vec<Moved> {
        before
            .iter()
            .filter_map(|(name, (_, view))| {
                let field = self.fields.get(name)?;
                let place = self.places.get(name)?;
                let now = field.render();
                (now != *view).then(|| Moved {
                    field: name.clone(),
                    place: place.clone(),
                    view: now,
                })
            })
            .collect()
    }
}

/// Whether the held store holds a field of `kind`: text today, every kind once the held store is
/// generic over them.
#[must_use]
pub(super) const fn holds(kind: &Kind) -> bool {
    matches!(kind, Kind::Text)
}

impl MergeFieldDef {
    /// Whether the held store holds the field rather than its field log.
    #[must_use]
    pub(crate) fn held(&self) -> bool {
        holds(&Kinds::of(self.kind, None))
    }
}

impl Txn<'_> {
    /// The writes of held fields, taken out of `writes`: every other kind stays the field log's.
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

    /// Each held field of `before` whose sequence moved takes the store's next landing token.
    fn held_landed(
        &self,
        holds: &mut Holds,
        before: &BTreeMap<String, (u64, String)>,
    ) -> Result<(), StorageError> {
        let moved: Vec<(String, u64)> = before
            .iter()
            .filter_map(|(name, (sequence, _))| {
                let field = holds.fields.get(name)?;
                (field.sequence != *sequence).then(|| (name.clone(), field.sequence))
            })
            .collect();
        for (name, sequence) in moved {
            let token = self.fields_landed_next()?;
            holds
                .landings
                .entry(name)
                .or_default()
                .push((token, sequence));
        }
        Ok(())
    }

    /// A pushed `mutation`'s writes of held fields: a record of each against its base, the field
    /// as its client was handed it at `handed` with this device's own calls when the write is a
    /// declared argument's, its document showing the view after it. With no pushed mutation, a
    /// job's run on a device that does not replicate, each record folds into its field's head
    /// at once (docs/spec/mutations/scheduler.yaml, Unreplicated). A row the batch inserts writes
    /// its value plainly: its field's first state is the seed of that value on both sides, so the
    /// insert records nothing (`arch/writers/wcutover-wire.md`, Inserts).
    pub(super) fn held_commit(
        &self,
        batch: &mut WriteBatch<'_>,
        writes: Vec<FieldWrite>,
        mutation: Option<&Mutation>,
        handed: Option<u64>,
        args: &Value,
        declared: &[(String, String)],
    ) -> Result<Vec<HeldRow>, StorageError> {
        let mut rows = Vec::with_capacity(writes.len());
        let mut rendered = Vec::new();
        let mut holds = self.holds()?;
        let mut before = BTreeMap::new();
        for write in writes {
            let FieldWrite { row, field, value } = write;
            let RowKey { table, document_id } = row;
            if batch
                .fresh_ids
                .iter()
                .any(|fresh| fresh.table == table && fresh.document_id == document_id)
            {
                continue;
            }
            let Value::String(written) = &value else {
                return Err(untext(&table, &field));
            };
            let name = super::reference(&table, &document_id, &field);
            if !holds.fields.contains_key(&name) {
                let seed = self
                    .doc_before(&table, &document_id)?
                    .and_then(|mut doc| match doc.remove(&field) {
                        Some(Value::String(text)) => Some(text),
                        _ => None,
                    })
                    .unwrap_or_default();
                holds.fields.insert(name.clone(), Field::seed(&seed)?);
                holds.places.insert(
                    name.clone(),
                    HeldPlace {
                        table: table.clone(),
                        row: document_id.clone(),
                        name: field.clone(),
                    },
                );
            }
            before.entry(name.clone()).or_insert_with(|| {
                (
                    holds
                        .fields
                        .get(&name)
                        .map_or_default(|field| field.sequence),
                    String::new(),
                )
            });
            let argument = argument(args, declared, written);
            let version = holds.version(&name, argument.and(handed));
            let Some(held) = holds.fields.get_mut(&name) else {
                return Err(unheld());
            };
            let counter = held.write(&value, version, 0, mutation.cloned().unwrap_or_default())?;
            let shown = held.render();
            if shown != *written {
                rendered.push((
                    (table.clone(), document_id.clone(), field.clone()),
                    Value::String(shown),
                ));
            }
            match (counter, mutation) {
                (Some(counter), None) => held.fold(counter)?,
                (Some(counter), Some(_)) => rows.push(HeldRow {
                    table,
                    row_id: document_id,
                    name: field,
                    field: name,
                    counter,
                    argument: argument.map(str::to_owned),
                }),
                (None, _) => {}
            }
        }
        self.held_landed(&mut holds, &before)?;
        holds.collect(&before.keys().collect::<Vec<_>>())?;
        self.held_flush(&mut holds, before.keys())?;
        drop(holds);
        Self::fields_rendered(batch, &rendered)?;
        Ok(rows)
    }
}

/// The declared argument a write of `written` took as its whole value: the function's one
/// declared text argument, or among several the one whose value the handler wrote, else none.
fn argument<'a>(args: &Value, declared: &'a [(String, String)], written: &str) -> Option<&'a str> {
    let mut texts = declared
        .iter()
        .filter(|(_, kind)| kind == "text")
        .filter_map(|(arg, _)| match args.get(arg) {
            Some(Value::String(text)) => Some((arg.as_str(), text.as_str())),
            _ => None,
        });
    let (first, value) = texts.next()?;
    let mut rest = texts.peekable();
    if rest.peek().is_none() {
        return Some(first);
    }
    std::iter::once((first, value))
        .chain(rest)
        .find(|(_, text)| *text == written)
        .map(|(arg, _)| arg)
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn untext(table: &str, field: &str) -> StorageError {
    StorageError::InvalidArgument(format!(
        "{table}.{field}: a collaborative text that is not a string"
    ))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unheld() -> StorageError {
    StorageError::Invariant("a held field its commit seeded is gone".to_owned())
}

impl Txn<'_> {
    /// `work` over the held fields `names` (each it may move), in one store transaction: each it
    /// moved takes the store's next landing token, and the document of each whose view moved
    /// shows it (docs/spec/fields/log.yaml, Unrendered). Answers the commits that showed them.
    pub(crate) fn held_with(
        &self,
        names: &[String],
        work: &mut dyn FnMut(&mut Holds) -> Result<(), StorageError>,
    ) -> Result<Written, StorageError> {
        let mut holds = self.holds()?;
        let before = holds.states(names);
        holds.rejected.clear();
        work(&mut holds)?;
        self.held_landed(&mut holds, &before)?;
        holds.collect(&before.keys().collect::<Vec<_>>())?;
        self.held_flush(&mut holds, names)?;
        let moved = holds.moved(&before);
        let rejected = std::mem::take(&mut holds.rejected);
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
                Some(Value::String(rejected.shown)),
                &deferred,
                rejected.rejection,
                &mut written.kept,
            )?);
        }
        let committed = &mut written.committed;
        for Moved { place, view, .. } in moved {
            let Some(mut doc) = self.doc_before(&place.table, &place.row)? else {
                continue;
            };
            let runtime = self.store().runtime(&place.table)?;
            doc.insert(place.name, Value::String(view));
            committed.push(self.commit(
                WriteBatch {
                    doc_writes: vec![DocWrite::listed(
                        runtime.def.as_ref(),
                        &place.row,
                        crate::data::Data::fields(Value::Object(doc))?,
                        self.store().clock.lock().reading.now_ms(),
                    )],
                    ..WriteBatch::default()
                },
                &CommitOptions {
                    source: CommitSource::Remote,
                    changes: CommitChanges::Omit,
                    ..CommitOptions::default()
                },
            )?);
        }
        Ok(written)
    }
}

impl Txn<'_> {
    /// The held records the calls `cut` wrote leave their fields, so no row shows them: a
    /// migration cut each call, which stays a `rejected` revision (docs/spec/storage/migration.md,
    /// Policy). A field the schema no longer holds shows nothing to leave.
    pub(crate) fn held_cut(&self, cut: &[String]) -> Result<Written, StorageError> {
        let cut: rustc_hash::FxHashSet<&str> = cut.iter().map(String::as_str).collect();
        let holding: Vec<(String, HeldPlace)> = {
            let holds = self.holds()?;
            holds
                .fields
                .iter()
                .filter(|(_, field)| {
                    field
                        .records
                        .values()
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
        if names.is_empty() {
            return Ok(Written::default());
        }
        self.held_with(&names, &mut |holds| {
            for name in &names {
                let Some(field) = holds.fields.get_mut(name) else {
                    continue;
                };
                let counters: Vec<i64> = field
                    .records
                    .values()
                    .filter(|record| cut.contains(record.mutation.id.as_str()))
                    .map(|record| record.counter)
                    .collect();
                for counter in counters {
                    field.refuse(counter)?;
                }
            }
            Ok(())
        })
    }

    /// The held fields, read in from the store at the first touch after it opened: a reopen
    /// reads each field's chunks and pending records as they were flushed, and folds nothing.
    fn holds(&self) -> Result<MutexGuard<'_, Holds>, StorageError> {
        let mut holds = self.store().held.lock();
        if holds.loaded {
            return Ok(holds);
        }
        let identity = self.identity_key.read();
        let places = self.driver.keys(&mut |keys| keys.held_places(&identity))?;
        for (table, row, name) in places {
            let at = Place {
                identity: &identity,
                table: &table,
                row: &row,
                field: &name,
            };
            let Some(stored) = self.driver.keys(&mut |keys| keys.held_read(at))? else {
                continue;
            };
            let field = Field::open(&Saved::decode(&stored)?)?;
            let reference = super::reference(&table, &row, &name);
            holds.fields.insert(reference.clone(), field);
            holds
                .places
                .insert(reference, HeldPlace { table, row, name });
        }
        holds.loaded = true;
        Ok(holds)
    }

    /// `work` over the held field `name` where it moves no view (a mint keys its records), in
    /// one store transaction that writes what it moved.
    pub(crate) fn held_minted<T>(
        &self,
        name: &String,
        work: impl FnOnce(&mut Holds) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let mut holds = self.holds()?;
        let out = work(&mut holds)?;
        self.held_flush(&mut holds, [name])?;
        Ok(out)
    }

    /// Writes each of the held fields `names` that moved since its last flush, in the transaction
    /// that moved them: a change names every field it touches, so a flush costs what it touched.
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

    /// The view of the held field `field` of the row `row` of `table` while it holds a record the
    /// deployment has not folded: with none, its reads are closed and its head trails the page.
    pub(super) fn held_view(
        &self,
        table: &str,
        row: &str,
        field: &str,
    ) -> Result<Option<String>, StorageError> {
        Ok(self
            .holds()?
            .fields
            .get(&super::reference(table, row, field))
            .filter(|field| !field.records.is_empty())
            .map(Field::render))
    }

    pub(crate) fn held_floor(&self, floor: Option<u64>) {
        self.store().held.lock().floor = floor;
    }
}
