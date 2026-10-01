//! The pull lane: the scope a host publishes, and the page writes the rows lane stages for it,
//! applied one at a time.

use std::collections::{BTreeMap, VecDeque};

use sha2::{Digest, Sha256};
use storage::AuthoritativeRow;

use super::{
    dispatch::PushLane,
    history::{History, PreparedMerge},
    session::Session,
    RemoteSubscription, WriteAdmission,
};
use crate::{codec, pull, store::RemoteStoreFuture, RemoteError, RemoteResult, RemoteTick};

pub struct PendingRemoteWrite {
    pub pull_changes: usize,
    pub subscription: String,
    pub write: RemoteWrite,
}

pub enum RemoteWrite {
    Held(Box<HeldWrite>),
    /// A retained result written with no page behind it: rows it no longer names leave the store
    /// unless a page or another retained result still names them.
    Result(Box<storage::RemotePageWrite>),
    SubscriptionDelete {
        now_ms: i64,
    },
}

/// A row-sync page's write, and the record a restarted replica knows the page by.
pub struct HeldWrite {
    pub page: storage::RemotePageWrite,
    pub receipt: storage::RemotePageReceipt,
    pub record: storage::RemoteHeldPage,
}

/// A page write the store is applying. The page itself went into the future; what stays is what
/// its completion settles on the driver.
pub struct ActiveRemoteWrite {
    pub future: RemoteStoreFuture<storage::RemotePageWriteResult>,
    pub pull_changes: usize,
    /// Whether it writes a page, whose landing releases a replay waiting on the pull lane.
    pub held: bool,
    pub subscription: String,
}

/// The page writes a turn owes the store: at most one active, the rest queued per subscription.
#[derive(Default)]
pub struct WriteQueue {
    pub active: Option<ActiveRemoteWrite>,
    /// Monotonic start of the active page write, for the tick's `page_write_ms`.
    pub started_at: u64,
    pub order: VecDeque<String>,
    pub pending: BTreeMap<String, PendingRemoteWrite>,
}

impl WriteQueue {
    pub fn receipt(page: &storage::RemotePageWrite) -> RemoteResult<storage::RemotePageReceipt> {
        let page_id = codec::sha256_serializable(page, b"convex-embedded-remote-page\0")?;
        Ok(storage::RemotePageReceipt { page_id })
    }

    /// Stages `pending` behind every write already queued, its own earlier one included, so writes
    /// staged in turn are applied in that order.
    pub fn stage_last(&mut self, pending: PendingRemoteWrite) {
        if self.pending.contains_key(&pending.subscription) {
            self.order.retain(|queued| *queued != pending.subscription);
        }
        self.order.push_back(pending.subscription.clone());
        self.pending.insert(pending.subscription.clone(), pending);
    }

    /// Whether a write under a key starting with `prefix` is queued or being applied: one ordered
    /// lookup, however many writes are queued.
    #[must_use]
    pub fn holds(&self, prefix: &str) -> bool {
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

    fn next(&mut self) -> Option<PendingRemoteWrite> {
        while let Some(subscription) = self.order.pop_front() {
            if let Some(pending) = self.pending.remove(&subscription) {
                return Some(pending);
            }
        }
        None
    }
}

#[derive(Default)]
pub struct PullLane {
    /// The published scope, keyed once by each entry's subscription key when it is written, so no
    /// lookup re-encodes an entry.
    pub scope: BTreeMap<String, RemoteSubscription>,
    pub writes: WriteQueue,
    pub history: History,
}

impl PullLane {
    pub fn clear(&mut self, session: &mut Session) {
        self.history.retire_window(session);
    }

    /// The store write a pulled page becomes under `subscription`, and how many rows it changes.
    /// Its result, when it carries one, is retained under `descriptor`'s result key.
    pub fn prepare_page(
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
        // Every row in this result is authoritative as of the transition that last moved the
        // results; a settlement that committed later carries a later clock and wins in the store.
        let authoritative_at = session.results_ts;
        // A delivered row the store already holds is skipped. Acceptance is never derived from
        // memory: a driver whose acceptance outlived the data it described (a store emptied by a
        // devtools reset, storage clearing, OPFS eviction) would never be woken to refill it.
        let changes = page.changes;
        let projections = session.store.read(move |store| {
            let rows = changes
                .iter()
                .map(|change| storage::HeldRow {
                    table: &change.row.table,
                    server_document_id: &change.row.id,
                    plain_hash: &change.plain_hash,
                    live: change.row.row.is_some(),
                })
                .collect::<Vec<_>>();
            let held = store.remote().projection().has(&rows)?;
            drop(rows);
            Ok(changes
                .into_iter()
                .zip(held)
                .filter(|(_, held)| !held)
                .map(|(change, _)| AuthoritativeRow {
                    projection_hash: pull_change_hash(&change.row),
                    table: change.row.table,
                    server_document_id: change.row.id,
                    plain_hash: change.plain_hash,
                    row: change.row.row,
                    current_root_id: None,
                    current_node_id: None,
                    local_document_id: None,
                    logical_clock: authoritative_at,
                    received_time: pulled_at,
                })
                .collect::<Vec<_>>())
        })?;
        let result_entry = page
            .result
            .as_ref()
            .map(|payload| {
                let descriptor = descriptor
                    .ok_or_else(|| RemoteError::protocol("retained result has no scope entry"))?;
                Self::result_entry(session, descriptor, payload, &projections, pulled_at)
            })
            .transpose()?;
        let pull_changes = projections.len();
        let page = storage::RemotePageWrite {
            subscription: subscription.to_owned(),
            members,
            projections,
            merge: merge.into_iter().flatten().collect(),
            blobs: Vec::new(),
            received_time: pulled_at,
            result: result_entry.map(Box::new),
        };
        Ok((page, pull_changes))
    }

    /// Assemble the retained authored-result cache entry (Cut 7 §2/§3) for the writing pull page. The
    /// skeleton is the Convex-value codec with matched subtrees encoded as `null`; `paths` is the codec of `resultRows`,
    /// and `skeleton_hash` covers BOTH so a paths-only change still leaves the zero-write fast path.
    fn result_entry(
        session: &Session,
        descriptor: &RemoteSubscription,
        payload: &pull::PullResult,
        projections: &[storage::AuthoritativeRow],
        pulled_at: i64,
    ) -> RemoteResult<storage::ResultEntry> {
        let args_key = serde_json::to_string(&codec::canonical_json(&descriptor.pull_args))
            .map_err(|error| {
                RemoteError::Protocol(format!("result args encode failed: {error}"))
            })?;
        let skeleton =
            serde_json::to_vec(&codec::canonical_json(&payload.skeleton)).map_err(|error| {
                RemoteError::Protocol(format!("result skeleton encode failed: {error}"))
            })?;
        let rows = serde_json::Value::Array(
            payload
                .rows
                .iter()
                .map(|row| {
                    serde_json::json!({
                        "path": row.path,
                        "table": row.table,
                        "rowId": row.row_id,
                    })
                })
                .collect(),
        );
        let paths = serde_json::to_vec(&codec::canonical_json(&rows)).map_err(|error| {
            RemoteError::Protocol(format!("result paths encode failed: {error}"))
        })?;
        let skeleton_hash = codec::sha256_hex(&[skeleton.as_slice(), paths.as_slice()].concat());
        let clock = projections
            .iter()
            .filter_map(|record| record.logical_clock)
            .filter(|value| value.is_finite())
            .fold(None, |acc, value| {
                Some(acc.map_or(value, |current: f64| current.max(value)))
            })
            .unwrap_or(codec::Number::encode(pulled_at));
        Ok(storage::ResultEntry {
            key: descriptor.result_cache_key.clone(),
            function: descriptor.pull_fn.clone(),
            args: args_key,
            schema_hash: session.config.runtime.schema_hash.clone(),
            module_hash: session.config.runtime.module_graph_hash.clone(),
            skeleton,
            paths,
            skeleton_hash,
            clock,
        })
    }

    pub fn start_next_write(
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
        let Some(pending) = self.writes.next() else {
            return;
        };
        let subscription = pending.subscription.clone();
        let held = matches!(pending.write, RemoteWrite::Held(..));
        let future = match pending.write {
            RemoteWrite::Held(held) => session.store.queue_write(move |store| {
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
                store.remote().held().write(&page, &receipt, &record)
            }),
            RemoteWrite::Result(page) => session
                .store
                .queue_write(move |store| store.remote().page().write(&page)),
            RemoteWrite::SubscriptionDelete { now_ms } => session.store.queue_write(move |store| {
                store.remote().subscription().delete(&subscription, now_ms)
            }),
        };
        self.writes.started_at = session.clock.monotonic_ms();
        self.writes.active = Some(ActiveRemoteWrite {
            future,
            pull_changes: pending.pull_changes,
            held,
            subscription: pending.subscription,
        });
    }

    pub fn complete_write(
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
                if active.held {
                    pushes.replay = pushes.replay.release_remote_write_wait();
                }
                return Ok(RemoteTick {
                    pull_diagnostics: 1,
                    pull_error: Some(RemoteError::from(error).describe()),
                    ..RemoteTick::default()
                });
            }
            Err(error) => return Err(error.into()),
        };
        let mut tick = RemoteTick::default();
        tick.pull_snapshots += 1;
        tick.pull_changes_applied += active.pull_changes;
        tick.rows_applied += apply.projection.committed.len();
        tick.retained_revisions.extend(apply.projection.reroots);
        for commit in &apply.projection.committed {
            for table in &commit.changed_tables {
                if !tick.changed_tables.contains(table) {
                    tick.changed_tables.push(table.clone());
                }
            }
        }
        for change in &apply.merge {
            if !tick.changed_tables.contains(&change.table) {
                tick.changed_tables.push(change.table.clone());
            }
        }
        if let Some(key) = apply.result_changed {
            if !tick.changed_results.contains(&key) {
                tick.changed_results.push(key);
            }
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
fn pull_change_hash(change: &storage::RowChange) -> String {
    let mut hash = Sha256::new();
    hash.update(change.table.as_bytes());
    hash.update([0u8]);
    hash.update(change.id.as_bytes());
    hash.update([0u8]);
    match &change.row {
        Some(row) => hash.update(row.as_bytes()),
        None => hash.update(b"__deleted__"),
    }
    format!("sha256:{}", codec::hex(&hash.finalize()))
}
