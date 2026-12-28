//! docs/spec/mutations/settlement.yaml, Atomic

use crate::types::Shown;
use std::collections::{BTreeMap, BTreeSet};

use value::{DocId, Object, Value};

use super::{Writes, unqueued};
use crate::data::put_path;
use crate::error::StorageError;
use crate::keyspace::counts::Count;
use crate::keyspace::table::Table;
use crate::keyspace::writes::{Copies, Copy, Effect, PendingByDoc, PendingWrites, Uncarried};
use crate::outbox::Frame;
use crate::push::{Image, Push};
use crate::store::id::Alias;
use crate::store::outbox::Quotes;
use crate::store::refs::Settled as Named;
use crate::store::revision::{ARCHIVE, Archive, DISMISSED, Images, Left, Refused, Written};
use crate::types::write::{Failure, Receipt, Record, Settled, Unreleased, WriteOutcome};
use crate::types::{
    Answered, CommitSeq, IdMap, IdMappingContent, OriginKind, REVISIONS, Rejection, Released,
    RetainedRevision, RowChangeOp,
};

pub(super) type Moved = BTreeMap<DocId, RowChangeOp>;

impl Writes<'_, '_> {
    /// docs/spec/mutations/settlement.yaml, Outcomes
    pub(crate) fn settle(
        &self,
        seq: CommitSeq,
        outcome: WriteOutcome,
        session: Option<&Answered<'_>>,
        now_ms: i64,
    ) -> Result<Settled, StorageError> {
        let ((mut settled, shown), mut changed) = self
            .txn
            .gathered(|| self.settle_gathered(seq, outcome, session, now_ms))?;
        changed.show(shown);
        settled.changed = changed;
        Ok(settled)
    }

    fn settle_gathered(
        &self,
        seq: CommitSeq,
        outcome: WriteOutcome,
        session: Option<&Answered<'_>>,
        now_ms: i64,
    ) -> Result<(Settled, Vec<Shown>), StorageError> {
        let (record, heard) = match self.pending(seq)? {
            Some(Unreleased::Queued(record)) => (record, false),
            Some(Unreleased::Refused { record, .. }) => (record, true),
            Some(Unreleased::Applied { .. } | Unreleased::Cut { .. }) | None => {
                return Err(unqueued());
            }
        };
        let mut moved = Moved::new();
        let mut settled = Settled::default();
        let mutation_id = record.push.mutation_id.clone();
        let mut applied: Box<[DocId]> = Box::default();
        let refused = matches!(outcome, WriteOutcome::Refused(_));
        let mut unmade = None;
        match outcome {
            // docs/spec/sync/push.yaml, Resent
            WriteOutcome::Heard(failure) => {
                if !heard {
                    let pending = Unreleased::Refused { record, failure };
                    self.keys(&mut |keys, partition| {
                        keys.put::<PendingWrites>(&(partition, seq), &pending);
                        Ok(())
                    })?;
                }
                return Ok((Settled::default(), Vec::new()));
            }
            WriteOutcome::Refused(failure) => {
                // docs/spec/mutations/revisions.yaml, Called; docs/spec/fields/sealed.yaml, Quoted
                let called = (record.push.function_name.clone(), record.push.args.clone());
                let quotes = record.replayed.unwrap_or(Quotes::Coded);
                self.refuse(
                    seq,
                    *record,
                    (&failure, &Left::default()),
                    (now_ms, &mut moved),
                    &mut settled,
                )?;
                if settled.kept.is_empty() {
                    let refused = Refused::of(failure.rejection, failure.data.as_ref());
                    settled.released.committed.push(self.txn.rev_called(
                        &mutation_id,
                        (&called.0, called.1),
                        (refused.code(), &refused.failure(quotes)),
                        false,
                    )?);
                }
            }
            WriteOutcome::Applied { at, receipt } => {
                unmade = Some(self.unmade(&record, &receipt)?);
                if !receipt.gone.is_empty() {
                    settled.kept = self.unwritten(seq, &record, &receipt.gone, now_ms)?;
                }
                let docs = self.apply(seq, &record, &receipt, (now_ms, &mut moved))?;
                self.respell(&record, &receipt, &mut settled)?;
                applied.clone_from(&docs);
                let pending = Unreleased::Applied { at, docs };
                self.keys(&mut |keys, partition| {
                    keys.put::<PendingWrites>(&(partition, seq), &pending);
                    Ok(())
                })?;
            }
        }
        // docs/spec/sync/peers.yaml, Unsigned
        settled.framed = self.txn.push_frames_settle(&mutation_id, &|table, row| {
            (unmade.as_ref())
                .is_none_or(|unmade| unmade.contains(&(table.to_owned(), row.to_owned())))
        })?;
        self.settled(&mutation_id)?;
        let mut released = match session {
            Some(session) => self.release(session, now_ms)?,
            None => Released::default(),
        };
        for &doc in &released.rows {
            let (table, id) = self.names(doc)?;
            let op = if self.txn.doc_before(&table, &id)?.is_some() {
                RowChangeOp::Write
            } else {
                RowChangeOp::Delete
            };
            moved.insert(doc, op);
            settled.landed.push((table, id));
        }
        self.reshow(&applied, now_ms, &mut moved)?;
        let shown = self.txn.shown(moved)?;
        released.committed.append(&mut settled.released.committed);
        // docs/spec/queries/watches.yaml, Stood
        if refused {
            released.writes.push(seq);
        }
        settled.released = released;
        Ok((settled, shown))
    }

    /// docs/spec/sync/peers.yaml, Unmade
    fn unmade(
        &self,
        record: &Record,
        receipt: &Receipt,
    ) -> Result<BTreeSet<(String, String)>, StorageError> {
        let mut unmade: BTreeSet<_> = (record.push.inserts.iter())
            .enumerate()
            .filter(|(at, _)| receipt.ids.get(*at).and_then(Option::as_ref).is_none())
            .map(|(_, insert)| (insert.table.clone(), insert.local_id.clone()))
            .collect();
        for &doc in &record.docs {
            if matches!(self.copy(doc)?, Some(Copy::Unmade)) {
                unmade.insert(self.names(doc)?);
            }
        }
        unmade.extend(self.local_rows(&receipt.gone)?);
        Ok(unmade)
    }

    /// docs/spec/storage/layout.md, `PendingKeys`
    pub(super) fn settled(&self, mutation_id: &str) -> Result<(), StorageError> {
        self.txn
            .driver
            .outbox_stage(Frame::Settled(mutation_id.to_owned()))?;
        let identity = self.txn.identity_key.read();
        let mut unsettled = 0;
        self.keys(&mut |keys, partition| {
            keys.count_add(&identity, Count::Envelopes, -1)?;
            unsettled = keys.count_read(&identity, Count::Envelopes)?;
            if unsettled == 0 {
                let bases = keys.table(Table::QueuedBases).ordinal(partition);
                keys.clear(&bases);
            }
            Ok(())
        })?;
        if unsettled == 0 {
            self.txn.origin_delete(OriginKind::QueuedRuntimes, &[])?;
        }
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Applied
    fn apply(
        &self,
        seq: CommitSeq,
        record: &Record,
        receipt: &Receipt,
        (now_ms, moved): (i64, &mut Moved),
    ) -> Result<Box<[DocId]>, StorageError> {
        self.schedule(&record.push, &receipt.schedules, now_ms)?;
        self.unrevised(&record.push, &receipt.revisions, now_ms, moved)?;
        let mut docs = self
            .own_settled(seq, record.docs.clone(), false, (now_ms, moved))?
            .0;
        let images = Images::new(&record.push.after_images);
        let mut bound = Vec::new();
        for (at, insert) in record.push.inserts.iter().enumerate() {
            let (table, id) = (insert.table.as_str(), insert.local_id.as_str());
            let hosted = receipt.ids.get(at).and_then(Option::as_ref);
            if let Some(hosted) = hosted {
                self.file_id((table, id), hosted, now_ms)?;
                bound.push((id.to_owned(), hosted.clone()));
            }
            let doc = self.doc(table, id)?;
            let later = self.later(doc, seq)?;
            let copy = match hosted {
                Some(_) if later => match images.get(table, id) {
                    Some(Image::Value {
                        value: Value::Object(fields),
                        creation_time,
                        ..
                    }) => {
                        let mut row = fields.clone();
                        row.insert("_id", Value::String(id.to_owned()));
                        row.insert("_creationTime", Value::Float64(*creation_time));
                        Some(Copy::Row { at: None, row })
                    }
                    _ => None,
                },
                Some(_) => None,
                None if later => Some(Copy::Unmade),
                None => {
                    self.keys(&mut |keys, partition| {
                        keys.remove::<PendingByDoc>(&(partition, doc, seq));
                        keys.remove::<Uncarried>(&(partition, doc));
                        Ok(())
                    })?;
                    docs.retain(|held| *held != doc);
                    if !self.stands(doc)? {
                        self.show(doc, None, now_ms, moved)?;
                    }
                    None
                }
            };
            if let Some(copy) = copy {
                self.keys(&mut |keys, partition| {
                    keys.put::<Copies>(&(partition, doc), &copy);
                    Ok(())
                })?;
            }
        }
        if !bound.is_empty() {
            self.txn.driver.outbox_stage(Frame::Bound {
                identity: self.txn.identity_key.read().as_ref().to_owned(),
                pairs: bound,
            })?;
        }
        Ok(docs.into())
    }

    /// docs/spec/mutations/scheduler.yaml, Mapped
    fn schedule(
        &self,
        push: &Push,
        hosted: &[(u32, String)],
        now_ms: i64,
    ) -> Result<(), StorageError> {
        let local = |ordinal: u32| {
            usize::try_from(ordinal)
                .ok()
                .and_then(|at| push.local_schedules.get(at))
                .ok_or_else(unqueued)
        };
        self.txn
            .schedule_settled(push.local_schedules.iter().map(String::as_str), None)?;
        for (ordinal, id) in hosted {
            self.txn.schedule_hosted(local(*ordinal)?, id, now_ms)?;
        }
        Ok(())
    }

    /// docs/spec/mutations/revisions.yaml, Stored
    pub(super) fn unrevised(
        &self,
        push: &Push,
        made: &[(u32, String)],
        now_ms: i64,
        moved: &mut Moved,
    ) -> Result<(), StorageError> {
        for (at, checkpoint) in push.revision_checkpoints.iter().enumerate() {
            let Some(rev_id) = checkpoint.rev_id.as_deref() else {
                continue;
            };
            let kept = (made.iter())
                .any(|(ordinal, id)| usize::try_from(*ordinal) == Ok(at) && id == rev_id);
            if !kept {
                let local = self.txn.rev_local_id(rev_id)?;
                self.show(self.doc(REVISIONS, &local)?, None, now_ms, moved)?;
            }
        }
        Ok(())
    }

    /// docs/spec/storage/ids.md, Settled, Files, Unnamed
    fn respell(
        &self,
        record: &Record,
        receipt: &Receipt,
        settled: &mut Settled,
    ) -> Result<(), StorageError> {
        let named: Vec<Named<'_>> = (record.push.inserts.iter())
            .zip(&receipt.ids)
            .filter_map(|(insert, hosted)| {
                let (table, minted) = (insert.table.as_str(), insert.local_id.as_str());
                let hosted = hosted.as_deref()?;
                (table != REVISIONS
                    && value::Minted::decode(minted).is_some_and(|id| id.table == table))
                .then_some(Named {
                    table,
                    minted,
                    hosted,
                })
            })
            .collect();
        let committed = &mut settled.released.committed;
        committed.extend(self.txn.rekey(&named)?);
        committed.extend(self.txn.refs_filed()?);
        let (respelled, refused, unkeyed) = self.txn.held_respelled(&named)?;
        committed.extend(respelled.committed);
        let reminted = self
            .txn
            .held_reminted(&record.push.held, &receipt.reminted)?;
        committed.extend(reminted.committed);
        settled.flipped = respelled.kept;
        settled.flipped.extend(reminted.kept);
        settled.refused = refused;
        settled.unkeyed = unkeyed;
        Ok(())
    }

    /// docs/spec/storage/ids.md, Settled
    fn file_id(
        &self,
        (table, local_id): (&str, &str),
        hosted: &str,
        now_ms: i64,
    ) -> Result<(), StorageError> {
        let held = self.txn.id_read(table, local_id)?;
        // docs/spec/storage/ids.md, Tables
        if let Some(number) = value::Hosted::decode(hosted) {
            self.txn.hosted_number_note(table, number.table, i64::MIN)?;
        }
        let convex_id = hosted.to_owned();
        let mapping = match held.as_ref().map(|held| &held.mapping) {
            Some(IdMappingContent::Deleted { .. }) => IdMappingContent::Deleted {
                convex_id: Some(convex_id),
            },
            _ => IdMappingContent::Mapped { convex_id },
        };
        self.txn.id_write(&IdMap {
            table: table.to_owned(),
            local_id: local_id.to_owned(),
            mapping,
            created_time: held.map_or(now_ms, |held| held.created_time),
            updated_time: now_ms,
        })
    }

    /// docs/spec/sync/pages.yaml, Rejected
    pub(super) fn refuse(
        &self,
        seq: CommitSeq,
        mut record: Record,
        (failure, left): (&Failure, &Left),
        (now_ms, moved): (i64, &mut Moved),
        settled: &mut Settled,
    ) -> Result<(), StorageError> {
        self.txn.schedule_settled(
            record.push.local_schedules.iter().map(String::as_str),
            Some((&failure.rejection.record(), now_ms)),
        )?;
        // docs/spec/storage/migration.md, Policy
        let mut docs = Vec::with_capacity(record.docs.len());
        for doc in std::mem::take(&mut record.docs) {
            if self.replicated(&self.names(doc)?.0) {
                docs.push(doc);
            }
        }
        let (docs, places) = self.own_settled(seq, docs, true, (now_ms, moved))?;
        record.docs = docs;
        (settled.released.committed).extend(self.txn.rev_recarded(places, now_ms)?);
        self.whole(&mut record.push)?;
        (record.push.after_images).retain(|image| self.replicated(image.row().0));
        settled.kept = self.archive(seq, &record, (failure, left), now_ms)?;
        settled.revision = (settled.kept.iter())
            .map(|revision| revision.archived_rev_id.clone())
            .max();
        for &doc in &record.docs {
            let inserted = self.effect(doc, seq)? == Some(Effect::Inserted);
            if self.unstood(doc, seq)? {
                if inserted {
                    self.keys(&mut |keys, partition| {
                        keys.put::<Copies>(&(partition, doc), &Copy::Unmade);
                        Ok(())
                    })?;
                }
                continue;
            }
            // docs/spec/storage/migration.md, Policy
            if self.unapplied(doc)? {
                continue;
            }
            let row = match self.copy(doc)? {
                Some(Copy::Row { at: None, .. }) if inserted => None,
                Some(_) => self.advanced(doc)?,
                None => None,
            };
            let framed = self.framed(doc)?;
            let unmade = inserted && row.is_none();
            if !framed {
                self.show(doc, row, now_ms, moved)?;
            }
            let applied = !self.effects(doc)?.is_empty();
            self.keys(&mut |keys, partition| {
                // docs/spec/sync/peers.yaml, Overlaid
                if !applied && !framed {
                    keys.remove::<Copies>(&(partition, doc));
                } else if !applied && unmade {
                    keys.put::<Copies>(&(partition, doc), &Copy::Unmade);
                }
                if inserted {
                    keys.remove::<Uncarried>(&(partition, doc));
                }
                Ok(())
            })?;
        }
        if record.docs.is_empty() {
            self.unreplayed(&record.push, now_ms, moved)?;
        }
        self.keys(&mut |keys, partition| {
            keys.remove::<PendingWrites>(&(partition, seq));
            Ok(())
        })
    }

    /// docs/spec/storage/outbox.md, Validator; docs/spec/sync/peers.yaml, Overlaid
    fn unreplayed(&self, push: &Push, now_ms: i64, moved: &mut Moved) -> Result<(), StorageError> {
        for insert in &push.inserts {
            if !self.replicated(&insert.table) {
                continue;
            }
            let held = self.txn.id_read(&insert.table, &insert.local_id)?;
            if held.is_some_and(|held| held.mapping.convex_id().is_some()) {
                continue;
            }
            let doc = self.doc(&insert.table, &insert.local_id)?;
            if matches!(
                self.copy(doc)?,
                Some(Copy::Row { at: Some(_), .. } | Copy::Gone { .. })
            ) {
                continue;
            }
            if !self.effects(doc)?.is_empty() || self.framed(doc)? {
                self.keys(&mut |keys, partition| {
                    keys.put::<Copies>(&(partition, doc), &Copy::Unmade);
                    Ok(())
                })?;
            } else {
                self.keys(&mut |keys, partition| {
                    keys.remove::<Copies>(&(partition, doc));
                    Ok(())
                })?;
                self.show(doc, None, now_ms, moved)?;
            }
        }
        Ok(())
    }

    /// docs/spec/mutations/revisions.yaml, Refused
    fn own_settled(
        &self,
        seq: CommitSeq,
        docs: Vec<DocId>,
        refused: bool,
        (now_ms, moved): (i64, &mut Moved),
    ) -> Result<(Vec<DocId>, BTreeSet<String>), StorageError> {
        let mut others = Vec::with_capacity(docs.len());
        let mut places = BTreeSet::new();
        for doc in docs {
            let (table, id) = self.names(doc)?;
            let row = if &*table == REVISIONS {
                self.copy(doc)?
            } else {
                None
            };
            let own = |row: &Object| {
                (row.get("revId").and_then(Value::as_str))
                    .is_some_and(|rev_id| rev_id.starts_with(ARCHIVE))
            };
            let kept = match row {
                Some(Copy::Row { row, .. }) if own(&row) => row,
                _ => {
                    others.push(doc);
                    continue;
                }
            };
            let removal = matches!(self.effect(doc, seq)?, Some(Effect::Deleted { .. }));
            let later = self.unstood(doc, seq)?;
            if refused {
                let row = match self.txn.doc_before(&table, &id)? {
                    Some(row) => (!later).then_some(row),
                    None if removal => Some(self.filed_since(kept)?),
                    None => None,
                };
                if let Some(mut row) = row {
                    row.remove(DISMISSED);
                    if let Some(Value::String(place)) = row.get("place") {
                        places.insert(place.clone());
                    }
                    self.show(doc, Some(row), now_ms, moved)?;
                }
            }
            if self.effects(doc)?.is_empty() {
                self.txn.clear_pending_row(&table, &id)?;
                self.txn.item_settled(&id)?;
                self.keys(&mut |keys, partition| {
                    keys.remove::<Copies>(&(partition, doc));
                    Ok(())
                })?;
            }
        }
        Ok((others, places))
    }

    /// docs/spec/storage/ids.md, Unnamed
    fn filed_since(&self, row: Object) -> Result<Object, StorageError> {
        let mut row = Value::Object(row);
        self.txn.rev_rewrite(&mut row, &mut |tables, id| {
            self.txn.local_for(tables, id, Alias::Derive)
        })?;
        match row {
            Value::Object(row) => Ok(row),
            _ => Err(unqueued()),
        }
    }

    /// docs/spec/mutations/revisions.yaml, Unwritten; docs/spec/sync/peers.yaml, Unmade
    pub(super) fn local_rows(
        &self,
        rows: &[(String, String)],
    ) -> Result<Vec<(String, String)>, StorageError> {
        let mut local = (rows.iter())
            .map(|(table, id)| {
                let local = self.txn.local_id_for_server(table, id)?;
                Ok((table.clone(), local.unwrap_or_else(|| id.clone())))
            })
            .collect::<Result<Vec<_>, StorageError>>()?;
        local.sort_unstable();
        Ok(local)
    }

    /// docs/spec/mutations/revisions.yaml, Unwritten
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn unwritten(
        &self,
        seq: CommitSeq,
        record: &Record,
        gone: &[(String, String)],
        now_ms: i64,
    ) -> Result<Vec<RetainedRevision>, StorageError> {
        let mut record = record.clone();
        self.whole(&mut record.push)?;
        let rows = self.local_rows(gone)?;
        (record.push.after_images).retain(|image| {
            let (table, id) = image.row();
            rows.binary_search_by(|(gone, row)| (gone.as_str(), row.as_str()).cmp(&(table, id)))
                .is_ok()
        });
        let failure = Failure {
            rejection: Rejection::Rejected,
            reason: None,
            data: None,
        };
        self.archive(seq, &record, (&failure, &Left::default()), now_ms)
    }

    /// docs/spec/mutations/revisions.yaml, Refused, Archive
    fn archive(
        &self,
        seq: CommitSeq,
        record: &Record,
        (failure, left): (&Failure, &Left),
        now_ms: i64,
    ) -> Result<Vec<RetainedRevision>, StorageError> {
        let push = &record.push;
        let written = Written::new(Some(push), &self.written(seq, &record.docs)?);
        let images = self.viewed(push, &written)?;
        let mut retained = Vec::new();
        for image in &images {
            let (table, id) = image.row();
            if table != REVISIONS {
                retained.extend(self.txn.archive_row_image(
                    &push.mutation_id,
                    Some(image),
                    table,
                    id,
                    now_ms,
                )?);
            }
        }
        let archive = Archive {
            mutation_id: &push.mutation_id,
            time: push.mutation_time,
            left,
            written: &written,
            refused: Some(Refused::of(failure.rejection, failure.data.as_ref())),
            whole: false,
        };
        self.txn.rev_list_archived(
            &archive,
            &Images::new(&images),
            // docs/spec/mutations/revisions.yaml, Called
            (
                &retained,
                (record.replayed.is_some())
                    .then(|| (push.function_name.clone(), push.args.clone())),
            ),
            now_ms,
        )?;
        Ok(retained)
    }

    /// docs/spec/mutations/revisions.yaml, Archive, Shown
    fn viewed(&self, push: &Push, written: &Written) -> Result<Vec<Image>, StorageError> {
        let mut rowed = Vec::new();
        for held in &push.held {
            if self.txn.room_rowed(&held.table, &held.row_id)?
                || written.framed(&held.table, &held.row_id)
            {
                rowed.push(held);
            }
        }
        let views = self.txn.held_shown(&rowed)?;
        let mut images = push.after_images.clone();
        for (held, view) in rowed.into_iter().zip(views) {
            let Some(view) = view else { continue };
            for image in &mut images {
                if let Image::Value {
                    table,
                    row_id,
                    value: Value::Object(fields),
                    ..
                } = image
                    && *table == held.table
                    && *row_id == held.row_id
                {
                    put_path(fields, &held.name, Some(view.clone()));
                }
            }
        }
        Ok(images)
    }

    /// docs/spec/sync/pages.yaml, Applied
    fn reshow(&self, docs: &[DocId], now_ms: i64, moved: &mut Moved) -> Result<(), StorageError> {
        for &doc in docs {
            if self.copy(doc)?.is_some()
                && !self.effects(doc)?.is_empty()
                && !self.unapplied(doc)?
                && !self.framed(doc)?
            {
                self.show(doc, self.advanced(doc)?, now_ms, moved)?;
            }
        }
        Ok(())
    }

    fn replicated(&self, table: &str) -> bool {
        self.txn.store().replicated_def(table).is_ok()
    }

    fn unstood(&self, doc: DocId, seq: CommitSeq) -> Result<bool, StorageError> {
        self.keys(&mut |keys, partition| {
            keys.remove::<PendingByDoc>(&(partition, doc, seq));
            Ok(())
        })?;
        self.later(doc, seq)
    }

    fn later(&self, doc: DocId, seq: CommitSeq) -> Result<bool, StorageError> {
        Ok((self.effects(doc)?.iter()).any(|&(held, _)| held > seq))
    }

    fn show(
        &self,
        doc: DocId,
        row: Option<Object>,
        now_ms: i64,
        moved: &mut Moved,
    ) -> Result<(), StorageError> {
        let (table, id) = self.names(doc)?;
        let op = match row {
            Some(_) => RowChangeOp::Write,
            None if self.txn.doc_before(&table, &id)?.is_some() => RowChangeOp::Delete,
            None => return Ok(()),
        };
        self.txn
            .adopt_accepted_row(&table, &id, row.map(Value::Object), now_ms, false)?;
        moved.insert(doc, op);
        Ok(())
    }
}
