use super::super::{CommitResult, MutationStatus, OriginKind, StorageError, Txn};
use crate::keyspace::ledger::MutationRow;
use crate::push::{Image, Push};
use crate::store::keyrings::{handles, stored};
use crate::store::outbox::{Held, Maker, Waited};
use crate::types::write::Uncommitted;
use std::collections::BTreeSet;

impl Txn<'_> {
    /// docs/spec/storage/outbox.md, Call, Coded; docs/spec/fields/sealed.yaml, Image
    pub(in super::super) fn carried(
        &self,
        push: &Push,
        (mutation, replica): (
            &crate::types::CommitMutation,
            Option<crate::keyspace::replicas::ReplicaRecord>,
        ),
        based: bool,
        (sealed, seals, allocated): (
            &[crate::types::SealedImage],
            &crate::types::Seals,
            &[crate::types::ScheduledJob],
        ),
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
            &self.allocated(push.uploads, allocated)?,
            seals,
            &outcome,
        ))
    }

    /// docs/spec/storage/outbox.md, Coded; docs/spec/mutations/scheduler.yaml, Allocated
    fn allocated(
        &self,
        uploads: u32,
        jobs: &[crate::types::ScheduledJob],
    ) -> Result<crate::outbox::Allocated, StorageError> {
        Ok(crate::outbox::Allocated {
            uploads,
            schedules: jobs
                .iter()
                .map(|job| {
                    let mut job = job.clone();
                    job.args = self.hosted_value(&job.args)?.into_owned();
                    Ok(job)
                })
                .collect::<Result<_, StorageError>>()?,
        })
    }

    /// docs/spec/storage/outbox.md, Base
    pub(in super::super) fn carried_base(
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
        if let Some(call) = self.writes().uncommitted(&from, mutation_id)? {
            self.writes().uncommitted_remove(&from, mutation_id)?;
            self.writes()
                .uncommitted_put(&self.identity_key.read(), mutation_id, call)?;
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

    /// docs/spec/storage/outbox.md, Late
    pub(in super::super) fn forward_next(
        &self,
        mutation_id: &str,
        replica: crate::types::Replica,
    ) -> Result<Option<u64>, StorageError> {
        let Some(Uncommitted::Forwarded { .. }) = self
            .writes()
            .uncommitted(&self.identity_key.read(), mutation_id)?
        else {
            return Err(StorageError::Invariant(
                "a forwarded call goes with no barrier kept beside it".to_owned(),
            ));
        };
        let held = self.replica_record()?;
        Ok(if held.replica() == replica {
            Some(self.fields_replica()?.next)
        } else {
            None
        })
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
            .map(|kept| kept.changed.row_keys().collect())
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
            kept.extend(filed.changed.row_keys());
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
        self.writes()
            .uncommitted_remove(&self.identity_key.read(), mutation_id)
    }

    /// docs/spec/storage/outbox.md, Crossed
    pub(in super::super) fn laid_carry(
        &self,
        identity: &str,
        mutation_id: &str,
    ) -> Result<Waited, StorageError> {
        if let Some(Uncommitted::Parked { laid }) =
            self.writes().uncommitted(identity, mutation_id)?
        {
            return Ok(laid);
        }
        let laid = Uncommitted::Parked { laid: Waited::LOST };
        self.writes().uncommitted_put(identity, mutation_id, laid)?;
        Ok(Waited::LOST)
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
    pub(in super::super) fn pushed_seals(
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
        match self.writes().queued(mutation_id)? {
            Some((seq, record)) => self.writes().written(seq, &record.docs).map(Some),
            None => Ok(None),
        }
    }

    /// docs/spec/storage/outbox.md, Seals; docs/spec/sync/keys.yaml, Resealed
    pub(in super::super) fn resealed_seals(
        &self,
        record: &crate::types::write::Record,
    ) -> Result<crate::types::Seals, StorageError> {
        let handed = crate::types::Seals {
            entries: Vec::new(),
            ..record.seals.clone()
        };
        let mut seals = self.pushed_seals(&record.push, &record.sealed, handed)?;
        let Some(user) = crate::store::identity::principal(self)? else {
            return Ok(seals);
        };
        let mut held = crate::KeyringsHeld::default();
        let principal = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.keyrings_unanswered(&principal, &mut held))?;
        for proposed in held.proposed.values() {
            if owing(proposed, &user).any(|seq| i64::try_from(seq) == Ok(record.push.commit_seq)) {
                carry(&mut seals, proposed);
            }
        }
        Ok(seals)
    }

    /// docs/spec/storage/outbox.md, Named; docs/spec/sync/keys.yaml, Resealed
    pub(in super::super) fn outbox_resealed(
        &self,
        id: &str,
        seals: crate::types::Seals,
        swaps: &[(Vec<u8>, Vec<u8>)],
    ) -> Result<(), StorageError> {
        let Some(mut call) = self.driver.outbox_read(&mut |outbox| outbox.read(id))? else {
            return Ok(());
        };
        if !matches!(
            call.outcome,
            crate::outbox::Outcome::Run(_) | crate::outbox::Outcome::Answered(..)
        ) {
            return Ok(());
        }
        call.seals = seals;
        crate::store::writes::swapped(&mut call.args, swaps);
        for image in &mut call.images {
            if let Image::Value { value, .. } = image {
                crate::store::writes::swapped(value, swaps);
            }
        }
        self.outbox_relaid(id, &call)
    }

    /// docs/spec/storage/outbox.md, Claim; docs/spec/sync/reclaim.yaml, Rotate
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
    pub(in super::super) fn outbox_relaid(
        &self,
        id: &str,
        call: &crate::outbox::Carried,
    ) -> Result<(), StorageError> {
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
                self.writes()
                    .keep_seals(seq, &mut |seals| carry(seals, proposed))?;
            }
        }
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Seals
    pub(in super::super) fn queued_owe(
        &self,
        owed: &[crate::KeyringOwed],
    ) -> Result<(), StorageError> {
        let mut pushes: std::collections::BTreeMap<u64, Vec<crate::KeyringOwed>> =
            std::collections::BTreeMap::new();
        for owed in owed.iter().filter(|owed| owed.removed && !owed.settled) {
            let kept = crate::KeyringOwed {
                push: 0,
                ..owed.clone()
            };
            pushes.entry(owed.push).or_default().push(kept);
        }
        for (seq, owed) in pushes {
            self.writes().keep_seals(seq, &mut |seals| {
                let kept = seals.owed.len();
                for owed in &owed {
                    if !seals.owed.contains(owed) {
                        seals.owed.push(owed.clone());
                    }
                }
                seals.owed.len() != kept
            })?;
        }
        Ok(())
    }

    pub(in super::super) fn queued_push_held(
        &self,
        mutation_id: &str,
    ) -> Result<Option<Push>, StorageError> {
        Ok((self.writes().queued(mutation_id)?).map(|(_, record)| record.push))
    }
}

/// docs/spec/storage/outbox.md, Seals
fn owing<'a>(
    proposed: &'a crate::KeyringProposed,
    user: &'a str,
) -> impl Iterator<Item = u64> + 'a {
    (proposed.owed.iter())
        .filter(move |owed| !owed.removed && owed.user == user)
        .map(|owed| owed.push)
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

/// docs/spec/sync/keys.yaml, Withheld
fn pushed_files(push: &Push) -> BTreeSet<String> {
    let values = push.after_images.iter().filter_map(|image| match image {
        Image::Value { value, .. } => Some(value),
        Image::Deleted { .. } => None,
    });
    stored(std::iter::once(&push.args).chain(values))
}
