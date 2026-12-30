//! docs/spec/sync/pages.yaml, Applied, Rejected

pub(crate) mod view;

pub(crate) mod carried;
mod settle;

use std::collections::BTreeMap;
use std::ops::ControlFlow;

use rustc_hash::FxHashMap;
use value::{DocId, MutationId, Object, QueryKey, RowKey, TableId, Value};

use super::fields::Minted;
use super::origin::{unheld, unminted};
use super::outbox::Quotes;
use super::pages::{Lister, asked, lister, made, packed};
use super::revision::notice;
use super::txn::Txn;
use crate::error::StorageError;
use crate::keyspace::Keys;
use crate::keyspace::codec::{Field as _, Record as _};
use crate::keyspace::counts::Count;
use crate::keyspace::names::Kind;
use crate::keyspace::writes::{
    Copies, Copy, Effect, Partition, PendingByDoc, PendingWrites, QueuedBases, Uncarried,
    UncommittedCalls,
};
use crate::outbox::Frame;
use crate::push::{HeldRow, Image, Push, Unset};
use crate::types::page::Request;
use crate::types::write::{Record, Uncommitted, Unreleased};
use crate::types::{
    Answered, AuthoritativeRow, CommitMutation, CommitOptions, CommitPush, CommitResult, CommitSeq,
    DocWrite, Origin, Patched, Queued, REVISIONS, Released, Seals, TablePlacement, Under,
    WriteBatch,
};

type Front = (CommitSeq, value::Version, Box<[DocId]>);

struct Touched {
    doc: DocId,
    before: Option<Object>,
    effect: Effect,
}

type Numbers = (u64, i64, i64);

pub(crate) struct Writes<'t, 'a> {
    txn: &'t Txn<'a>,
}

impl<'a> Txn<'a> {
    pub(crate) const fn writes(&self) -> Writes<'_, 'a> {
        Writes { txn: self }
    }
}

impl Writes<'_, '_> {
    /// docs/spec/storage/outbox.md, Parked, Forwarded
    pub(crate) fn uncommitted(
        &self,
        identity: &str,
        mutation: &str,
    ) -> Result<Option<Uncommitted>, StorageError> {
        self.txn.driver.keys(&mut |keys| {
            let partition = keys.ordinal(Kind::Identity, identity)?;
            keys.get::<UncommittedCalls>(&(partition, MutationId::new(mutation)))
        })
    }

    pub(crate) fn uncommitted_put(
        &self,
        identity: &str,
        mutation: &str,
        call: Uncommitted,
    ) -> Result<(), StorageError> {
        self.txn.driver.keys(&mut |keys| {
            let partition = keys.ordinal(Kind::Identity, identity)?;
            keys.put::<UncommittedCalls>(&(partition, MutationId::new(mutation)), &call);
            Ok(())
        })
    }

    pub(crate) fn uncommitted_remove(
        &self,
        identity: &str,
        mutation: &str,
    ) -> Result<(), StorageError> {
        self.txn.driver.keys(&mut |keys| {
            let partition = keys.ordinal(Kind::Identity, identity)?;
            keys.remove::<UncommittedCalls>(&(partition, MutationId::new(mutation)));
            Ok(())
        })
    }

    /// docs/spec/storage/outbox.md, Batch
    pub(crate) fn commit(
        &self,
        batch: &mut WriteBatch<'_>,
        mut options: CommitOptions,
        (held, minted): (Vec<HeldRow>, Minted),
    ) -> Result<CommitResult, StorageError> {
        let Some(push) = options.push.as_ref() else {
            return self.txn.commit_writes(batch, &options);
        };
        let numbers = self.txn.fields_numbered(minted, push.under.claim())?;
        let touched = self.touched(batch, &push.written)?;
        let result = self.txn.commit_writes(batch, &options)?;
        if let Some(push) = options.push.take() {
            let seq = result.commit_seq;
            self.queue(push, &options.mutation, (seq, numbers, held), touched)?;
        }
        Ok(result)
    }

    fn touched(
        &self,
        batch: &WriteBatch<'_>,
        written: &crate::types::Writes,
    ) -> Result<Vec<Touched>, StorageError> {
        let patched = written.rows();
        let writes = (batch.doc_writes.iter())
            .map(|write| (write.table.as_str(), write.id.as_str(), Some(write)));
        let deletes =
            (batch.deletes.iter()).map(|delete| (delete.table.as_str(), delete.id.as_str(), None));
        let mut touched = Vec::with_capacity(batch.doc_writes.len() + batch.deletes.len());
        for (table, id, write) in writes.chain(deletes) {
            let runtime = self.txn.store().runtime(table)?;
            if runtime.def.placement != TablePlacement::Replicated
                || table == REVISIONS && self.notice_written(id, write)?
            {
                continue;
            }
            let doc = self.doc(table, id)?;
            let (before, effect) = match write {
                Some(write) if write.insert => (None, Effect::Inserted),
                Some(write) => {
                    let before = self.txn.doc_before(table, id)?.unwrap_or_default();
                    let Value::Object(after) =
                        Value::decode(&write.data).map_err(crate::data::unread)?
                    else {
                        return Err(unqueued());
                    };
                    let merged: Vec<&str> = (runtime.def.merge_fields.iter())
                        .map(|field| field.field.as_str())
                        .collect();
                    let effect =
                        wrote(&before, &after, patched.get(&(table, id)).copied(), &merged);
                    (Some(before), effect)
                }
                None => (
                    self.txn.doc_before(table, id)?,
                    Effect::Deleted { held: None },
                ),
            };
            touched.push(Touched {
                doc,
                before,
                effect,
            });
        }
        Ok(touched)
    }

    /// docs/spec/mutations/revisions.yaml, Refused
    fn notice_written(&self, id: &str, write: Option<&DocWrite<'_>>) -> Result<bool, StorageError> {
        let held = match write {
            Some(write) => match Value::decode(&write.data).map_err(crate::data::unread)? {
                Value::Object(fields) => Some(fields),
                _ => None,
            },
            None => self.txn.doc_before(REVISIONS, id)?,
        };
        Ok(notice(
            held.as_ref()
                .and_then(|fields| fields.get("revId"))
                .and_then(Value::as_str),
        ))
    }

    fn queue(
        &self,
        push: CommitPush,
        mutation: &CommitMutation,
        (commit_seq, (counter, clock, minted), held): (i64, Numbers, Vec<HeldRow>),
        touched: Vec<Touched>,
    ) -> Result<(), StorageError> {
        let CommitPush {
            mutation_id,
            record: mut push_record,
            author,
            reads,
            shown,
            sealed,
            seals,
            parked,
            under,
            replica,
            ..
        } = push;
        if push_record.mutation_id != mutation_id {
            return Err(StorageError::Unsatisfiable(
                "push envelope mutation id does not match commit".to_owned(),
            ));
        }
        let txn = self.txn;
        let seq = commit_seq.cast_unsigned();
        name(&mut push_record.after_images, &held);
        push_record.commit_seq = commit_seq;
        push_record.counter = counter;
        push_record.clock = clock;
        push_record.minted = minted;
        push_record.held = held;
        // docs/spec/mutations/commit/timestamps.yaml, Creation
        for image in &push_record.after_images {
            if let Image::Value { creation_time, .. } = image {
                txn.creation_time_note(*creation_time);
            }
        }
        // docs/spec/storage/outbox.md, Parked
        if parked {
            txn.driver
                .outbox_stage(Frame::Settled(mutation_id.clone()))?;
            self.uncommitted_remove(&txn.identity_key.read(), &mutation_id)?;
        }
        // docs/spec/mutations/scheduler.yaml, Allocated
        let allocated = (push_record.local_schedules.iter())
            .map(|job| txn.schedule_read(job)?.ok_or_else(unqueued))
            .collect::<Result<Vec<_>, StorageError>>()?;
        // docs/spec/storage/outbox.md, Seals
        let seals = match under {
            Under::Current => txn.pushed_seals(&push_record, &sealed, seals)?,
            Under::Claimed(_) => seals,
        };
        for (at, base) in self.based(&mut push_record)? {
            if let Some(frame) = txn.carried_base(&push_record, at, base)? {
                txn.driver.outbox_stage(frame)?;
            }
        }
        if parked
            || !txn
                .driver
                .outbox_read(&mut |outbox| outbox.holds(&mutation_id))?
        {
            txn.driver.outbox_stage(txn.carried(
                &push_record,
                (mutation, replica),
                true,
                (&sealed, &seals, &allocated),
            )?)?;
        }
        let docs: Vec<DocId> = touched.iter().map(|row| row.doc).collect();
        for row in touched {
            self.stand(seq, row)?;
        }
        let record = Record {
            docs,
            reads: self.docs(&reads)?,
            shown: self.docs(&shown)?,
            push: push_record,
            author,
            sealed,
            seals,
            allocated,
            replayed: None,
        };
        let pending = Unreleased::Queued(Box::new(record));
        self.keys(&mut |keys, partition| {
            keys.put::<PendingWrites>(&(partition, seq), &pending);
            keys.count_add(&txn.identity_key.read(), Count::Envelopes, 1)
        })
    }

    fn stand(&self, seq: CommitSeq, row: Touched) -> Result<(), StorageError> {
        let Touched {
            doc,
            before,
            mut effect,
        } = row;
        let mut kept = None;
        if let Some(before) = before
            && self.copy(doc)?.is_none()
        {
            // docs/spec/sync/peers.yaml, Overlaid; docs/spec/sync/keys.yaml, Removed
            if self.framed(doc)? || self.unapplied(doc)? {
                effect.hold(before);
            } else {
                // docs/spec/sync/pages.yaml, Applied
                kept = Some(Copy::Row {
                    at: None,
                    row: before,
                });
            }
        }
        self.txn.store().printed.lock().rewritten(doc);
        self.keys(&mut |keys, partition| {
            if let Some(copy) = &kept {
                keys.put::<Copies>(&(partition, doc), copy);
            }
            if effect == Effect::Inserted {
                keys.put::<Uncarried>(&(partition, doc), &());
            }
            keys.put::<PendingByDoc>(&(partition, doc, seq), &effect);
            Ok(())
        })
    }

    /// docs/spec/principles.yaml, Cost
    fn unapplied(&self, doc: DocId) -> Result<bool, StorageError> {
        let Some(oldest) = self.next_seq()? else {
            return Ok(false);
        };
        self.stood_from(doc, oldest)
    }

    /// docs/spec/sync/reclaim.yaml, Fresh
    pub(crate) fn unanswered(&self, retired: Option<i64>) -> Result<Option<u64>, StorageError> {
        self.keys(&mut |keys, partition| {
            let mut counter = None;
            keys.each::<PendingWrites, CommitSeq>(&|key| partition.put(key), &mut |seq, bytes| {
                if retired.is_some_and(|through| seq.cast_signed() <= through)
                    || Unreleased::applied(bytes)?
                {
                    return Ok(ControlFlow::Continue(()));
                }
                counter = Some(match Unreleased::decode(bytes)? {
                    Unreleased::Queued(record) | Unreleased::Refused { record, .. } => {
                        record.push.counter
                    }
                    Unreleased::Cut { envelope } => carried::unsealed(&envelope)?.push.counter,
                    Unreleased::Applied { .. } => return Ok(ControlFlow::Continue(())),
                });
                Ok(ControlFlow::Break(()))
            })?;
            Ok(counter)
        })
    }

    /// docs/spec/sync/reclaim.yaml, Rotate
    pub(crate) fn waiting(&self) -> Result<Vec<(CommitSeq, Unreleased)>, StorageError> {
        self.keys(&mut |keys, partition| {
            let mut waiting = Vec::new();
            keys.each::<PendingWrites, CommitSeq>(&|key| partition.put(key), &mut |seq, bytes| {
                if !Unreleased::applied(bytes)? {
                    let pending = Unreleased::decode(bytes)?;
                    if let Unreleased::Queued(_) | Unreleased::Refused { .. } = pending {
                        waiting.push((seq, pending));
                    }
                }
                Ok(ControlFlow::Continue(()))
            })?;
            Ok(waiting)
        })
    }

    /// docs/spec/sync/reclaim.yaml, Rotate; docs/spec/mutations/admission.yaml, Clock
    pub(crate) fn renew(
        &self,
        renewed: &mut dyn FnMut(&mut Push),
    ) -> Result<Option<u64>, StorageError> {
        let waiting = self.waiting()?;
        let mut first = None;
        for (seq, mut pending) in waiting {
            let (Unreleased::Queued(record) | Unreleased::Refused { record, .. }) = &mut pending
            else {
                continue;
            };
            first = first.or(Some(record.push.counter));
            renewed(&mut record.push);
            self.keys(&mut |keys, partition| {
                keys.put::<PendingWrites>(&(partition, seq), &pending);
                Ok(())
            })?;
        }
        Ok(first)
    }

    fn next_seq(&self) -> Result<Option<CommitSeq>, StorageError> {
        self.keys(&mut |keys, partition| {
            let mut next = None;
            keys.each::<PendingWrites, CommitSeq>(&|key| partition.put(key), &mut |seq, bytes| {
                if Unreleased::applied(bytes)? {
                    return Ok(ControlFlow::Continue(()));
                }
                next = Some(seq);
                Ok(ControlFlow::Break(()))
            })?;
            Ok(next)
        })
    }

    fn stood_from(&self, doc: DocId, from: CommitSeq) -> Result<bool, StorageError> {
        self.keys(&mut |keys, partition| {
            let mut stood = false;
            keys.each::<PendingByDoc, CommitSeq>(
                &|key| doc.put(partition.put(key)),
                &mut |seq, _| {
                    stood = seq >= from;
                    Ok(if stood {
                        ControlFlow::Break(())
                    } else {
                        ControlFlow::Continue(())
                    })
                },
            )?;
            Ok(stood)
        })
    }

    /// docs/spec/sync/push.yaml, Queued
    fn based(&self, push: &mut Push) -> Result<Vec<(usize, Value)>, StorageError> {
        let identity = self.txn.identity_key.read();
        let mut runtimes = self
            .txn
            .queued_runtimes(self.txn.driver.generation(), &identity)?;
        let held = runtimes.iter().position(|held| *held == push.runtime);
        let at = held.unwrap_or(runtimes.len());
        if held.is_none() {
            runtimes.push(push.runtime.clone());
            self.txn
                .origin_record_put(&[], &Origin::QueuedRuntimes(runtimes))?;
        }
        push.runtime_at = u32::try_from(at).map_err(|_| unheld())?;
        let (mut unset, mut laid) = (Vec::new(), Vec::new());
        for (at, (table, id), value) in unminted(&mut push.after_images, &push.inserts) {
            let doc = self.doc(table, id)?;
            let base =
                self.keys(&mut |keys, partition| keys.get::<QueuedBases>(&(partition, doc)))?;
            let Value::Object(whole) = value else {
                return Err(unheld());
            };
            let Some(base) = base else {
                self.keys(&mut |keys, partition| {
                    keys.put::<QueuedBases>(&(partition, doc), whole);
                    Ok(())
                })?;
                laid.push((at, Value::Object(std::mem::take(whole))));
                continue;
            };
            let absent: Vec<String> = (base.iter())
                .filter(|(field, _)| !whole.contains_key(field))
                .map(|(field, _)| field.to_string())
                .collect();
            let mut changed = Object::new();
            for (field, value) in whole.iter() {
                if base
                    .get(field)
                    .is_none_or(|held| held.encode() != value.encode())
                {
                    changed.insert(field, value.clone());
                }
            }
            *whole = changed;
            if !absent.is_empty() {
                unset.push(Unset {
                    image: u32::try_from(at).map_err(|_| unheld())?,
                    fields: absent,
                });
            }
        }
        push.unset = unset;
        Ok(laid)
    }

    /// docs/spec/sync/push.yaml, Serial
    pub(crate) fn next(&self) -> Result<Option<(CommitSeq, Unreleased)>, StorageError> {
        let next = self.keys(&mut |keys, partition| {
            let mut next = None;
            keys.each::<PendingWrites, CommitSeq>(&|key| partition.put(key), &mut |seq, bytes| {
                Ok(match Unreleased::decode(bytes)? {
                    Unreleased::Applied { .. } => ControlFlow::Continue(()),
                    pending => {
                        next = Some((seq, pending));
                        ControlFlow::Break(())
                    }
                })
            })?;
            Ok(next)
        })?;
        let Some((seq, mut pending)) = next else {
            return Ok(None);
        };
        if let Unreleased::Queued(record) | Unreleased::Refused { record, .. } = &mut pending {
            self.whole(&mut record.push)?;
        }
        Ok(Some((seq, pending)))
    }

    /// docs/spec/sync/reclaim.yaml, Rotate
    pub(crate) fn unsettled_through(&self, counter: u64) -> Result<bool, StorageError> {
        self.keys(&mut |keys, partition| {
            let mut unsettled = false;
            keys.each::<PendingWrites, CommitSeq>(&|key| partition.put(key), &mut |_, bytes| {
                unsettled = match Unreleased::decode(bytes)? {
                    Unreleased::Applied { .. } => false,
                    Unreleased::Queued(record) | Unreleased::Refused { record, .. } => {
                        record.push.counter <= counter
                    }
                    Unreleased::Cut { .. } => true,
                };
                Ok(if unsettled {
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                })
            })?;
            Ok(unsettled)
        })
    }

    /// docs/spec/sync/push.yaml, Serial
    pub(crate) fn after(
        &self,
        after: Option<CommitSeq>,
    ) -> Result<Option<(CommitSeq, Box<Record>)>, StorageError> {
        let found = self.keys(&mut |keys, partition| {
            let mut found = None;
            let from = after.map(|seq| (partition, seq));
            keys.each_after::<PendingWrites, CommitSeq>(
                &|key| partition.put(key),
                from.as_ref(),
                &mut |seq, bytes| {
                    Ok(match Unreleased::decode(bytes)? {
                        Unreleased::Queued(record) | Unreleased::Refused { record, .. } => {
                            found = Some((seq, record));
                            ControlFlow::Break(())
                        }
                        Unreleased::Applied { .. } | Unreleased::Cut { .. } => {
                            ControlFlow::Continue(())
                        }
                    })
                },
            )?;
            Ok(found)
        })?;
        let Some((seq, mut record)) = found else {
            return Ok(None);
        };
        self.whole(&mut record.push)?;
        Ok(Some((seq, record)))
    }

    /// docs/spec/patterns.yaml, Readable
    pub(crate) fn inflight(&self) -> Result<Queued, StorageError> {
        self.txn.driver.keys(&mut |keys| {
            let mut inflight = Queued::default();
            for (partition, count) in keys.count_partitions(Count::Envelopes)? {
                let mut since = None;
                keys.each::<PendingWrites, CommitSeq>(
                    &|key| partition.put(key),
                    &mut |_, bytes| {
                        Ok(match Unreleased::decode(bytes)? {
                            Unreleased::Queued(record) | Unreleased::Refused { record, .. } => {
                                since = Some(crate::clock::millis(record.push.mutation_time));
                                ControlFlow::Break(())
                            }
                            Unreleased::Applied { .. } | Unreleased::Cut { .. } => {
                                ControlFlow::Continue(())
                            }
                        })
                    },
                )?;
                inflight.count = inflight.count.saturating_add(count);
                inflight.since = inflight.since.into_iter().chain(since).min();
            }
            Ok(inflight)
        })
    }

    /// docs/spec/sync/pages.yaml, Applied
    pub(crate) fn applied(&self, doc: DocId) -> Result<bool, StorageError> {
        for (seq, _) in self.effects(doc)? {
            if self.keys(&mut |keys, partition| keys.applied_at(&(partition, seq)))? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// docs/spec/queries.yaml, Proved
    pub(crate) fn unreleased(&self, table: &str) -> Result<bool, StorageError> {
        let written = self.keys(&mut |keys, partition| {
            let Some(ordinal) = keys.name(Kind::Table, table)? else {
                return Ok(false);
            };
            let table = TableId::new(u32::try_from(ordinal).map_err(|_| unheld())?);
            let mut written = false;
            keys.each::<PendingByDoc, (RowKey, CommitSeq)>(
                &|key| table.put(partition.put(key)),
                &mut |_, _| {
                    written = true;
                    Ok(ControlFlow::Break(()))
                },
            )?;
            Ok(written)
        })?;
        if written {
            return Ok(true);
        }
        // docs/spec/sync/peers.yaml, Released
        let identity = self.txn.identity_key.read();
        self.txn
            .driver
            .keys(&mut |keys| keys.room_shown_in(&identity, table))
    }

    /// docs/spec/sync/keys.yaml, Resealed; docs/spec/storage/outbox.md, Named
    pub(crate) fn resealed(
        &self,
        mutation_id: &str,
        swaps: &[(Vec<u8>, Vec<u8>)],
    ) -> Result<(), StorageError> {
        let Some((seq, _)) = self.queued(mutation_id)? else {
            return Ok(());
        };
        let Some(mut pending) = self.pending(seq)? else {
            return Ok(());
        };
        let (Unreleased::Queued(record) | Unreleased::Refused { record, .. }) = &mut pending else {
            return Ok(());
        };
        swapped(&mut record.push.args, swaps);
        for image in &mut record.sealed {
            let Some((_, envelope)) = swaps.iter().find(|(old, _)| *old == image.envelope) else {
                continue;
            };
            for after in &mut record.push.after_images {
                if let Image::Value {
                    table,
                    row_id,
                    value: Value::Object(fields),
                    ..
                } = after
                    && *table == image.table
                    && *row_id == image.row
                {
                    fields.insert(image.field.as_str(), Value::Bytes(envelope.clone()));
                }
            }
            image.envelope.clone_from(envelope);
        }
        for &doc in &record.docs {
            let Some(Effect::Wrote {
                mut set,
                unset,
                held,
            }) = self.effect(doc, seq)?
            else {
                continue;
            };
            for (_, value) in set.iter_mut() {
                swapped(value, swaps);
            }
            let effect = Effect::Wrote { set, unset, held };
            self.keys(&mut |keys, partition| {
                keys.put::<PendingByDoc>(&(partition, doc, seq), &effect);
                Ok(())
            })?;
        }
        record.seals = self.txn.resealed_seals(record)?;
        let seals = record.seals.clone();
        self.keys(&mut |keys, partition| {
            keys.put::<PendingWrites>(&(partition, seq), &pending);
            Ok(())
        })?;
        self.txn.outbox_resealed(mutation_id, seals, swaps)
    }

    /// docs/spec/sync/push.yaml, Queued
    fn whole(&self, push: &mut Push) -> Result<(), StorageError> {
        let identity = self.txn.identity_key.read();
        self.txn
            .queued_read(self.txn.driver.generation(), &identity, push)
    }

    pub(crate) fn queued(
        &self,
        mutation_id: &str,
    ) -> Result<Option<(CommitSeq, Box<Record>)>, StorageError> {
        self.keys(&mut |keys, partition| {
            let mut found = None;
            keys.each::<PendingWrites, CommitSeq>(&|key| partition.put(key), &mut |seq, bytes| {
                Ok(match Unreleased::decode(bytes)? {
                    Unreleased::Queued(record) | Unreleased::Refused { record, .. }
                        if record.push.mutation_id == mutation_id =>
                    {
                        found = Some((seq, record));
                        ControlFlow::Break(())
                    }
                    _ => ControlFlow::Continue(()),
                })
            })?;
            Ok(found)
        })
    }

    /// docs/spec/sync/peers.yaml, Effects
    pub(crate) fn written(
        &self,
        seq: CommitSeq,
        docs: &[DocId],
    ) -> Result<crate::types::Writes, StorageError> {
        let mut written = crate::types::Writes::default();
        for &doc in docs {
            if let Some(Effect::Wrote { set, unset, .. }) = self.effect(doc, seq)? {
                let (table, row_id) = self.names(doc)?;
                written.0.push(Patched {
                    table,
                    row_id,
                    set: Value::Object(set),
                    unset: unset.iter().map(ToString::to_string).collect(),
                });
            }
        }
        Ok(written)
    }

    /// docs/spec/storage/outbox.md, Seals
    pub(in crate::store) fn keep_seals(
        &self,
        seq: CommitSeq,
        add: &mut dyn FnMut(&mut Seals) -> bool,
    ) -> Result<(), StorageError> {
        let Some(mut pending) = self.pending(seq)? else {
            return Ok(());
        };
        let (Unreleased::Queued(record) | Unreleased::Refused { record, .. }) = &mut pending else {
            return Ok(());
        };
        if !add(&mut record.seals) {
            return Ok(());
        }
        let (id, seals) = (record.push.mutation_id.clone(), record.seals.clone());
        self.keys(&mut |keys, partition| {
            keys.put::<PendingWrites>(&(partition, seq), &pending);
            Ok(())
        })?;
        if let Some(mut call) = self
            .txn
            .driver
            .outbox_read(&mut |outbox| outbox.read(&id))?
        {
            call.seals = seals;
            self.txn.outbox_relaid(&id, &call)?;
        }
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Rejected
    pub(crate) fn replayed(&self, seq: CommitSeq, quotes: Quotes) -> Result<(), StorageError> {
        let Some(Unreleased::Queued(mut record)) = self.pending(seq)? else {
            return Err(unqueued());
        };
        record.replayed = Some(quotes);
        let pending = Unreleased::Queued(record);
        self.keys(&mut |keys, partition| {
            keys.put::<PendingWrites>(&(partition, seq), &pending);
            Ok(())
        })
    }

    fn effect(&self, doc: DocId, seq: CommitSeq) -> Result<Option<Effect>, StorageError> {
        self.keys(&mut |keys, partition| keys.get::<PendingByDoc>(&(partition, doc, seq)))
    }

    /// docs/spec/queries/watches.yaml, Holds
    pub(crate) fn outstanding(&self) -> Result<bool, StorageError> {
        Ok(self.first()?.is_some())
    }

    /// docs/spec/queries.yaml, Shown
    pub(crate) fn first(&self) -> Result<Option<CommitSeq>, StorageError> {
        self.keys(&mut |keys, partition| {
            let mut first = None;
            keys.each::<PendingWrites, CommitSeq>(&|key| partition.put(key), &mut |seq, _| {
                first = Some(seq);
                Ok(ControlFlow::Break(()))
            })?;
            Ok(first)
        })
    }

    pub(crate) fn stands(&self, doc: DocId) -> Result<bool, StorageError> {
        Ok(!self.effects(doc)?.is_empty() || self.framed(doc)?)
    }

    /// docs/spec/sync/pages.yaml, Applied
    pub(crate) fn applied_only(&self, doc: DocId) -> Result<bool, StorageError> {
        Ok(!self.unapplied(doc)? && !self.framed(doc)?)
    }

    pub(super) fn rewritten<'r>(
        &self,
        rows: impl Iterator<Item = (&'r str, &'r str)>,
    ) -> Result<(), StorageError> {
        if self.txn.store().printed.lock().is_empty() {
            return Ok(());
        }
        for (table, id) in rows {
            let doc = self.doc(table, id)?;
            self.txn.store().printed.lock().rewritten(doc);
        }
        Ok(())
    }

    // docs/spec/sync/pages.yaml, Release
    pub(crate) fn carried(&self, doc: DocId) -> Result<(), StorageError> {
        self.keys(&mut |keys, partition| {
            let key = (partition, doc);
            if keys.get::<Uncarried>(&key)?.is_some() {
                keys.remove::<Uncarried>(&key);
            }
            Ok(())
        })
    }

    /// docs/spec/runtime/kernel.yaml, Mapped
    pub(crate) fn unsettled(&self, args: &Value) -> Result<Option<CommitSeq>, StorageError> {
        let mut named = Vec::new();
        args.held_minted(&mut |id| named.push(id));
        named
            .into_iter()
            .try_fold(None, |newest, id| Ok(newest.max(self.inserted_by(id)?)))
    }

    /// docs/spec/runtime/kernel.yaml, Mapped
    fn inserted_by(&self, id: &str) -> Result<Option<CommitSeq>, StorageError> {
        let Some(minted) = value::Minted::decode(id) else {
            return Ok(None);
        };
        self.keys(&mut |keys, partition| {
            let Some(table) = keys.table_id(minted.table)? else {
                return Ok(None);
            };
            let row = RowKey::Minted(minted.bits);
            let Some(seq) = made(keys, partition, DocId { table, row })? else {
                return Ok(None);
            };
            let write = keys.get::<PendingWrites>(&(partition, seq))?;
            Ok(write
                .filter(|write| !matches!(write, Unreleased::Applied { .. }))
                .map(|_| seq))
        })
    }

    pub(crate) fn answered(&self, doc: DocId) -> Result<Option<Object>, StorageError> {
        match self.copy(doc)? {
            Some(Copy::Row { row, .. }) => Ok(Some(row)),
            Some(Copy::Gone { .. } | Copy::Unmade) => Ok(None),
            // docs/spec/sync/pages.yaml, Applied
            None if !self.effects(doc)?.is_empty() => Ok(None),
            None => {
                let (table, id) = self.names(doc)?;
                self.txn.doc_before(&table, &id)
            }
        }
    }

    /// docs/spec/sync/keys.yaml, Removed; docs/spec/sync/pages.yaml, Rejected
    pub(crate) fn held(&self, doc: DocId) -> Result<Option<Object>, StorageError> {
        for (seq, effect) in self.effects(doc)? {
            if let Effect::Wrote {
                held: Some(row), ..
            }
            | Effect::Deleted { held: Some(row) } = effect
                && !matches!(self.pending(seq)?, Some(Unreleased::Applied { .. }))
            {
                return Ok(Some(row));
            }
        }
        Ok(None)
    }

    pub(crate) fn advanced(&self, doc: DocId) -> Result<Option<Object>, StorageError> {
        let Some(mut copy) = self.copy(doc)? else {
            return self.answered(doc);
        };
        let held = match &copy {
            Copy::Row { at, .. } => *at,
            Copy::Gone { at, .. } => Some(*at),
            Copy::Unmade => return Ok(None),
        };
        for (seq, effect) in self.effects(doc)? {
            if let Some(Unreleased::Applied { at, .. }) = self.pending(seq)?
                && held.is_none_or(|held| at > held)
            {
                copy = over(copy, effect, at);
            }
        }
        Ok(shown(copy))
    }

    // docs/spec/sync/peers.yaml, Overlaid
    pub(crate) fn hold(&self, doc: DocId, row: &Object) -> Result<(), StorageError> {
        if self.copy(doc)?.is_none() {
            let copy = Copy::Row {
                at: None,
                row: row.clone(),
            };
            self.keys(&mut |keys, partition| {
                keys.put::<Copies>(&(partition, doc), &copy);
                Ok(())
            })?;
        }
        Ok(())
    }

    // docs/spec/sync/peers.yaml, Overlaid
    pub(crate) fn forget(&self, doc: DocId) -> Result<(), StorageError> {
        if self.effects(doc)?.is_empty() && self.copy(doc)?.is_some() {
            self.keys(&mut |keys, partition| {
                keys.remove::<Copies>(&(partition, doc));
                Ok(())
            })?;
        }
        Ok(())
    }

    pub(crate) fn release(
        &self,
        session: &Answered<'_>,
        now_ms: i64,
    ) -> Result<Released, StorageError> {
        let mut released = Released::default();
        while let Some((seq, at, docs)) = self.front()? {
            if at > session.through {
                break;
            }
            released.hidden = self.hidden(seq, at, &docs, session)?;
            if !released.hidden.is_empty() {
                break;
            }
            for &doc in &docs {
                self.release_row(seq, at, doc, session, now_ms, &mut released)?;
            }
            self.keys(&mut |keys, partition| {
                keys.remove::<PendingWrites>(&(partition, seq));
                Ok(())
            })?;
            released.writes.push(seq);
        }
        Ok(released)
    }

    fn release_row(
        &self,
        seq: CommitSeq,
        at: value::Version,
        doc: DocId,
        session: &Answered<'_>,
        now_ms: i64,
        released: &mut Released,
    ) -> Result<(), StorageError> {
        let Some(effect) = self.effect(doc, seq)? else {
            return Ok(());
        };
        if let Some(copy) = self.copy(doc)?
            && copy.behind(at)
        {
            // docs/spec/sync/pages.yaml, Applied
            let keeps = self.listed(doc, session.live)?
                || matches!(effect, Effect::Deleted { .. }) && self.listed(doc, session.refused)?;
            let copy = if keeps {
                dated(copy, session.through)
            } else {
                over(copy, effect, at)
            };
            self.keys(&mut |keys, partition| {
                keys.put::<Copies>(&(partition, doc), &copy);
                Ok(())
            })?;
        }
        self.keys(&mut |keys, partition| {
            keys.remove::<PendingByDoc>(&(partition, doc, seq));
            Ok(())
        })?;
        released.rows.push(doc);
        if self.stands(doc)? {
            return Ok(());
        }
        let (table, id) = self.names(doc)?;
        let Some(copy) = self.copy(doc)? else {
            return self.txn.clear_pending_row(&table, &id);
        };
        let row = shown(copy);
        if row.is_some() || self.txn.doc_before(&table, &id)?.is_some() {
            let commit =
                self.txn
                    .adopt_accepted_row(&table, &id, row.map(Value::Object), now_ms, false)?;
            released.committed.extend(commit);
        }
        self.keys(&mut |keys, partition| {
            keys.remove::<Copies>(&(partition, doc));
            Ok(())
        })
    }

    fn hidden(
        &self,
        seq: CommitSeq,
        at: value::Version,
        docs: &[DocId],
        session: &Answered<'_>,
    ) -> Result<BTreeMap<QueryKey, Request>, StorageError> {
        let mut pages = BTreeMap::new();
        for &doc in docs {
            if matches!(self.effect(doc, seq)?, Some(Effect::Deleted { .. }))
                && self.copy(doc)?.is_some_and(|copy| copy.behind(at))
                && !self.listed(doc, session.refused)?
                && let Lister::Dormant(query) = self.lister(doc, session.live)?
            {
                self.keys(&mut |keys, partition| asked(keys, partition, query, &mut pages))?;
            }
        }
        Ok(pages)
    }

    pub(crate) fn releasable(&self, through: value::Version) -> Result<bool, StorageError> {
        Ok(self.front()?.is_some_and(|(_, at, _)| at <= through))
    }

    fn front(&self) -> Result<Option<Front>, StorageError> {
        self.keys(&mut |keys, partition| {
            let mut front = None;
            keys.each::<PendingWrites, CommitSeq>(&|key| partition.put(key), &mut |seq, bytes| {
                if let Unreleased::Applied { at, docs } = Unreleased::decode(bytes)? {
                    front = Some((seq, at, docs));
                }
                Ok(ControlFlow::Break(()))
            })?;
            Ok(front)
        })
    }

    fn pending(&self, seq: CommitSeq) -> Result<Option<Unreleased>, StorageError> {
        self.keys(&mut |keys, partition| keys.get::<PendingWrites>(&(partition, seq)))
    }

    pub(crate) fn copy(&self, doc: DocId) -> Result<Option<Copy>, StorageError> {
        self.keys(&mut |keys, partition| keys.get::<Copies>(&(partition, doc)))
    }

    fn effects(&self, doc: DocId) -> Result<Vec<(CommitSeq, Effect)>, StorageError> {
        self.keys(&mut |keys, partition| {
            let mut effects = Vec::new();
            keys.each::<PendingByDoc, CommitSeq>(
                &|key| doc.put(partition.put(key)),
                &mut |seq, bytes| {
                    effects.push((seq, Effect::decode(bytes)?));
                    Ok(ControlFlow::Continue(()))
                },
            )?;
            Ok(effects)
        })
    }

    fn listed(&self, doc: DocId, counts: &dyn Fn(QueryKey) -> bool) -> Result<bool, StorageError> {
        Ok(matches!(self.lister(doc, counts)?, Lister::Watched))
    }

    fn lister(&self, doc: DocId, live: &dyn Fn(QueryKey) -> bool) -> Result<Lister, StorageError> {
        self.keys(&mut |keys, partition| lister(keys, partition, doc, live))
    }

    /// docs/spec/sync/peers.yaml, Landed
    fn framed(&self, doc: DocId) -> Result<bool, StorageError> {
        let (table, id) = self.names(doc)?;
        self.framed_at(&table, &id)
    }

    /// docs/spec/sync/peers.yaml, Landed
    pub(crate) fn framed_at(&self, table: &str, id: &str) -> Result<bool, StorageError> {
        Ok(self.txn.origin_standing(table, id)?.framed())
    }

    pub(crate) fn doc(&self, table: &str, id: &str) -> Result<DocId, StorageError> {
        self.keys(&mut |keys, _| packed(keys, table, id))
    }

    fn docs(&self, rows: &[(String, String)]) -> Result<Vec<DocId>, StorageError> {
        self.keys(&mut |keys, _| {
            rows.iter()
                .map(|(table, id)| packed(keys, table, id))
                .collect()
        })
    }

    fn names(&self, doc: DocId) -> Result<(String, String), StorageError> {
        self.keys(&mut |keys, _| keys.doc_names(doc))
    }

    /// docs/spec/storage/layout.md, Identity
    fn keys<T>(
        &self,
        work: &mut dyn FnMut(&mut Keys<'_>, Partition) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let identity = self.txn.identity_key.read();
        self.txn.driver.keys(&mut |keys| {
            let partition = keys.ordinal(Kind::Identity, &identity)?;
            work(keys, partition)
        })
    }
}

/// docs/spec/sync/keys.yaml, Resealed
pub(in crate::store) fn swapped(value: &mut Value, swaps: &[(Vec<u8>, Vec<u8>)]) {
    match value {
        Value::Bytes(bytes) => {
            if let Some((_, envelope)) = swaps.iter().find(|(old, _)| old == bytes) {
                bytes.clone_from(envelope);
            }
        }
        Value::Object(fields) => {
            for (_, field) in fields.iter_mut() {
                swapped(field, swaps);
            }
        }
        Value::Array(items) => {
            for item in items {
                swapped(item, swaps);
            }
        }
        _ => {}
    }
}

/// docs/spec/storage/outbox.md, Images
fn name(images: &mut [Image], held: &[HeldRow]) {
    if held.is_empty() {
        return;
    }
    let mut named: FxHashMap<(&str, &str), Vec<String>> = FxHashMap::default();
    for row in held {
        named
            .entry((row.table.as_str(), row.row_id.as_str()))
            .or_default()
            .push(row.name.clone());
    }
    for image in images {
        if let Image::Value {
            table,
            row_id,
            collaborative,
            ..
        } = image
        {
            *collaborative = named
                .get(&(table.as_str(), row_id.as_str()))
                .cloned()
                .unwrap_or_default();
        }
    }
}

fn wrote(before: &Object, after: &Object, patched: Option<&Patched>, merged: &[&str]) -> Effect {
    let kept = |name: &str, value: Option<&Value>| {
        AuthoritativeRow::kept(name, matches!(value, Some(Value::Bytes(_))), merged)
    };
    let mut set = match patched {
        Some(Patched {
            set: Value::Object(set),
            ..
        }) => set.clone(),
        _ => Object::new(),
    };
    if patched.is_none() {
        for (name, value) in after.iter() {
            if kept(name, Some(value)) && before.get(name) != Some(value) {
                set.insert(name, value.clone());
            }
        }
    }
    let unset = (before.iter())
        .filter(|(name, value)| !after.contains_key(name) && kept(name, Some(value)))
        .map(|(name, _)| Box::from(name))
        .collect();
    Effect::Wrote {
        set,
        unset,
        held: None,
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unqueued() -> StorageError {
    StorageError::Invariant("a queued write names what its store does not hold".to_owned())
}

fn over(copy: Copy, effect: Effect, at: value::Version) -> Copy {
    match (copy, effect) {
        (Copy::Row { mut row, .. }, Effect::Wrote { set, unset, .. }) => {
            for field in &unset {
                row.remove(field);
            }
            for (name, value) in set.iter() {
                row.insert(name, value.clone());
            }
            Copy::Row { at: Some(at), row }
        }
        (Copy::Row { row, .. }, Effect::Deleted { .. }) => Copy::Gone { at, last: row },
        (copy, _) => dated(copy, at),
    }
}

fn dated(copy: Copy, at: value::Version) -> Copy {
    match copy {
        Copy::Row { row, .. } => Copy::Row { at: Some(at), row },
        Copy::Gone { last, .. } => Copy::Gone { at, last },
        Copy::Unmade => Copy::Unmade,
    }
}

fn shown(copy: Copy) -> Option<Object> {
    match copy {
        Copy::Row { row, .. } => Some(row),
        Copy::Gone { .. } | Copy::Unmade => None,
    }
}
