//! docs/spec/storage/outbox.md, Reconcile

use rustc_hash::FxHashSet;
use std::collections::{BTreeMap, BTreeSet};

use crate::arena::Arenas;
use crate::keyspace::names::Kind;
use crate::keyspace::schedules::SCHEDULED_FUNCTIONS;
use crate::outbox::{
    At, Carried, Filed, Forward, Frame, Items, Keep, Latest, Outcome, Pinned, Restored,
};
use crate::push::Image;
use crate::store::id::Alias;
use crate::store::receivers::scoped;
use crate::store::revision::{Left, Refused, Subject};
use crate::store::{
    CommitMutation, CommitOptions, CommitSource, DocWrite, FileMetadata, IdMap, IdMappingContent,
    StorageError, Txn, WriteBatch,
};
use crate::types::Origin;
use crate::types::REVISIONS;
use crate::types::{CommitChanges, CommitPush, Forwarded, OriginKind, TablePlacement, Under};
use value::Value;

scoped! {
    Outbox
}

/// docs/spec/mutations/revisions.yaml, Called
pub type Held = std::collections::BTreeMap<(String, String), String>;

/// docs/spec/mutations/revisions.yaml, Called
#[derive(Debug, Clone)]
pub enum Maker {
    Held(String),
    /// docs/spec/storage/outbox.md, Refused
    Unheld {
        account: (String, String),
        signed_out: String,
    },
    Unnamed(String),
}

/// docs/spec/storage/outbox.md, Reconcile
/// docs/spec/storage/outbox.md, Crossed
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Witness {
    #[default]
    Uncrossed,
    Crossed,
}

impl Witness {
    #[must_use]
    pub const fn crossed(self) -> bool {
        matches!(self, Self::Crossed)
    }
}

/// docs/spec/fields/sealed.yaml, Quoted
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quotes {
    Whole,
    Coded,
}

impl Quotes {
    pub(crate) const fn coded(self) -> bool {
        matches!(self, Self::Coded)
    }
}

/// docs/spec/storage/outbox.md, Parked, Crossed
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Waited {
    pub witness: Witness,
    /// docs/spec/fields/base.yaml, Landed
    pub landed: Option<i64>,
}

impl Waited {
    pub(crate) const LOST: Self = Self {
        witness: Witness::Crossed,
        landed: None,
    };
}

#[derive(Default)]
pub struct Requeued {
    /// docs/spec/storage/outbox.md, Reconcile
    pub replays: Vec<Carried>,
    /// docs/spec/storage/outbox.md, Hidden
    pub replayed: BTreeMap<String, BTreeSet<String>>,
    /// docs/spec/mutations/online.yaml, Offline
    pub waiting: Vec<(Carried, Forward, (Forwarded, Witness))>,
    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/storage/outbox.md, Parked, Crossed
    pub loading: Vec<(Carried, Waited)>,
    /// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/end.md, Reopen
    pub gone: Vec<String>,
    /// docs/spec/runtime/kernel.yaml, Acked
    pub named: Vec<(u64, Vec<String>)>,
    /// docs/spec/storage/outbox.md, Refused
    pub filed: Vec<crate::types::RowKey>,
    /// docs/spec/storage/migration.md, Policy
    pub cut: Vec<CutFrames>,
}

/// docs/spec/sync/peers.yaml, Unsigned
pub struct CutFrames {
    pub mutation_id: String,
    pub room: String,
    pub header: Vec<u8>,
    pub rooms: Vec<(String, Vec<u32>)>,
}

pub struct Replayed {
    pub id: String,
    pub id_paths: Vec<String>,
    pub schema_hash: String,
    pub module_graph_hash: String,
    /// docs/spec/fields/sealed.yaml, Quoted
    pub quotes: crate::Quotes,
}

/// docs/spec/storage/outbox.md, Restored
pub struct Opened {
    items: Items,
    at: At,
    latest: Latest,
    unshelved: Vec<(u64, u64)>,
    damaged: usize,
    written: usize,
    untold: Vec<String>,
    pinned: Pinned,
}

impl Opened {
    /// docs/spec/storage/outbox.md, Restored
    pub fn land(&mut self, batch: Batch) -> bool {
        self.at = batch.at;
        self.unshelved.extend(batch.restored);
        self.damaged += batch.damaged;
        self.written += batch.written;
        self.untold.extend(batch.untold);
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
    /// docs/spec/storage/outbox.md, Restored
    untold: Vec<String>,
    /// docs/spec/sync/keys.yaml, Borne
    keyed: bool,
}

impl Batch {
    #[must_use]
    pub const fn written(&self) -> usize {
        self.written
    }

    /// docs/spec/sync/keys.yaml, Borne
    #[must_use]
    pub const fn keyed(&self) -> bool {
        self.keyed
    }
}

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
                    untold: Vec::new(),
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
            let cut = txn.atomic(|| {
                // docs/spec/storage/outbox.md, Restored
                let mut cut = Vec::new();
                for id in &restoring.untold {
                    cut.extend(txn.cut_frames_settle(id)?);
                }
                txn.driver.keys(&mut |keys| keys.restore_settle(identity))?;
                Ok(cut)
            })?;
            Ok(Restored {
                written: restoring.written,
                damaged: restoring.damaged,
                cut,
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
        (forwarded, witness): (Forwarded, Witness),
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
                // docs/spec/fields/base.yaml, Restart
                if witness.crossed() {
                    txn.laid_write(mutation_id, Waited::LOST)?;
                }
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
        (parked, waited): (&crate::outbox::Outcome, Waited),
    ) -> Result<(), StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                txn.forward_queue(mutation_id, call, parked)?;
                // docs/spec/storage/outbox.md, Crossed
                let identity = txn.identity_key.read();
                if txn.laid_read(&identity, mutation_id)?.is_none() {
                    // docs/spec/fields/base.yaml, Restart
                    let waited = match waited.landed {
                        Some(landed) if !txn.landing_named(landed)? => Waited::LOST,
                        _ => waited,
                    };
                    txn.laid_write(mutation_id, waited)?;
                }
                Ok(())
            })
        })
    }

    /// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/outbox.md, Parked
    pub fn regate(
        &self,
        mutation_id: &str,
        call: (&str, &Value),
        gated: &crate::outbox::Outcome,
    ) -> Result<(), StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.regate(mutation_id, call, gated)))
    }

    /// docs/spec/storage/outbox.md, Forwarded, Crossed
    pub fn placed(&self, mutation_id: &str, forwarded: Forwarded) -> Result<Witness, StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let identity = txn.identity_key.read();
                let waited = txn.laid_carry(&identity, mutation_id)?;
                txn.origin_record_put(
                    mutation_id.as_bytes(),
                    &crate::types::Origin::PushForwarded(forwarded),
                )?;
                Ok(waited.witness)
            })
        })
    }

    /// docs/spec/storage/outbox.md, Late
    pub fn next(
        &self,
        mutation_id: &str,
        replica: crate::Replica,
    ) -> Result<Option<u64>, StorageError> {
        self.store
            .read(|txn| txn.forward_next(mutation_id, replica))
    }

    /// docs/spec/sync/auth/switch.yaml, Refused; docs/spec/mutations/revisions.yaml, Called
    pub fn refused(
        &self,
        maker: &Maker,
        (mutation_id, path, args): (&str, &str, &value::Value),
        refused: (&str, &value::Value),
    ) -> Result<Vec<crate::types::RowKey>, StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let call = (path, args.clone());
                txn.made_refused(maker, (mutation_id, call), refused)
            })
        })
    }

    /// docs/spec/mutations/online.yaml, Offline; docs/spec/mutations/revisions.yaml, Called;
    /// docs/spec/runtime/tabs.yaml, Receipt
    pub fn forwarded(
        &self,
        mutation_id: &str,
        refused: Option<(&str, Option<(&str, &value::Value)>)>,
        makers: (&Held, &str),
    ) -> Result<Vec<crate::types::RowKey>, StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let made = match refused {
                    Some((error, kept)) => {
                        txn.forward_refused(mutation_id, error, makers)?.zip(kept)
                    }
                    None => None,
                };
                txn.forward_settle(mutation_id)?;
                let Some(((maker, call), refused)) = made else {
                    return Ok(Vec::new());
                };
                txn.made_refused(&maker, (mutation_id, (&call.path, call.args)), refused)
            })
        })
    }

    /// docs/spec/storage/outbox.md, Refused
    pub fn file_refused(&self) -> Result<Vec<crate::types::RowKey>, StorageError> {
        self.store.read(|txn| txn.atomic(|| txn.refused_file()))
    }

    /// docs/spec/storage/outbox.md, Reconcile; docs/spec/mutations/online.yaml, Offline
    pub fn carry(&self, carrying: &[&str], given: &[&str]) -> Result<Requeued, StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let identity = txn.identity_key.read();
                let ids = txn.driver.keys(&mut |keys| {
                    keys.remote_queued(&identity, std::ops::Bound::Unbounded, usize::MAX)
                })?;
                let (mut queued, mut cut) = (Vec::with_capacity(ids.len()), Vec::new());
                for (_, id) in ids {
                    match txn.queued_origin(OriginKind::PushCut, id.as_bytes())? {
                        Some(Origin::PushCut(envelope)) => cut.push((id, envelope)),
                        _ => queued.push(id),
                    }
                }
                txn.queued_laid(&queued)?;
                let held: FxHashSet<&str> = queued
                    .iter()
                    .chain(cut.iter().map(|(id, _)| id))
                    .map(String::as_str)
                    .collect();
                let (mut replays, mut waiting) = (Vec::new(), Vec::new());
                let answering = txn.queued_hidden(&queued)?;
                let skipped = |id: &str| held.contains(id) || carrying.contains(&id);
                for (id, strayed) in txn.put_back(&identity, &skipped)? {
                    if strayed {
                        replays.push(id);
                        continue;
                    }
                    if let Some(forwarded) = txn.forward_read(&identity, &id)? {
                        waiting.push((id, forwarded));
                        continue;
                    }
                    replays.push(id);
                }
                let (mut undone, refused) = txn.cut_settle(cut)?;
                let mut unqueued = Vec::new();
                let (mut requeued, loading) = txn.driver.outbox_read(&mut |outbox| {
                    let mut requeued = Requeued {
                        replays: Vec::with_capacity(replays.len()),
                        waiting: Vec::with_capacity(waiting.len()),
                        ..Requeued::default()
                    };
                    let mut loading = Vec::new();
                    for id in given {
                        if !outbox.holds(id)? {
                            requeued.gone.push((*id).to_owned());
                        }
                    }
                    for id in &answering {
                        if let Some(call) = outbox.read(id)? {
                            requeued.replayed.insert(call.id.clone(), call.tables());
                        }
                    }
                    for id in &replays {
                        let Some(call) = outbox.read(id)? else {
                            continue;
                        };
                        if call.cut {
                            unqueued.push(call);
                            continue;
                        }
                        match call.outcome {
                            Outcome::Parked(_) | Outcome::Gated { .. } => loading.push(call),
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
                    Ok((requeued, loading))
                })?;
                undone.extend(txn.cut_unqueued(&identity, unqueued)?);
                requeued.named = txn.held_awaited()?;
                requeued.filed = txn.refused_file()?;
                requeued.filed.extend(undone);
                requeued.cut = refused;
                // docs/spec/storage/outbox.md, Crossed
                for call in loading {
                    let waited = txn.laid_carry(&identity, &call.id)?;
                    requeued.loading.push((call, waited));
                }
                Ok(requeued)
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

    /// docs/spec/storage/outbox.md, Claim, Validator, Decided
    pub fn replay(&self, replayed: Replayed) -> Result<(), StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                // docs/spec/storage/outbox.md, Reconcile
                if txn.queued_push_held(&replayed.id)?.is_some() {
                    return Ok(());
                }
                let Some(call) = txn
                    .driver
                    .outbox_read(&mut |outbox| outbox.read(&replayed.id))?
                else {
                    return Ok(());
                };
                let claim = replayed_claim(&call.outcome)?;
                let principal = txn.store().identity_key.read();
                txn.driver
                    .keys(&mut |keys| keys.keyrings_unseal(&principal, &call.seals.entries))?;
                txn.replica_claims(&claim)?;
                let under = Under::Claimed(claim);
                let owed = call.seals.owed.clone();
                let sealed = txn.replayed_sealed(call.sealed_images()?)?;
                let inserts: Vec<(String, String)> = call
                    .inserts
                    .into_iter()
                    .filter(|(table, _)| txn.store().replicated_def(table).is_ok())
                    .collect();
                let after_images = txn.replayed_images(call.images)?;
                let mutation = replayed_receipt(call.outcome);
                let now_ms = crate::clock::millis(txn.store().clock.lock().next());
                let local_schedules = call.allocated.ids();
                let mut batch = replayed_batch(&inserts, now_ms);
                batch.schedules = txn.replayed_jobs(call.allocated.schedules, &replayed.id)?;
                let record = crate::push::Push {
                    mutation_id: replayed.id.clone(),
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
                    // docs/spec/storage/outbox.md, Claim
                    mutation_time: crate::clock::float(claim.time),
                    local_schedules,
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
                    uploads: call.allocated.uploads,
                    files: Vec::new(),
                    after_images,
                    unset: Vec::new(),
                    revision_checkpoints: Vec::new(),
                };
                let written = replayed_writes(&record);
                let options = CommitOptions {
                    source: CommitSource::Local,
                    mutation,
                    push: Some(CommitPush {
                        mutation_id: replayed.id.clone(),
                        record,
                        now_ms,
                        author: None,
                        after_images_commit_ts: false,
                        handed: crate::Handed::Unnamed,
                        declared: Vec::new(),
                        reads: Vec::new(),
                        shown: Vec::new(),
                        written,
                        sealed,
                        seals: call.seals,
                        parked: false,
                        under,
                        replica: None,
                    }),
                    changes: CommitChanges::Omit,
                    kept: crate::types::CommitKept::Carried,
                    commit_ts: false,
                    mutation_result_commit_ts: false,
                };
                let committed = txn.commit_batch(&mut batch, options)?;
                // docs/spec/storage/outbox.md, Rejected
                txn.origin_record_put(
                    replayed.id.as_bytes(),
                    &crate::types::Origin::PushReplayed(replayed.quotes),
                )?;
                txn.replayed_owed(&owed, committed.commit_seq)?;
                txn.replica_replayed(&claim, committed.commit_seq)
            })
        })
    }
}

/// docs/spec/storage/outbox.md, Claim, Reconcile
fn replayed_claim(outcome: &Outcome) -> Result<crate::Claim, StorageError> {
    match outcome {
        Outcome::Run(claim) | Outcome::Answered(_, claim) => Ok(*claim),
        Outcome::Forwarded(_)
        | Outcome::Parked(_)
        | Outcome::Gated { .. }
        | Outcome::Refused { .. } => Err(StorageError::Invariant(
            "a replayed call carries its claim".to_owned(),
        )),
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

/// docs/spec/sync/peers.yaml, Effects; docs/spec/storage/outbox.md, Base
fn replayed_writes(push: &crate::push::Push) -> crate::types::Writes {
    let inserted = push.inserted();
    let patched = push.after_images.iter().filter_map(|image| match image {
        Image::Value { value, .. } if !inserted.contains(&image.row()) => {
            let (table, row_id) = image.row();
            Some(crate::types::Patched {
                table: table.to_owned(),
                row_id: row_id.to_owned(),
                set: value.clone(),
                unset: Vec::new(),
            })
        }
        Image::Value { .. } | Image::Deleted { .. } => None,
    });
    crate::types::Writes(patched.collect())
}

/// docs/spec/storage/outbox.md, Reconcile
fn replayed_receipt(outcome: Outcome) -> CommitMutation {
    let Outcome::Answered(receipt, _) = outcome else {
        return CommitMutation::None;
    };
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
    ) -> Result<Vec<crate::types::SealedImage>, StorageError> {
        sealed.retain(|image| self.store().replicated_def(&image.table).is_ok());
        for image in &mut sealed {
            if let Some(local) = self.local_for(
                std::slice::from_ref(&image.table),
                &image.row,
                Alias::Derive,
            )? {
                image.row = local;
            }
        }
        Ok(sealed)
    }

    /// docs/spec/storage/migration.md, Policy
    fn cut_settle(
        &self,
        cut: Vec<(String, Vec<u8>)>,
    ) -> Result<(Vec<crate::types::RowKey>, Vec<CutFrames>), StorageError> {
        if cut.is_empty() {
            return Ok(Default::default());
        }
        let mut ids = Vec::with_capacity(cut.len());
        let (mut pushes, mut envelopes) = (Vec::new(), Vec::new());
        for (id, envelope) in cut {
            pushes.push(self.queued_pushed(&id, &envelope)?);
            envelopes.push(envelope);
            ids.push(id);
        }
        let mut shows = self.held_cut(&ids)?;
        let now_ms = crate::clock::millis(self.store().clock.lock().next());
        let mut undone = self.rev_cut(&pushes, now_ms)?;
        let mut places = Vec::with_capacity(ids.len());
        for (push, envelope) in pushes.into_iter().zip(envelopes) {
            places.push(push.commit_seq);
            let mutation_id = push.mutation_id.clone();
            let view = crate::store::codec::push_view(&envelope)?;
            let whole = std::cell::OnceCell::from(push);
            let mut settling = Subject::new(&mutation_id, Some((&envelope, &view)), &whole);
            settling.left = Left::new(shows.remove(&mutation_id).unwrap_or_default());
            if let Some(filed) = self.cut_file(&settling, now_ms)? {
                undone.extend(filed.rows);
            }
        }
        let mut refused = Vec::new();
        for (id, commit_seq) in ids.into_iter().zip(places) {
            self.header_delete(commit_seq)?;
            refused.extend(self.cut_frames_settle(&id)?);
            self.origin_delete(OriginKind::PushCut, id.as_bytes())?;
            self.origin_delete(OriginKind::PushLaid, id.as_bytes())?;
            self.push_records_delete(&id)?;
            self.driver.outbox_stage(Frame::Settled(id))?;
        }
        self.queued_drain()?;
        Ok((undone, refused))
    }

    /// docs/spec/storage/outbox.md, Reconcile, Rejected
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn cut_unqueued(
        &self,
        identity: &str,
        calls: Vec<Carried>,
    ) -> Result<Vec<crate::types::RowKey>, StorageError> {
        let mut rows = Vec::new();
        for call in calls {
            if let Outcome::Answered(receipt, _) = &call.outcome {
                self.receipt_write(&receipt.owner, &receipt.mutation, &receipt.result)?;
            }
            let refused = Refused::of(crate::types::Rejection::Rejected, None);
            let kept = self.called_under(
                identity,
                (&call.id, (&call.path, call.args)),
                (refused.code(), &refused.failure(crate::Quotes::Coded)),
                false,
            )?;
            rows.extend(kept.rows);
            self.origin_delete(OriginKind::PushLaid, call.id.as_bytes())?;
            self.driver.outbox_stage(Frame::Settled(call.id))?;
        }
        Ok(rows)
    }

    pub(crate) fn replayed_images(&self, images: Vec<Image>) -> Result<Vec<Image>, StorageError> {
        let mut out = Vec::with_capacity(images.len());
        for mut image in images {
            let row = match &mut image {
                Image::Value {
                    table,
                    row_id,
                    value,
                    ..
                } => (table, row_id, Some(value)),
                Image::Deleted { table, row_id } => (table, row_id, None),
            };
            if self.replayed_row(row)? {
                out.push(image);
            }
        }
        Ok(out)
    }

    /// docs/spec/storage/outbox.md, Seals
    fn replayed_owed(&self, owed: &[crate::KeyringOwed], seq: i64) -> Result<(), StorageError> {
        if owed.is_empty() {
            return Ok(());
        }
        let push = u64::try_from(seq).unwrap_or_default();
        let principal = self.store().identity_key.read();
        self.driver.keys(&mut |keys| {
            for owed in owed {
                let owed = crate::KeyringOwed {
                    push,
                    ..owed.clone()
                };
                keys.keyrings_owe(&principal, &owed);
            }
            Ok(())
        })
    }

    pub(crate) fn replayed_written(
        &self,
        written: crate::types::Writes,
    ) -> Result<crate::types::Writes, StorageError> {
        let mut out = Vec::with_capacity(written.0.len());
        for mut row in written.0 {
            if self.replayed_row((&mut row.table, &mut row.row_id, Some(&mut row.set)))? {
                out.push(row);
            }
        }
        Ok(crate::types::Writes(out))
    }

    fn replayed_row(
        &self,
        (table, row_id, value): (&mut String, &mut String, Option<&mut Value>),
    ) -> Result<bool, StorageError> {
        if self.store().replicated_def(table).is_err() {
            return Ok(false);
        }
        let runtime = self.store().runtime(table)?;
        if let Some(local) = self.local_for(std::slice::from_ref(table), row_id, Alias::Derive)? {
            *row_id = local;
        }
        if let Some(value) = value
            && let Some(walk) = runtime.walk.as_ref()
        {
            walk.rewrite(value, &mut |tables, id| {
                self.local_for(tables, id, Alias::Derive)
            })?;
        }
        Ok(true)
    }
}

impl Restore<'_> {
    fn pending(&self) -> bool {
        !self.restored.is_empty()
            || self.invalid
            || !self.jobs.is_empty()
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
    /// docs/spec/sync/keys.yaml, Borne
    keyrings: Vec<crate::types::SealEntry>,
    /// docs/spec/mutations/scheduler.yaml, Ended
    jobs: Vec<crate::types::ScheduledJob>,
    /// docs/spec/mutations/revisions.yaml, Refused
    refused: std::collections::BTreeSet<String>,
    /// docs/spec/storage/outbox.md, Restored
    invalid: bool,
    restored: Vec<(u64, u64)>,
    untold: Vec<String>,
    bytes: usize,
}

impl Txn<'_> {
    /// docs/spec/storage/outbox.md, Restored
    pub(crate) fn restores_owe(&self) -> Result<(), StorageError> {
        let partitions = self
            .driver
            .outbox_read(&mut crate::outbox::Outbox::partitions);
        self.driver.keys(&mut |keys| {
            keys.restore_refuse(false);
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
            kept += self.keep_keyrings(&identity)?;
        }
        Ok(kept)
    }

    /// docs/spec/storage/outbox.md, Kept; docs/spec/sync/keys.yaml, Borne
    fn keep_keyrings(&self, identity: &str) -> Result<usize, StorageError> {
        let roots = self
            .driver
            .keys(&mut |keys| keys.keyrings_unlanded(identity))?;
        if !roots.is_empty() {
            self.driver
                .outbox_keep(&mut |outbox| outbox.keep_keyrings(identity, &roots))?;
        }
        Ok(roots.len())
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
                keep @ (Keep::Framed { .. } | Keep::Pushed { .. }) => {
                    rows.untold.extend(self.restore_room(items, latest, keep)?);
                }
                // docs/spec/mutations/scheduler.yaml, Ended
                Keep::Job { id, value } => {
                    written += self.restore_job(&mut rows, items, latest, id, value)?;
                }
                // docs/spec/sync/keys.yaml, Borne
                Keep::Keyring { entries } => {
                    rows.bytes += entries.iter().map(|entry| entry.bytes.len()).sum::<usize>();
                    rows.keyrings.extend(entries);
                    rows.restored.push(items.done()?);
                }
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
                    url,
                    created,
                    size,
                } => {
                    if rows.pending() {
                        let at = items.before();
                        return self.restored(&mut rows, (at, items.damaged()), (written, false));
                    }
                    let metadata = FileMetadata {
                        storage_id: id,
                        sha256: String::new(),
                        size: 0,
                        content_type,
                        created_time: Some(created),
                        updated_time: created,
                        state: crate::store::file::restored(url.as_deref()),
                    };
                    let named = url.as_deref() != Some(crate::store::file::UNNAMED_URL);
                    match self.restore_file(items, (metadata, named), size) {
                        Ok((file, extent)) => {
                            return Ok(Batch {
                                at: items.after(),
                                restored: vec![extent],
                                damaged: items.damaged(),
                                written: file,
                                end: false,
                                untold: std::mem::take(&mut rows.untold),
                                keyed: false,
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
        self.restored(&mut rows, (items.after(), items.damaged()), (written, end))
    }

    fn restored(
        &self,
        rows: &mut Restore<'_>,
        (at, damaged): (At, usize),
        (written, end): (usize, bool),
    ) -> Result<Batch, StorageError> {
        let keyed = !rows.keyrings.is_empty();
        Ok(Batch {
            at,
            keyed,
            restored: self.restore_flush(rows)?,
            damaged,
            written,
            end,
            untold: std::mem::take(&mut rows.untold),
        })
    }

    fn keep_files(&self, identity: &str) -> Result<usize, StorageError> {
        let mut after: Option<String> = None;
        let mut kept = 0;
        loop {
            let page = self.driver.keys(&mut |keys| {
                keys.id_mappings_page(identity, "_storage", after.as_deref(), 64)
            })?;
            let Some(last) = page.last() else {
                return Ok(kept);
            };
            after = Some(last.local_id.clone());
            for mapping in page {
                if mapping.mapping != crate::types::IdMappingContent::Local {
                    continue;
                }
                let id = mapping.local_id;
                let Some(metadata) = self
                    .driver
                    .keys(&mut |keys| keys.file_read(identity, &id))?
                else {
                    continue;
                };
                let named = self
                    .driver
                    .keys(&mut |keys| keys.upload_read(identity, &id))?
                    .is_some();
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
                let Some(created) = metadata.created_time else {
                    continue;
                };
                let filed = Filed {
                    id: &id,
                    content_type: metadata.content_type.as_deref(),
                    url: if metadata.sealed() {
                        Some(crate::store::file::SEALED_URL)
                    } else {
                        (!named).then_some(crate::store::file::UNNAMED_URL)
                    },
                    created,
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

    /// docs/spec/storage/outbox.md, Replay
    fn replayed_jobs(
        &self,
        jobs: Vec<crate::types::ScheduledJob>,
        call: &str,
    ) -> Result<Vec<crate::types::ScheduledJob>, StorageError> {
        let mut unheld = Vec::with_capacity(jobs.len());
        for mut job in jobs {
            if self.schedule_read(&job.job_id)?.is_none() {
                job.call = Some(call.to_owned());
                unheld.push(job);
            }
        }
        Ok(unheld)
    }

    /// docs/spec/mutations/scheduler.yaml, Ended
    fn restore_job(
        &self,
        rows: &mut Restore<'_>,
        items: &mut Items,
        latest: &Latest,
        id: String,
        mut value: Value,
    ) -> Result<usize, StorageError> {
        let extent = items.done()?;
        let key = (SCHEDULED_FUNCTIONS.to_owned(), id);
        if latest.get(&key) != Some(&extent.0)
            || self.driver.keys(&mut |keys| {
                keys.restore_skips(items.identity(), (SCHEDULED_FUNCTIONS, &key.1))
            })?
        {
            return Ok(0);
        }
        self.driver
            .outbox_read(&mut |outbox| outbox.rename(items.identity(), &mut value));
        let held = self.schedule_read(&key.1)?;
        let Some(job) =
            crate::types::ScheduledJob::decode(key.1, &value).filter(|job| job.state.finished())
        else {
            return Ok(0);
        };
        if !held.is_none_or(|held| held.state == crate::types::ScheduledState::Pending) {
            return Ok(0);
        }
        rows.bytes += job.name.len();
        rows.jobs.push(job);
        Ok(1)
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
        let value::Value::Object(mut fields) = value else {
            return Ok(None);
        };
        if self.doc_has(table, id)? {
            return Ok(Some(0));
        }
        if remote {
            crate::store::revision::kept(&mut fields);
        }
        let Some(fields) = self.schema_holds(table, fields)? else {
            rows.invalid |= !remote;
            return Ok(None);
        };
        // docs/spec/mutations/revisions.yaml, Refused
        if remote
            && let Some(value::Value::String(origin)) = fields.get("origin")
            && origin == "rejected"
            && let Some(value::Value::String(place)) = fields.get("place")
        {
            rows.refused.insert(place.clone());
        }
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
        let owned = self.owned();
        if validator.refusal(&row, &owned)?.is_some() {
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

    /// docs/spec/storage/outbox.md, Restored; docs/spec/sync/peers.yaml, Forked, Headed
    fn restore_room(
        &self,
        items: &mut Items,
        latest: &Latest,
        keep: Keep,
    ) -> Result<Option<String>, StorageError> {
        let extent = items.done()?;
        let newest = |table: &str, id: &str| {
            latest.get(&(table.to_owned(), id.to_owned())) == Some(&extent.0)
        };
        match keep {
            Keep::Framed {
                table,
                id,
                record: Some(record),
            } if newest(&table, &id) => {
                self.restore_framed(items.identity(), (&table, &id), &record)?;
                Ok(None)
            }
            Keep::Pushed {
                id,
                rooms: Some(rooms),
            } if newest(crate::outbox::PUSHES, &id) => self.restore_pushed(&id, &rooms),
            _ => Ok(None),
        }
    }

    /// docs/spec/storage/outbox.md, Restored; docs/spec/sync/peers.yaml, Forked
    fn restore_framed(
        &self,
        identity: &str,
        (table, id): (&str, &str),
        value: &[u8],
    ) -> Result<(), StorageError> {
        let (room, author, turn) = crate::outbox::framed_of(table, id)?;
        let Some(record) = crate::outbox::kept_record(value)? else {
            return Ok(());
        };
        let kept = [(turn, record.to_vec())];
        self.atomic(|| {
            self.driver
                .keys(&mut |keys| keys.room_own_write(identity, &room, author, &kept))
        })
    }

    /// docs/spec/storage/outbox.md, Restored; docs/spec/sync/peers.yaml, Headed
    fn restore_pushed(
        &self,
        mutation_id: &str,
        value: &[u8],
    ) -> Result<Option<String>, StorageError> {
        let queued = self
            .queued_origin(OriginKind::PushEnvelope, mutation_id.as_bytes())?
            .is_some();
        if !queued && !self.rev_refused(mutation_id)? {
            return Ok(None);
        }
        let mut frames = Vec::new();
        for (_, held) in crate::outbox::kept_rooms(value)? {
            let origin = crate::types::Origin::decode(OriginKind::PushFrames as i64, &held)?;
            if let crate::types::Origin::PushFrames(held) = origin {
                frames.extend(held);
            }
        }
        if frames.is_empty() {
            return Ok(None);
        }
        self.atomic(|| self.queued_framed_put(mutation_id.as_bytes(), frames.clone()))?;
        Ok((!queued).then(|| mutation_id.to_owned()))
    }

    fn restore_flush(&self, rows: &mut Restore<'_>) -> Result<Vec<(u64, u64)>, StorageError> {
        if !rows.pending() {
            return Ok(Vec::new());
        }
        let device = std::mem::take(&mut rows.device);
        let remote = std::mem::take(&mut rows.remote);
        let refused = std::mem::take(&mut rows.refused);
        let invalid = std::mem::take(&mut rows.invalid);
        let restored = std::mem::take(&mut rows.restored);
        let pairs = std::mem::take(&mut rows.pairs);
        let keyrings = std::mem::take(&mut rows.keyrings);
        let jobs = std::mem::take(&mut rows.jobs);
        rows.bytes = 0;
        let now = self.store().clock.lock().reading.now_ms();
        self.atomic(|| {
            if invalid {
                self.driver.keys(&mut |keys| {
                    keys.restore_refuse(true);
                    Ok(())
                })?;
            }
            self.id_keep(&pairs)?;
            if !keyrings.is_empty() {
                let principal = self.identity_key.read();
                self.driver
                    .keys(&mut |keys| keys.keyrings_unseal(&principal, &keyrings))?;
            }
            // docs/spec/mutations/scheduler.yaml, Retention, Ended
            for job in &jobs {
                if job
                    .updated_time
                    .saturating_add(crate::types::SCHEDULED_JOB_RETENTION_MS)
                    <= now
                {
                    let identity = self.identity_key.read();
                    self.driver
                        .keys(&mut |keys| keys.schedule_delete(&identity, &job.job_id))?;
                } else {
                    self.schedule_write(job)?;
                }
            }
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
            self.rev_recarded(refused, now)?;
            self.refs_filed().map(drop)
        })?;
        Ok(restored)
    }

    /// docs/spec/storage/outbox.md, Restored
    fn restore_file(
        &self,
        items: &mut Items,
        (mut metadata, named): (FileMetadata, bool),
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
                // docs/spec/fields/sealed.yaml, Attached
                self.atomic(|| {
                    if named {
                        self.file_store(stage, &metadata)
                    } else {
                        self.file_keep(stage, &metadata)
                    }
                })?;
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
