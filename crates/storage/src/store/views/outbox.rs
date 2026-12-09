//! The store's side of the outbox (docs/spec/storage/outbox.md, Reconcile): what the current
//! partition's queue and its outbox each hold that the other does not, and the commit that queues
//! a carried call again.

use rustc_hash::{FxHashMap, FxHashSet};

use super::scoped;
use crate::arena::Arenas;
use crate::keyspace::names::Kind;
use crate::outbox::{Carried, Filed, Frame, Items, Keep, Latest, Restored, rename};
use crate::push::Image;
use crate::store::id::Alias;
use crate::store::revision::REVISIONS;
use crate::store::{
    CommitMutation, CommitOptions, CommitSource, DocWrite, FileMetadata, IdMap, IdMappingContent,
    ORIGIN_FLAGS_NONE, StorageError, Txn, WriteBatch,
};
use crate::types::{CommitChanges, CommitPush, OriginKind, TablePlacement};
use value::Value;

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
    /// docs/spec/storage/outbox.md, Framed: the chain call `id`'s frame took on a peer link,
    /// which its push states (docs/spec/sync/peers.yaml, Chain).
    pub fn chain(&self, id: &str) -> Result<Option<[u8; 8]>, StorageError> {
        self.store
            .read(|txn| txn.driver.outbox_read(&mut |outbox| outbox.chain(id)))
    }

    /// docs/spec/storage/outbox.md, Kept
    pub fn keep(&self) -> Result<usize, StorageError> {
        self.store
            .read(|txn| txn.driver.outbox_keeping(&mut || txn.keep_all()))
    }

    /// docs/spec/storage/outbox.md, Restored
    pub fn restore(&self) -> Result<Restored, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read().as_ref().to_owned();
            txn.driver
                .outbox_restoring(&identity, &mut |items, latest, held| {
                    txn.restore_all(items, latest, held)
                })
        })
    }

    /// Makes the outbox hold every push the partition's queue holds, settles each live call of
    /// the partition whose push a migration cut, its held records leaving their fields, and
    /// answers its other live calls of the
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
                    .map(|(_, id)| id)
                    .collect();
                for id in &queued {
                    if txn.driver.outbox_read(&mut |outbox| outbox.holds(id))? {
                        continue;
                    }
                    if let Some(push) = txn.queued_push(id)? {
                        txn.driver.outbox_stage(txn.carried(
                            &push,
                            &CommitMutation::None,
                            false,
                        )?)?;
                    }
                }
                let held: FxHashSet<&str> = queued.iter().map(String::as_str).collect();
                let generation = txn.driver.generation();
                let (mut cut, mut replays) = (Vec::new(), Vec::new());
                for id in txn
                    .driver
                    .outbox_read(&mut |outbox| outbox.ids(&identity))?
                {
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
                    txn.held_cut(&cut)?;
                    for id in cut {
                        txn.driver.outbox_stage(Frame::Settled(id))?;
                    }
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

    /// docs/spec/storage/outbox.md, Index: the current partition's carry has queued all it
    /// answered, so the outbox holds its rows no longer.
    pub fn carried(&self) -> Result<(), StorageError> {
        self.store.read(|txn| {
            txn.driver.outbox_read(&mut crate::outbox::Outbox::release);
            Ok(())
        })
    }

    /// Queues `replayed` as a push of no device run: the deployment's run decides what it
    /// writes, as it does for a record of no field. Its arguments are the call's as the outbox
    /// holds them, read through every rename an earlier replay made, and its rows' recorded ids
    /// are renamed to the ones minted now, an insert into a table the schema no longer replicates
    /// left to the deployment's run alone, and each id the call's run minted reaches the row by
    /// the id minted now (docs/spec/storage/ids.md, Renamed). Its after-images are the plain values the call's run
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
                txn.id_rename(&inserts, &minted)?;
                let after_images = txn.replayed_images(call.images, &minted)?;
                let mutation = replayed_receipt(call.receipt, &minted);
                if !minted.is_empty() {
                    txn.driver.outbox_stage(Frame::Bound {
                        identity: txn.identity_key.read().as_ref().to_owned(),
                        pairs: minted,
                    })?;
                }
                let now_ms = crate::clock::millis(txn.store().clock.lock().next());
                let mut batch = replayed_batch(&inserts, now_ms);
                let written = crate::types::Writes {
                    images: after_images.clone(),
                    unset: Vec::new(),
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
                    counter: 0,
                    clock: 0,
                    minted: 0,
                    fields: Vec::new(),
                    held: Vec::new(),
                    uploads: 0,
                    files: Vec::new(),
                    after_images,
                    unset: Vec::new(),
                    revision_checkpoints: Vec::new(),
                };
                let options = CommitOptions {
                    source: CommitSource::Local,
                    mutation,
                    push: Some(CommitPush {
                        mutation_id: replayed.id.clone(),
                        record,
                        now_ms,
                        author: None,
                        after_images_commit_ts: false,
                        handed: None,
                        declared: Vec::new(),
                        framed: None,
                        reads: Vec::new(),
                        written,
                        swaps: Vec::new(),
                    }),
                    changes: CommitChanges::Omit,
                    commit_ts: false,
                    mutation_result_commit_ts: false,
                };
                txn.commit_batch(&mut batch, options).map(|_| ())
            })
        })
    }
}

/// A replay's batch: a local mapping of each id it minted, made at `now_ms`.
fn replayed_batch(inserts: &[(String, String)], now_ms: i64) -> WriteBatch<'static> {
    WriteBatch {
        id_mappings: inserts
            .iter()
            .map(|(table, id)| IdMap {
                table: table.clone(),
                local_id: id.clone(),
                mapping: IdMappingContent::Local,
                created_time: now_ms,
                updated_time: now_ms,
            })
            .collect(),
        ..WriteBatch::default()
    }
}

/// docs/spec/storage/outbox.md, Reconcile
fn replayed_receipt(
    receipt: Option<(String, String, Value)>,
    minted: &[(String, String)],
) -> CommitMutation {
    receipt.map_or(CommitMutation::None, |(owner, mutation_id, mut result)| {
        rename(&mut result, &minted.iter().cloned().collect());
        CommitMutation::Terminal {
            owner,
            mutation_id,
            result,
        }
    })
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
struct Restore<'a> {
    device: WriteBatch<'a>,
    remote: WriteBatch<'a>,
    /// docs/spec/storage/ids.md, Reset: `(table, from, to)`.
    pairs: Vec<(String, String, String)>,
    restored: Vec<(u64, u64)>,
    bytes: usize,
}

impl Txn<'_> {
    fn keep_all(&self) -> Result<usize, StorageError> {
        let mut kept = 0;
        for table in self.store().tables() {
            let revisions = table.name == REVISIONS;
            if table.placement != TablePlacement::Device && !revisions {
                continue;
            }
            kept += self.keep_rows(&table.name, revisions)?;
        }
        let identities = self
            .driver
            .keys(&mut |keys| keys.names_of(Kind::Identity))?;
        for identity in identities {
            kept += self.keep_pairs(&identity)?;
            kept += self.keep_files(&identity)?;
        }
        Ok(kept)
    }

    /// docs/spec/storage/ids.md, Reset: each id of `identity`'s partition minted on a device that
    /// the store files under or reaches by another, read in one walk of its lineage entries.
    fn keep_pairs(&self, identity: &str) -> Result<usize, StorageError> {
        let mut after: Option<Vec<u8>> = None;
        let mut kept = 0;
        loop {
            let mut pairs = Vec::new();
            let next = self.driver.keys(&mut |keys| {
                keys.lineage_minted(identity, after.as_deref(), lsm::STEP, &mut pairs)
            })?;
            kept += pairs.len();
            if !pairs.is_empty() {
                self.driver
                    .outbox_keep(&mut |outbox| outbox.keep_pairs(identity, &pairs))?;
            }
            let Some(next) = next else {
                return Ok(kept);
            };
            after = Some(next);
        }
    }

    fn restore_all(
        &self,
        items: &mut Items,
        latest: &Latest,
        held: &mut Vec<(u64, u64)>,
    ) -> Result<usize, StorageError> {
        let mut rows = Restore::default();
        let mut written = 0;
        while let Some(keep) = items.next()? {
            match keep {
                Keep::Row {
                    table,
                    id,
                    mut value,
                } => {
                    let extent = items.done()?;
                    let key = (table, id);
                    let restored = if latest.get(&key) == Some(&extent.0) {
                        self.driver
                            .outbox_read(&mut |outbox| outbox.rename(&mut value));
                        self.restore_row(&mut rows, &key.0, &key.1, value)?
                    } else {
                        Some(0)
                    };
                    if let Some(row) = restored {
                        written += row;
                        rows.restored.push(extent);
                        if rows.bytes >= lsm::STEP {
                            self.restore_flush(&mut rows, held)?;
                        }
                    }
                }
                Keep::Pair { table, from, to } => {
                    if self.store().validate_id_mapping_table(&table).is_err() {
                        continue;
                    }
                    rows.bytes += table.len() + from.len() + to.len();
                    rows.pairs.push((table, from, to));
                    rows.restored.push(items.done()?);
                    if rows.bytes >= lsm::STEP {
                        self.restore_flush(&mut rows, held)?;
                    }
                }
                Keep::File {
                    id,
                    content_type,
                    source,
                    created,
                    size,
                } => {
                    let metadata = FileMetadata {
                        storage_id: id,
                        sha256: String::new(),
                        size: 0,
                        content_type,
                        source,
                        created_time: created,
                        updated_time: created,
                    };
                    match self.restore_file(items, metadata, size) {
                        Ok(file) => {
                            written += file;
                            held.push(items.done()?);
                        }
                        Err(StorageError::Outbox(_)) => items.abandon()?,
                        Err(error) => return Err(error),
                    }
                }
            }
        }
        self.restore_flush(&mut rows, held)?;
        Ok(written)
    }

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
            let mut items = Vec::with_capacity(rows.len());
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
                items.push((row.id.clone(), fields));
            }
            kept += items.len();
            self.driver
                .outbox_keep(&mut |outbox| outbox.keep_rows(&identity, table, &items))?;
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
                let Some(digest) = value::Hex::array::<32>(&metadata.sha256) else {
                    continue;
                };
                let Some(content) = self.driver.keys(&mut |keys| keys.content_read(&digest))?
                else {
                    continue;
                };
                let Some(body) = self.driver.keys(&mut |keys| keys.body_read(content.id))? else {
                    continue;
                };
                let filed = Filed {
                    id: &id,
                    content_type: metadata.content_type.as_deref(),
                    source: metadata.source.as_deref(),
                    created: metadata.created_time,
                    size: body.size,
                };
                let mut index = 0;
                self.driver.outbox_keep(&mut |outbox| {
                    outbox.keep_file(identity, &filed, &mut |chunk| {
                        let Some(at) = (index < body.runs.count())
                            .then(|| body.runs.at(index))
                            .flatten()
                        else {
                            return Ok(false);
                        };
                        self.driver
                            .arenas()
                            .read_into(body.arena, at, Arenas::chunk(body.size, index), chunk)
                            .map_err(|error| self.driver.failed(error))?;
                        index += 1;
                        Ok(true)
                    })
                })?;
                kept += 1;
            }
        }
    }

    fn restore_row(
        &self,
        rows: &mut Restore<'_>,
        table: &str,
        id: &str,
        value: value::Value,
    ) -> Result<Option<usize>, StorageError> {
        let Ok(def) = self.store().def(table) else {
            return Ok(None);
        };
        let remote = table == REVISIONS;
        if def.placement != TablePlacement::Device && !remote {
            return Ok(None);
        }
        let value::Value::Object(fields) = value else {
            return Ok(None);
        };
        if self.doc_has(table, id)? {
            return Ok(Some(0));
        }
        let Some(fields) = self.schema_holds(table, fields)? else {
            return Ok(None);
        };
        let now = self.store().clock.lock().reading.now_ms();
        let write = DocWrite::encoded(&def, id, &value::Value::Object(fields).encode(), now)?;
        rows.bytes += write.data.len();
        if remote {
            rows.remote.doc_writes.push(write);
        } else {
            rows.device.doc_writes.push(write);
        }
        Ok(Some(1))
    }

    fn schema_holds(
        &self,
        table: &str,
        mut fields: value::Object,
    ) -> Result<Option<value::Object>, StorageError> {
        let runtime = self.store().runtime(table)?;
        let Some(validator) = &runtime.validator else {
            return Ok(Some(fields));
        };
        let time = fields.remove("_creationTime");
        let row = value::Value::Object(fields);
        if validator.refusal(&row, table, &self.numbers()).is_some() {
            return Ok(None);
        }
        let value::Value::Object(mut fields) = row else {
            return Ok(None);
        };
        if let Some(time) = time {
            fields.insert("_creationTime".to_owned(), time);
        }
        Ok(Some(fields))
    }

    fn restore_flush(
        &self,
        rows: &mut Restore<'_>,
        held: &mut Vec<(u64, u64)>,
    ) -> Result<(), StorageError> {
        if rows.restored.is_empty() {
            return Ok(());
        }
        let device = std::mem::take(&mut rows.device);
        let remote = std::mem::take(&mut rows.remote);
        let restored = std::mem::take(&mut rows.restored);
        let pairs = std::mem::take(&mut rows.pairs);
        rows.bytes = 0;
        self.atomic(|| {
            self.id_keep(&pairs)?;
            for (mut batch, source) in [
                (device, CommitSource::Device),
                (remote, CommitSource::Remote),
            ] {
                if !batch.doc_writes.is_empty() {
                    self.commit(
                        &mut batch,
                        &CommitOptions {
                            source,
                            ..CommitOptions::default()
                        },
                    )?;
                }
            }
            Ok(())
        })?;
        held.extend(restored);
        Ok(())
    }

    fn restore_file(
        &self,
        items: &mut Items,
        mut metadata: FileMetadata,
        size: u64,
    ) -> Result<usize, StorageError> {
        if self.id_read("_storage", &metadata.storage_id)?.is_some() {
            return Ok(0);
        }
        let stage = self.stage_open()?;
        let staged = self
            .restore_stage(items, stage, size)
            .and_then(|(sha256, size)| {
                metadata.sha256 = value::Hex::encode(&sha256);
                metadata.size = i64::try_from(size).map_err(|_| {
                    StorageError::InvalidArgument("the file is too large to size".to_owned())
                })?;
                self.atomic(|| self.file_store(stage, &metadata))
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

    fn restore_stage(
        &self,
        items: &mut Items,
        stage: u64,
        size: u64,
    ) -> Result<([u8; 32], u64), StorageError> {
        while let Some(chunk) = items.chunk()? {
            self.stage_append(stage, chunk)?;
        }
        let (sha256, staged) = self.stage_digest(stage)?;
        if staged != size {
            return Err(StorageError::Outbox(
                "a kept file's bytes are not its size".to_owned(),
            ));
        }
        Ok((sha256, staged))
    }
}
