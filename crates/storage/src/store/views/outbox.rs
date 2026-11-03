//! The store's side of the outbox (docs/spec/storage/outbox.md, Reconcile): what the current
//! partition's queue and its outbox each hold that the other does not, and the commit that queues
//! a carried call again.

use rustc_hash::{FxHashMap, FxHashSet};

use super::scoped;
use crate::outbox::{rename, Carried, Frame};
use crate::push::Image;
use crate::store::id::Alias;
use crate::store::{
    CommitMutation, CommitOptions, CommitSource, IdMapping, IdMappingContent, StorageError, Txn,
    WriteBatch, ORIGIN_FLAGS_NONE, REMOTE_PUSH_ENVELOPE_PREFIX,
};
use crate::types::{CommitChanges, CommitPush, OriginKind};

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
