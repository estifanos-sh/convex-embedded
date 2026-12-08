//! A queued push: its projection head, envelope and held writes.

use super::super::{
    AuthoritativeRow, CommitResult, OriginKind, RowHead, StorageError, Txn, push_decode,
    push_record,
};
use crate::push::{Image, Push};

use super::handed;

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

    /// The projection head `record` leaves for the row `local_id`.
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
        let crate::types::CommitPush {
            mutation_id,
            mut record,
            now_ms,
            author,
            reads,
            written,
            swaps,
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
        let bases = self.queued_hold(&mut record)?;
        #[cfg(feature = "counters")]
        drop(hold);
        #[cfg(feature = "counters")]
        let images = crate::Phase::enter("images");
        for (at, base) in bases {
            if let Some(frame) = self.carried_base(&record, at, base)? {
                self.driver.outbox_stage(frame)?;
            }
        }
        if !self
            .driver
            .outbox_read(&mut |outbox| outbox.carrying(mutation_id))
        {
            self.driver
                .outbox_stage(self.carried(&record, mutation, true)?)?;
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
        if let Some(author) = author {
            self.origin_record_put(
                mutation_id.as_bytes(),
                &crate::types::Origin::PushAuthor(author),
            )?;
        }
        if !reads.is_empty() {
            self.origin_record_put(
                mutation_id.as_bytes(),
                &crate::types::Origin::PushReads(reads),
            )?;
        }
        if !written.images.is_empty() {
            self.origin_record_put(
                mutation_id.as_bytes(),
                &crate::types::Origin::PushWritten(written),
            )?;
        }
        if !swaps.is_empty() {
            self.origin_record_put(
                mutation_id.as_bytes(),
                &crate::types::Origin::PushSwaps(swaps),
            )?;
        }
        self.origin_put(
            crate::types::OriginKind::PushEnvelope,
            mutation_id.as_bytes(),
            &|value| push_record(value, &record),
        )
    }

    /// The outbox's record of the queued `push`: the call as Convex receives it, the plain
    /// values its run left in each row it wrote, and the receipt its commit keeps, each id they
    /// name bound to the hosted id the store maps it to, so it reads the same once the store is
    /// gone; an id no hosted id maps yet is a row a write still queued inserts, which the outbox
    /// binds when that write settles. docs/spec/storage/outbox.md, Call
    ///
    /// With `based`, `push` is as [`Self::queued_hold`] left it: each image of a row it does not
    /// insert what its write changed against the row's queued base, which the outbox holds by the
    /// row's id in the store (docs/spec/storage/outbox.md, Coded).
    pub(in super::super) fn carried(
        &self,
        push: &Push,
        mutation: &crate::types::CommitMutation,
        based: bool,
    ) -> Result<crate::outbox::Frame, StorageError> {
        let args = self.hosted_value(&push.args)?;
        let receipt = match mutation {
            crate::types::CommitMutation::Terminal {
                owner,
                mutation_id,
                result,
            } => Some(crate::outbox::Receipt {
                owner: owner.clone(),
                mutation: mutation_id.clone(),
                result: self.hosted_value(result)?.into_owned(),
            }),
            crate::types::CommitMutation::None => None,
        };
        let minted: super::super::FxHashSet<(&str, &str)> = push
            .inserts
            .iter()
            .map(|insert| (insert.table.as_str(), insert.local_id.as_str()))
            .collect();
        let mut images = Vec::with_capacity(push.after_images.len());
        let mut patches = Vec::new();
        for (at, image) in push.after_images.iter().enumerate() {
            let (table, row_id) = image.row();
            if table == super::super::revision::REVISIONS {
                continue;
            }
            let inserted = minted.contains(&(table, row_id));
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
        let inserts: Vec<(&str, &str)> = push
            .inserts
            .iter()
            .map(|insert| (insert.table.as_str(), insert.local_id.as_str()))
            .collect();
        Ok(crate::outbox::Frame::patched(
            push.mutation_id.clone(),
            self.identity_key.read().as_ref().to_owned(),
            &push.function_name,
            &args,
            &inserts,
            &images,
            &patches,
            receipt.as_ref(),
        ))
    }

    /// The outbox's record of the base [`Self::queued_hold`] kept for image `at` of `push`: the
    /// row's plain fields, each id they name bound to its hosted id, by the row's id in the store,
    /// which each later image of the row names (docs/spec/storage/outbox.md, Base). The revisions
    /// table's images reach no call, so neither do their bases.
    fn carried_base(
        &self,
        push: &Push,
        at: usize,
        mut base: value::Value,
    ) -> Result<Option<crate::outbox::Frame>, StorageError> {
        let Some(Image::Value { table, row_id, .. }) = push.after_images.get(at) else {
            return Ok(None);
        };
        if table == super::super::revision::REVISIONS {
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

    /// `value`, each id it names that a hosted id maps written as that id.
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

    /// Whether a peer session holds the queued `push`'s frame, which no rewrite of it may change.
    pub(in super::super) fn queued_push_handed(&self, push: &Push) -> Result<bool, StorageError> {
        let frame = self.session_framed(push.commit_seq, push.counter)?;
        Ok(self.store().custody.lock().contains(&frame))
    }

    /// Writes the queued `push` back under `mutation_id` as the store holds it.
    pub(in super::super) fn queued_push_held_write(
        &self,
        mutation_id: &str,
        push: &Push,
    ) -> Result<(), StorageError> {
        let frame = self.session_framed(push.commit_seq, push.counter)?;
        if self.store().custody.lock().contains(&frame) {
            return Err(handed());
        }
        let mut held = push.clone();
        held.mutation_id.clear();
        self.origin_put(
            crate::types::OriginKind::PushEnvelope,
            mutation_id.as_bytes(),
            &|value| push_record(value, &held),
        )
    }

    /// Writes the queued `push` back under `mutation_id` at the record counter it moved to, its
    /// queue header with it.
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

    /// The push `mutation_id` queued, each image rebuilt whole.
    pub(in super::super) fn queued_push(
        &self,
        mutation_id: &str,
    ) -> Result<Option<Push>, StorageError> {
        let Some(mut push) = self.queued_push_held(mutation_id)? else {
            return Ok(None);
        };
        let identity = self.identity_key.read();
        self.queued_read(self.driver.generation(), &identity, &mut push)?;
        Ok(Some(push))
    }

    /// The push `record` holds as `mutation_id` queued it, each image rebuilt whole, its runtime
    /// and fingerprint left unnamed: what its settlement reads of an image.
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

    /// The record of the push `mutation_id` queued, as the store keeps it: what its settlement
    /// reads in place.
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

    /// The push `mutation_id` queued, as it goes on the wire: its runtime and fingerprint named,
    /// each image left what its write changed against its row's queued base, since the call
    /// names a written row by its id alone.
    pub(in super::super) fn queued_push_sent(
        &self,
        mutation_id: &str,
    ) -> Result<Option<Push>, StorageError> {
        let Some(mut push) = self.queued_push_held(mutation_id)? else {
            return Ok(None);
        };
        let identity = self.identity_key.read();
        let generation = self.driver.generation();
        self.queued_named(generation, &identity, &mut push)?;
        self.push_held_named(generation, &identity, &mut push)?;
        Ok(Some(push))
    }

    /// docs/spec/fields/log.yaml, Reads: the rows the run of the push `mutation_id` queued read.
    pub(in super::super) fn queued_reads(
        &self,
        mutation_id: &str,
    ) -> Result<Vec<(String, String)>, StorageError> {
        let identity = self.identity_key.read();
        let record = self.driver.keys(&mut |keys| {
            keys.origin_read(
                keys.generation,
                &identity,
                OriginKind::PushReads as i64,
                mutation_id.as_bytes(),
            )
        })?;
        match record
            .map(|record| crate::types::Origin::decode(record.kind, &record.payload))
            .transpose()?
        {
            Some(crate::types::Origin::PushReads(rows)) => Ok(rows),
            _ => Ok(Vec::new()),
        }
    }

    /// docs/spec/sync/peers.yaml, Ranked: the room frames the commit of the push `mutation_id`
    /// built, none where it wrote no room's rows.
    pub(in super::super) fn queued_frames(
        &self,
        mutation_id: &str,
    ) -> Result<Vec<crate::room::Pushed>, StorageError> {
        let identity = self.identity_key.read();
        let record = self.driver.keys(&mut |keys| {
            keys.origin_read(
                keys.generation,
                &identity,
                OriginKind::PushFrames as i64,
                mutation_id.as_bytes(),
            )
        })?;
        match record
            .map(|record| crate::types::Origin::decode(record.kind, &record.payload))
            .transpose()?
        {
            Some(crate::types::Origin::PushFrames(frames)) => Ok(frames),
            _ => Ok(Vec::new()),
        }
    }

    /// docs/spec/sync/peers.yaml, Released, Superseded: every queued push whose commit built a
    /// room frame, by mutation id, with the frames and claims it carries: one range over those
    /// records, never the queue.
    pub(in super::super) fn queued_framed(
        &self,
    ) -> Result<Vec<(String, Vec<crate::room::Pushed>)>, StorageError> {
        let identity = self.identity_key.read();
        let records = self.driver.keys(&mut |keys| {
            keys.origin_records(keys.generation, &identity, OriginKind::PushFrames as i64)
        })?;
        drop(identity);
        let mut framed = Vec::with_capacity(records.len());
        for record in records {
            let Ok(mutation_id) = String::from_utf8(record.record_key) else {
                continue;
            };
            if let crate::types::Origin::PushFrames(frames) =
                crate::types::Origin::decode(record.kind, &record.payload)?
            {
                framed.push((mutation_id, frames));
            }
        }
        Ok(framed)
    }

    /// docs/spec/sync/peers.yaml, Departed: the sealed fields the run of the push `mutation_id`
    /// sealed again, none where it moved no sealed row.
    pub(in super::super) fn queued_swaps(
        &self,
        mutation_id: &str,
    ) -> Result<Vec<crate::types::Swap>, StorageError> {
        let identity = self.identity_key.read();
        let record = self.driver.keys(&mut |keys| {
            keys.origin_read(
                keys.generation,
                &identity,
                OriginKind::PushSwaps as i64,
                mutation_id.as_bytes(),
            )
        })?;
        match record
            .map(|record| crate::types::Origin::decode(record.kind, &record.payload))
            .transpose()?
        {
            Some(crate::types::Origin::PushSwaps(swaps)) => Ok(swaps),
            _ => Ok(Vec::new()),
        }
    }

    /// docs/spec/sync/peers.yaml, Effects: what the run of the push `mutation_id` queued wrote,
    /// as its commit left it in memory or the store kept it, each id it names read through its
    /// lineage as the push's are; nothing where neither holds it.
    pub(in super::super) fn queued_writes(
        &self,
        mutation_id: &str,
    ) -> Result<crate::types::Writes, StorageError> {
        let kept = self
            .store()
            .written
            .lock()
            .as_ref()
            .filter(|(id, _)| id == mutation_id)
            .map(|(_, written)| written.clone());
        let Some(mut written) = kept else {
            return Ok(self.queued_written(mutation_id)?.unwrap_or_default());
        };
        let identity = self.identity_key.read();
        self.images_named(
            self.driver.generation(),
            &identity,
            &mut written.images,
            (&mut [], &mut []),
        )?;
        Ok(written)
    }

    /// docs/spec/sync/peers.yaml, Effects: what the run of the push `mutation_id` queued wrote,
    /// each id it names read through its lineage as the push's are; none where the store kept
    /// none, no room's render standing on a row of the partition at its commit.
    pub(in super::super) fn queued_written(
        &self,
        mutation_id: &str,
    ) -> Result<Option<crate::types::Writes>, StorageError> {
        let identity = self.identity_key.read();
        let record = self.driver.keys(&mut |keys| {
            keys.origin_read(
                keys.generation,
                &identity,
                OriginKind::PushWritten as i64,
                mutation_id.as_bytes(),
            )
        })?;
        match record
            .map(|record| crate::types::Origin::decode(record.kind, &record.payload))
            .transpose()?
        {
            Some(crate::types::Origin::PushWritten(mut written)) => {
                self.images_named(
                    self.driver.generation(),
                    &identity,
                    &mut written.images,
                    (&mut [], &mut []),
                )?;
                Ok(Some(written))
            }
            _ => Ok(None),
        }
    }

    /// The push `mutation_id` queued, as the store holds it: each image what its write changed
    /// against its row's queued base.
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
