//! The pull lane: live subscriptions, their cursors, and the page writes their results become.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use sha2::{Digest, Sha256};
use storage::{AuthoritativeRow, WIRE_ENDPOINT_PULL};

use super::{
    dispatch::PushLane,
    history::{History, PreparedMerge},
    session::{function_result_error, Session},
    RemoteSubscription, WriteAdmission,
};
use crate::{
    codec,
    config::RemoteFunction,
    protocol, pull,
    store::RemoteStoreFuture,
    sync::{FunctionResult, SubscriberId},
    RemoteError, RemoteResult, RemoteTick,
};

pub struct PullSubscription {
    pub last_result: Option<FunctionResult>,
    /// The most recent retained result whose application failed for a permanent (non-transient)
    /// reason. A live manifest that keeps re-delivering unchanged — e.g. one whose checkpoint prefix no
    /// longer exists server-side — is reported once and then skipped until it changes, so the one-shot
    /// pull lane cannot hot-loop. Cleared as soon as any result applies cleanly.
    pub last_failed_result: Option<FunctionResult>,
    pub key: String,
    pub subscriber_id: SubscriberId,
    pub cursor: Option<String>,
}

pub struct PendingRemoteWrite {
    pub pull_changes: usize,
    pub result: Option<FunctionResult>,
    pub subscription: String,
    pub write: RemoteWrite,
}

pub enum RemoteWrite {
    Page(storage::RemotePageWrite, storage::RemotePageReceipt),
    /// A row-sync page's write, and the record a restarted replica knows the page by.
    Held(
        storage::RemotePageWrite,
        storage::RemotePageReceipt,
        storage::RemoteHeldPage,
    ),
    SubscriptionDelete { now_ms: i64 },
}

/// A page write the store is applying. The page itself went into the future; what stays is what
/// its completion settles on the driver.
pub struct ActiveRemoteWrite {
    pub future: RemoteStoreFuture<storage::RemotePageWriteResult>,
    pub pull_changes: usize,
    pub result: Option<FunctionResult>,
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
    pub fn receipt(
        page: &storage::RemotePageWrite,
    ) -> RemoteResult<storage::RemotePageReceipt> {
        let page_id = codec::sha256_serializable(page, b"convex-embedded-remote-page\0")?;
        Ok(storage::RemotePageReceipt { page_id })
    }

    pub fn stage(&mut self, pending: PendingRemoteWrite) {
        if !self.pending.contains_key(&pending.subscription) {
            self.order.push_back(pending.subscription.clone());
        }
        self.pending.insert(pending.subscription.clone(), pending);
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
                .range::<str, _>((std::ops::Bound::Included(prefix), std::ops::Bound::Unbounded))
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

    fn remove(&mut self, key: &str) {
        self.pending.remove(key);
        self.order.retain(|queued| queued != key);
    }

    fn is_active(&self, key: &str) -> bool {
        self.active
            .as_ref()
            .is_some_and(|active| active.subscription == key)
    }
}

#[derive(Default)]
pub struct PullLane {
    /// The published scope, keyed once by each entry's subscription key when it is written, so no
    /// lookup re-encodes an entry.
    pub scope: BTreeMap<String, RemoteSubscription>,
    pub scope_pending_removals: BTreeSet<String>,
    pub active: BTreeMap<String, PullSubscription>,
    /// Subscriptions whose hosted cursor boundary a full scan could not find. The boundary names a
    /// row the deployment has already evicted, so re-scanning it every tick is 1024 `embedded:pull`
    /// queries that can never converge. Held until the key leaves the scope, which is the only event
    /// that can produce a different boundary.
    pub cursor_boundary_missing: BTreeSet<String>,
    /// Subscriptions whose page already spent its one drop-and-reprocess recovery from a
    /// page-commit disclosure violation. A second violation on the same page is the failure state,
    /// not another retry.
    desync_reprocessing: BTreeSet<String>,
    pub writes: WriteQueue,
    pub history: History,
}

impl PullLane {
    pub async fn queue_changed_results(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
        admission: WriteAdmission,
    ) -> RemoteResult<RemoteTick> {
        if self.writes.active.is_some() {
            return Ok(RemoteTick::default());
        }
        let pending = self.changed_results(session, &BTreeSet::new());
        let mut tick = RemoteTick::default();
        for (key, result) in pending {
            tick.pull_attempted += 1;
            match self.enqueue_result(session, pushes, result, &key).await {
                Ok(enqueued) => tick.merge(enqueued),
                // The socket going down while a result's history is fetched is not the actor
                // failing: the result stays unobserved, and the turn after the reconnect stages it.
                Err(error) if error.is_transient() => break,
                Err(error) => return Err(error),
            }
        }
        self.start_next_write(session, pushes, admission);
        Ok(tick)
    }

    pub async fn ensure_live(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        let (added, subscribed) = self.subscribe_missing(session, pushes).await?;
        tick.merge(subscribed);
        self.remove_retired(session)?;
        tick.sent += session.flush_outbound().await?;

        let mut pending = Vec::new();
        for (key, subscriber_id) in added {
            let deadline = session.operation_deadline();
            let (result, query_tick) = session
                .wait_for_query_result(pushes, subscriber_id, deadline)
                .await?;
            tick.merge(query_tick);
            pending.push((key, result));
        }
        let pending_keys = pending
            .iter()
            .map(|(key, _)| key.clone())
            .collect::<BTreeSet<_>>();
        pending.extend(self.changed_results(session, &pending_keys));
        for (key, result) in pending {
            tick.pull_attempted += 1;
            tick.merge(self.enqueue_result(session, pushes, result, &key).await?);
        }
        self.start_next_write(session, pushes, WriteAdmission::Next);
        tick.sent += session.flush_outbound().await?;
        Ok(tick)
    }

    pub async fn subscribe_missing(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
    ) -> RemoteResult<(Vec<(String, SubscriberId)>, RemoteTick)> {
        let mut added = Vec::new();
        let mut tick = RemoteTick::default();
        let pages = session.config.pages;
        let missing = self
            .scope
            .iter()
            .filter(|(key, subscription)| {
                (!pages || !subscription.paged())
                    && !self.active.contains_key(*key)
                    && !self.cursor_boundary_missing.contains(*key)
            })
            .map(|(key, subscription)| (key.clone(), subscription.clone()))
            .collect::<Vec<_>>();
        for (key, subscription) in missing {
            let (resolution, resolved) = self
                .resolve_cursor(session, pushes, &subscription, &key)
                .await?;
            tick.merge(resolved);
            let Some((pull_args, cursor)) = resolution else {
                tick.merge(self.report_missing_cursor_boundary(key));
                continue;
            };
            let args = pull::args(&session.config.runtime, &pull_args)?;
            tick.sent += session.ensure_connected().await?;
            let path = RemoteFunction::parse(&subscription.pull_fn)?.into_udf_path();
            let subscriber_id = session.base.subscribe(path, args);
            match session.flush_outbound().await {
                Ok(sent) => tick.sent += sent,
                Err(e) => {
                    session.base.unsubscribe(subscriber_id);
                    session.flush_outbound().await.ok();
                    return Err(e);
                }
            }
            added.push((key.clone(), subscriber_id));
            self.active.insert(
                key.clone(),
                PullSubscription {
                    last_result: None,
                    last_failed_result: None,
                    key,
                    subscriber_id,
                    cursor,
                },
            );
        }
        Ok((added, tick))
    }

    /// Settle one subscription whose hosted cursor boundary is gone, as a diagnostic on this tick
    /// rather than a failure of it.
    ///
    /// The boundary cannot come back, so the subscription is held exactly as
    /// [`Self::result_already_failed`] holds a manifest that can never apply — reported once,
    /// then silent. It is survivable for the same reason: the failure is scoped to the one
    /// subscription whose args named the evicted boundary, and every other subscription, the
    /// settlement write, and the push lane still have work this turn that is unaffected by it.
    fn report_missing_cursor_boundary(&mut self, key: String) -> RemoteTick {
        let error = RemoteError::Protocol(format!(
            "hosted cursor boundary was not found for subscription {key}"
        ));
        self.cursor_boundary_missing.insert(key);
        RemoteTick {
            pull_attempted: 1,
            pull_diagnostics: 1,
            pull_error: Some(error.describe()),
            ..RemoteTick::default()
        }
    }

    pub fn remove_retired(&mut self, session: &mut Session) -> RemoteResult<()> {
        let scope = &self.scope;
        let pages = session.config.pages;
        let live = |key: &String| {
            scope
                .get(key)
                .is_some_and(|subscription| !pages || !subscription.paged())
        };
        self.scope_pending_removals.retain(|key| !live(key));
        self.cursor_boundary_missing
            .retain(|key| scope.contains_key(key));
        for key in std::mem::take(&mut self.scope_pending_removals) {
            if self.writes.is_active(&key) {
                self.scope_pending_removals.insert(key);
                continue;
            }
            if let Some(active) = self.active.remove(&key) {
                session.base.unsubscribe(active.subscriber_id);
            }
            self.writes.remove(&key);
            self.writes.stage(PendingRemoteWrite {
                pull_changes: 0,
                result: None,
                subscription: key,
                write: RemoteWrite::SubscriptionDelete {
                    now_ms: session.clock.now_ms()?,
                },
            });
        }
        Ok(())
    }

    /// Resolve one subscription's hosted cursor boundary: the query args with the hosted cursor
    /// spliced in and the cursor itself, or `None` for a boundary the deployment has evicted.
    ///
    /// A missing boundary is a status, not a fault of the turn: the wire already reports it as
    /// `CursorPage.found`, and an evicted boundary is gone for good. Carrying it as a value rather
    /// than an error is what lets the pull settle this one subscription and leave every other
    /// subscription, the settlement write, and the push lane to finish the turn.
    async fn resolve_cursor(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
        subscription: &RemoteSubscription,
        key: &str,
    ) -> RemoteResult<(Option<(serde_json::Value, Option<String>)>, RemoteTick)> {
        let Some(request) = &subscription.cursor else {
            return Ok((
                Some((subscription.pull_args.clone(), None)),
                RemoteTick::default(),
            ));
        };
        let mut tick = RemoteTick::default();
        let persisted = key.to_owned();
        let hosted = if let Some(cursor) = session
            .store
            .read(move |store| Ok(store.remote().cursor().read(&persisted)?))?
        {
            cursor
        } else {
            let mut cursor = None;
            let mut resolved = None;
            for _ in 0..1_024 {
                let args = pull::cursor_args(
                    &session.config.runtime,
                    &subscription.pull_fn,
                    &subscription.pull_args,
                    &request.path,
                    &request.boundary,
                    cursor.as_deref(),
                )?;
                let (result, queried) = session
                    .query(pushes, protocol::pull_function()?, args)
                    .await?;
                tick.merge(queried);
                let FunctionResult::Value(value) = result else {
                    return Err(function_result_error(WIRE_ENDPOINT_PULL, &result));
                };
                let page = pull::CursorPage::decode(value)?;
                if page.found {
                    resolved = page.cursor;
                    break;
                }
                if page.is_done || page.cursor.is_none() {
                    break;
                }
                cursor = page.cursor;
            }
            let Some(resolved) = resolved else {
                return Ok((None, tick));
            };
            resolved
        };
        let mut args = subscription.pull_args.clone();
        let slot = args.pointer_mut(&request.path).ok_or_else(|| {
            RemoteError::protocol("pagination cursor path is missing from query arguments")
        })?;
        *slot = serde_json::Value::String(hosted.clone());
        Ok((Some((args, Some(hosted))), tick))
    }

    fn changed_results(
        &self,
        session: &Session,
        pending_keys: &BTreeSet<String>,
    ) -> Vec<(String, FunctionResult)> {
        self.active
            .values()
            .filter(|subscription| !pending_keys.contains(&subscription.key))
            .filter_map(|subscription| {
                session
                    .base
                    .latest_results()
                    .get(&subscription.subscriber_id)
                    .filter(|result| self.observed(subscription) != Some(*result))
                    .cloned()
                    .map(|result| (subscription.key.clone(), result))
            })
            .collect()
    }

    /// True while some hosted result has not yet been planned into a page write.
    #[must_use]
    pub fn has_unobserved_result(&self, session: &Session) -> bool {
        self.active.values().any(|subscription| {
            session
                .base
                .latest_results()
                .get(&subscription.subscriber_id)
                .is_some_and(|result| self.observed(subscription) != Some(result))
        })
    }

    pub fn clear(&mut self, session: &mut Session) {
        self.history.retire_window(session);
        for subscription in std::mem::take(&mut self.active).into_values() {
            session.base.unsubscribe(subscription.subscriber_id);
        }
    }

    pub async fn enqueue_result(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
        result: FunctionResult,
        subscription: &str,
    ) -> RemoteResult<RemoteTick> {
        if self
            .observed_result(subscription)
            .is_some_and(|observed| observed == &result)
        {
            return Ok(RemoteTick::default());
        }
        if self.result_already_failed(subscription, &result) {
            return Ok(RemoteTick::default());
        }
        let descriptor = self.descriptor(subscription).cloned().ok_or_else(|| {
            RemoteError::protocol("pull result has no active descriptor")
        })?;
        match self
            .stage_result(session, pushes, result.clone(), subscription, &descriptor)
            .await
        {
            Ok(()) => {
                self.record_failure(subscription, None);
                Ok(RemoteTick::default())
            }
            Err(error) if error.is_transient() => Err(error),
            Err(error) => {
                // A query that throws grants nothing: the rows its last value claimed are
                // released, so a row deleted on the deployment leaves this device too instead of
                // staying a member of a subscription that can no longer see it.
                if !matches!(result, FunctionResult::Value(_)) {
                    let released = self.prepare_write(
                        session,
                        pull::PullPage {
                            members: Vec::new(),
                            changes: Vec::new(),
                            merge: Vec::new(),
                            result: Some(pull::PullResult {
                                skeleton: serde_json::Value::Null,
                                rows: Vec::new(),
                            }),
                        },
                        Vec::new(),
                        result.clone(),
                        subscription,
                    )?;
                    self.writes.stage(released);
                }
                self.record_failure(subscription, Some(result));
                Ok(RemoteTick {
                    pull_diagnostics: 1,
                    pull_error: Some(error.describe()),
                    ..RemoteTick::default()
                })
            }
        }
    }

    async fn stage_result(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
        result: FunctionResult,
        subscription: &str,
        descriptor: &RemoteSubscription,
    ) -> RemoteResult<()> {
        let (page, merge, result) = self
            .prepare_result(session, pushes, result, subscription, descriptor)
            .await?;
        let prepared = self.prepare_write(session, page, merge, result, subscription)?;
        self.writes.stage(prepared);
        Ok(())
    }

    #[must_use]
    pub fn active(&self, key: &str) -> Option<&PullSubscription> {
        self.active.get(key)
    }

    fn active_mut(&mut self, key: &str) -> Option<&mut PullSubscription> {
        self.active.get_mut(key)
    }

    /// The scope entry a subscription key was published from.
    fn descriptor(&self, key: &str) -> Option<&RemoteSubscription> {
        self.scope.get(key)
    }

    /// The newest hosted result the sync session holds for a subscription.
    fn latest_result(&self, session: &Session, key: &str) -> Option<FunctionResult> {
        self.active(key)
            .and_then(|active| session.base.latest_results().get(&active.subscriber_id))
            .cloned()
    }

    /// The result this lane last planned for a subscription: queued, being written, or committed.
    #[must_use]
    pub fn observed_result(&self, subscription: &str) -> Option<&FunctionResult> {
        self.planned(subscription).or_else(|| {
            self.active(subscription)
                .and_then(|active| active.last_result.as_ref())
        })
    }

    fn observed<'a>(&'a self, subscription: &'a PullSubscription) -> Option<&'a FunctionResult> {
        self.planned(&subscription.key)
            .or(subscription.last_result.as_ref())
    }

    /// The result queued or being written for a subscription.
    fn planned(&self, subscription: &str) -> Option<&FunctionResult> {
        self.writes
            .pending
            .get(subscription)
            .and_then(|pending| pending.result.as_ref())
            .or_else(|| {
                self.writes
                    .active
                    .as_ref()
                    .filter(|active| active.subscription == subscription)
                    .and_then(|active| active.result.as_ref())
            })
    }

    /// A retained result whose application already failed permanently is not re-attempted until the
    /// live manifest changes. Without this gate a checkpoint prefix the server can no longer supply
    /// (e.g. after a component wipe) re-issues a fresh one-shot pull on every tick — an unbounded hot
    /// loop with no convergence.
    fn result_already_failed(&self, subscription: &str, result: &FunctionResult) -> bool {
        self.active(subscription)
            .and_then(|active| active.last_failed_result.as_ref())
            .is_some_and(|failed| {
                // A query that throws is re-run on every change to what it read and its
                // message names a fresh request each time; it stays held until it returns a
                // value again.
                failed == result || !matches!(result, FunctionResult::Value(_))
            })
    }

    fn record_failure(&mut self, subscription: &str, result: Option<FunctionResult>) {
        if let Some(active) = self.active_mut(subscription) {
            active.last_failed_result = result;
        }
    }

    pub async fn prepare_result(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
        mut result: FunctionResult,
        subscription: &str,
        descriptor: &RemoteSubscription,
    ) -> RemoteResult<(pull::PullPage, Vec<PreparedMerge>, FunctionResult)> {
        let mut stale_restarts = 0usize;
        let mut carried: Vec<(pull::PullMerge, Option<PreparedMerge>)> = Vec::new();
        'manifest: loop {
            let FunctionResult::Value(value) = result.clone() else {
                return Err(function_result_error(WIRE_ENDPOINT_PULL, &result));
            };
            let page = pull::PullPage::decode(value)?;
            let prepared_merge = match self
                .history
                .prepare_page(session, pushes, descriptor, &page.merge, &mut carried)
                .await
            {
                Ok(prepared) => prepared,
                Err(RemoteError::StaleCheckpoint) => {
                    stale_restarts += 1;
                    if stale_restarts > 4 {
                        return Err(RemoteError::protocol("checkpoint manifest kept changing during bounded restart"));
                    }
                    let refreshed = self
                        .refresh_stale_result(session, pushes, subscription, descriptor, &result)
                        .await?;
                    if refreshed == result {
                        return Err(RemoteError::protocol("live pull returned the same stale checkpoint manifest"));
                    }
                    result = refreshed;
                    continue 'manifest;
                }
                Err(error) => return Err(error),
            };
            if let Some(latest) = self
                .latest_result(session, subscription)
                .filter(|latest| latest != &result)
            {
                // A newer result is prepared instead, so the page written is the freshest one
                // known — the next push witnesses its rows. The history already fetched carries
                // over: a field whose tail the fetch already read past is not fetched again, and
                // under live typing that is nearly every restart, since the tail moves on every
                // round trip while the rows rarely do.
                carried = page
                    .merge
                    .into_iter()
                    .zip(prepared_merge.into_iter().map(Some))
                    .collect();
                result = latest;
                continue;
            }
            return Ok((page, prepared_merge, result));
        }
    }

    async fn refresh_stale_result(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
        subscription: &str,
        descriptor: &RemoteSubscription,
        current: &FunctionResult,
    ) -> RemoteResult<FunctionResult> {
        if let Some(latest) = self
            .latest_result(session, subscription)
            .filter(|latest| latest != current)
        {
            return Ok(latest);
        }
        let args = pull::live_args(
            &session.config.runtime,
            &descriptor.pull_fn,
            &descriptor.pull_args,
        )?;
        let (result, _) = session
            .query(pushes, protocol::pull_function()?, args)
            .await?;
        Ok(result)
    }

    pub fn prepare_write(
        &mut self,
        session: &Session,
        page: pull::PullPage,
        merge: Vec<PreparedMerge>,
        result: FunctionResult,
        subscription: &str,
    ) -> RemoteResult<PendingRemoteWrite> {
        let cursor = self
            .active(subscription)
            .and_then(|active| active.cursor.clone());
        let descriptor = self.descriptor(subscription).cloned();
        let (page, pull_changes) =
            Self::prepare_page(session, page, merge, subscription, descriptor.as_ref(), cursor)?;
        let receipt = WriteQueue::receipt(&page)?;
        Ok(PendingRemoteWrite {
            pull_changes,
            result: Some(result),
            subscription: subscription.to_owned(),
            write: RemoteWrite::Page(page, receipt),
        })
    }

    /// The store write a pulled page becomes under `subscription`, and how many rows it changes.
    /// Its result, when it carries one, is retained under `descriptor`'s result key.
    pub fn prepare_page(
        session: &Session,
        page: pull::PullPage,
        merge: Vec<PreparedMerge>,
        subscription: &str,
        descriptor: Option<&RemoteSubscription>,
        cursor: Option<String>,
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
        // `last_result`: Convex delivers transitions, so a driver whose in-memory acceptance
        // outlived the data it described (a store emptied by a devtools reset, storage clearing,
        // OPFS eviction) would never be woken to refill it. The hosted live result carries every
        // row, so this is one probe per delivered row in one snapshot; skipping unchanged rows
        // without one needs the result to carry a delta.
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
                let descriptor = descriptor.ok_or_else(|| {
                    RemoteError::protocol(
                        "retained result has no live subscription descriptor",
                    )
                })?;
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
            cursor,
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
        let future = match pending.write {
            RemoteWrite::Page(page, receipt) => session.store.queue_write(move |store| {
                store
                    .remote()
                    .page()
                    .attempt()
                    .write(&page.subscription, &receipt.page_id)?;
                store.remote().page().receipt().write(&page, &receipt)
            }),
            RemoteWrite::Held(page, receipt, held) => session.store.queue_write(move |store| {
                store
                    .remote()
                    .page()
                    .attempt()
                    .write(&page.subscription, &receipt.page_id)?;
                store.remote().held().write(&page, &receipt, &held)
            }),
            RemoteWrite::SubscriptionDelete { now_ms } => session.store.queue_write(move |store| {
                store.remote().subscription().delete(&subscription, now_ms)
            }),
        };
        self.writes.started_at = session.clock.monotonic_ms();
        self.writes.active = Some(ActiveRemoteWrite {
            future,
            pull_changes: pending.pull_changes,
            result: pending.result,
            subscription: pending.subscription,
        });
    }

    pub async fn complete_write(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
        apply: Result<storage::RemotePageWriteResult, storage::StorageError>,
    ) -> RemoteResult<RemoteTick> {
        #[cfg(feature = "testkit")]
        session.trace("remote_write");
        let active = self.writes.active.take().ok_or_else(|| {
            RemoteError::protocol("remote write completed without active work")
        })?;
        let apply = match apply {
            Ok(apply) => apply,
            Err(error @ storage::StorageError::CommitIndeterminate(_)) => {
                return Err(error.into());
            }
            Err(error @ storage::StorageError::Desync { .. }) => {
                return self
                    .recover_desync(session, pushes, active.subscription, active.result, error)
                    .await;
            }
            // The store refused this page and rolled it back: held as this subscription's
            // failure, the way a manifest that can never apply is held, so the other
            // subscriptions, the settlements, and the push lane keep their turn. A page the
            // deployment delivers again identically stays refused without a retry.
            Err(error) if !error.is_transient() => {
                let error = RemoteError::from(error);
                if let Some(result) = active.result {
                    self.record_failure(&active.subscription, Some(result));
                    pushes.replay = pushes.replay.release_remote_write_wait();
                }
                return Ok(RemoteTick {
                    pull_diagnostics: 1,
                    pull_error: Some(error.describe()),
                    ..RemoteTick::default()
                });
            }
            Err(error) => return Err(error.into()),
        };
        self.desync_reprocessing.remove(&active.subscription);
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
        let page_committed = active.result.is_some();
        if let Some(result) = active.result {
            if let Some(active) = self.active_mut(&active.subscription) {
                active.last_result = Some(result);
            }
        }
        self.remove_retired(session)?;
        if page_committed {
            pushes.replay = pushes.replay.release_remote_write_wait();
        }
        Ok(tick)
    }

    /// Answer a page-commit disclosure violation: recover once, then settle it as a failure state.
    ///
    /// A first violation is treated as driver state that is merely behind the store. The in-memory
    /// pull acceptance is dropped and the delivered result is reprocessed from scratch against the
    /// store, which is enough whenever the store moved underneath a live driver. A second violation
    /// on the same subscription's page means the deployment's disclosed members genuinely cannot be
    /// resolved by this replica: that is `EMBEDDED_DESYNC`, reported on the tick as the pull lane's
    /// first failure so the replication status becomes `error` without a new status value.
    async fn recover_desync(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
        subscription: String,
        result: Option<FunctionResult>,
        error: storage::StorageError,
    ) -> RemoteResult<RemoteTick> {
        let descriptor = self.descriptor(&subscription).cloned();
        let (Some(result), Some(descriptor)) = (result, descriptor) else {
            return Err(error.into());
        };
        if self.desync_reprocessing.insert(subscription.clone()) {
            if let Some(active) = self.active_mut(&subscription) {
                active.last_result = None;
                active.last_failed_result = None;
            }
            match self
                .stage_result(session, pushes, result.clone(), &subscription, &descriptor)
                .await
            {
                Ok(()) => return Ok(RemoteTick::default()),
                Err(reprocess) if reprocess.is_transient() => return Err(reprocess),
                Err(_) => {}
            }
        }
        self.desync_reprocessing.remove(&subscription);
        self.record_failure(&subscription, Some(result));
        Ok(RemoteTick {
            pull_diagnostics: 1,
            pull_error: Some(RemoteError::from(error).describe()),
            ..RemoteTick::default()
        })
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
