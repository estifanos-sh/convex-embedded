//! A row this device inserted offline, or a file it stored, is filed under the id it minted
//! until its insert or upload settles, then under the hosted id the deployment answered, its
//! minted id kept as its lineage (docs/spec/storage/ids.md, Settled). The rows that name the
//! minted id meanwhile are recorded as they are written (`[Refs]`), so the settlement rewrites
//! exactly those, in its own transaction; a queued push keeps the ids its mutation ran with and
//! is read through their lineage. A row naming an id another replica minted, its pair not yet
//! filed, is recorded alike, and filing the pair rewrites it (docs/spec/storage/ids.md, Unnamed).

use value::{Minted, Value};

use super::documents::TableRuntime;
use super::{
    Arc, CommitOptions, CommitResult, CommitSource, FxHashMap, FxHashSet, OriginKind, StorageError,
    Txn, WriteBatch, origin_key,
};
use crate::keyspace::documents::Doc;
use crate::push::{Image, Push};
use crate::types::{FileMetadata, Origin, RowKey};

const STORAGE: &str = "_storage";

/// A settled insert or upload: its table, the id this device minted and the hosted id.
pub(super) struct Settled<'a> {
    pub(super) table: &'a str,
    pub(super) minted: &'a str,
    pub(super) hosted: &'a str,
}

/// What one settled id's rekey hands back: the row's document taken out of the store, with its
/// table's runtime, the rows recorded as holding the minted id, and the names of its fields.
type Rekeyed = (Option<(Arc<TableRuntime>, Doc)>, Vec<(String, String)>);

/// A rekey's commit, and each field it filed under a hosted id, by name, with that id.
pub(crate) type Moved = Option<CommitResult>;

impl Txn<'_> {
    /// The minted ids `bytes` hold of a row or file whose insert or upload may settle, each once.
    fn minted_in(&self, bytes: &[u8]) -> Result<Vec<(String, String)>, StorageError> {
        let mut found = Vec::new();
        Value::minted(bytes, &mut |id| {
            found.push((id.table.to_owned(), id.text()));
        })
        .map_err(crate::data::refused)?;
        Ok(self.settling(found))
    }

    fn settling(&self, mut found: Vec<(String, String)>) -> Vec<(String, String)> {
        found.sort_unstable();
        found.dedup();
        found.retain(|(table, _)| {
            table == STORAGE
                || (table != super::revision::REVISIONS
                    && self.store().replicated_def(table).is_ok())
        });
        found
    }

    /// Names each id `value` holds of a row or file whose settlement filed it under its hosted id
    /// by that hosted id, as a value kept with the ids a write named is read.
    pub(super) fn refs_named(&self, value: &mut Value) -> Result<(), StorageError> {
        let mut found = Vec::new();
        value.held_minted(&mut |id| {
            if let Some(minted) = Minted::decode(id) {
                found.push((minted.table.to_owned(), id.to_owned()));
            }
        });
        let mut renamed = FxHashMap::default();
        for (table, id) in self.settling(found) {
            if let Some(hosted) = self.lineage_read(&table, &id)? {
                renamed.insert(id, hosted);
            }
        }
        if !renamed.is_empty() {
            value.rename(&|text| renamed.get(text).cloned());
        }
        Ok(())
    }

    /// Before a batch writes its rows, names each id they hold of a row or file whose settlement
    /// filed it under its hosted id by that hosted id, and records each they hold of one filed
    /// under its minted id still: a row with a mapping or none yet, a file whose upload has not
    /// completed (a hosted file's alias stays): a stale id an application kept, or a deployment's
    /// row that names one, is never stored. A collaborative value keeps its ids as written
    /// (docs/spec/fields/lineage.yaml, Row), so only what it holds still filed is recorded.
    #[inline(never)]
    pub(super) fn refs_note(&self, batch: &mut WriteBatch<'_>) -> Result<(), StorageError> {
        let mut held = Vec::new();
        for write in &mut batch.doc_writes {
            let mut renamed = FxHashMap::default();
            let mut found = self.minted_in(&write.data)?;
            if write.table == super::revision::REVISIONS
                && let Some(Value::Bytes(bytes)) = Value::decode(&write.data)
                    .map_err(crate::data::refused)?
                    .get("value")
            {
                found.extend(self.minted_in(bytes)?);
                found.sort_unstable();
                found.dedup();
            }
            for (table, id) in found {
                if let Some(hosted) = self.lineage_read(&table, &id)? {
                    renamed.insert(id, hosted);
                } else {
                    held.push((table, id, write.table.clone(), write.id.clone(), true));
                }
            }
            if !renamed.is_empty() {
                let mut value = Value::decode(&write.data).map_err(crate::data::refused)?;
                held_renamed(&write.table, &mut value, &|value| {
                    value.rename(&|text| renamed.get(text).cloned())
                })?;
                write.data = std::borrow::Cow::Owned(value.encode());
            }
        }
        for write in &batch.field_writes {
            let mut found = Vec::new();
            write.value.held_minted(&mut |id| {
                if let Some(minted) = Minted::decode(id) {
                    found.push((minted.table.to_owned(), id.to_owned()));
                }
            });
            for (table, id) in self.settling(found) {
                if self.lineage_read(&table, &id)?.is_none() {
                    let row = &write.row;
                    held.push((table, id, row.table.clone(), row.document_id.clone(), false));
                }
            }
        }
        self.refs_reclaim(batch)?;
        if held.is_empty() {
            return Ok(());
        }
        let fresh = batch
            .id_mappings
            .iter()
            .map(|mapping| (mapping.table.as_str(), mapping.local_id.as_str()))
            .collect::<FxHashSet<_>>();
        for (table, id, holder, holder_id, plain) in &held {
            let unsettled = match self.id_read(table, id)? {
                Some(mapping) => table != STORAGE || mapping.convex_id().is_none(),
                None => table != STORAGE,
            };
            if unsettled || fresh.contains(&(table.as_str(), id.as_str())) {
                let identity = self.identity_key.read();
                self.driver.keys(&mut |keys| {
                    keys.ref_write(&identity, table, id, holder, holder_id, *plain)
                })?;
            }
        }
        Ok(())
    }

    /// docs/spec/storage/ids.md, Unnamed
    fn refs_reclaim(&self, batch: &WriteBatch<'_>) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        for delete in &batch.deletes {
            let (holder, row) = (&delete.table, &delete.id);
            let named = self
                .driver
                .keys(&mut |keys| keys.refs_held(&identity, holder, row))?;
            for (table, id) in named {
                self.driver
                    .keys(&mut |keys| keys.ref_delete(&identity, &table, &id, holder, row))?;
            }
        }
        Ok(())
    }

    fn refs_take(&self, table: &str, id: &str) -> Result<Vec<(String, String)>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.refs_take(&identity, table, id))
    }

    /// Forgets what holds `table`'s minted id `id` once the row's insert left the device unsettled.
    pub(super) fn refs_drop(&self, table: &str, id: &str) -> Result<(), StorageError> {
        if Minted::decode(id).is_none_or(|minted| minted.table != table)
            || self.id_content(table, id)?.is_some()
        {
            return Ok(());
        }
        self.refs_take(table, id).map(drop)
    }

    /// Names each id `push`, as `identity`'s partition of `generation` holds it, holds of a row
    /// or file whose settlement filed it under its hosted id by that hosted id: its rows' ids and
    /// images, its reads and its revisions. Its arguments stay as its mutation ran, so its
    /// fingerprint does; they are bound as the push is sent.
    /// docs/spec/storage/ids.md, Queued: each held row of `push`, as `identity`'s partition of
    /// `generation` holds it, of a row whose settlement filed it under its hosted id, named by
    /// that id and the held field the settlement refiled with it (Settled).
    pub(super) fn push_held_named(
        &self,
        generation: i64,
        identity: &str,
        push: &mut Push,
    ) -> Result<(), StorageError> {
        for row in &mut push.held {
            if Minted::decode(&row.row_id).is_none() {
                continue;
            }
            let hosted = self.driver.keys(&mut |keys| {
                keys.lineage_read_at(generation, identity, &row.table, &row.row_id)
            })?;
            if let Some(hosted) = hosted {
                row.field = super::reference(&row.table, &hosted, &row.name);
                row.row_id = hosted;
            }
        }
        Ok(())
    }

    pub(super) fn push_named(
        &self,
        generation: i64,
        identity: &str,
        push: &mut Push,
    ) -> Result<(), StorageError> {
        let Push {
            after_images,
            fields,
            revision_checkpoints,
            ..
        } = push;
        self.images_named(
            generation,
            identity,
            after_images,
            (fields, revision_checkpoints),
        )
    }

    /// What a settlement reads of a queued push in place, read through its lineage as
    /// [`Self::push_named`] reads the push whole: each image's row and each field row, where it
    /// names an id this device minted for a row settled since, by its hosted id.
    pub(super) fn envelope_named(
        &self,
        envelope: &mut crate::push::PushView<'_>,
    ) -> Result<(), StorageError> {
        let generation = self.driver.generation();
        let identity = self.identity_key.read();
        let images = envelope.after_images.iter_mut().map(|image| match image {
            crate::push::ImageView::Value { row_id, .. }
            | crate::push::ImageView::Deleted { row_id, .. } => row_id,
        });
        let fields = envelope.fields.iter_mut().map(|row| &mut row.row_id);
        for id in images.chain(fields) {
            let Some(minted) =
                Minted::decode(id).filter(|id| id.table != super::revision::REVISIONS)
            else {
                continue;
            };
            let hosted = self
                .driver
                .keys(&mut |keys| keys.lineage_read_at(generation, &identity, minted.table, id))?;
            if let Some(hosted) = hosted {
                *id = hosted;
            }
        }
        Ok(())
    }

    /// [`Self::push_named`] over a push's `images` and, with them, its field rows and revision
    /// checkpoints.
    pub(super) fn images_named(
        &self,
        generation: i64,
        identity: &str,
        images: &mut [Image],
        (fields, checkpoints): (&mut [crate::push::FieldRow], &mut [crate::push::Checkpoint]),
    ) -> Result<(), StorageError> {
        let mut held: Vec<&str> = Vec::new();
        for image in images.iter() {
            let (Image::Value { row_id, .. } | Image::Deleted { row_id, .. }) = image;
            held.push(row_id);
            if let Image::Value { value, .. } = image {
                value.held_minted(&mut |id| held.push(id));
            }
        }
        held.extend(fields.iter().map(|row| row.row_id.as_str()));
        for checkpoint in checkpoints.iter() {
            held.push(&checkpoint.row_id);
            if let Some(revision) = &checkpoint.revision {
                revision.held_minted(&mut |id| held.push(id));
            }
        }
        held.sort_unstable();
        held.dedup();
        let mut renamed = FxHashMap::default();
        for id in held {
            let Some(minted) =
                Minted::decode(id).filter(|id| id.table != super::revision::REVISIONS)
            else {
                continue;
            };
            if let Some(hosted) = self
                .driver
                .keys(&mut |keys| keys.lineage_read_at(generation, identity, minted.table, id))?
            {
                renamed.insert(id.to_owned(), hosted);
            }
        }
        if renamed.is_empty() {
            return Ok(());
        }
        let id = |id: &mut String| {
            if let Some(hosted) = renamed.get(id.as_str()) {
                hosted.clone_into(id);
            }
        };
        let rename = |value: &mut Value| value.rename(&|text| renamed.get(text).cloned());
        for image in images {
            let (Image::Value { row_id, .. } | Image::Deleted { row_id, .. }) = image;
            id(row_id);
            if let Image::Value { value, .. } = image {
                rename(value);
            }
        }
        for row in fields {
            id(&mut row.row_id);
        }
        for checkpoint in checkpoints {
            id(&mut checkpoint.row_id);
            if let Some(revision) = &mut checkpoint.revision {
                rename(revision);
            }
        }
        Ok(())
    }

    /// Files each row or file `settled` names under its hosted id, as one pulled from the
    /// deployment is filed, its minted id kept as its lineage: a row's document, mapping and head,
    /// pending change, revisions, collaborative fields and accepted base; a file's mapping,
    /// metadata and hold on its bytes. Every row recorded as holding a minted id then names the
    /// hosted id instead. Answers the commit that did it, when it moved any, and the fields it
    /// moved.
    pub(super) fn rekey(&self, settled: &[Settled<'_>]) -> Result<Moved, StorageError> {
        let mut renamed: FxHashMap<String, String> = FxHashMap::default();
        let mut moved = Vec::new();
        let mut named = FxHashSet::default();
        let mut rows = Vec::new();
        for row in settled {
            let rekeyed = if row.table == STORAGE {
                self.rekey_file(row)?
            } else {
                self.rekey_row(row)?
            };
            let Some((doc, held)) = rekeyed else {
                continue;
            };
            moved.extend(doc.map(|(runtime, doc)| (runtime, row.hosted, doc)));
            named.extend(held);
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
        self.refs_renamed(named, &renamed, &mut rows)?;
        self.refs_commit(rows).map(Some)
    }

    /// docs/spec/storage/ids.md, Unnamed
    pub(super) fn refs_paired(
        &self,
        lineages: &[String],
    ) -> Result<Option<CommitResult>, StorageError> {
        let mut renamed: FxHashMap<String, String> = FxHashMap::default();
        let mut named = FxHashSet::default();
        for lineage in lineages {
            let Some(minted) = Minted::decode(lineage) else {
                continue;
            };
            let Some(hosted) = self.lineage_read(minted.table, lineage)? else {
                continue;
            };
            named.extend(self.refs_take(minted.table, lineage)?);
            renamed.insert(lineage.clone(), hosted);
        }
        let mut rows = Vec::new();
        self.refs_renamed(named, &renamed, &mut rows)?;
        if rows.is_empty() {
            return Ok(None);
        }
        self.refs_commit(rows).map(Some)
    }

    /// Writes each row of `named` still held, under the id it is filed by now, with every id
    /// `renamed` holds named by its hosted id.
    fn refs_renamed(
        &self,
        named: FxHashSet<(String, String)>,
        renamed: &FxHashMap<String, String>,
        rows: &mut Vec<RowKey>,
    ) -> Result<(), StorageError> {
        let rename = |value: &mut Value| value.rename(&|text| renamed.get(text).cloned());
        for (table, id) in named {
            let id = match renamed.get(&id) {
                Some(hosted) => hosted.clone(),
                None if Minted::decode(&id).is_some_and(|minted| minted.table == table) => {
                    self.lineage_read(&table, &id)?.unwrap_or(id)
                }
                None => id,
            };
            // A table the schema no longer declares holds no row.
            let runtime = match self.store().runtime(&table) {
                Ok(runtime) => runtime,
                Err(StorageError::InvalidIdent(_)) => continue,
                Err(error) => return Err(error),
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
        Ok(())
    }

    fn refs_commit(&self, rows: Vec<RowKey>) -> Result<CommitResult, StorageError> {
        self.write_commit(
            rows,
            &CommitOptions {
                source: CommitSource::Remote,
                ..CommitOptions::default()
            },
        )
    }

    /// Files `row` under its hosted id, all but its document, which it answers taken out of the
    /// store, with what held its minted id; `None` when no mapping maps it so. A table with no
    /// collaborative field holds no field state to move.
    fn rekey_row(&self, row: &Settled<'_>) -> Result<Option<Rekeyed>, StorageError> {
        let runtime = self.store().runtime(row.table)?;
        let fielded = !runtime.merged.is_empty();
        let identity = self.identity_key.read();
        let mut owed = false;
        let rekeyed = self.driver.keys(&mut |keys| {
            if !keys.id_mapping_rekey(&identity, row.table, row.minted, row.hosted)? {
                return Ok(None);
            }
            let mut documents = keys.documents(row.table, &identity, &runtime.layout);
            let doc = documents.read(row.minted)?;
            if doc.is_some() {
                documents.delete(row.minted)?;
            }
            drop(documents);
            keys.revisions_rekey(&identity, row.table, row.minted, row.hosted)?;
            if fielded {
                owed = keys.fields_rekey(&identity, row.table, row.minted, row.hosted)?;
            }
            keys.refs_rehold(&identity, row.table, row.minted, row.hosted)?;
            Ok(Some(doc))
        })?;
        if owed {
            self.fields_owed_changed();
        }
        let Some(doc) = rekeyed else {
            return Ok(None);
        };
        drop(identity);
        if fielded {
            self.fields_resident_moved(row.table, row.minted, row.hosted)?;
            self.held_rekeyed(row.table, row.minted, row.hosted)?;
        }
        self.origin_rekey(row)?;
        let held = self.refs_take(row.table, row.minted)?;
        Ok(Some((doc.map(|doc| (runtime, doc)), held)))
    }

    /// Files the file `file` names under its hosted id: its mapping, its metadata and its hold on
    /// its bytes, with what held its minted id; `None` when no mapping maps it so.
    fn rekey_file(&self, file: &Settled<'_>) -> Result<Option<Rekeyed>, StorageError> {
        let identity = self.identity_key.read();
        let rekeyed = self.driver.keys(&mut |keys| {
            if !keys.id_mapping_rekey(&identity, STORAGE, file.minted, file.hosted)? {
                return Ok(false);
            }
            if let Some(metadata) = keys.file_read(&identity, file.minted)? {
                keys.file_delete(&identity, file.minted)?;
                keys.file_write(
                    &identity,
                    &FileMetadata {
                        storage_id: file.hosted.to_owned(),
                        ..metadata
                    },
                )?;
            }
            let generation = keys.generation;
            if let Some(sha256) = keys.hold_read(generation, &identity, file.minted)? {
                keys.hold_delete(generation, &identity, file.minted)?;
                keys.hold_write(generation, &identity, file.hosted, &sha256)?;
            }
            Ok(true)
        })?;
        drop(identity);
        if !rekeyed {
            return Ok(None);
        }
        Ok(Some((None, self.refs_take(STORAGE, file.minted)?)))
    }

    /// Writes `doc` under `id` with its plain fields as `rename` leaves them: as it is stored when
    /// they are as they were and it `moved`, and not at all when they are and it did not.
    fn doc_renamed(
        &self,
        runtime: &TableRuntime,
        id: &str,
        doc: &Doc,
        rename: &dyn Fn(&mut Value) -> bool,
        moved: bool,
    ) -> Result<bool, StorageError> {
        let mut fields = Value::Object(runtime.layout.data.decode(doc.data())?);
        let data = if held_renamed(&runtime.def.name, &mut fields, rename)? {
            runtime
                .layout
                .data
                .doc(&fields.encode(), doc.creation_time(), &[])?
        } else if moved {
            runtime.layout.data.restored(&doc.bytes)?
        } else {
            return Ok(false);
        };
        let mut data = Some(data);
        self.documents(runtime, |documents| match data.take() {
            Some(data) => documents.write(id, data, false),
            None => Ok(()),
        })?;
        Ok(true)
    }

    /// Files the row's accepted base under its hosted id. Its queued base stays under the minted
    /// id the queued pushes that wrote it name it by.
    fn origin_rekey(&self, row: &Settled<'_>) -> Result<(), StorageError> {
        let from = origin_key(&[row.table.as_bytes(), row.minted.as_bytes()]);
        let identity = self.identity_key.read();
        let record = self.driver.keys(&mut |keys| {
            let kind = OriginKind::RemoteProjection as i64;
            let record = keys.origin_read(keys.generation, &identity, kind, &from)?;
            if record.is_some() {
                keys.origin_delete(keys.generation, &identity, kind, &from)?;
            }
            Ok(record)
        })?;
        drop(identity);
        let Some(record) = record else {
            return Ok(());
        };
        let origin = match Origin::decode(record.kind, &record.payload)? {
            Origin::RemoteProjection {
                mut head,
                row: kept,
                applied,
                standing,
                units,
            } => {
                if let Some(head) = &mut head {
                    row.hosted.clone_into(&mut head.local_document_id);
                }
                Origin::RemoteProjection {
                    head,
                    row: kept,
                    applied,
                    standing,
                    units,
                }
            }
            held => held,
        };
        let to = origin_key(&[row.table.as_bytes(), row.hosted.as_bytes()]);
        self.origin_record_put(&to, &origin)
    }
}

/// `rename` over a row's fields and, in a revision, over the value it holds as its own encoding
/// (docs/spec/mutations/revisions.yaml, Stored); whether either changed.
fn held_renamed(
    table: &str,
    fields: &mut Value,
    rename: &dyn Fn(&mut Value) -> bool,
) -> Result<bool, StorageError> {
    let mut changed = rename(fields);
    if table == super::revision::REVISIONS
        && let Some(Value::Bytes(bytes)) = fields.get_mut("value")
    {
        let mut held = Value::decode(bytes).map_err(crate::data::refused)?;
        if rename(&mut held) {
            *bytes = held.encode();
            changed = true;
        }
    }
    Ok(changed)
}
