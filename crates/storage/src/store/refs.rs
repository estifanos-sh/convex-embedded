//! A row this device inserted offline is filed under the id it minted until its insert settles,
//! then under the hosted id the deployment answered, its minted id kept as its lineage
//! (docs/laws/identity.md, References). What names the minted id meanwhile is recorded as it is
//! written (`[Refs]`), so the settlement rewrites exactly that, in its own transaction.

use std::borrow::Cow;

use value::{Minted, Value};

use super::documents::TableRuntime;
use super::{
    origin_key, push_encode, Arc, CommitOptions, CommitResult, CommitSource, FxHashMap, FxHashSet,
    OriginKind, StorageError, Txn, WriteBatch,
};
use crate::keyspace::documents::Doc;
use crate::keyspace::refs::Holder;
use crate::push::{Image, Push};
use crate::types::{Origin, RowKey};

/// A row's settled insert: its table, the id this device minted for it and its hosted id.
pub(super) struct Settled<'a> {
    pub(super) table: &'a str,
    pub(super) minted: &'a str,
    pub(super) hosted: &'a str,
}

impl Txn<'_> {
    /// The minted ids `bytes` hold of a row whose insert may settle, each once.
    fn minted_in(&self, bytes: &[u8]) -> Result<Vec<(String, String)>, StorageError> {
        let mut found = Vec::new();
        Value::minted(bytes, &mut |id| {
            found.push((id.table.to_owned(), id.text()));
        })
        .map_err(crate::data::refused)?;
        found.sort_unstable();
        found.dedup();
        found.retain(|(table, _)| {
            table != super::revision::REVISIONS && self.store().replicated_def(table).is_ok()
        });
        Ok(found)
    }

    /// Before a batch writes its rows, names each id they hold of a row whose insert has settled
    /// by the row's hosted id, and records each they hold of one filed under its minted id still,
    /// whose mapping is under that id until its settlement files it under its hosted id: a stale
    /// id an application kept, or a deployment's row that names one, is never stored.
    pub(super) fn refs_note(&self, batch: &mut WriteBatch<'_>) -> Result<(), StorageError> {
        let mut unsettled: Option<FxHashSet<(&str, &str)>> = None;
        let mappings = &batch.id_mappings;
        for write in &mut batch.doc_writes {
            let mut renamed = FxHashMap::default();
            for (table, id) in self.minted_in(&write.data)? {
                let fresh = unsettled.get_or_insert_with(|| {
                    mappings
                        .iter()
                        .map(|mapping| (mapping.table.as_str(), mapping.local_id.as_str()))
                        .collect()
                });
                if let Some(hosted) = self.lineage_read(&table, &id)? {
                    renamed.insert(id, hosted);
                } else if fresh.contains(&(table.as_str(), id.as_str()))
                    || self.id_read(&table, &id)?.is_some()
                {
                    let holder = Holder::Row(write.table.clone(), write.id.clone());
                    self.ref_write(&table, &id, &holder)?;
                }
            }
            if !renamed.is_empty() {
                let mut value = Value::decode(&write.data).map_err(crate::data::refused)?;
                value.rename(&|text| renamed.get(text).cloned());
                write.data = Cow::Owned(value.encode());
            }
        }
        Ok(())
    }

    /// Records each id `push` holds of a row whose insert has not settled, as the push is queued:
    /// its rows' ids and images, its reads and its revisions. Its arguments are bound as the push
    /// is sent.
    pub(super) fn refs_note_push(&self, mutation: &str, push: &Push) -> Result<(), StorageError> {
        let mut held: Vec<&str> = Vec::new();
        for image in &push.after_images {
            let (Image::Value { row_id, .. } | Image::Deleted { row_id, .. }) = image;
            held.push(row_id);
            if let Image::Value { value, .. } = image {
                value.held_minted(&mut |id| held.push(id));
            }
        }
        held.extend(push.reads.iter().map(|read| read.row_id.as_str()));
        for checkpoint in &push.revision_checkpoints {
            held.push(&checkpoint.row_id);
            if let Some(revision) = &checkpoint.revision {
                revision.held_minted(&mut |id| held.push(id));
            }
        }
        held.sort_unstable();
        held.dedup();
        let holder = Holder::Push(mutation.to_owned());
        for id in held {
            let Some(minted) =
                Minted::decode(id).filter(|id| id.table != super::revision::REVISIONS)
            else {
                continue;
            };
            if self.id_read(minted.table, id)?.is_some() {
                self.ref_write(minted.table, id, &holder)?;
            }
        }
        Ok(())
    }

    fn ref_write(&self, table: &str, id: &str, holder: &Holder) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.ref_write(&identity, table, id, holder))
    }

    fn refs_take(&self, table: &str, id: &str) -> Result<Vec<Holder>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.refs_take(&identity, table, id))
    }

    /// Forgets what holds `table`'s minted id `id` once the row's insert left the device unsettled.
    pub(super) fn refs_drop(&self, table: &str, id: &str) -> Result<(), StorageError> {
        if Minted::decode(id).is_none_or(|minted| minted.table != table)
            || self.id_read(table, id)?.is_some()
        {
            return Ok(());
        }
        self.refs_take(table, id).map(drop)
    }

    /// Files each row `settled` names under its hosted id, as a row pulled from the deployment
    /// is filed, its minted id kept as its lineage: its document, mapping and head, pending change,
    /// revisions, collaborative fields, accepted and queued bases. Every row and queued push
    /// recorded as holding a minted id then names the hosted id instead. Answers the commit that
    /// did it, when it moved any.
    pub(super) fn rekey(
        &self,
        settled: &[Settled<'_>],
    ) -> Result<Option<CommitResult>, StorageError> {
        let mut renamed: FxHashMap<String, String> = FxHashMap::default();
        let mut moved = Vec::new();
        let mut holders = FxHashSet::default();
        let mut rows = Vec::new();
        for row in settled {
            let Some((runtime, doc, held)) = self.rekey_row(row)? else {
                continue;
            };
            moved.extend(doc.map(|doc| (runtime, row.hosted, doc)));
            holders.extend(held);
            renamed.insert(row.minted.to_owned(), row.hosted.to_owned());
            for id in [row.minted, row.hosted] {
                rows.push(RowKey {
                    table: row.table.to_owned(),
                    document_id: id.to_owned(),
                });
            }
        }
        if renamed.is_empty() {
            return Ok(None);
        }
        let rename = |value: &mut Value| value.rename(&|text| renamed.get(text).cloned());
        for (runtime, id, doc) in moved {
            self.doc_renamed(&runtime, id, &doc, &rename, true)?;
        }
        let mut named = FxHashSet::default();
        let mut pushes = Vec::new();
        for holder in holders {
            match holder {
                Holder::Row(table, id) => {
                    let id = renamed.get(&id).cloned().unwrap_or(id);
                    named.insert((table, id));
                }
                Holder::Push(mutation) => pushes.push(mutation),
            }
        }
        for (table, id) in named {
            // A table the schema no longer declares holds no row.
            let Ok(runtime) = self.store().runtime(&table) else {
                continue;
            };
            let Some(doc) = self.documents(&runtime, |documents| documents.read(&id))? else {
                continue;
            };
            if self.doc_renamed(&runtime, &id, &doc, &rename, false)? {
                rows.push(RowKey {
                    table,
                    document_id: id,
                });
            }
        }
        pushes.sort_unstable();
        pushes.dedup();
        for mutation in pushes {
            self.push_rekey(&mutation, &rename, &renamed)?;
        }
        let mut tables: Vec<String> = rows.iter().map(|row| row.table.clone()).collect();
        tables.sort_unstable();
        tables.dedup();
        self.write_commit(
            tables,
            rows,
            Vec::new(),
            &CommitOptions {
                source: CommitSource::Remote,
                ..CommitOptions::default()
            },
        )
        .map(Some)
    }

    /// Files `row` under its hosted id, all but its document, which it answers taken out of the
    /// store, with what held its minted id; `None` when no mapping maps it so.
    #[expect(
        clippy::type_complexity,
        reason = "the parts one row's rekey hands back"
    )]
    fn rekey_row(
        &self,
        row: &Settled<'_>,
    ) -> Result<Option<(Arc<TableRuntime>, Option<Doc>, Vec<Holder>)>, StorageError> {
        let identity = self.identity_key.read();
        let rekeyed = self.driver.keys(&mut |keys| {
            let rekeyed = keys.id_mapping_rekey(&identity, row.table, row.minted, row.hosted)?;
            if rekeyed {
                keys.revisions_rekey(&identity, row.table, row.minted, row.hosted)?;
                keys.fields_rekey(&identity, row.table, row.minted, row.hosted)?;
            }
            Ok(rekeyed)
        })?;
        if !rekeyed {
            return Ok(None);
        }
        self.store()
            .fields
            .lock()
            .forget(&identity, row.table, row.minted);
        drop(identity);
        let runtime = self.store().runtime(row.table)?;
        let doc = self.documents(&runtime, |documents| {
            let doc = documents.read(row.minted)?;
            if doc.is_some() {
                documents.delete(row.minted)?;
            }
            Ok(doc)
        })?;
        self.origin_rekey(row)?;
        let held = self.refs_take(row.table, row.minted)?;
        Ok(Some((runtime, doc, held)))
    }

    /// Writes `doc` under `id` with its plain fields as `rename` leaves them, unless `moved` is
    /// unset and it leaves them as they were; answers whether it wrote.
    fn doc_renamed(
        &self,
        runtime: &TableRuntime,
        id: &str,
        doc: &Doc,
        rename: &dyn Fn(&mut Value) -> bool,
        moved: bool,
    ) -> Result<bool, StorageError> {
        let mut fields = Value::Object(runtime.layout.data.decode(doc.data())?);
        if !rename(&mut fields) && !moved {
            return Ok(false);
        }
        let data =
            runtime
                .layout
                .data
                .doc(&fields.encode(), doc.creation_time(), &runtime.merged)?;
        self.documents(runtime, |documents| documents.write(id, data, false))?;
        Ok(true)
    }

    /// Files the row's accepted base and queued base under its hosted id.
    fn origin_rekey(&self, row: &Settled<'_>) -> Result<(), StorageError> {
        let from = origin_key(&[row.table.as_bytes(), row.minted.as_bytes()]);
        let to = origin_key(&[row.table.as_bytes(), row.hosted.as_bytes()]);
        for kind in [OriginKind::RemoteProjection, OriginKind::QueuedBase] {
            let Some(origin) = self.origin_held(kind, &from, true)? else {
                continue;
            };
            let origin = match origin {
                Origin::RemoteProjection {
                    mut head,
                    row: kept,
                } => {
                    row.hosted.clone_into(&mut head.local_document_id);
                    Origin::RemoteProjection { head, row: kept }
                }
                held => held,
            };
            self.origin_record_put(&to, &origin)?;
        }
        Ok(())
    }

    /// The origin record of `kind` at `key` in the active partition, deleted when `take`.
    fn origin_held(
        &self,
        kind: OriginKind,
        key: &[u8],
        take: bool,
    ) -> Result<Option<Origin>, StorageError> {
        let identity = self.identity_key.read();
        let record = self.driver.keys(&mut |keys| {
            let record = keys.origin_read(keys.generation, &identity, kind as i64, key)?;
            if take && record.is_some() {
                keys.origin_delete(keys.generation, &identity, kind as i64, key)?;
            }
            Ok(record)
        })?;
        drop(identity);
        record
            .map(|record| Origin::decode(record.kind, &record.payload))
            .transpose()
    }

    /// Names the settled rows by their hosted ids in queued push `mutation`, and in the queued
    /// base of each row it wrote: its images, reads and revisions. Its arguments stay as its
    /// mutation ran, so its fingerprint does; they are bound as the push is sent.
    fn push_rekey(
        &self,
        mutation: &str,
        rename: &dyn Fn(&mut Value) -> bool,
        renamed: &FxHashMap<String, String>,
    ) -> Result<(), StorageError> {
        let Some(mut push) = self.queued_push_held(mutation)? else {
            return Ok(());
        };
        let id = |id: &mut String| {
            if let Some(hosted) = renamed.get(id.as_str()) {
                hosted.clone_into(id);
            }
        };
        for image in &mut push.after_images {
            let (Image::Value { table, row_id, .. } | Image::Deleted { table, row_id }) = image;
            id(row_id);
            let key = origin_key(&[table.as_bytes(), row_id.as_bytes()]);
            if let Some(Origin::QueuedBase(mut base)) =
                self.origin_held(OriginKind::QueuedBase, &key, false)?
            {
                if rename(&mut base) {
                    self.origin_record_put(&key, &Origin::QueuedBase(base))?;
                }
            }
            if let Image::Value { value, .. } = image {
                rename(value);
            }
        }
        for read in &mut push.reads {
            id(&mut read.row_id);
        }
        for checkpoint in &mut push.revision_checkpoints {
            id(&mut checkpoint.row_id);
            if let Some(revision) = &mut checkpoint.revision {
                rename(revision);
            }
        }
        push.mutation_id.clear();
        self.origin_record_put(
            mutation.as_bytes(),
            &Origin::PushEnvelope(push_encode(&push)),
        )
    }
}
