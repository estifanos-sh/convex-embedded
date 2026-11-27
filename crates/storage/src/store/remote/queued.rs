//! A queued push: its projection head, envelope and held writes.

use super::super::{
    AuthoritativeRow, CommitResult, OriginKind, RowHead, StorageError, Txn, push_decode,
    push_encode,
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
        if !self
            .driver
            .outbox_read(&mut |outbox| outbox.carrying(mutation_id))
        {
            #[cfg(feature = "counters")]
            let _images = crate::Phase::enter("images");
            self.driver.outbox_stage(self.carried(&record, mutation)?)?;
        }
        #[cfg(feature = "counters")]
        let hold = crate::Phase::enter("hold");
        self.queued_hold(&mut record)?;
        #[cfg(feature = "counters")]
        drop(hold);
        record.mutation_id.clear();
        let encoded = push_encode(&record);
        drop(record);
        self.header_write(
            &self.identity_key.read(),
            result.commit_seq,
            mutation_id,
            now_ms,
        )?;
        if let Some(author) = author {
            self.origin_record_put(
                mutation_id.as_bytes(),
                &crate::types::Origin::PushAuthor(author),
            )?;
        }
        let payload = crate::types::Origin::PushEnvelope(encoded).encode();
        self.origin_write(
            crate::types::OriginKind::PushEnvelope,
            mutation_id.as_bytes(),
            payload,
        )
    }

    /// The outbox's record of the queued `push`: the call as Convex receives it, the plain
    /// values its run left in each row it wrote, and the receipt its commit keeps, each id they
    /// name bound to the hosted id the store maps it to, so it reads the same once the store is
    /// gone; an id no hosted id maps yet is a row a write still queued inserts, which the outbox
    /// binds when that write settles. docs/spec/storage/outbox.md, Call
    pub(in super::super) fn carried(
        &self,
        push: &Push,
        mutation: &crate::types::CommitMutation,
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
        for image in &push.after_images {
            let (Image::Value { table, row_id, .. } | Image::Deleted { table, row_id }) = image;
            if table == super::super::revision::REVISIONS {
                continue;
            }
            let hosted = if minted.contains(&(table.as_str(), row_id.as_str())) {
                None
            } else {
                self.id_read(table, row_id)?
                    .and_then(|mapping| mapping.convex_id().map(str::to_owned))
            };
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
            images.push(image);
        }
        let inserts: Vec<(String, String)> = push
            .inserts
            .iter()
            .map(|insert| (insert.table.clone(), insert.local_id.clone()))
            .collect();
        Ok(crate::outbox::Frame::call(
            push.mutation_id.clone(),
            self.identity_key.read().as_ref().to_owned(),
            &push.function_name,
            &args,
            &inserts,
            &images,
            receipt.as_ref(),
        ))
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

    /// Writes the queued `push` back under `mutation_id` as the store holds it.
    pub(in super::super) fn queued_push_held_write(
        &self,
        mutation_id: &str,
        push: &Push,
    ) -> Result<(), StorageError> {
        if self.store().custody.lock().contains(&(push.counter + 1)) {
            return Err(handed());
        }
        let mut held = push.clone();
        held.mutation_id.clear();
        let payload = crate::types::Origin::PushEnvelope(push_encode(&held)).encode();
        self.origin_write(
            crate::types::OriginKind::PushEnvelope,
            mutation_id.as_bytes(),
            payload,
        )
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
        self.queued_named(self.driver.generation(), &identity, &mut push)?;
        Ok(Some(push))
    }

    /// The push `mutation_id` queued, as the store holds it: each image what its write changed
    /// against its row's queued base.
    pub(in super::super) fn queued_push_held(
        &self,
        mutation_id: &str,
    ) -> Result<Option<Push>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| {
                keys.origin_bytes_read(
                    &identity,
                    OriginKind::PushEnvelope as i64,
                    mutation_id.as_bytes(),
                )
            })?
            .map(|bytes| push_decode(mutation_id, &bytes))
            .transpose()
    }
}
