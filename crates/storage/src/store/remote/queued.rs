use super::super::{
    AuthoritativeRow, CommitResult, MutationStatus, OriginKind, RowHead, StorageError, Txn,
    push_decode, push_record,
};
use crate::keyspace::ledger::MutationRow;
use crate::push::{Image, Push};
use crate::store::keyrings::{handles, stored};
use crate::store::outbox::{Held, Maker, Waited, Witness};
use crate::store::remote::view::missing_envelope;
use std::collections::BTreeSet;
use value::Value;

impl Txn<'_> {
    pub(in super::super) fn write_projection_head(
        &self,
        record: &AuthoritativeRow,
        local_id: &str,
        existing: Option<&RowHead>,
        current_rev_id: String,
    ) -> Result<(), StorageError> {
        let head = Self::projection_head(record, local_id, existing, current_rev_id);
        self.remote_doc_write(&head)?;
        self.origin_remote_projection_write(&head, record.row.as_ref())
    }

    pub(in super::super) fn projection_head(
        record: &AuthoritativeRow,
        local_id: &str,
        existing: Option<&RowHead>,
        current_rev_id: String,
    ) -> RowHead {
        RowHead {
            current_rev_id,
            server_base: Some(record.plain_hash.clone()),
            local_document_id: local_id.to_owned(),
            held: true,
            birth: existing.map_or(crate::types::Birth::Elsewhere, |head| head.birth),
            server_document_id: record.server_document_id.clone(),
            table: record.table.clone(),
            updated_time: record.received_time,
            logical_clock: record.clock(existing),
        }
    }

    pub(in super::super) fn write_push_envelope(
        &self,
        push: crate::types::CommitPush,
        mutation: &crate::types::CommitMutation,
        result: &CommitResult,
    ) -> Result<(), StorageError> {
        let kept = whole(&push);
        let crate::types::CommitPush {
            mutation_id,
            mut record,
            now_ms,
            author,
            reads,
            shown,
            written,
            sealed,
            seals,
            parked,
            under,
            replica,
            ..
        } = push;
        if record.mutation_id != mutation_id {
            return Err(StorageError::Unsatisfiable(
                "push envelope mutation id does not match commit".to_owned(),
            ));
        }
        record.commit_seq = result.commit_seq;
        let mutation_id = mutation_id.as_str();
        #[cfg(feature = "counters")]
        let _origin = crate::Phase::enter("origin");
        #[cfg(feature = "counters")]
        let hold = crate::Phase::enter("hold");
        // docs/spec/storage/outbox.md, Parked
        if parked {
            self.driver
                .outbox_stage(crate::outbox::Frame::Settled(mutation_id.to_owned()))?;
            self.origin_delete(OriginKind::PushLaid, mutation_id.as_bytes())?;
        }
        let bases = self.queued_hold(&mut record)?;
        #[cfg(feature = "counters")]
        drop(hold);
        // docs/spec/mutations/scheduler.yaml, Allocated
        if !record.local_schedules.is_empty() {
            let jobs = record
                .local_schedules
                .iter()
                .map(|job| self.schedule_read(job)?.ok_or_else(unscheduled))
                .collect::<Result<_, StorageError>>()?;
            self.origin_record_put(
                mutation_id.as_bytes(),
                &crate::types::Origin::PushAllocated(jobs),
            )?;
        }
        #[cfg(feature = "counters")]
        let images = crate::Phase::enter("images");
        // docs/spec/storage/outbox.md, Seals
        let seals = match under {
            crate::types::Under::Current => self.pushed_seals(&record, &sealed, seals)?,
            crate::types::Under::Claimed(_) => seals,
        };
        for (at, base) in bases {
            if let Some(frame) = self.carried_base(&record, at, base)? {
                self.driver.outbox_stage(frame)?;
            }
        }
        if parked
            || !self
                .driver
                .outbox_read(&mut |outbox| outbox.carrying(mutation_id))
        {
            self.driver.outbox_stage(self.carried(
                &record,
                (mutation, replica),
                true,
                (&sealed, &seals),
            )?)?;
        }
        #[cfg(feature = "counters")]
        drop(images);
        record.mutation_id.clear();
        let counter = record.counter;
        self.header_write(
            &self.identity_key.read(),
            result.commit_seq,
            mutation_id,
            (now_ms, counter),
        )?;
        let origins = [
            author.map(crate::types::Origin::PushAuthor),
            (!reads.is_empty()).then_some(crate::types::Origin::PushReads(reads)),
            (!shown.is_empty()).then_some(crate::types::Origin::PushShown(shown)),
            (!written.0.is_empty()).then_some(crate::types::Origin::PushWritten(written)),
            (!sealed.is_empty()).then_some(crate::types::Origin::PushSealed(sealed)),
            // docs/spec/storage/outbox.md, Seals
            (!seals.is_empty()).then_some(crate::types::Origin::PushSeals(seals)),
        ];
        for origin in origins.into_iter().flatten() {
            self.origin_record_put(mutation_id.as_bytes(), &origin)?;
        }
        self.origin_put(
            crate::types::OriginKind::PushEnvelope,
            mutation_id.as_bytes(),
            &|value| push_record(value, &record),
        )?;
        self.keep(kept, &record)
    }

    /// docs/spec/sync/push.yaml, Latest
    fn keep(
        &self,
        whole: Option<crate::types::QueuedPush>,
        record: &Push,
    ) -> Result<(), StorageError> {
        let Some(mut kept) = whole else {
            return Ok(());
        };
        kept.push.commit_seq = record.commit_seq;
        kept.push.runtime_at = record.runtime_at;
        let identity = self.identity_key.read();
        let mut kept = Some(kept);
        self.driver.keys(&mut |keys| {
            kept.take()
                .map_or(Ok(()), |kept| keys.latest_keep(&identity, kept))
        })
    }

    /// docs/spec/storage/outbox.md, Claim
    pub(in super::super) fn outbox_reclaimed(
        &self,
        id: &str,
        claim: crate::types::Claim,
    ) -> Result<(), StorageError> {
        let Some(mut call) = self.driver.outbox_read(&mut |outbox| outbox.read(id))? else {
            return Ok(());
        };
        call.outcome = match call.outcome {
            crate::outbox::Outcome::Run(_) => crate::outbox::Outcome::Run(claim),
            crate::outbox::Outcome::Answered(receipt, _) => {
                crate::outbox::Outcome::Answered(receipt, claim)
            }
            crate::outbox::Outcome::Forwarded(_)
            | crate::outbox::Outcome::Parked(_)
            | crate::outbox::Outcome::Gated { .. }
            | crate::outbox::Outcome::Refused { .. } => return Ok(()),
        };
        self.outbox_relaid(id, &call)
    }

    /// docs/spec/storage/outbox.md, Claim, Named
    fn outbox_relaid(&self, id: &str, call: &crate::outbox::Carried) -> Result<(), StorageError> {
        let inserts: Vec<(&str, &str)> = call
            .inserts
            .iter()
            .map(|(table, row)| (table.as_str(), row.as_str()))
            .collect();
        let images: Vec<std::borrow::Cow<'_, Image>> =
            call.images.iter().map(std::borrow::Cow::Borrowed).collect();
        self.driver
            .outbox_stage(crate::outbox::Frame::Settled(id.to_owned()))?;
        self.driver.outbox_stage(crate::outbox::Frame::patched(
            id.to_owned(),
            self.identity_key.read().as_ref().to_owned(),
            &call.path,
            &call.args,
            &inserts,
            &images,
            &[],
            &call.sealed,
            &call.allocated,
            &call.seals,
            &call.outcome,
        ))
    }

    /// docs/spec/storage/outbox.md, Seals; docs/spec/sync/keys.yaml, Borne
    pub(in super::super) fn queued_bore<'p>(
        &self,
        proposed: impl Iterator<Item = &'p crate::KeyringProposed>,
    ) -> Result<(), StorageError> {
        let mut user = None;
        for proposed in proposed.filter(|proposed| !proposed.owed.is_empty()) {
            if user.is_none() {
                user = Some(crate::store::identity::principal(self)?);
            }
            let Some(Some(user)) = &user else {
                return Ok(());
            };
            for seq in owing(proposed, user) {
                self.queued_keep(seq, |seals| carry(seals, proposed))?;
            }
        }
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Seals
    pub(in super::super) fn queued_owe(
        &self,
        owed: &[crate::KeyringOwed],
    ) -> Result<(), StorageError> {
        let mut pushes: std::collections::BTreeMap<i64, Vec<crate::KeyringOwed>> =
            std::collections::BTreeMap::new();
        for owed in owed.iter().filter(|owed| owed.removed && !owed.settled) {
            if let Ok(seq) = i64::try_from(owed.push) {
                let kept = crate::KeyringOwed {
                    push: 0,
                    ..owed.clone()
                };
                pushes.entry(seq).or_default().push(kept);
            }
        }
        for (seq, owed) in pushes {
            self.queued_keep(seq, |seals| {
                let kept = seals.owed.len();
                for owed in owed {
                    if !seals.owed.contains(&owed) {
                        seals.owed.push(owed);
                    }
                }
                seals.owed.len() != kept
            })?;
        }
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Seals
    fn queued_keep(
        &self,
        seq: i64,
        add: impl FnOnce(&mut crate::types::Seals) -> bool,
    ) -> Result<(), StorageError> {
        let Some(id) = self.push_after(std::ops::Bound::Excluded(seq - 1))? else {
            return Ok(());
        };
        if (self.queued_push_held(&id)?).is_none_or(|push| push.commit_seq != seq) {
            return Ok(());
        }
        let mut seals = self.queued_seals(&id)?;
        if !add(&mut seals) {
            return Ok(());
        }
        let origin = crate::types::Origin::PushSeals(seals.clone());
        self.origin_record_put(id.as_bytes(), &origin)?;
        if let Some(mut call) = self.driver.outbox_read(&mut |outbox| outbox.read(&id))? {
            call.seals = seals;
            self.outbox_relaid(&id, &call)?;
        }
        Ok(())
    }

    /// docs/spec/sync/keys.yaml, Resealed; docs/spec/storage/outbox.md, Named
    pub(in super::super) fn queued_resealed(
        &self,
        mutation_id: &str,
        swaps: &[(Vec<u8>, Vec<u8>)],
    ) -> Result<(), StorageError> {
        let Some(mut push) = self.queued_push_held(mutation_id)? else {
            return Ok(());
        };
        swapped(&mut push.args, swaps);
        if let Some(crate::types::Origin::PushSealed(mut sealed)) =
            self.queued_origin(OriginKind::PushSealed, mutation_id.as_bytes())?
        {
            for image in &mut sealed {
                let Some((_, envelope)) = swaps.iter().find(|(old, _)| *old == image.envelope)
                else {
                    continue;
                };
                for after in &mut push.after_images {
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
            self.origin_record_put(
                mutation_id.as_bytes(),
                &crate::types::Origin::PushSealed(sealed),
            )?;
        }
        if let Some(crate::types::Origin::PushWritten(mut written)) =
            self.queued_origin(OriginKind::PushWritten, mutation_id.as_bytes())?
        {
            for row in &mut written.0 {
                swapped(&mut row.set, swaps);
            }
            self.origin_record_put(
                mutation_id.as_bytes(),
                &crate::types::Origin::PushWritten(written),
            )?;
        }
        self.queued_push_held_write(mutation_id, &push)?;
        // docs/spec/storage/outbox.md, Seals
        let handed = crate::types::Seals {
            entries: Vec::new(),
            ..self.queued_seals(mutation_id)?
        };
        let mut seals = self.pushed_seals(&push, &self.queued_sealed(mutation_id)?, handed)?;
        if let Some(user) = crate::store::identity::principal(self)? {
            let mut held = crate::KeyringsHeld::default();
            let principal = self.identity_key.read();
            self.driver
                .keys(&mut |keys| keys.keyrings_unanswered(&principal, &mut held))?;
            drop(principal);
            for proposed in held.proposed.values() {
                if owing(proposed, &user).any(|seq| seq == push.commit_seq) {
                    carry(&mut seals, proposed);
                }
            }
        }
        if seals.is_empty() {
            self.origin_delete(OriginKind::PushSeals, mutation_id.as_bytes())?;
        } else {
            let origin = crate::types::Origin::PushSeals(seals.clone());
            self.origin_record_put(mutation_id.as_bytes(), &origin)?;
        }
        let Some(mut call) = self
            .driver
            .outbox_read(&mut |outbox| outbox.read(mutation_id))?
        else {
            return Ok(());
        };
        if !matches!(
            call.outcome,
            crate::outbox::Outcome::Run(_) | crate::outbox::Outcome::Answered(..)
        ) {
            return Ok(());
        }
        call.seals = seals;
        swapped(&mut call.args, swaps);
        for image in &mut call.images {
            if let Image::Value { value, .. } = image {
                swapped(value, swaps);
            }
        }
        self.outbox_relaid(mutation_id, &call)
    }

    /// docs/spec/storage/outbox.md, Call, Coded; docs/spec/fields/sealed.yaml, Image
    pub(in super::super) fn carried(
        &self,
        push: &Push,
        (mutation, replica): (
            &crate::types::CommitMutation,
            Option<crate::keyspace::replicas::ReplicaRecord>,
        ),
        based: bool,
        (sealed, seals): (&[crate::types::SealedImage], &crate::types::Seals),
    ) -> Result<crate::outbox::Frame, StorageError> {
        let args = self.hosted_value(&push.args)?;
        let replica = self.replica_held(replica)?;
        let writer = replica.writer_of(push.commit_seq);
        let claim = crate::types::Claim {
            root: replica.root,
            writer: writer.id,
            key: writer.key,
            counter: push.counter,
            clock: push.clock,
            minted: push.minted,
            time: crate::clock::millis(push.mutation_time),
        };
        let outcome = match mutation {
            crate::types::CommitMutation::Terminal {
                owner,
                mutation_id,
                result,
            } => crate::outbox::Outcome::Answered(
                crate::outbox::Receipt {
                    owner: owner.clone(),
                    mutation: mutation_id.clone(),
                    result: self.hosted_value(result)?.into_owned(),
                },
                claim,
            ),
            crate::types::CommitMutation::None => crate::outbox::Outcome::Run(claim),
        };
        let inserts: Vec<(&str, &str)> = push
            .inserts
            .iter()
            .map(|insert| (insert.table.as_str(), insert.local_id.as_str()))
            .collect();
        let minted: super::super::FxHashSet<(&str, &str)> = inserts.iter().copied().collect();
        let mut images = Vec::with_capacity(push.after_images.len());
        let mut patches = Vec::new();
        let mut placed: super::super::FxHashMap<(&str, &str), usize> =
            super::super::FxHashMap::default();
        for (at, image) in push.after_images.iter().enumerate() {
            let (table, row_id) = image.row();
            if table == crate::types::REVISIONS {
                continue;
            }
            let inserted = minted.contains(&(table, row_id));
            placed.insert((table, row_id), images.len());
            if based && !inserted && matches!(image, Image::Value { .. }) {
                let unset = push
                    .unset
                    .iter()
                    .find(|unset| usize::try_from(unset.image) == Ok(at))
                    .map_or_else(Vec::new, |unset| unset.fields.clone());
                patches.resize(images.len(), None);
                patches.push(Some(crate::outbox::Patch {
                    key: row_id.to_owned(),
                    unset,
                }));
            }
            let hosted = if inserted {
                None
            } else {
                let identity = self.identity_key.read();
                self.driver
                    .keys(&mut |keys| keys.id_mapping_content(&identity, table, row_id))?
                    .and_then(crate::types::IdMappingContent::into_convex_id)
            };
            let walked =
                matches!(image, Image::Value { .. }) && self.store().runtime(table)?.walk.is_some();
            if hosted.is_none() && !walked {
                images.push(std::borrow::Cow::Borrowed(image));
                continue;
            }
            let mut image = image.clone();
            match &mut image {
                Image::Value { row_id, value, .. } => {
                    self.hosted_bind(table, value)?;
                    if let Some(hosted) = hosted {
                        *row_id = hosted;
                    }
                }
                Image::Deleted { row_id, .. } => {
                    if let Some(hosted) = hosted {
                        *row_id = hosted;
                    }
                }
            }
            images.push(std::borrow::Cow::Owned(image));
        }
        let sealed = laid(sealed, &placed);
        Ok(crate::outbox::Frame::patched(
            push.mutation_id.clone(),
            self.identity_key.read().as_ref().to_owned(),
            &push.function_name,
            &args,
            &inserts,
            &images,
            &patches,
            &sealed,
            &self.allocated(push)?,
            seals,
            &outcome,
        ))
    }

    /// docs/spec/storage/outbox.md, Coded; docs/spec/mutations/scheduler.yaml, Allocated
    fn allocated(&self, push: &Push) -> Result<crate::outbox::Allocated, StorageError> {
        Ok(crate::outbox::Allocated {
            uploads: push.uploads,
            schedules: self
                .queued_allocated(push)?
                .into_iter()
                .map(|mut job| {
                    job.args = self.hosted_value(&job.args)?.into_owned();
                    Ok(job)
                })
                .collect::<Result<_, StorageError>>()?,
        })
    }

    /// docs/spec/storage/outbox.md, Base
    fn carried_base(
        &self,
        push: &Push,
        at: usize,
        mut base: value::Value,
    ) -> Result<Option<crate::outbox::Frame>, StorageError> {
        let Some(Image::Value { table, row_id, .. }) = push.after_images.get(at) else {
            return Ok(None);
        };
        if table == crate::types::REVISIONS {
            return Ok(None);
        }
        self.hosted_bind(table, &mut base)?;
        Ok(Some(crate::outbox::Frame::based(
            self.identity_key.read().as_ref(),
            table,
            row_id,
            &base,
        )))
    }

    fn hosted_value<'v>(
        &self,
        value: &'v value::Value,
    ) -> Result<std::borrow::Cow<'v, value::Value>, StorageError> {
        let hosted = self.hosted_names(value)?;
        if hosted.is_empty() {
            return Ok(std::borrow::Cow::Borrowed(value));
        }
        let mut value = value.clone();
        value.rename(&|text| hosted.get(text).cloned());
        Ok(std::borrow::Cow::Owned(value))
    }

    /// docs/spec/mutations/online.yaml, Offline
    pub(in super::super) fn forward_queue(
        &self,
        mutation_id: &str,
        (path, args): (&str, &value::Value),
        outcome: &crate::outbox::Outcome,
    ) -> Result<(), StorageError> {
        let partition = self.identity_key.read();
        self.waiting_queue(&partition, mutation_id, (path, args), outcome)
    }

    /// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/outbox.md, Parked
    pub(in super::super) fn regate(
        &self,
        mutation_id: &str,
        call: (&str, &value::Value),
        gated: &crate::outbox::Outcome,
    ) -> Result<(), StorageError> {
        let from = self
            .driver
            .outbox_read(&mut |outbox| outbox.identity(mutation_id))?;
        self.driver
            .outbox_stage(crate::outbox::Frame::Settled(mutation_id.to_owned()))?;
        self.forward_queue(mutation_id, call, gated)?;
        // docs/spec/storage/outbox.md, Crossed
        let Some(from) = from else {
            return Ok(());
        };
        if let Some(waited) = self.laid_read(&from, mutation_id)? {
            self.laid_delete(&from, mutation_id)?;
            self.laid_write(mutation_id, waited)?;
        }
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Parked
    pub(in super::super) fn put_back(
        &self,
        identity: &str,
        skipped: &dyn Fn(&str) -> bool,
    ) -> Result<Vec<(String, bool)>, StorageError> {
        let mut calls = self
            .driver
            .outbox_read(&mut |outbox| outbox.put_back(identity))?;
        calls.retain(|(id, _)| !skipped(id));
        for (id, strayed) in &calls {
            if *strayed
                && let Some(call) = self.driver.outbox_read(&mut |outbox| outbox.read(id))?
            {
                self.regate(id, (&call.path, &call.args), &call.outcome)?;
            }
        }
        Ok(calls)
    }

    /// docs/spec/storage/outbox.md, Coded, Refused
    fn waiting_queue(
        &self,
        partition: &str,
        mutation_id: &str,
        (path, args): (&str, &value::Value),
        outcome: &crate::outbox::Outcome,
    ) -> Result<(), StorageError> {
        let args = self.hosted_value(args)?;
        self.driver.outbox_stage(crate::outbox::Frame::patched(
            mutation_id.to_owned(),
            partition.to_owned(),
            path,
            &args,
            &[],
            &[],
            &[],
            &[],
            &crate::outbox::Allocated::default(),
            &crate::types::Seals::default(),
            outcome,
        ))
    }

    /// docs/spec/mutations/online.yaml, Offline; docs/spec/fields/base.yaml, Restart
    pub(in super::super) fn forward_read(
        &self,
        identity: &str,
        mutation_id: &str,
    ) -> Result<Option<(crate::types::Forwarded, Witness)>, StorageError> {
        let Some(crate::types::Origin::PushForwarded(forwarded)) =
            self.queued_origin(OriginKind::PushForwarded, mutation_id.as_bytes())?
        else {
            return Ok(None);
        };
        let witness = self
            .laid_read(identity, mutation_id)?
            .map_or(Witness::Uncrossed, |laid| laid.witness);
        Ok(Some((forwarded, witness)))
    }

    /// docs/spec/storage/outbox.md, Late
    pub(in super::super) fn forward_next(
        &self,
        mutation_id: &str,
        replica: crate::types::Replica,
    ) -> Result<Option<u64>, StorageError> {
        let Some(crate::types::Origin::PushForwarded(crate::types::Forwarded { barrier })) =
            self.queued_origin(OriginKind::PushForwarded, mutation_id.as_bytes())?
        else {
            return Err(StorageError::Invariant(
                "a forwarded call goes with no barrier kept beside it".to_owned(),
            ));
        };
        let held = self.replica_record()?;
        let identity = self.identity_key.read();
        let next = self.driver.keys(&mut |keys| {
            let Some((commit_seq, _)) = keys.remote_past(&identity, barrier)? else {
                return Ok(None);
            };
            let header = keys.remote_read(&identity, commit_seq)?;
            Ok(header.map(|header| (commit_seq, header.counter)))
        })?;
        Ok(match next {
            Some((commit_seq, counter)) if held.writer_of(commit_seq) == replica => Some(counter),
            None if held.replica() == replica => Some(self.fields_replica()?.next),
            _ => None,
        })
    }

    /// docs/spec/storage/outbox.md, Reconcile
    pub(in super::super) fn queued_laid(&self, queued: &[String]) -> Result<(), StorageError> {
        for id in queued {
            if self.driver.outbox_read(&mut |outbox| outbox.holds(id))? {
                continue;
            }
            if let Some(push) = self.queued_push(id)? {
                self.driver.outbox_stage(self.carried(
                    &push,
                    (&crate::types::CommitMutation::None, None),
                    false,
                    (&self.queued_sealed(id)?, &self.queued_seals(id)?),
                )?)?;
            }
        }
        Ok(())
    }

    /// docs/spec/mutations/revisions.yaml, Called; docs/spec/storage/outbox.md, Refused
    pub(in super::super) fn made_refused(
        &self,
        maker: &Maker,
        (mutation_id, (path, args)): (&str, (&str, value::Value)),
        (code, failure): (&str, &value::Value),
    ) -> Result<Vec<crate::types::RowKey>, StorageError> {
        let (partition, args, unread) = match maker {
            Maker::Held(partition) => (partition, args, false),
            Maker::Unnamed(partition) => (partition, args, true),
            // docs/spec/storage/outbox.md, Refused
            Maker::Unheld {
                account,
                signed_out,
            } => {
                self.waiting_queue(
                    &crate::outbox::signed_in(account),
                    mutation_id,
                    (path, &args),
                    &crate::outbox::Outcome::Refused {
                        code: code.to_owned(),
                        failure: failure.clone(),
                    },
                )?;
                (signed_out, value::Value::Null, true)
            }
        };
        let call = (mutation_id, (path, args));
        self.called_under(partition, call, (code, failure), unread)
            .map(|kept| kept.rows)
    }

    /// docs/spec/mutations/revisions.yaml, Called; docs/spec/storage/outbox.md, Refused
    pub(in super::super) fn refused_file(&self) -> Result<Vec<crate::types::RowKey>, StorageError> {
        let mut kept = Vec::new();
        let (standing, state) = crate::store::identity::state(self)?;
        let Some(account) = state.and_then(|state| state.account()) else {
            return Ok(kept);
        };
        for id in self
            .driver
            .outbox_read(&mut |outbox| outbox.ids(&crate::outbox::signed_in(&account)))?
        {
            let Some(call) = self.driver.outbox_read(&mut |outbox| outbox.read(&id))? else {
                continue;
            };
            let crate::outbox::Outcome::Refused { code, failure } = &call.outcome else {
                return Err(StorageError::corrupt(
                    "a refused call",
                    format!("call {id} lies under a sign-in but is not refused"),
                ));
            };
            let filed = self.called_under(
                &standing,
                (&id, (&call.path, call.args)),
                (code, failure),
                false,
            )?;
            kept.extend(filed.rows);
            self.driver
                .outbox_stage(crate::outbox::Frame::Settled(id))?;
        }
        Ok(kept)
    }

    /// docs/spec/mutations/revisions.yaml, Called; docs/spec/runtime/tabs.yaml, Receipt
    pub(in super::super) fn forward_refused(
        &self,
        mutation_id: &str,
        error: &str,
        (held, signed_out): (&Held, &str),
    ) -> Result<Option<(Maker, crate::outbox::Carried)>, StorageError> {
        let Some(call) = self
            .driver
            .outbox_read(&mut |outbox| outbox.read(mutation_id))?
        else {
            return Ok(None);
        };
        if let Some((mutation, owner)) = call.outcome.waiting() {
            // docs/spec/runtime/tabs.yaml, Receipt
            let forwarded = matches!(call.outcome, crate::outbox::Outcome::Forwarded(_));
            match self
                .mutation_record(owner, mutation)?
                .map(|held| held.status)
            {
                Some(MutationStatus::Committed) => return Ok(None),
                Some(MutationStatus::Failed) if !forwarded => return Ok(None),
                Some(MutationStatus::Failed) => {}
                Some(MutationStatus::Sent) | None => {
                    let selector = &self.store().selector_key;
                    let failed = MutationRow {
                        status: MutationStatus::Failed,
                        result: None,
                        error: Some(error),
                    };
                    self.driver.keys(&mut |keys| {
                        keys.mutation_write(selector, owner, mutation, &failed)
                    })?;
                }
            }
        }
        // docs/spec/mutations/revisions.yaml, Called
        let maker = match &call.outcome {
            crate::outbox::Outcome::Gated { account: None, .. } => {
                Some(Maker::Unnamed(signed_out.to_owned()))
            }
            crate::outbox::Outcome::Gated {
                account: Some(account),
                ..
            } => Some(held.get(account).map_or_else(
                || Maker::Unheld {
                    account: account.clone(),
                    signed_out: signed_out.to_owned(),
                },
                |partition| Maker::Held(partition.clone()),
            )),
            _ => self
                .driver
                .outbox_read(&mut |outbox| outbox.identity(mutation_id))?
                .map(Maker::Held),
        };
        Ok(maker.map(|maker| (maker, call)))
    }

    /// docs/spec/storage/outbox.md, Rejected; docs/spec/mutations/revisions.yaml, Called
    pub(in super::super) fn replay_called(
        &self,
        mutation_id: &str,
    ) -> Result<Option<crate::outbox::Carried>, StorageError> {
        self.driver
            .outbox_read(&mut |outbox| outbox.read(mutation_id))
    }

    /// docs/spec/mutations/revisions.yaml, Called
    pub(in super::super) fn called_bound(
        &self,
        (mutation_id, call): (&str, crate::outbox::Carried),
        refused: (&str, &value::Value),
    ) -> Result<Option<CommitResult>, StorageError> {
        match self
            .driver
            .outbox_read(&mut |outbox| outbox.identity(mutation_id))?
        {
            Some(identity) => self
                .called_under(
                    &identity,
                    (mutation_id, (&call.path, call.args)),
                    refused,
                    false,
                )
                .map(Some),
            None => Ok(None),
        }
    }

    /// docs/spec/mutations/revisions.yaml, Called
    pub(in super::super) fn called_under(
        &self,
        partition: &str,
        (mutation_id, call): (&str, (&str, value::Value)),
        refused: (&str, &value::Value),
        unread: bool,
    ) -> Result<CommitResult, StorageError> {
        let standing = self.identity_key.read();
        self.identity_key.write(partition.into());
        let called = self.rev_called(mutation_id, call, refused, unread);
        self.identity_key.write(standing);
        called
    }

    /// docs/spec/mutations/online.yaml, Offline
    pub(in super::super) fn forward_settle(&self, mutation_id: &str) -> Result<(), StorageError> {
        self.driver
            .outbox_stage(crate::outbox::Frame::Settled(mutation_id.to_owned()))?;
        self.origin_delete(OriginKind::PushForwarded, mutation_id.as_bytes())?;
        self.origin_delete(OriginKind::PushLaid, mutation_id.as_bytes())
    }

    /// docs/spec/storage/outbox.md, Crossed
    pub(in super::super) fn laid_read(
        &self,
        identity: &str,
        mutation_id: &str,
    ) -> Result<Option<Waited>, StorageError> {
        match self.identity_origin(identity, OriginKind::PushLaid, mutation_id.as_bytes())? {
            Some(crate::types::Origin::PushLaid(waited)) => Ok(Some(waited)),
            _ => Ok(None),
        }
    }

    /// docs/spec/storage/outbox.md, Crossed
    pub(in super::super) fn laid_write(
        &self,
        mutation_id: &str,
        waited: Waited,
    ) -> Result<(), StorageError> {
        self.origin_record_put(
            mutation_id.as_bytes(),
            &crate::types::Origin::PushLaid(waited),
        )
    }

    /// docs/spec/storage/outbox.md, Crossed
    pub(in super::super) fn laid_carry(
        &self,
        identity: &str,
        mutation_id: &str,
    ) -> Result<Waited, StorageError> {
        if let Some(waited) = self.laid_read(identity, mutation_id)? {
            return Ok(waited);
        }
        self.laid_write(mutation_id, Waited::LOST)?;
        Ok(Waited::LOST)
    }

    /// docs/spec/storage/outbox.md, Crossed
    pub(in super::super) fn laid_delete(
        &self,
        identity: &str,
        mutation_id: &str,
    ) -> Result<(), StorageError> {
        let kind = OriginKind::PushLaid as i64;
        self.driver.keys(&mut |keys| {
            keys.origin_delete(keys.generation, identity, kind, mutation_id.as_bytes())?;
            Ok(())
        })
    }

    /// docs/spec/storage/outbox.md, Crossed; docs/spec/sync/auth/partitions.yaml, Clear
    pub(in super::super) fn laid_clear(&self, identity: &str) -> Result<(), StorageError> {
        for id in self
            .driver
            .outbox_read(&mut |outbox| outbox.ids(identity))?
        {
            let laid = self.laid_read(identity, &id)?;
            if laid.is_some_and(|laid| !laid.witness.crossed()) {
                self.laid_delete(identity, &id)?;
            }
        }
        Ok(())
    }

    pub(in super::super) fn queued_push_held_write(
        &self,
        mutation_id: &str,
        push: &Push,
    ) -> Result<(), StorageError> {
        let mut held = push.clone();
        held.mutation_id.clear();
        self.origin_put(
            crate::types::OriginKind::PushEnvelope,
            mutation_id.as_bytes(),
            &|value| push_record(value, &held),
        )
    }

    pub(in super::super) fn queued_push_moved(
        &self,
        mutation_id: &str,
        push: &Push,
    ) -> Result<(), StorageError> {
        self.queued_push_held_write(mutation_id, push)?;
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.remote_counted(&identity, push.commit_seq, push.counter))
    }

    pub(in super::super) fn queued_push(
        &self,
        mutation_id: &str,
    ) -> Result<Option<Push>, StorageError> {
        self.queued_push_held(mutation_id)?
            .map(|push| self.queued_reread(push))
            .transpose()
    }

    /// docs/spec/sync/push.yaml, Queued
    pub(in super::super) fn queued_reread(&self, mut push: Push) -> Result<Push, StorageError> {
        let identity = self.identity_key.read();
        self.queued_read(self.driver.generation(), &identity, &mut push)?;
        Ok(push)
    }

    pub(in super::super) fn queued_push_whole(
        &self,
        mutation_id: &str,
        record: &[u8],
    ) -> Result<Push, StorageError> {
        let mut push = push_decode(mutation_id, record)?;
        let identity = self.identity_key.read();
        self.queued_whole(self.driver.generation(), &identity, &mut push)?;
        Ok(push)
    }

    /// docs/spec/storage/outbox.md, Rejected
    pub(in super::super) fn queued_pushed(
        &self,
        mutation_id: &str,
        record: &[u8],
    ) -> Result<Push, StorageError> {
        let mut push = self.queued_push_whole(mutation_id, record)?;
        if self.queued_replayed(mutation_id)?.is_some() {
            push.after_images = self.replayed_images(push.after_images)?;
        }
        Ok(push)
    }

    pub(in super::super) fn queued_record(
        &self,
        mutation_id: &str,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        let identity = self.identity_key.read();
        let mut record = None;
        self.driver.keys(&mut |keys| {
            keys.origin_payload(
                &identity,
                OriginKind::PushEnvelope as i64,
                mutation_id.as_bytes(),
                &mut |bytes| {
                    record = Some(bytes.to_vec());
                    Ok(())
                },
            )
        })?;
        Ok(record)
    }

    /// docs/spec/storage/layout.md, `OriginLog`
    pub(in super::super) fn queued_records(
        &self,
        mutation_id: &str,
    ) -> Result<QueuedRecords, StorageError> {
        let identity = self.identity_key.read();
        let mut records = QueuedRecords::default();
        let mut rooms_framed = Vec::new();
        self.driver.keys(&mut |keys| {
            keys.origin_push(
                keys.generation,
                &identity,
                mutation_id,
                &mut |kind, payload| {
                    match OriginKind::decode(kind)? {
                        OriginKind::PushEnvelope => {
                            let bytes = crate::keyspace::record::Values::new(payload).bytes()?;
                            records.push = Some(push_decode(mutation_id, bytes)?);
                        }
                        OriginKind::PushReads => {
                            if let crate::types::Origin::PushReads(rows) =
                                crate::types::Origin::decode(kind, payload)?
                            {
                                records.reads = rows;
                            }
                        }
                        OriginKind::PushShown => {
                            if let crate::types::Origin::PushShown(rows) =
                                crate::types::Origin::decode(kind, payload)?
                            {
                                records.shown = rows;
                            }
                        }
                        OriginKind::PushRooms => {
                            if let crate::types::Origin::PushRooms(rooms) =
                                crate::types::Origin::decode(kind, payload)?
                            {
                                rooms_framed = rooms;
                            }
                        }
                        OriginKind::PushSealed => {
                            if let crate::types::Origin::PushSealed(sealed) =
                                crate::types::Origin::decode(kind, payload)?
                            {
                                records.sealed = sealed;
                            }
                        }
                        OriginKind::PushReplayed => records.crossed = true,
                        _ => {}
                    }
                    Ok(())
                },
            )
        })?;
        drop(identity);
        records.frames = self.queued_roomed(mutation_id, &rooms_framed)?;
        Ok(records)
    }

    /// docs/spec/sync/peers.yaml, Headed
    pub(in super::super) fn queued_frames(
        &self,
        mutation_id: &str,
    ) -> Result<Vec<crate::room::Pushed>, StorageError> {
        match self.queued_origin(OriginKind::PushRooms, mutation_id.as_bytes())? {
            Some(crate::types::Origin::PushRooms(rooms)) => self.queued_roomed(mutation_id, &rooms),
            _ => Ok(Vec::new()),
        }
    }

    /// docs/spec/storage/layout.md, `OriginLog`
    fn queued_roomed(
        &self,
        mutation_id: &str,
        rooms: &[String],
    ) -> Result<Vec<crate::room::Pushed>, StorageError> {
        let mut frames = Vec::new();
        for room in rooms {
            #[cfg(feature = "counters")]
            crate::Walked::named();
            let key = crate::keyspace::origin::framed_key(room, mutation_id.as_bytes());
            match self.queued_origin(OriginKind::PushFrames, &key)? {
                Some(crate::types::Origin::PushFrames(held)) => frames.extend(roomed(room, held)?),
                _ => return Err(unroomed(room)),
            }
        }
        Ok(frames)
    }

    /// docs/spec/sync/peers.yaml, Headed
    pub(in super::super) fn queued_framed_put(
        &self,
        mutation_id: &[u8],
        frames: Vec<crate::room::Pushed>,
    ) -> Result<(), StorageError> {
        let mut roomed: std::collections::BTreeMap<String, Vec<crate::room::Pushed>> =
            std::collections::BTreeMap::new();
        for frame in frames {
            roomed.entry(frame.room.clone()).or_default().push(frame);
        }
        let rooms = roomed.keys().cloned().collect();
        for (room, framed) in roomed {
            self.origin_record_put(
                &crate::keyspace::origin::framed_key(&room, mutation_id),
                &crate::types::Origin::PushFrames(framed),
            )?;
        }
        self.origin_record_put(mutation_id, &crate::types::Origin::PushRooms(rooms))
    }

    /// docs/spec/sync/peers.yaml, Released, Superseded
    pub(in super::super) fn queued_framed(
        &self,
        room: &str,
    ) -> Result<Vec<(String, Vec<crate::room::Pushed>)>, StorageError> {
        let identity = self.identity_key.read();
        let mut framed = Vec::new();
        self.driver.keys(&mut |keys| {
            keys.origin_room(
                keys.generation,
                &identity,
                room,
                &mut |mutation_id, payload| {
                    let mutation_id = String::from_utf8(mutation_id).map_err(|_| {
                        StorageError::corrupt(
                            "a push's frames",
                            "its mutation id is not UTF-8".to_owned(),
                        )
                    })?;
                    if let crate::types::Origin::PushFrames(frames) =
                        crate::types::Origin::decode(OriginKind::PushFrames as i64, payload)?
                    {
                        framed.push((mutation_id, roomed(room, frames)?));
                    }
                    Ok(())
                },
            )
        })?;
        Ok(framed)
    }

    /// docs/spec/sync/peers.yaml, Departed
    pub(in super::super) fn queued_sealed(
        &self,
        mutation_id: &str,
    ) -> Result<Vec<crate::types::SealedImage>, StorageError> {
        match self.queued_origin(OriginKind::PushSealed, mutation_id.as_bytes())? {
            Some(crate::types::Origin::PushSealed(sealed)) => Ok(sealed),
            _ => Ok(Vec::new()),
        }
    }

    /// docs/spec/sync/keys.yaml, Withheld
    pub(crate) fn pushed_handles(
        &self,
        push: &Push,
        sealed: &[crate::types::SealedImage],
    ) -> Result<BTreeSet<[u8; seal::HANDLE]>, StorageError> {
        let mut heads = Vec::new();
        for file in pushed_files(push) {
            let hosted = match value::RowId::decode(&file) {
                Some(row) => self.id_resolve("_storage", row)?.hosted(),
                None => None,
            };
            heads.extend(self.file_sealed_head(hosted.as_deref().unwrap_or(&file))?);
        }
        Ok(handles(&push.args, sealed, &heads))
    }

    /// docs/spec/storage/outbox.md, Seals
    fn pushed_seals(
        &self,
        push: &Push,
        sealed: &[crate::types::SealedImage],
        mut seals: crate::types::Seals,
    ) -> Result<crate::types::Seals, StorageError> {
        // docs/spec/principles.yaml, Cost
        if handles(&push.args, sealed, &[]).is_empty() && pushed_files(push).is_empty() {
            return Ok(seals);
        }
        let principal = self.identity_key.read();
        if !self
            .driver
            .keys(&mut |keys| keys.keyrings_unsent_any(&principal))?
        {
            return Ok(seals);
        }
        let handles = self
            .pushed_handles(push, sealed)?
            .iter()
            .map(|handle| value::Hex::encode(handle))
            .collect();
        let entries = self
            .driver
            .keys(&mut |keys| keys.keyrings_seals(&principal, &handles))?;
        seals.entries.extend(entries);
        Ok(seals)
    }

    /// docs/spec/storage/outbox.md, Seals
    pub(crate) fn queued_seals(
        &self,
        mutation_id: &str,
    ) -> Result<crate::types::Seals, StorageError> {
        match self.queued_origin(OriginKind::PushSeals, mutation_id.as_bytes())? {
            Some(crate::types::Origin::PushSeals(seals)) => Ok(seals),
            _ => Ok(crate::types::Seals::default()),
        }
    }

    /// docs/spec/mutations/scheduler.yaml, Allocated
    fn queued_allocated(
        &self,
        push: &Push,
    ) -> Result<Vec<crate::types::ScheduledJob>, StorageError> {
        if push.local_schedules.is_empty() {
            return Ok(Vec::new());
        }
        match self.queued_origin(OriginKind::PushAllocated, push.mutation_id.as_bytes())? {
            Some(crate::types::Origin::PushAllocated(jobs))
                if jobs.len() == push.local_schedules.len() =>
            {
                Ok(jobs)
            }
            _ => Err(unscheduled()),
        }
    }

    /// docs/spec/storage/layout.md, `OriginPayloads`
    pub(in super::super) fn queued_origin(
        &self,
        kind: OriginKind,
        record_key: &[u8],
    ) -> Result<Option<crate::types::Origin>, StorageError> {
        self.identity_origin(&self.identity_key.read(), kind, record_key)
    }

    fn identity_origin(
        &self,
        identity: &str,
        kind: OriginKind,
        record_key: &[u8],
    ) -> Result<Option<crate::types::Origin>, StorageError> {
        self.driver
            .keys(&mut |keys| keys.origin_read(keys.generation, identity, kind as i64, record_key))?
            .map(|record| crate::types::Origin::decode(record.kind, &record.payload))
            .transpose()
    }

    /// docs/spec/sync/peers.yaml, Effects
    pub(in super::super) fn queued_written(
        &self,
        mutation_id: &str,
    ) -> Result<Option<crate::types::Writes>, StorageError> {
        match self.queued_origin(OriginKind::PushWritten, mutation_id.as_bytes())? {
            Some(crate::types::Origin::PushWritten(written)) => Ok(Some(written)),
            _ => Ok(None),
        }
    }

    /// docs/spec/storage/outbox.md, Rejected
    pub(in super::super) fn queued_replayed(
        &self,
        mutation_id: &str,
    ) -> Result<Option<crate::Quotes>, StorageError> {
        match self.queued_origin(OriginKind::PushReplayed, mutation_id.as_bytes())? {
            Some(crate::types::Origin::PushReplayed(quotes)) => Ok(Some(quotes)),
            _ => Ok(None),
        }
    }

    /// docs/spec/storage/outbox.md, Hidden
    pub(in super::super) fn queued_hidden<'a>(
        &self,
        queued: &'a [String],
    ) -> Result<Vec<&'a str>, StorageError> {
        let mut hidden = Vec::new();
        for id in queued {
            if self.queued_replayed(id)?.is_some() {
                hidden.push(id.as_str());
            }
        }
        Ok(hidden)
    }

    pub(in super::super) fn queued_push_stands(
        &self,
        mutation_id: &str,
    ) -> Result<bool, StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            let mut stands = |kind: OriginKind| {
                let kind = kind as i64;
                keys.origin_payload(&identity, kind, mutation_id.as_bytes(), &mut |_| Ok(()))
            };
            Ok(stands(OriginKind::PushEnvelope)? || stands(OriginKind::PushCut)?)
        })
    }

    /// docs/spec/storage/migration.md, Policy
    pub(in super::super) fn queued_uncut(
        &self,
        mutation_id: &str,
    ) -> Result<Option<Push>, StorageError> {
        match self.queued_push_held(mutation_id)? {
            Some(push) => Ok(Some(push)),
            None if self.queued_push_stands(mutation_id)? => Ok(None),
            None => Err(missing_envelope()),
        }
    }

    pub(in super::super) fn queued_push_held(
        &self,
        mutation_id: &str,
    ) -> Result<Option<Push>, StorageError> {
        let identity = self.identity_key.read();
        let mut push = None;
        self.driver.keys(&mut |keys| {
            keys.origin_payload(
                &identity,
                OriginKind::PushEnvelope as i64,
                mutation_id.as_bytes(),
                &mut |bytes| {
                    push = Some(push_decode(mutation_id, bytes)?);
                    Ok(())
                },
            )
        })?;
        Ok(push)
    }
}

/// docs/spec/sync/push.yaml, Latest
fn whole(push: &crate::types::CommitPush) -> Option<crate::types::QueuedPush> {
    (!push.parked && matches!(push.under, crate::types::Under::Current)).then(|| {
        crate::types::QueuedPush {
            push: push.record.clone(),
            reads: push.reads.clone(),
            shown: push.shown.clone(),
            unfolded: Vec::new(),
            frames: Vec::new(),
            sealed: push.sealed.clone(),
            crossed: false,
        }
    })
}

/// docs/spec/storage/outbox.md, Seals
fn owing<'a>(
    proposed: &'a crate::KeyringProposed,
    user: &'a str,
) -> impl Iterator<Item = i64> + 'a {
    (proposed.owed.iter())
        .filter(move |owed| !owed.removed && owed.user == user)
        .filter_map(|owed| i64::try_from(owed.push).ok())
}

/// docs/spec/storage/outbox.md, Seals
fn carry(seals: &mut crate::types::Seals, proposed: &crate::KeyringProposed) -> bool {
    if seals
        .entries
        .iter()
        .any(|entry| entry.root == proposed.root)
    {
        return false;
    }
    let calls = proposed.staged.iter().chain([&proposed.append]);
    seals
        .entries
        .extend(calls.map(|bytes| crate::types::SealEntry {
            root: proposed.root,
            bytes: bytes.clone(),
        }));
    true
}

/// docs/spec/storage/outbox.md, Coded; docs/spec/fields/sealed.yaml, Image
fn laid(
    sealed: &[crate::types::SealedImage],
    placed: &super::super::FxHashMap<(&str, &str), usize>,
) -> Vec<crate::outbox::Sealed> {
    sealed
        .iter()
        .filter_map(|image| {
            Some(crate::outbox::Sealed {
                image: *placed.get(&(image.table.as_str(), image.row.as_str()))?,
                field: image.field.clone(),
                reads: image.reads.clone(),
            })
        })
        .collect()
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unscheduled() -> StorageError {
    StorageError::Invariant(
        "a queued call names a scheduled job its store does not hold".to_owned(),
    )
}

/// docs/spec/storage/layout.md, `OriginLog`
fn roomed(
    room: &str,
    frames: Vec<crate::room::Pushed>,
) -> Result<Vec<crate::room::Pushed>, StorageError> {
    if frames.is_empty() || frames.iter().any(|frame| frame.room != room) {
        return Err(unroomed(room));
    }
    Ok(frames)
}

/// docs/spec/storage/layout.md, `OriginLog`
#[cold]
#[optimize(size)]
#[inline(never)]
fn unroomed(room: &str) -> StorageError {
    StorageError::corrupt(
        "a push's frames",
        format!(
            "the push's frames record of room {room} holds none of its frames or another room's"
        ),
    )
}

/// docs/spec/storage/layout.md, `OriginLog`
#[derive(Default)]
pub(in super::super) struct QueuedRecords {
    pub(in super::super) push: Option<Push>,
    pub(in super::super) reads: Vec<(String, String)>,
    pub(in super::super) shown: Vec<(String, String)>,
    pub(in super::super) frames: Vec<crate::room::Pushed>,
    pub(in super::super) sealed: Vec<crate::types::SealedImage>,
    pub(in super::super) crossed: bool,
}

/// docs/spec/sync/keys.yaml, Resealed
fn swapped(value: &mut Value, swaps: &[(Vec<u8>, Vec<u8>)]) {
    match value {
        Value::Bytes(bytes) => {
            if let Some((_, envelope)) = swaps.iter().find(|(old, _)| old == bytes) {
                bytes.clone_from(envelope);
            }
        }
        Value::Object(fields) => {
            for field in fields.values_mut() {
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

/// docs/spec/sync/keys.yaml, Withheld
fn pushed_files(push: &Push) -> BTreeSet<String> {
    let values = push.after_images.iter().filter_map(|image| match image {
        Image::Value { value, .. } => Some(value),
        Image::Deleted { .. } => None,
    });
    stored(std::iter::once(&push.args).chain(values))
}
