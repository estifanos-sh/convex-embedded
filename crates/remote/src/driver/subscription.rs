//! The pull lane: the scope a host publishes, and the page writes the rows lane stages for it,
//! applied one at a time.

use std::collections::{BTreeMap, VecDeque};

use storage::AuthoritativeRow;

use super::{
    dispatch::PushLane, feeds::Feeds, scope::Scope, session::Session, RemoteSubscription,
    WriteAdmission,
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
    /// The collaborative fields the page discloses, which the device holds and follows once
    /// the page lands; `None` for a write that leaves what the page discloses as it stands.
    pub fields: Option<Vec<pull::PullMerge>>,
}

pub(crate) enum RemoteWrite {
    Held(Box<HeldWrite>),
    /// A retained result written with no page behind it: rows it no longer names leave the store
    /// unless a page or another retained result still names them.
    Result(Box<storage::RemotePageWrite>),
    SubscriptionDelete {
        now_ms: i64,
    },
    /// The record of a page another takes the place of (`HeldPage::supersede`), staged under a
    /// key of its own so it neither replaces nor is replaced by the page's other writes.
    Supersede {
        subscription: String,
    },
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
    pub subscription: String,
    /// The generation it was staged as.
    pub generation: u64,
    /// The collaborative fields the page discloses, unless the write leaves them as they stand.
    pub fields: Option<Vec<pull::PullMerge>>,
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
}

impl WriteQueue {
    /// A receipt no other write of the page has carried: a page write that may not have committed
    /// resolves as applied only when the page holds this receipt. Nothing reads what a receipt
    /// spells, so it names the write and hashes none of its content.
    #[must_use]
    pub(crate) fn receipt() -> storage::RemotePageReceipt {
        storage::RemotePageReceipt {
            page_id: value::Hex::encode(
                &value::Domain::PAGE_ID.hash(uuid::Uuid::new_v4().as_bytes()),
            ),
        }
    }

    /// Stages `pending` behind every write already queued, its own earlier one included, so writes
    /// staged in turn are applied in that order; answers the generation it is staged as.
    pub(crate) fn stage_last(&mut self, pending: PendingRemoteWrite) -> u64 {
        self.generation += 1;
        self.order
            .push_back((pending.subscription.clone(), self.generation));
        // A write this one supersedes is dropped.
        self.pending
            .insert(pending.subscription.clone(), (self.generation, pending));
        self.generation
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
    pub feeds: Feeds,
}

impl PullLane {
    /// The store write a pulled page becomes under `subscription`, how many rows it changes, and
    /// the fields it discloses, landing the result parts `results`.
    pub(crate) fn prepare_page(
        session: &Session,
        page: pull::PullPage,
        subscription: &str,
        results: Vec<storage::ResultEntry>,
    ) -> RemoteResult<(storage::RemotePageWrite, usize, Vec<pull::PullMerge>)> {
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
                projection_hash: codec::projection_hash(
                    &change.row.table,
                    &change.row.id,
                    change.row.row.as_ref(),
                ),
                table: change.row.table,
                server_document_id: change.row.id,
                plain_hash: change.plain_hash,
                row: change.row.row,
                local_document_id: change.lineage,
                logical_clock: authoritative_at,
                received_time: pulled_at,
            })
            .collect::<Vec<_>>();
        let pull_changes = projections.len();
        let write = storage::RemotePageWrite {
            subscription: subscription.to_owned(),
            members,
            projections,
            files: page.files,
            received_time: pulled_at,
            results,
            kept: false,
            observed: session.observed(),
        };
        Ok((write, pull_changes, page.merge))
    }

    /// One page's part of the retained result `descriptor` names, at `position` among its
    /// query's pages: its skeleton, the rows it splices in, and the rows the page holds, with
    /// `skeleton_hash` covering the skeleton and its rows so a change to the rows alone still
    /// writes. The result is moved into the part, and the hash takes each encoding as it is made.
    pub(crate) fn result_part(
        descriptor: &RemoteSubscription,
        position: String,
        payload: pull::PullResult,
        mut members: Vec<storage::RemoteMember>,
    ) -> storage::ResultEntry {
        let mut hash = value::Hasher::new(value::Domain::SKELETON);
        hash.bytes(&payload.skeleton.encode());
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
        hash.bytes(&addresses.encode());
        drop(addresses);
        for field in &payload.fields {
            for text in [
                &field.path,
                &field.table,
                &field.row_id,
                &field.field,
                &field.at,
            ] {
                hash.bytes(text.as_bytes());
            }
            hash.fixed(&field.seq.to_be_bytes());
        }
        let rows = payload
            .rows
            .into_iter()
            .map(|row| storage::ResultRow {
                path: row.path,
                table: row.table,
                row_id: row.row_id,
            })
            .collect();
        members.sort();
        storage::ResultEntry {
            key: descriptor.result_cache_key.clone(),
            position,
            skeleton: payload.skeleton,
            rows,
            fields: payload.fields,
            members,
            skeleton_hash: hash.finish(),
        }
    }

    pub(crate) fn start_next_write(
        &mut self,
        session: &Session,
        pushes: &PushLane,
        admission: WriteAdmission,
    ) {
        if admission == WriteAdmission::ActiveOnly || pushes.inflight() > 0 {
            return;
        }
        if self.writes.active.is_some() {
            return;
        }
        let Some((generation, pending)) = self.writes.next() else {
            return;
        };
        let subscription = pending.subscription.clone();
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
                store.remote().held().write(page, &receipt, &record)
            }),
            RemoteWrite::Result(page) => session
                .store
                .queue_write(move |store| store.remote().page().write(*page)),
            RemoteWrite::SubscriptionDelete { now_ms } => session.store.queue_write(move |store| {
                store.remote().subscription().delete(&subscription, now_ms)
            }),
            RemoteWrite::Supersede { subscription } => session
                .store
                .queue_write(move |store| store.remote().held().supersede(&subscription)),
        };
        self.writes.started_at = session.clock.monotonic_ms();
        self.writes.active = Some(ActiveRemoteWrite {
            future,
            pull_changes: pending.pull_changes,
            read_at: pending.read_at,
            subscription: pending.subscription,
            generation,
            fields: pending.fields,
        });
    }

    /// The tick a page write's completion reports, and, when the write landed and changed them,
    /// the fields its page discloses: none for a page that left, or holds no rows.
    pub(crate) fn complete_write(
        &mut self,
        apply: Result<storage::RemotePageWriteResult, storage::StorageError>,
    ) -> RemoteResult<(RemoteTick, Option<Vec<pull::PullMerge>>)> {
        let active =
            self.writes.active.take().ok_or_else(|| {
                RemoteError::protocol("remote write completed without active work")
            })?;
        let apply = match apply {
            Ok(apply) => apply,
            // The store refused this write and rolled it back: a diagnostic on this tick, so the
            // other pages, the settlements, and the push lane keep their turn.
            Err(error)
                if !error.is_transient()
                    && !matches!(error, storage::StorageError::CommitIndeterminate(_)) =>
            {
                let mut tick = RemoteTick::default();
                tick.diagnostic(RemoteError::from(error).describe());
                return Ok((tick, None));
            }
            Err(error) => return Err(error.into()),
        };
        let mut tick = RemoteTick::default();
        tick.pull_snapshots += 1;
        tick.pull_changes_applied += active.pull_changes;
        tick.rows_applied += apply.projection.committed.len();
        tick.revisions(apply.projection.reroots);
        for commit in &apply.projection.committed {
            tick.committed(commit);
        }
        for id in apply.files {
            tick.row(ChangedRow {
                table: "_storage".to_owned(),
                id,
                fields: Vec::new(),
            });
        }
        if let Some(key) = apply.result_changed {
            tick.result(key);
        }
        Ok((tick, active.fields.filter(|_| !apply.stale)))
    }
}
