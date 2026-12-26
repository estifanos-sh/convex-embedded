//! docs/spec/storage/ids.md, Files, Unnamed
//! docs/spec/storage/layout.md, Refs

use std::borrow::Cow;

use value::{Minted, Value};

use super::documents::TableRuntime;
use super::id::{Alias, Sought};
use super::{
    CommitOptions, CommitResult, CommitSource, FxHashMap, FxHashSet, StorageError, Txn, WriteBatch,
};
use crate::keyspace::documents::Doc;
use crate::types::{BoundIds, DocWrite, FileMetadata, IdMap, RemoteIdMap, RowKey};

const STORAGE: &str = "_storage";

pub(super) struct Settled<'a> {
    pub(super) table: &'a str,
    pub(super) minted: &'a str,
    pub(super) hosted: &'a str,
}

/// docs/spec/storage/ids.md, Unnamed
#[derive(Default)]
pub(super) struct Filed {
    noted: FxHashMap<String, bool>,
    rows: Vec<RemoteIdMap>,
    unit: usize,
}

impl Filed {
    /// docs/spec/storage/durability.md, Savepoint
    pub(super) const fn open(&mut self) -> usize {
        std::mem::replace(&mut self.unit, self.rows.len())
    }

    pub(super) const fn keep(&mut self, outer: usize) {
        self.unit = outer;
    }

    pub(super) fn undo(&mut self, outer: usize) {
        self.rows.truncate(self.unit);
        self.noted.clear();
        self.unit = outer;
    }

    fn drain(&mut self) -> Vec<RemoteIdMap> {
        self.rows.split_off(self.unit)
    }

    pub(super) const fn drained(&self) -> bool {
        self.rows.is_empty()
    }

    fn note(&mut self, table: &str) {
        if let Some(noted) = self.noted.get_mut(table) {
            *noted = true;
        }
    }
}

pub(crate) type Moved = Option<CommitResult>;

type Rename<'a> = dyn Fn(&TableRuntime, &mut Value) -> Result<bool, StorageError> + 'a;

#[cold]
#[optimize(size)]
#[inline(never)]
fn undrained() -> StorageError {
    StorageError::Invariant(
        "a transaction filed a hosted id and renamed no row naming it".to_owned(),
    )
}

impl Txn<'_> {
    /// docs/spec/storage/ids.md, Files
    #[inline(never)]
    pub(super) fn refs_note(&self, batch: &mut WriteBatch<'_>) -> Result<(), StorageError> {
        let mut held = Vec::new();
        for write in &batch.doc_writes {
            let mut found = files_in(&write.data)?;
            let undecoded = |refusal: value::Refusal| {
                StorageError::undecoded("a batch's document", refusal.to_string())
            };
            // docs/spec/principles.yaml, Cost
            if write.table == crate::types::REVISIONS
                && let Some((_, value)) = value::Entries::new(&write.data)
                    .map_err(undecoded)?
                    .find(|(name, _)| *name == "value")
                && let Value::Bytes(bytes) = Value::decode(value).map_err(undecoded)?
            {
                found.extend(files_in(&bytes)?);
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
    pub(super) fn refs_written(&self, batch: &WriteBatch<'_>) -> Result<(), StorageError> {
        let kept = match &batch.bound {
            BoundIds::Part(kept) => kept,
            BoundIds::Row(kept) => {
                let notes = kept.notes();
                return (batch.doc_writes.iter())
                    .try_for_each(|write| self.refs_unnamed((&write.table, &write.id), &notes));
            }
        };
        for run in batch.doc_writes.chunk_by(|a, b| a.table == b.table) {
            let Some(first) = run.first() else { continue };
            let runtime = self.store().runtime(&first.table)?;
            let revisions = first.table == crate::types::REVISIONS;
            if runtime.walk.is_none() && !revisions {
                continue;
            }
            for write in run {
                let mut unnamed = Vec::new();
                let note: &mut crate::walk::Bind<'_> = &mut |tables, id| {
                    let named = match kept.unnamed(id, tables) {
                        Some(unnamed) => unnamed.to_vec(),
                        None => match self.local_sought(tables, id, Alias::Derive)? {
                            Sought::Kept(unnamed) => unnamed,
                            Sought::Unhosted | Sought::Filed(_) => return Ok(None),
                        },
                    };
                    unnamed.extend(named.into_iter().map(|table| (table, id.to_owned())));
                    Ok(None)
                };
                if revisions {
                    self.rev_rebound(&write.data, note)?;
                } else if let Some(walk) = runtime.walk.as_ref() {
                    walk.rebound(&write.data, note)?;
                }
                self.refs_unnamed((&write.table, &write.id), &unnamed)?;
            }
        }
        Ok(())
    }

    /// docs/spec/storage/ids.md, Unnamed
    fn refs_unnamed(
        &self,
        (holder, row): (&str, &str),
        unnamed: &[(String, String)],
    ) -> Result<(), StorageError> {
        if unnamed.is_empty() {
            return Ok(());
        }
        let mut filed = self.filed.borrow_mut();
        for (table, _) in unnamed {
            filed.note(table);
        }
        drop(filed);
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            unnamed
                .iter()
                .try_for_each(|(table, id)| keys.ref_write(&identity, table, id, holder, row, true))
        })
    }

    /// docs/spec/storage/ids.md, Unnamed
    pub(super) fn refs_file(&self, mapping: &IdMap) -> Result<(), StorageError> {
        let Some(hosted) = mapping.mapping.hosted() else {
            return Ok(());
        };
        let table = mapping.table.as_str();
        if super::EmbeddedStore::system(table) {
            return Ok(());
        }
        let held = self.filed.borrow().noted.get(table).copied();
        let noted = if let Some(noted) = held {
            noted
        } else {
            let identity = self.identity_key.read();
            let noted = self
                .driver
                .keys(&mut |keys| keys.refs_any(&identity, table))?;
            (self.filed.borrow_mut().noted).insert(table.to_owned(), noted);
            noted
        };
        if noted {
            self.filed.borrow_mut().rows.push(RemoteIdMap {
                table: table.to_owned(),
                server_document_id: hosted.to_owned(),
                local_document_id: mapping.local_id.clone(),
            });
        }
        Ok(())
    }

    /// docs/spec/storage/ids.md, Unnamed
    pub(super) fn refs_filed(&self) -> Result<Moved, StorageError> {
        let mut rows = Vec::new();
        let filed = self.filed.borrow_mut().drain();
        for RemoteIdMap {
            table,
            server_document_id: hosted,
            local_document_id: minted,
        } in filed
        {
            let named = self.refs_take(&table, &hosted)?;
            if minted == hosted {
                continue;
            }
            let renamed = rows.len();
            self.refs_renamed(
                named,
                &|runtime, fields| {
                    let bind: &mut crate::walk::Bind<'_> = &mut |tables, id| {
                        Ok((id == hosted && tables.contains(&table)).then(|| minted.clone()))
                    };
                    if runtime.def.name == crate::types::REVISIONS {
                        return self.rev_rewrite(fields, bind);
                    }
                    (runtime.walk.as_ref()).map_or(Ok(false), |walk| walk.rewrite(fields, bind))
                },
                &mut rows,
            )?;
            // docs/spec/mutations/revisions.yaml, Refused
            // docs/spec/principles.yaml, Cost
            if (rows.iter().skip(renamed)).any(|row| row.table == crate::types::REVISIONS) {
                self.refs_carded([hosted, minted], &mut rows)?;
            }
        }
        if rows.is_empty() {
            return Ok(None);
        }
        self.refs_commit(rows).map(Some)
    }

    /// docs/spec/mutations/revisions.yaml, Refused
    fn refs_carded(&self, places: [String; 2], rows: &mut Vec<RowKey>) -> Result<(), StorageError> {
        let now_ms = self.store().clock.lock().reading.now_ms();
        let places = places.into_iter().map(|place| (place, None)).collect();
        let mut batch = self.rev_carded(places, now_ms)?;
        let written = batch.doc_writes.iter().map(|write| &write.id);
        rows.extend(
            (written.chain(batch.deletes.iter().map(|delete| &delete.id))).map(|id| RowKey {
                table: crate::types::REVISIONS.to_owned(),
                document_id: id.clone(),
            }),
        );
        self.rows_write(&mut batch, CommitSource::Remote).map(drop)
    }

    /// docs/spec/storage/ids.md, Unnamed
    pub(super) fn refs_drained(&self) -> Result<(), StorageError> {
        if self.filed.borrow().drained() {
            Ok(())
        } else {
            Err(undrained())
        }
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
        self.refs_renamed(
            named,
            &|runtime, fields| {
                held_renamed(&runtime.def.name, fields, &|value| {
                    value.rename(&|text| renamed.get(text).cloned())
                })
                .map_err(|refusal| StorageError::unread("a revision's value", &refusal))
            },
            &mut rows,
        )?;
        self.refs_commit(rows).map(Some)
    }

    fn refs_renamed(
        &self,
        named: impl IntoIterator<Item = (String, String)>,
        rename: &Rename<'_>,
        rows: &mut Vec<RowKey>,
    ) -> Result<(), StorageError> {
        for (table, id) in named {
            let runtime = match self.store().runtime(&table) {
                Ok(runtime) => runtime,
                Err(StorageError::InvalidIdent(_)) => continue,
                Err(error) => return Err(error),
            };
            let Some(doc) = self.documents(&runtime, |documents| documents.read(&id))? else {
                continue;
            };
            if self.doc_renamed(&runtime, &id, &doc, rename)? {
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
        rename: &Rename<'_>,
    ) -> Result<bool, StorageError> {
        let mut fields = Value::Object(runtime.layout.data.decode(doc.data())?);
        if !rename(runtime, &mut fields)? {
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
    if table == crate::types::REVISIONS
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
