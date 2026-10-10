//! The pull lane: the scope a host publishes, and the page writes the rows lane stages for it,
//! applied one at a time.

use std::collections::{BTreeMap, VecDeque};

use sha2::{Digest, Sha256};
use storage::AuthoritativeRow;

use super::{
    dispatch::PushLane,
    history::{History, PreparedMerge},
    scope::Scope,
    session::Session,
    RemoteSubscription, WriteAdmission,
};
use crate::{
    codec, pull, store::RemoteStoreFuture, sync::Value, ChangedRow, RemoteError, RemoteResult,
    RemoteTick,
};

pub(crate) struct PendingRemoteWrite {
    pub pull_changes: usize,
    /// The deployment time the page it writes was read at, when it writes an answered page.
    pub read_at: Option<f64>,
    pub subscription: String,
    pub write: RemoteWrite,
}

pub(crate) enum RemoteWrite {
    Held(Box<HeldWrite>),
    /// A retained result written with no page behind it: rows it no longer names leave the store
    /// unless a page or another retained result still names them.
    Result(Box<storage::RemotePageWrite>),
    SubscriptionDelete {
        now_ms: i64,
    },
}

impl PendingRemoteWrite {
    /// The images it would install, which go with it when it never lands.
    fn images(&self) -> Vec<[u8; 16]> {
        let page = match &self.write {
            RemoteWrite::Held(held) => &held.page,
            RemoteWrite::Result(page) => page,
            RemoteWrite::SubscriptionDelete { .. } => return Vec::new(),
        };
        page.merge
            .iter()
            .filter_map(|change| Some(change.checkpoint.as_ref()?.staged))
            .collect()
    }
}

/// A row-sync page's write, and the record a restarted replica knows the page by.
pub(crate) struct HeldWrite {
    pub page: storage::RemotePageWrite,
    pub receipt: storage::RemotePageReceipt,
    pub record: storage::RemoteHeldPage,
}

/// A page write the store is applying. The page itself went into the future; what stays is what
/// its completion settles on the driver.
pub(crate) struct ActiveRemoteWrite {
    pub future: RemoteStoreFuture<storage::RemotePageWriteResult>,
    pub pull_changes: usize,
    pub read_at: Option<f64>,
    /// Whether it writes a page, whose landing releases a replay waiting on the pull lane.
    pub held: bool,
    pub subscription: String,
    /// The generation it was staged as.
    pub generation: u64,
    /// The images it installs, which go with it when the store refuses it.
    pub images: Vec<[u8; 16]>,
}

/// The page writes a turn owes the store: at most one active, the rest queued per subscription.
#[derive(Default)]
pub(crate) struct WriteQueue {
    pub active: Option<ActiveRemoteWrite>,
    /// Monotonic start of the active page write, for the tick's `page_write_ms`.
    pub started_at: u64,
    /// Each staging's subscription and generation; one whose generation `pending` no longer holds
    /// was restaged behind it and is skipped.
    order: VecDeque<(String, u64)>,
    pub pending: BTreeMap<String, (u64, PendingRemoteWrite)>,
    generation: u64,
    /// Images staged for writes that will never land, superseded or refused: the next store job
    /// discards them, so none outlives its write but across a crash.
    orphaned: Vec<[u8; 16]>,
}

impl WriteQueue {
    /// A receipt no other write of the page has carried: a page write that may not have committed
    /// resolves as applied only when the page holds this receipt. Nothing reads what a receipt
    /// spells, so it names the write and hashes none of its content.
    #[must_use]
    pub(crate) fn receipt() -> storage::RemotePageReceipt {
        storage::RemotePageReceipt {
            page_id: codec::sha256_hex(uuid::Uuid::new_v4().as_bytes()),
        }
    }

    /// Stages `pending` behind every write already queued, its own earlier one included, so writes
    /// staged in turn are applied in that order; answers the generation it is staged as.
    pub(crate) fn stage_last(&mut self, pending: PendingRemoteWrite) -> u64 {
        self.generation += 1;
        self.order
            .push_back((pending.subscription.clone(), self.generation));
        if let Some((_, superseded)) = self
            .pending
            .insert(pending.subscription.clone(), (self.generation, pending))
        {
            self.orphaned.extend(superseded.images());
        }
        self.generation
    }

    /// Keeps `images` to discard: their write will never land.
    pub(crate) fn orphan(&mut self, images: Vec<[u8; 16]>) {
        self.orphaned.extend(images);
    }

    /// Discards the images of writes that will never land, now.
    pub(crate) fn discard(&mut self, session: &Session) -> RemoteResult<()> {
        if self.orphaned.is_empty() {
            return Ok(());
        }
        let orphaned = std::mem::take(&mut self.orphaned);
        session.store.write(move |store| {
            for image in &orphaned {
                store.remote().image().discard(image)?;
            }
            Ok(())
        })
    }

    /// Whether a write under a key starting with `prefix` is queued or being applied: one ordered
    /// lookup, however many writes are queued.
    #[must_use]
    pub(crate) fn holds(&self, prefix: &str) -> bool {
        self.active
            .as_ref()
            .is_some_and(|active| active.subscription.starts_with(prefix))
            || self
                .pending
                .range::<str, _>((
                    std::ops::Bound::Included(prefix),
                    std::ops::Bound::Unbounded,
                ))
                .next()
                .is_some_and(|(key, _)| key.starts_with(prefix))
    }

    fn next(&mut self) -> Option<(u64, PendingRemoteWrite)> {
        while let Some((subscription, generation)) = self.order.pop_front() {
            if self
                .pending
                .get(&subscription)
                .is_some_and(|(staged, _)| *staged == generation)
            {
                return self.pending.remove(&subscription);
            }
        }
        None
    }
}

#[derive(Default)]
pub(crate) struct PullLane {
    pub scope: Scope,
    pub writes: WriteQueue,
    pub history: History,
}

impl PullLane {
    pub(crate) fn clear(&mut self, session: &mut Session) {
        self.history.retire_window(session);
    }

    /// The store write a pulled page becomes under `subscription`, and how many rows it changes.
    /// Its result, when it carries one, is retained under `descriptor`'s result key.
    pub(crate) fn prepare_page(
        session: &Session,
        page: pull::PullPage,
        merge: Vec<PreparedMerge>,
        subscription: &str,
        descriptor: Option<&RemoteSubscription>,
    ) -> RemoteResult<(storage::RemotePageWrite, usize)> {
        let members = page
            .members
            .into_iter()
            .map(|member| storage::RemoteMember {
                table: member.table,
                server_document_id: member.id,
            })
            .collect::<Vec<_>>();
        let pulled_at = session.clock.now_ms()?;
        // Every row in this result is authoritative as of the snapshot it was read at; a
        // settlement that committed later carries a later clock and wins in the store.
        let authoritative_at = page.read_at;
        // Every delivered row is carried to the write: the page's transaction skips a row the store
        // holds then. Judged here, a row a write staged ahead of this one releases would be
        // dropped from the page that discloses it.
        let projections = page
            .changes
            .into_iter()
            .map(|change| AuthoritativeRow {
                projection_hash: pull_change_hash(&change.row),
                table: change.row.table,
                server_document_id: change.row.id,
                plain_hash: change.plain_hash,
                row: change.row.row,
                current_root_id: None,
                current_node_id: None,
                local_document_id: change.lineage,
                logical_clock: authoritative_at,
                received_time: pulled_at,
            })
            .collect::<Vec<_>>();
        let result_entry = page
            .result
            .map(|payload| {
                let descriptor = descriptor
                    .ok_or_else(|| RemoteError::protocol("retained result has no scope entry"))?;
                Ok::<_, RemoteError>(Self::result_entry(descriptor, payload))
            })
            .transpose()?;
        let pull_changes = projections.len();
        let page = storage::RemotePageWrite {
            subscription: subscription.to_owned(),
            members,
            projections,
            merge: merge.into_iter().flatten().collect(),
            files: page.files,
            received_time: pulled_at,
            result: result_entry.map(Box::new),
        };
        Ok((page, pull_changes))
    }

    /// The retained result a writing page carries: its skeleton and the rows it splices in,
    /// `skeleton_hash` covering both so a change to the rows alone still writes. The result is
    /// moved into the entry, and the hash takes each encoding as it is made.
    fn result_entry(
        descriptor: &RemoteSubscription,
        payload: pull::PullResult,
    ) -> storage::ResultEntry {
        let mut hash = Sha256::new();
        hash.update(payload.skeleton.encode());
        let addresses = Value::Array(
            payload
                .rows
                .iter()
                .map(|row| {
                    codec::Object::default()
                        .text("path", &row.path)
                        .text("table", &row.table)
                        .text("rowId", &row.row_id)
                        .finish()
                })
                .collect(),
        );
        hash.update(addresses.encode());
        drop(addresses);
        let rows = payload
            .rows
            .into_iter()
            .map(|row| storage::ResultRow {
                path: row.path,
                table: row.table,
                row_id: row.row_id,
            })
            .collect();
        storage::ResultEntry {
            key: descriptor.result_cache_key.clone(),
            skeleton: payload.skeleton,
            rows,
            members: Vec::new(),
            skeleton_hash: hash.finalize().into(),
        }
    }

    pub(crate) fn start_next_write(
        &mut self,
        session: &Session,
        pushes: &PushLane,
        admission: WriteAdmission,
    ) {
        if admission == WriteAdmission::ActiveOnly || !pushes.inflight.is_empty() {
            return;
        }
        if self.writes.active.is_some() {
            return;
        }
        let Some((generation, pending)) = self.writes.next() else {
            return;
        };
        let subscription = pending.subscription.clone();
        let held = matches!(pending.write, RemoteWrite::Held(..));
        let images = pending.images();
        let orphaned = std::mem::take(&mut self.writes.orphaned);
        let discard = move |store: &storage::EmbeddedStore| -> Result<(), storage::StorageError> {
            for image in &orphaned {
                store.remote().image().discard(image)?;
            }
            Ok(())
        };
        let future = match pending.write {
            RemoteWrite::Held(held) => session.store.queue_write(move |store| {
                discard(store)?;
                let HeldWrite {
                    page,
                    receipt,
                    record,
                } = *held;
                store
                    .remote()
                    .page()
                    .attempt()
                    .write(&page.subscription, &receipt.page_id)?;
                store.remote().held().write(page, &receipt, &record)
            }),
            RemoteWrite::Result(page) => session.store.queue_write(move |store| {
                discard(store)?;
                store.remote().page().write(*page)
            }),
            RemoteWrite::SubscriptionDelete { now_ms } => session.store.queue_write(move |store| {
                discard(store)?;
                store.remote().subscription().delete(&subscription, now_ms)
            }),
        };
        self.writes.started_at = session.clock.monotonic_ms();
        self.writes.active = Some(ActiveRemoteWrite {
            future,
            pull_changes: pending.pull_changes,
            read_at: pending.read_at,
            held,
            subscription: pending.subscription,
            generation,
            images,
        });
    }

    pub(crate) fn complete_write(
        &mut self,
        pushes: &mut PushLane,
        apply: Result<storage::RemotePageWriteResult, storage::StorageError>,
    ) -> RemoteResult<RemoteTick> {
        let active =
            self.writes.active.take().ok_or_else(|| {
                RemoteError::protocol("remote write completed without active work")
            })?;
        let apply = match apply {
            Ok(apply) => apply,
            Err(error @ storage::StorageError::CommitIndeterminate(_)) => {
                return Err(error.into());
            }
            // The store refused this write and rolled it back: a diagnostic on this tick, so the
            // other pages, the settlements, and the push lane keep their turn.
            Err(error) if !error.is_transient() => {
                self.writes.orphaned.extend(active.images);
                if active.held {
                    pushes.replay = pushes.replay.release_remote_write_wait();
                }
                return Ok(RemoteTick {
                    pull_diagnostics: 1,
                    pull_error: Some(RemoteError::from(error).describe()),
                    ..RemoteTick::default()
                });
            }
            Err(error) => {
                self.writes.orphaned.extend(active.images);
                return Err(error.into());
            }
        };
        let mut tick = RemoteTick::default();
        tick.pull_snapshots += 1;
        tick.pull_changes_applied += active.pull_changes;
        tick.rows_applied += apply.projection.committed.len();
        tick.retained_revisions.extend(apply.projection.reroots);
        for commit in &apply.projection.committed {
            tick.changed_rows.extend(ChangedRow::committed(commit));
        }
        for id in apply.files {
            tick.changed_rows.push(ChangedRow {
                table: "_storage".to_owned(),
                id,
                fields: Vec::new(),
            });
        }
        for change in apply.merge {
            tick.changed_rows.push(ChangedRow {
                table: change.row.table,
                id: change.row.document_id,
                fields: vec![change.field],
            });
        }
        if let Some(key) = apply.result_changed {
            tick.changed_results.push(key);
        }
        if active.held && pushes.rebased.is_none() {
            pushes.replay = pushes.replay.release_remote_write_wait();
        }
        Ok(tick)
    }
}

/// Content identity for a pull change's projection record: the LWW `server_base` stored after
/// adoption. Ordering is by pull `seq` (`logical_clock`), so this only distinguishes equal-seq
/// re-delivery; a stable hash of `(table, id, row)` suffices.
fn pull_change_hash(change: &storage::RowChange) -> storage::Digest {
    let mut hash = Sha256::new();
    hash.update(change.table.as_bytes());
    hash.update([0u8]);
    hash.update(change.id.as_bytes());
    hash.update([0u8]);
    match &change.row {
        Some(row) => hash.update(row.encode()),
        None => hash.update(b"__deleted__"),
    }
    hash.finalize().into()
}
