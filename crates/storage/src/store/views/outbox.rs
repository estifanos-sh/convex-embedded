//! The store's side of the outbox (docs/spec/storage/outbox.md, Reconcile): what the current
//! partition's queue and its outbox each hold that the other does not, and the commit that queues
//! a carried call again.

use rustc_hash::{FxHashMap, FxHashSet};

use super::scoped;
use crate::arena::Arenas;
use crate::keyspace::names::Kind;
use crate::outbox::{rename, Carried, Frame, Keep};
use crate::push::Image;
use crate::store::id::Alias;
use crate::store::revision::REVISIONS;
use crate::store::{
    CommitMutation, CommitOptions, CommitSource, DocWrite, FileMetadata, IdMapping,
    IdMappingContent, StorageError, Txn, WriteBatch, ORIGIN_FLAGS_NONE,
    REMOTE_PUSH_ENVELOPE_PREFIX,
};
use crate::types::{CommitChanges, CommitPush, OriginKind, TablePlacement};

scoped! {
    /// The store's side of the unsent-writes outbox (`crates/storage/src/outbox.rs`), not the core's
    /// queue of answers.
    Outbox
}

/// A carried call as this version queues it: the push fields this version names, and the ids
/// minted now for the rows its call recorded inserting, in the same order.
pub struct Replayed {
    pub id: String,
    pub id_paths: Vec<String>,
    pub inserts: Vec<String>,
    pub schema_hash: String,
    pub module_graph_hash: String,
}

impl Outbox<'_> {
    /// docs/spec/storage/outbox.md, Kept
    pub fn keep(&self) -> Result<usize, StorageError> {
        self.store.read(|txn| {
            let mut kept = 0;
            for table in txn.store().tables() {
                let revisions = table.name == REVISIONS;
                if table.placement != TablePlacement::Device && !revisions {
                    continue;
                }
                kept += txn.keep_rows(&table.name, revisions)?;
            }
            let identities = txn.driver.keys(&mut |keys| keys.names_of(Kind::Identity))?;
            for identity in identities {
                kept += txn.keep_files(&identity)?;
            }
            txn.driver.fence(false)?;
            Ok(kept)
        })
    }

    /// docs/spec/storage/outbox.md, Restored
    pub fn restore(&self) -> Result<usize, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read().as_ref().to_owned();
            let ids = txn.driver.outbox_read(&mut |outbox| outbox.kept(&identity));
            if ids.is_empty() {
                return Ok(0);
            }
            let mut rows = Restoring::default();
            let mut written = 0;
            for id in ids {
                let keep = txn
                    .driver
                    .outbox_read(&mut |outbox| outbox.keep_read(&identity, &id))?;
                match keep {
                    Some(Keep::Row { table, id, value }) => {
                        written += txn.restore_row(&mut rows, &identity, &table, &id, value)?;
                    }
                    Some(Keep::File {
                        id,
                        content_type,
                        source,
                        created,
                        bytes,
                    }) => {
                        let metadata = FileMetadata {
                            storage_id: id,
                            sha256: String::new(),
                            size: 0,
                            content_type,
                            source,
                            created_time: created,
                            updated_time: created,
                        };
                        written += txn.restore_file(&identity, metadata, &bytes)?;
                    }
                    None => {}
                }
            }
            txn.restore_flush(&mut rows)?;
            txn.driver.fence(false)?;
            Ok(written)
        })
    }

    /// Makes the outbox hold every push the partition's queue holds, settles each live call of
    /// the partition whose push a migration cut, and answers its other live calls of the
    /// partition the queue does not hold, in the order they were written: the calls a store that
    /// was reset, or a commit that did not reach the store, left to replay.
    pub fn carry(&self) -> Result<Vec<Carried>, StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let identity = txn.identity_key.read();
                let queued: Vec<String> = txn
                    .driver
                    .keys(&mut |keys| keys.remote_queued(&identity, None, usize::MAX))?
                    .into_iter()
                    .filter_map(|watermark| {
                        watermark
                            .strip_prefix(REMOTE_PUSH_ENVELOPE_PREFIX)
                            .map(str::to_owned)
                    })
                    .collect();
                for id in &queued {
                    if txn.driver.outbox_read(&mut |outbox| outbox.holds(id)) {
                        continue;
                    }
                    if let Some(push) = txn.queued_push(id)? {
                        txn.driver.outbox_stage(txn.carried(&push)?)?;
                    }
                }
                let held: FxHashSet<&str> = queued.iter().map(String::as_str).collect();
                let generation = txn.driver.generation();
                let (mut cut, mut replays) = (Vec::new(), Vec::new());
                for id in txn.driver.outbox_read(&mut |outbox| outbox.ids(&identity)) {
                    if held.contains(id.as_str()) {
                        continue;
                    }
                    let record = txn.origin_record_read(
                        generation,
                        &identity,
                        OriginKind::PushEnvelope as i64,
                        id.as_bytes(),
                    )?;
                    if record.is_some_and(|record| record.flags != ORIGIN_FLAGS_NONE) {
                        cut.push(id);
                    } else {
                        replays.push(id);
                    }
                }
                if !cut.is_empty() {
                    txn.driver.outbox_stage(Frame::Settled(cut))?;
                }
                txn.driver.outbox_read(&mut |outbox| {
                    replays
                        .iter()
                        .filter_map(|id| outbox.read(id).transpose())
                        .collect()
                })
            })
        })
    }

    /// Queues `replayed` as a push of no device run: the deployment's run decides what it
    /// writes, as it does for a record of no field. Its arguments are the call's as the outbox
    /// holds them, read through every rename an earlier replay made, and its rows' recorded ids
    /// are renamed to the ones minted now, an insert into a table the schema no longer replicates
    /// left to the deployment's run alone. Its after-images are the plain values the call's run
    /// left, which only a refusal reads, to list them as the write's revisions. A call the queue
    /// holds, or the outbox no longer does, is left as it is.
    pub fn replay(&self, replayed: Replayed) -> Result<(), StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                if txn.queued_push_held(&replayed.id)?.is_some() {
                    return Ok(());
                }
                let Some(call) = txn
                    .driver
                    .outbox_read(&mut |outbox| outbox.read(&replayed.id))?
                else {
                    return Ok(());
                };
                if call.inserts.len() != replayed.inserts.len() {
                    return Err(StorageError::Unsatisfiable(
                        "a replay mints one id for each row its call inserts".to_owned(),
                    ));
                }
                let (mut inserts, mut minted) = (Vec::new(), Vec::new());
                for ((table, recorded), fresh) in call.inserts.into_iter().zip(replayed.inserts) {
                    if txn.store().replicated_def(&table).is_ok() {
                        inserts.push((table, fresh.clone()));
                        minted.push((recorded, fresh));
                    }
                }
                let after_images = txn.replayed_images(call.images, &minted)?;
                if !minted.is_empty() {
                    txn.driver.outbox_stage(Frame::Bound(minted))?;
                }
                let time = txn.store().clock.lock().next();
                let now_ms = crate::clock::millis(time);
                let batch = WriteBatch {
                    id_mappings: inserts
                        .iter()
                        .map(|(table, id)| IdMapping {
                            table: table.clone(),
                            local_id: id.clone(),
                            mapping: IdMappingContent::Local,
                            created_time: now_ms,
                            updated_time: now_ms,
                        })
                        .collect(),
                    ..WriteBatch::default()
                };
                let record = crate::push::Push {
                    mutation_id: replayed.id.clone(),
                    logical_fingerprint: String::new(),
                    commit_seq: 0,
                    runtime: crate::push::Runtime {
                        schema_hash: replayed.schema_hash,
                        module_graph_hash: replayed.module_graph_hash,
                        contract_id: crate::CURRENT_WIRE_CONTRACT_ID.to_owned(),
                    },
                    runtime_at: 0,
                    function_name: call.path,
                    args: call.args,
                    id_paths: replayed.id_paths,
                    mutation_time: crate::clock::float(now_ms),
                    local_schedules: Vec::new(),
                    inserts: inserts
                        .iter()
                        .map(|(table, id)| crate::push::Insert {
                            table: table.clone(),
                            local_id: id.clone(),
                        })
                        .collect(),
                    reads: Vec::new(),
                    bases: Vec::new(),
                    uploads: 0,
                    files: Vec::new(),
                    after_images,
                    unset: Vec::new(),
                    revision_checkpoints: Vec::new(),
                };
                let options = CommitOptions {
                    source: CommitSource::Local,
                    mutation: CommitMutation::None,
                    push: Some(CommitPush {
                        mutation_id: replayed.id.clone(),
                        record,
                        now_ms,
                        author: None,
                        after_images_commit_ts: false,
                    }),
                    changes: CommitChanges::Omit,
                    commit_ts: false,
                    mutation_result_commit_ts: false,
                };
                txn.commit_batch(batch, options).map(|_| ())
            })
        })
    }
}

impl Txn<'_> {
    /// A carried call's images as this store names them: a row the call inserted under the id
    /// minted for it now, a hosted row under the id this store gives it (`local_for`), and each
    /// id a value names alike. An image of a table the schema no longer replicates is dropped.
    fn replayed_images(
        &self,
        images: Vec<Image>,
        minted: &[(String, String)],
    ) -> Result<Vec<Image>, StorageError> {
        let minted: FxHashMap<String, String> = minted.iter().cloned().collect();
        let mut out = Vec::with_capacity(images.len());
        for mut image in images {
            let (Image::Value { table, row_id, .. } | Image::Deleted { table, row_id }) =
                &mut image;
            if self.store().replicated_def(table).is_err() {
                continue;
            }
            let runtime = self.store().runtime(table)?;
            if let Some(fresh) = minted.get(row_id.as_str()) {
                row_id.clone_from(fresh);
            } else if let Some(local) =
                self.local_for(std::slice::from_ref(table), row_id, Alias::Derive)?
            {
                *row_id = local;
            }
            if let Image::Value { value, .. } = &mut image {
                rename(value, &minted);
                if let Some(walk) = runtime.walk.as_ref() {
                    walk.rewrite(value, &mut |tables, id| {
                        self.local_for(tables, id, Alias::Derive)
                    })?;
                }
            }
            out.push(image);
        }
        Ok(out)
    }
}

#[derive(Default)]
struct Restoring<'a> {
    device: WriteBatch<'a>,
    remote: WriteBatch<'a>,
    restored: Vec<(String, String)>,
    bytes: usize,
}

impl Txn<'_> {
    fn keep_rows(&self, table: &str, revisions: bool) -> Result<usize, StorageError> {
        let runtime = self.store().runtime(table)?;
        let generation = self.driver.generation();
        let mut after: Option<Vec<u8>> = None;
        let mut kept = 0;
        loop {
            let page = self.driver.keys(&mut |keys| {
                keys.documents_rows(
                    generation,
                    table,
                    after.as_deref(),
                    lsm::STEP,
                    &runtime.layout.data,
                )
            })?;
            let Some((identity, rows)) = page else {
                return Ok(kept);
            };
            let mut frames = Vec::with_capacity(rows.len());
            for row in &rows {
                let mut fields = runtime.layout.data.decode(row.doc.data())?;
                if revisions
                    && fields.get("origin") != Some(&value::Value::String("rejected".to_owned()))
                {
                    continue;
                }
                fields.insert(
                    "_creationTime".to_owned(),
                    value::Value::Float64(row.doc.creation_time()),
                );
                frames.push(Frame::Kept {
                    identity: identity.clone(),
                    table: table.to_owned(),
                    id: row.id.clone(),
                    value: fields,
                });
            }
            kept += frames.len();
            self.driver.outbox_append(&frames)?;
            after = rows.last().map(|row| row.key.clone());
        }
    }

    fn keep_files(&self, identity: &str) -> Result<usize, StorageError> {
        let mut after: Option<String> = None;
        let mut kept = 0;
        loop {
            let uploads = self
                .driver
                .keys(&mut |keys| keys.upload_page(identity, after.as_deref(), 64))?;
            let Some(last) = uploads.last() else {
                return Ok(kept);
            };
            after = Some(last.local_storage_id.clone());
            for upload in uploads {
                let id = upload.local_storage_id;
                let Some(metadata) = self
                    .driver
                    .keys(&mut |keys| keys.file_read(identity, &id))?
                else {
                    continue;
                };
                let Some(bytes) = self.content_bytes(&metadata.sha256)? else {
                    continue;
                };
                self.driver.outbox_append(&[Frame::File {
                    identity: identity.to_owned(),
                    id,
                    content_type: metadata.content_type,
                    source: metadata.source,
                    created: metadata.created_time,
                    bytes,
                }])?;
                kept += 1;
            }
        }
    }

    fn content_bytes(&self, sha256: &str) -> Result<Option<Vec<u8>>, StorageError> {
        let Some(digest) = value::Hex::array::<32>(sha256) else {
            return Ok(None);
        };
        let Some(content) = self.driver.keys(&mut |keys| keys.content_read(&digest))? else {
            return Ok(None);
        };
        let Some(body) = self.driver.keys(&mut |keys| keys.body_read(content.id))? else {
            return Ok(None);
        };
        let mut out = Vec::with_capacity(usize::try_from(body.size).unwrap_or(0));
        for index in 0..body.runs.count() {
            let Some(at) = body.runs.at(index) else {
                break;
            };
            self.driver
                .arenas()
                .read_into(body.arena, at, Arenas::chunk(body.size, index), &mut out)
                .map_err(|error| self.driver.failed(error))?;
        }
        Ok(Some(out))
    }

    fn restore_row(
        &self,
        rows: &mut Restoring<'_>,
        identity: &str,
        table: &str,
        id: &str,
        value: value::Value,
    ) -> Result<usize, StorageError> {
        let Ok(def) = self.store().def(table) else {
            return Ok(0);
        };
        let remote = table == REVISIONS;
        if def.placement != TablePlacement::Device && !remote {
            return Ok(0);
        }
        let value::Value::Object(fields) = value else {
            return Err(StorageError::Outbox(
                "a kept row's value is not an object".to_owned(),
            ));
        };
        let held = self.doc_has(table, id)?;
        rows.restored.push((identity.to_owned(), id.to_owned()));
        if held {
            return Ok(0);
        }
        let now = self.store().clock.lock().reading.now_ms();
        let write = DocWrite::listed(&def, id, fields, now);
        rows.bytes += write.data.len();
        if remote {
            rows.remote.doc_writes.push(write);
        } else {
            rows.device.doc_writes.push(write);
        }
        if rows.bytes >= lsm::STEP {
            self.restore_flush(rows)?;
        }
        Ok(1)
    }

    fn restore_flush(&self, rows: &mut Restoring<'_>) -> Result<(), StorageError> {
        if rows.restored.is_empty() {
            return Ok(());
        }
        let device = std::mem::take(&mut rows.device);
        let remote = std::mem::take(&mut rows.remote);
        let restored = std::mem::take(&mut rows.restored);
        rows.bytes = 0;
        self.atomic(|| {
            for (batch, source) in [
                (device, CommitSource::Device),
                (remote, CommitSource::Remote),
            ] {
                if !batch.doc_writes.is_empty() {
                    self.commit(
                        batch,
                        &CommitOptions {
                            source,
                            ..CommitOptions::default()
                        },
                    )?;
                }
            }
            self.driver.outbox_stage(Frame::Restored(restored))
        })
    }

    fn restore_file(
        &self,
        identity: &str,
        mut metadata: FileMetadata,
        bytes: &[u8],
    ) -> Result<usize, StorageError> {
        let restored = Frame::Restored(vec![(identity.to_owned(), metadata.storage_id.clone())]);
        if self.id_read("_storage", &metadata.storage_id)?.is_some() {
            self.atomic(|| self.driver.outbox_stage(restored))?;
            return Ok(0);
        }
        let stage = self.stage_open()?;
        let staged = self.stage_append(stage, bytes).and_then(|()| {
            let (sha256, size) = self.stage_digest(stage)?;
            metadata.sha256 = value::Hex::encode(&sha256);
            metadata.size = i64::try_from(size).map_err(|_| {
                StorageError::InvalidArgument("the file is too large to size".to_owned())
            })?;
            self.atomic(|| {
                self.file_store(stage, &metadata)?;
                self.driver.outbox_stage(restored)
            })
        });
        match staged {
            Ok(()) => {
                self.stage_forget(stage);
                Ok(1)
            }
            Err(error) => {
                self.stage_discard(stage);
                Err(error)
            }
        }
    }
}
