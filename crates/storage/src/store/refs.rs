//! docs/spec/storage/ids.md, Files, Unnamed
//! docs/spec/storage/layout.md, Refs

use std::borrow::Cow;

use value::{Minted, Value};

use super::documents::TableRuntime;
use super::{
    CommitOptions, CommitResult, CommitSource, FxHashMap, FxHashSet, StorageError, Txn, WriteBatch,
};
use crate::keyspace::documents::Doc;
use crate::types::{DocWrite, FileMetadata, RowKey};

const STORAGE: &str = "_storage";

pub(super) struct Settled<'a> {
    pub(super) table: &'a str,
    pub(super) minted: &'a str,
    pub(super) hosted: &'a str,
}

pub(crate) type Moved = Option<CommitResult>;

impl Txn<'_> {
    /// docs/spec/storage/ids.md, Files
    #[inline(never)]
    pub(super) fn refs_note(&self, batch: &mut WriteBatch<'_>) -> Result<(), StorageError> {
        let mut held = Vec::new();
        for write in &batch.doc_writes {
            let mut found = files_in(&write.data)?;
            if write.table == super::revision::REVISIONS
                && let Some(Value::Bytes(bytes)) = Value::decode(&write.data)
                    .map_err(|refusal| {
                        StorageError::undecoded("a batch's document", refusal.to_string())
                    })?
                    .get("value")
            {
                found.extend(files_in(bytes)?);
                found.sort_unstable();
                found.dedup();
            }
            held.extend(
                found
                    .into_iter()
                    .map(|id| (id, write.table.clone(), write.id.clone(), true)),
            );
        }
        for write in &batch.field_writes {
            let mut found = Vec::new();
            write.value.held_minted(&mut |id| {
                if Minted::decode(id).is_some_and(|minted| minted.table == STORAGE) {
                    found.push(id.to_owned());
                }
            });
            found.sort_unstable();
            found.dedup();
            let row = &write.row;
            held.extend(
                found
                    .into_iter()
                    .map(|id| (id, row.table.clone(), row.document_id.clone(), false)),
            );
        }
        self.refs_reclaim(batch)?;
        if held.is_empty() {
            return Ok(());
        }
        let fresh = batch
            .id_mappings
            .iter()
            .filter(|mapping| mapping.table == STORAGE)
            .map(|mapping| mapping.local_id.as_str())
            .collect::<FxHashSet<_>>();
        for (id, holder, holder_id, plain) in &held {
            let unsettled = fresh.contains(id.as_str())
                || self
                    .id_read(STORAGE, id)?
                    .is_some_and(|mapping| mapping.convex_id().is_none());
            if unsettled {
                let identity = self.identity_key.read();
                self.driver.keys(&mut |keys| {
                    keys.ref_write(&identity, STORAGE, id, holder, holder_id, *plain)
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

    pub(super) fn refs_drop(&self, table: &str, id: &str) -> Result<(), StorageError> {
        if Minted::decode(id).is_none_or(|minted| minted.table != table)
            || self.id_content(table, id)?.is_some()
        {
            return Ok(());
        }
        self.refs_take(table, id).map(drop)
    }

    /// docs/spec/storage/ids.md, Files
    pub(super) fn rekey(&self, settled: &[Settled<'_>]) -> Result<Moved, StorageError> {
        let mut renamed: FxHashMap<String, String> = FxHashMap::default();
        let mut named = FxHashSet::default();
        for file in settled.iter().filter(|row| row.table == STORAGE) {
            let Some(held) = self.rekey_file(file)? else {
                continue;
            };
            named.extend(held);
            renamed.insert(file.minted.to_owned(), file.hosted.to_owned());
        }
        if renamed.is_empty() {
            return Ok(None);
        }
        let mut rows = Vec::new();
        self.refs_renamed(named, &renamed, &mut rows)?;
        self.refs_commit(rows).map(Some)
    }

    /// docs/spec/storage/ids.md, Unnamed
    pub(super) fn refs_paired(
        &self,
        lineages: &[String],
        folded: Vec<RowKey>,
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
        let mut rows = folded;
        self.refs_renamed(named, &renamed, &mut rows)?;
        if rows.is_empty() {
            return Ok(None);
        }
        self.refs_commit(rows).map(Some)
    }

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
            let runtime = match self.store().runtime(&table) {
                Ok(runtime) => runtime,
                Err(StorageError::InvalidIdent(_)) => continue,
                Err(error) => return Err(error),
            };
            let Some(doc) = self.documents(&runtime, |documents| documents.read(&id))? else {
                continue;
            };
            if self.doc_renamed(&runtime, &id, &doc, &rename)? {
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

    fn rekey_file(
        &self,
        file: &Settled<'_>,
    ) -> Result<Option<Vec<(String, String)>>, StorageError> {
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
        self.refs_take(STORAGE, file.minted).map(Some)
    }

    fn doc_renamed(
        &self,
        runtime: &TableRuntime,
        id: &str,
        doc: &Doc,
        rename: &dyn Fn(&mut Value) -> bool,
    ) -> Result<bool, StorageError> {
        let mut fields = Value::Object(runtime.layout.data.decode(doc.data())?);
        if !held_renamed(&runtime.def.name, &mut fields, rename)
            .map_err(|refusal| StorageError::unread("a revision's value", &refusal))?
        {
            return Ok(false);
        }
        self.rows_write(
            &mut WriteBatch {
                doc_writes: vec![DocWrite {
                    table: runtime.def.name.clone(),
                    id: id.to_owned(),
                    data: Cow::Owned(fields.encode()),
                    creation_time: doc.creation_time(),
                    insert: false,
                }],
                ..WriteBatch::default()
            },
            CommitSource::Remote,
        )?;
        Ok(true)
    }
}

/// docs/spec/mutations/revisions.yaml, Stored
fn held_renamed(
    table: &str,
    fields: &mut Value,
    rename: &dyn Fn(&mut Value) -> bool,
) -> Result<bool, value::Refusal> {
    let mut changed = rename(fields);
    if table == super::revision::REVISIONS
        && let Some(Value::Bytes(bytes)) = fields.get_mut("value")
    {
        let mut held = Value::decode(bytes)?;
        if rename(&mut held) {
            *bytes = held.encode();
            changed = true;
        }
    }
    Ok(changed)
}

/// docs/spec/storage/ids.md, Files
fn files_in(bytes: &[u8]) -> Result<Vec<String>, StorageError> {
    let mut found = Vec::new();
    Value::minted(bytes, &mut |id| {
        if id.table == STORAGE {
            found.push(id.text());
        }
    })
    .map_err(|refusal| StorageError::undecoded("a batch's document", refusal.to_string()))?;
    found.sort_unstable();
    found.dedup();
    Ok(found)
}
