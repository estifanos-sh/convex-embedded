//! docs/spec/storage/outbox.md, Reconcile

use rustc_hash::{FxHashMap, FxHashSet};

use super::scoped;
use crate::arena::Arenas;
use crate::keyspace::names::Kind;
use crate::outbox::{
    At, Carried, Filed, Forward, Frame, Items, Keep, Latest, Outcome, Pinned, Restored, rename,
};
use crate::push::Image;
use crate::store::id::Alias;
use crate::store::revision::REVISIONS;
use crate::store::{
    CommitMutation, CommitOptions, CommitSource, DocWrite, FileMetadata, IdMap, IdMappingContent,
    ORIGIN_FLAGS_NONE, StorageError, Txn, WriteBatch,
};
use crate::types::{CommitChanges, CommitPush, Forwarded, OriginKind, TablePlacement, Under};
use value::Value;

scoped! {
    Outbox
}

/// docs/spec/storage/outbox.md, Reconcile
pub struct Requeued {
    /// docs/spec/storage/outbox.md, Reconcile
    pub replays: Vec<Carried>,
    /// docs/spec/mutations/online.yaml, Offline
    pub waiting: Vec<(Carried, Forward, Forwarded)>,
    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/storage/outbox.md, Parked
    pub loading: Vec<Carried>,
}

pub struct Replayed {
    pub id: String,
    pub id_paths: Vec<String>,
    pub inserts: Vec<String>,
    pub schema_hash: String,
    pub module_graph_hash: String,
    /// docs/spec/errors/codes.yaml, Rejected; docs/spec/fields/sealed.yaml, Call
    pub moved: bool,
}

/// docs/spec/storage/outbox.md, Reconcile, Replay
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Settled {
    Unreplayed,
    Claimed,
    Renamed,
    Moved,
}

/// docs/spec/storage/outbox.md, Restored
pub struct Opened {
    items: Items,
    at: At,
    latest: Latest,
    unshelved: Vec<(u64, u64)>,
    damaged: usize,
    written: usize,
    pinned: Pinned,
}

impl Opened {
    /// docs/spec/storage/outbox.md, Restored
    pub fn land(&mut self, batch: Batch) -> bool {
        self.at = batch.at;
        self.unshelved.extend(batch.restored);
        self.damaged += batch.damaged;
        self.written += batch.written;
        batch.end
    }
}

/// docs/spec/storage/outbox.md, Restored
pub struct Batch {
    at: At,
    restored: Vec<(u64, u64)>,
    damaged: usize,
    written: usize,
    end: bool,
}

impl Batch {
    #[must_use]
    pub const fn written(&self) -> usize {
        self.written
    }
}

/// docs/spec/storage/outbox.md, Reconcile
#[cfg(feature = "counters")]
pub struct ReplayCommit {
    pub id: String,
    pub renames: Vec<(String, String)>,
    pub receipt: Option<(String, String)>,
}

/// docs/spec/storage/outbox.md, Reconcile
#[cfg(feature = "counters")]
pub static REPLAYED: std::sync::Mutex<Option<Vec<ReplayCommit>>> = std::sync::Mutex::new(None);

impl Outbox<'_> {
    /// docs/spec/storage/outbox.md, Kept
    pub fn keep(&self) -> Result<usize, StorageError> {
        self.store
            .read(|txn| txn.driver.outbox_keeping(&mut || txn.keep_all()))
    }

    /// docs/spec/storage/outbox.md, Restored
    pub fn land(&self) -> Result<(), StorageError> {
        self.store.read(|txn| txn.driver.outbox_land())
    }

    /// docs/spec/storage/outbox.md, Restored
    pub fn open(&self) -> Result<Option<Opened>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read().as_ref().to_owned();
            if !txn.driver.keys(&mut |keys| keys.restore_owes(&identity))? {
                return Ok(None);
            }
            Ok(txn
                .driver
                .outbox_open(&identity)?
                .map(|(items, latest, pinned)| Opened {
                    items,
                    at: At::default(),
                    latest,
                    unshelved: Vec::new(),
                    damaged: 0,
                    written: 0,
                    pinned,
                }))
        })
    }

    /// docs/spec/storage/outbox.md, Restored
    pub fn restore(&self, restoring: &Opened) -> Result<Batch, StorageError> {
        self.store.read(|txn| {
            txn.restore_batch(
                &mut restoring.items.reopened(restoring.at),
                &restoring.latest,
            )
        })
    }

    /// docs/spec/storage/outbox.md, Restored
    pub fn shelve(&self, restoring: &Opened) -> Result<Restored, StorageError> {
        self.store.read(|txn| {
            let identity = restoring.items.identity();
            txn.driver
                .outbox_shelve(&restoring.pinned, identity, &restoring.unshelved)?;
            // docs/spec/storage/outbox.md, Restored
            txn.atomic(|| txn.driver.keys(&mut |keys| keys.restore_settle(identity)))?;
            Ok(Restored {
                written: restoring.written,
                damaged: restoring.damaged,
            })
        })
    }

    /// docs/spec/storage/outbox.md, Restored
    #[cfg(feature = "counters")]
    pub fn restore_all(&self) -> Result<Restored, StorageError> {
        self.land()?;
        let Some(mut restoring) = self.open()? else {
            return Ok(Restored::default());
        };
        while !restoring.land(self.restore(&restoring)?) {}
        self.shelve(&restoring)
    }

    /// docs/spec/mutations/online.yaml, Offline; docs/spec/storage/outbox.md, Parked
    pub fn forward(
        &self,
        (mutation_id, waited): (&str, Option<&str>),
        call: (&str, &Value),
        forward: &crate::outbox::Forward,
        forwarded: Forwarded,
    ) -> Result<(), StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                if let Some(waited) = waited {
                    txn.forward_settle(waited)?;
                }
                txn.forward_queue(
                    mutation_id,
                    call,
                    &crate::outbox::Outcome::Forwarded(forward.clone()),
                )?;
                txn.origin_record_put(
                    mutation_id.as_bytes(),
                    &crate::types::Origin::PushForwarded(forwarded),
                )
            })
        })
    }

    /// docs/spec/runtime/kernel.yaml, Loaded, Gated; docs/spec/storage/outbox.md, Parked
    pub fn wait(
        &self,
        mutation_id: &str,
        call: (&str, &Value),
        parked: &crate::outbox::Outcome,
    ) -> Result<(), StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.forward_queue(mutation_id, call, parked)))
    }

    /// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/outbox.md, Parked
    pub fn regate(
        &self,
        mutation_id: &str,
        call: (&str, &Value),
        gated: &crate::outbox::Outcome,
    ) -> Result<(), StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                txn.driver
                    .outbox_stage(Frame::Settled(mutation_id.to_owned()))?;
                txn.forward_queue(mutation_id, call, gated)
            })
        })
    }

    /// docs/spec/storage/outbox.md, Forwarded
    pub fn placed(&self, mutation_id: &str, forwarded: Forwarded) -> Result<(), StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                txn.origin_record_put(
                    mutation_id.as_bytes(),
                    &crate::types::Origin::PushForwarded(forwarded),
                )
            })
        })
    }

    /// docs/spec/mutations/online.yaml, Offline; docs/spec/mutations/revisions.yaml, Called
    pub fn forwarded(
        &self,
        mutation_id: &str,
        refused: Option<(&str, &value::Value)>,
    ) -> Result<Vec<crate::types::RowKey>, StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let kept = match refused {
                    Some(refused) => txn.forward_refused(mutation_id, refused)?,
                    None => Vec::new(),
                };
                txn.forward_settle(mutation_id)?;
                Ok(kept)
            })
        })
    }

    /// docs/spec/storage/outbox.md, Reconcile; docs/spec/mutations/online.yaml, Offline
    pub fn carry(&self, carrying: &[&str]) -> Result<Requeued, StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let identity = txn.identity_key.read();
                let queued: Vec<String> = txn
                    .driver
                    .keys(&mut |keys| {
                        keys.remote_queued(&identity, std::ops::Bound::Unbounded, usize::MAX)
                    })?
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
                            &txn.queued_sealed(id)?,
                        )?)?;
                    }
                }
                let held: FxHashSet<&str> = queued.iter().map(String::as_str).collect();
                let generation = txn.driver.generation();
                let (mut cut, mut replays, mut waiting) = (Vec::new(), Vec::new(), Vec::new());
                for id in txn
                    .driver
                    .outbox_read(&mut |outbox| outbox.ids(&identity))?
                {
                    if held.contains(id.as_str()) || carrying.contains(&id.as_str()) {
                        continue;
                    }
                    if let Some(forwarded) = txn.forward_read(&id)? {
                        waiting.push((id, forwarded));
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
                    let mut requeued = Requeued {
                        replays: Vec::with_capacity(replays.len()),
                        waiting: Vec::with_capacity(waiting.len()),
                        loading: Vec::new(),
                    };
                    for id in &replays {
                        let Some(call) = outbox.read(id)? else {
                            continue;
                        };
                        match call.outcome {
                            Outcome::Parked(_) | Outcome::Gated { .. } => {
                                requeued.loading.push(call);
                            }
                            _ => requeued.replays.push(call),
                        }
                    }
                    for (id, forwarded) in std::mem::take(&mut waiting) {
                        let Some(call) = outbox.read(&id)? else {
                            continue;
                        };
                        // docs/spec/storage/outbox.md, Forwarded
                        let Outcome::Forwarded(forward) = &call.outcome else {
                            return Err(StorageError::corrupt(
                                "a forwarded call",
                                format!("call {id} has a forward record but is not forwarded"),
                            ));
                        };
                        let forward = forward.clone();
                        requeued.waiting.push((call, forward, forwarded));
                    }
                    Ok(requeued)
                })
            })
        })
    }

    /// docs/spec/storage/outbox.md, Index
    pub fn carried(&self) -> Result<(), StorageError> {
        self.store.read(|txn| {
            txn.driver.outbox_read(&mut crate::outbox::Outbox::release);
            Ok(())
        })
    }

    /// docs/spec/sync/keys.yaml, Borne
    pub fn inserted(&self) -> Result<std::collections::BTreeSet<(String, String)>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read().as_ref().to_owned();
            txn.driver.outbox_read(&mut |outbox| {
                let mut inserted = std::collections::BTreeSet::new();
                for id in outbox.ids(&identity)? {
                    inserted.extend(outbox.read(&id)?.into_iter().flat_map(|call| call.inserts));
                }
                Ok(inserted)
            })
        })
    }

    /// docs/spec/storage/ids.md, Renamed; docs/spec/storage/outbox.md, Validator, Decided
    #[expect(
        clippy::too_many_lines,
        reason = "docs/spec/storage/outbox.md, Reconcile"
    )]
    pub fn replay(&self, replayed: Replayed) -> Result<Settled, StorageError> {
        self.store.read(|txn| {
            let (recorded, settled) = txn.atomic(|| {
                // docs/spec/storage/outbox.md, Reconcile
                if txn.queued_push_held(&replayed.id)?.is_some() {
                    return Ok((None, Settled::Unreplayed));
                }
                let Some(call) = txn
                    .driver
                    .outbox_read(&mut |outbox| outbox.read(&replayed.id))?
                else {
                    return Ok((None, Settled::Unreplayed));
                };
                if call.inserts.len() != replayed.inserts.len() {
                    return Err(StorageError::Unsatisfiable(
                        "a replay mints one id for each row its call inserts".to_owned(),
                    ));
                }
                // docs/spec/storage/outbox.md, Claim, Reconcile
                let claim = match &call.outcome {
                    Outcome::Run(claim) | Outcome::Answered(_, claim) => Some(*claim),
                    Outcome::Forwarded(_) | Outcome::Parked(_) | Outcome::Gated { .. } => None,
                };
                let under = match claim {
                    Some(claim) => {
                        txn.replica_claims(&claim)?;
                        Under::Claimed(claim)
                    }
                    None => Under::Current,
                };
                let sealed = call.sealed_images()?;
                let (mut inserts, mut minted) = (Vec::new(), Vec::new());
                for ((table, recorded), fresh) in call.inserts.into_iter().zip(replayed.inserts) {
                    if txn.store().replicated_def(&table).is_err() {
                        continue;
                    }
                    if matches!(under, Under::Claimed(_)) {
                        inserts.push((table, recorded));
                    } else {
                        inserts.push((table, fresh.clone()));
                        minted.push((recorded, fresh));
                    }
                }
                #[cfg(feature = "counters")]
                let recorded = ReplayCommit {
                    id: replayed.id.clone(),
                    renames: minted.clone(),
                    receipt: match &call.outcome {
                        Outcome::Answered(receipt, _) => {
                            Some((receipt.owner.clone(), receipt.mutation.clone()))
                        }
                        Outcome::Run(_)
                        | Outcome::Forwarded(_)
                        | Outcome::Parked(_)
                        | Outcome::Gated { .. } => None,
                    },
                };
                #[cfg(not(feature = "counters"))]
                let recorded = ();
                txn.id_rename(&inserts, &minted)?;
                let sealed = txn.replayed_sealed(sealed, &minted)?;
                let after_images = txn.replayed_images(call.images, &minted)?;
                let mutation = replayed_receipt(call.outcome, &minted);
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
                        reads: Vec::new(),
                        written,
                        sealed,
                        parked: false,
                        under,
                    }),
                    changes: CommitChanges::Omit,
                    kept: crate::types::CommitKept::Carried,
                    commit_ts: false,
                    mutation_result_commit_ts: false,
                };
                let committed = txn.commit_batch(&mut batch, options)?;
                let settled = match under {
                    Under::Claimed(claim) => {
                        txn.replica_replayed(&claim, committed.commit_seq)?;
                        Settled::Claimed
                    }
                    Under::Current if replayed.moved => {
                        txn.replay_moved(&replayed.id, committed.commit_seq, now_ms)?;
                        Settled::Moved
                    }
                    Under::Current => Settled::Renamed,
                };
                Ok((Some(recorded), settled))
            })?;
            #[cfg(feature = "counters")]
            if let Some(recorded) = recorded
                && let Some(commits) = &mut *REPLAYED
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
            {
                commits.push(recorded);
            }
            #[cfg(not(feature = "counters"))]
            let _ = recorded;
            Ok(settled)
        })
    }
}

/// docs/spec/storage/outbox.md, Hidden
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
fn replayed_receipt(outcome: Outcome, minted: &[(String, String)]) -> CommitMutation {
    let Outcome::Answered(mut receipt, _) = outcome else {
        return CommitMutation::None;
    };
    rename(&mut receipt.result, &minted.iter().cloned().collect());
    CommitMutation::Terminal {
        owner: receipt.owner,
        mutation_id: receipt.mutation,
        result: receipt.result,
    }
}

impl Txn<'_> {
    /// docs/spec/fields/sealed.yaml, Image; docs/spec/storage/outbox.md, Replay
    fn replayed_sealed(
        &self,
        mut sealed: Vec<crate::types::SealedImage>,
        minted: &[(String, String)],
    ) -> Result<Vec<crate::types::SealedImage>, StorageError> {
        sealed.retain(|image| self.store().replicated_def(&image.table).is_ok());
        for image in &mut sealed {
            if let Some((_, fresh)) = minted.iter().find(|(recorded, _)| *recorded == image.row) {
                image.row.clone_from(fresh);
            } else if let Some(local) = self.local_for(
                std::slice::from_ref(&image.table),
                &image.row,
                Alias::Derive,
            )? {
                image.row = local;
            }
        }
        Ok(sealed)
    }

    /// docs/spec/errors/codes.yaml, Rejected; docs/spec/fields/sealed.yaml, Call
    fn replay_moved(&self, id: &str, commit_seq: i64, now_ms: i64) -> Result<(), StorageError> {
        let text = |text: &str| value::Value::String(text.to_owned());
        let data = value::Value::Object(value::Object::from([
            ("code", text(crate::types::Rejection::Rejected.code())),
            ("reason", text("moved")),
            (
                "message",
                text("A sealed write's envelope is sealed to an audience its row no longer has."),
            ),
        ]));
        let write = crate::types::RemoteSettlementWrite {
            mutation_id: id,
            expected_commit_seq: commit_seq,
            now_ms,
            outcome: crate::types::RemoteSettlementOutcome::Rejected {
                rejection: crate::types::Rejection::Rejected,
                schedules: Vec::new(),
                targets: Vec::new(),
                projections: Vec::new(),
            },
            rows: Some(crate::types::SettledRows::Refused {
                data: Some(std::sync::Arc::new(data)),
                reclaimed: false,
            }),
            observed: None,
        };
        self.store().validate_remote_push_settlement(&write)?;
        self.remote_settlement_write(&write).map(|_| ())
    }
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

impl Restore<'_> {
    fn pending(&self) -> bool {
        !self.restored.is_empty()
            || !self.device.doc_writes.is_empty()
            || !self.remote.doc_writes.is_empty()
    }
}

#[derive(Default)]
struct Restore<'a> {
    device: WriteBatch<'a>,
    remote: WriteBatch<'a>,
    /// docs/spec/storage/ids.md, Reset
    pairs: Vec<(String, String, String)>,
    restored: Vec<(u64, u64)>,
    bytes: usize,
}

impl Txn<'_> {
    /// docs/spec/storage/outbox.md, Restored
    pub(crate) fn restores_owe(&self) -> Result<(), StorageError> {
        let partitions = self
            .driver
            .outbox_read(&mut crate::outbox::Outbox::partitions);
        self.driver.keys(&mut |keys| {
            for partition in &partitions {
                keys.restore_owe(partition)?;
            }
            Ok(())
        })
    }

    fn keep_all(&self) -> Result<usize, StorageError> {
        let mut kept = 0;
        let identities = self
            .driver
            .keys(&mut |keys| keys.names_of(Kind::Identity))?;
        for identity in identities {
            kept += self.keep_pairs(&identity)?;
            kept += self.keep_mapped(&identity)?;
            kept += self.keep_files(&identity)?;
        }
        Ok(kept)
    }

    /// docs/spec/storage/ids.md, Reset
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

    /// docs/spec/storage/ids.md, Reset; docs/spec/storage/ids.md, First
    fn keep_mapped(&self, identity: &str) -> Result<usize, StorageError> {
        let mut kept = 0;
        for table in self.store().tables() {
            if table.placement != TablePlacement::Replicated || table.name == REVISIONS {
                continue;
            }
            let mut after: Option<String> = None;
            loop {
                let page = self.driver.keys(&mut |keys| {
                    keys.id_mappings_page(identity, &table.name, after.as_deref(), lsm::STEP)
                })?;
                let done = page.len() < lsm::STEP;
                after = page.last().map(|mapping| mapping.local_id.clone());
                let pairs: Vec<(String, String, String)> = page
                    .into_iter()
                    .filter(|mapping| {
                        value::Minted::decode(&mapping.local_id)
                            .is_some_and(|minted| minted.table == table.name)
                    })
                    .filter_map(|mapping| match mapping.mapping {
                        crate::types::IdMappingContent::Mapped { convex_id } => {
                            Some((table.name.clone(), convex_id, mapping.local_id))
                        }
                        crate::types::IdMappingContent::Placed { convex_id } => {
                            Some((table.name.clone(), mapping.local_id, convex_id))
                        }
                        _ => None,
                    })
                    .collect();
                kept += pairs.len();
                if !pairs.is_empty() {
                    self.driver
                        .outbox_keep(&mut |outbox| outbox.keep_pairs(identity, &pairs))?;
                }
                if done {
                    break;
                }
            }
        }
        Ok(kept)
    }

    /// docs/spec/storage/outbox.md, Restored
    fn restore_batch(&self, items: &mut Items, latest: &Latest) -> Result<Batch, StorageError> {
        let mut rows = Restore::default();
        let mut written = 0;
        let end = loop {
            let Some(keep) = items.next()? else {
                break true;
            };
            match keep {
                // docs/spec/storage/outbox.md, Kept
                keep @ (Keep::Row { .. } | Keep::Rejected { .. }) => {
                    let extent = items.done()?;
                    let (table, id, mut value) = match keep {
                        Keep::Row { table, id, value } => (table, id, value),
                        Keep::Rejected { id, value } => (REVISIONS.to_owned(), id, value),
                        _ => continue,
                    };
                    let key = if table == REVISIONS {
                        (String::new(), id)
                    } else {
                        (table, id)
                    };
                    let table = if key.0.is_empty() { REVISIONS } else { &key.0 };
                    // docs/spec/storage/outbox.md, Restored
                    if latest.get(&key) == Some(&extent.0)
                        && !self.driver.keys(&mut |keys| {
                            keys.restore_skips(items.identity(), (table, &key.1))
                        })?
                    {
                        self.driver
                            .outbox_read(&mut |outbox| outbox.rename(items.identity(), &mut value));
                        written += self
                            .restore_row(&mut rows, table, &key.1, value)?
                            .unwrap_or(0);
                    }
                }
                Keep::Gone { .. } | Keep::Retracted { .. } => {}
                Keep::Pair { table, from, to } => {
                    if self.store().validate_id_mapping_table(&table).is_err() {
                        continue;
                    }
                    rows.bytes += table.len() + from.len() + to.len();
                    rows.pairs.push((table, from, to));
                    rows.restored.push(items.done()?);
                }
                Keep::File {
                    id,
                    content_type,
                    source,
                    created,
                    size,
                } => {
                    if rows.pending() {
                        let at = items.before();
                        return Ok(Batch {
                            at,
                            restored: self.restore_flush(&mut rows)?,
                            damaged: items.damaged(),
                            written,
                            end: false,
                        });
                    }
                    let sealed = source.as_deref() == Some(crate::store::file::SEALED_SOURCE);
                    let metadata = FileMetadata {
                        storage_id: id,
                        sha256: String::new(),
                        size: 0,
                        content_type,
                        source: if sealed { None } else { source },
                        created_time: created,
                        updated_time: created,
                        sealed,
                    };
                    match self.restore_file(items, metadata, size) {
                        Ok((file, extent)) => {
                            return Ok(Batch {
                                at: items.after(),
                                restored: vec![extent],
                                damaged: items.damaged(),
                                written: file,
                                end: false,
                            });
                        }
                        Err(StorageError::Outbox(_)) => items.abandon()?,
                        Err(error) => return Err(error),
                    }
                }
            }
            if rows.bytes >= lsm::STEP {
                break false;
            }
        };
        Ok(Batch {
            at: items.after(),
            restored: self.restore_flush(&mut rows)?,
            damaged: items.damaged(),
            written,
            end,
        })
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
                    source: if metadata.sealed {
                        Some(crate::store::file::SEALED_SOURCE)
                    } else {
                        metadata.source.as_deref()
                    },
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
        let write = DocWrite::encoded(
            &def,
            id,
            std::borrow::Cow::Owned(value::Value::Object(fields).encode()),
            now,
        )?;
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
        let numbers = self.numbers();
        if validator.refusal(&row, table, &numbers)?.is_some() {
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

    fn restore_flush(&self, rows: &mut Restore<'_>) -> Result<Vec<(u64, u64)>, StorageError> {
        if !rows.pending() {
            return Ok(Vec::new());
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
                            kept: crate::types::CommitKept::Restored,
                            ..CommitOptions::default()
                        },
                    )?;
                }
            }
            Ok(())
        })?;
        Ok(restored)
    }

    /// docs/spec/storage/outbox.md, Restored
    fn restore_file(
        &self,
        items: &mut Items,
        mut metadata: FileMetadata,
        size: u64,
    ) -> Result<(usize, (u64, u64)), StorageError> {
        if self.id_read("_storage", &metadata.storage_id)?.is_some() {
            return Ok((0, items.done()?));
        }
        let stage = self.stage_open()?;
        let staged = self
            .restore_stage(items, stage, size)
            .and_then(|(sha256, size)| {
                metadata.sha256 = value::Hex::encode(&sha256);
                metadata.size = i64::try_from(size).map_err(|_| {
                    StorageError::InvalidArgument("the file is too large to size".to_owned())
                })?;
                let extent = items.done()?;
                self.atomic(|| self.file_store(stage, &metadata))?;
                Ok(extent)
            });
        match staged {
            Ok(extent) => {
                self.stage_forget(stage);
                Ok((1, extent))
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
