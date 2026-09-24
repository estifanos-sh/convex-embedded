//! The pull lane: live subscriptions, their cursors, and the page writes their results become.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use convex::base_client::{FunctionResult, SubscriberId};
use sha2::{Digest, Sha256};
use storage::{AuthoritativeRow, EmbeddedStore, WIRE_ENDPOINT_PULL};

use super::{
    dispatch::PushLane,
    history::{History, PreparedMerge},
    remote_subscription_key,
    session::{function_result_error, Session},
    RemoteScope, RemoteSubscription, WriteAdmission,
};
use crate::{
    codec, config::RemoteFunction, protocol, pull, store::RemoteStoreFuture, RemoteError,
    RemoteResult, RemoteTick,
};

pub(super) struct PullSubscription {
    pub(super) last_result: Option<FunctionResult>,
    /// The most recent retained result whose application failed for a permanent (non-transient)
    /// reason. A live manifest that keeps re-delivering unchanged — e.g. one whose checkpoint prefix no
    /// longer exists server-side — is reported once and then skipped until it changes, so the one-shot
    /// pull lane cannot hot-loop. Cleared as soon as any result applies cleanly.
    pub(super) last_failed_result: Option<FunctionResult>,
    pub(super) key: String,
    pub(super) subscriber_id: SubscriberId,
    pub(super) cursor: Option<String>,
}

pub(super) struct PendingRemoteWrite {
    pub(super) pull_changes: usize,
    pub(super) result: Option<FunctionResult>,
    pub(super) subscription: String,
    pub(super) write: RemoteWrite,
}

pub(super) enum RemoteWrite {
    Page(storage::RemotePageWrite, storage::RemotePageReceipt),
    SubscriptionDelete { now_ms: i64 },
}

/// A page write the store is applying. The page itself went into the future; what stays is what
/// its completion settles on the driver.
pub(super) struct ActiveRemoteWrite {
    pub(super) future: RemoteStoreFuture<storage::RemotePageWriteResult>,
    pub(super) pull_changes: usize,
    pub(super) result: Option<FunctionResult>,
    pub(super) subscription: String,
}

/// The page writes a turn owes the store: at most one active, the rest queued per subscription.
#[derive(Default)]
pub(super) struct WriteQueue {
    pub(super) active: Option<ActiveRemoteWrite>,
    /// Monotonic start of the active page write, for the tick's `page_write_ms`.
    pub(super) started_at: u64,
    pub(super) order: VecDeque<String>,
    pub(super) pending: BTreeMap<String, PendingRemoteWrite>,
}

impl WriteQueue {
    pub(super) fn receipt(
        page: &storage::RemotePageWrite,
    ) -> RemoteResult<storage::RemotePageReceipt> {
        let page_id = codec::sha256_serializable(page, b"convex-embedded-remote-page\0")?;
        Ok(storage::RemotePageReceipt { page_id })
    }

    pub(super) fn stage(&mut self, pending: PendingRemoteWrite) {
        if !self.pending.contains_key(&pending.subscription) {
            self.order.push_back(pending.subscription.clone());
        }
        self.pending.insert(pending.subscription.clone(), pending);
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
pub(super) struct PullLane {
    pub(super) scope: RemoteScope,
    pub(super) scope_pending_removals: BTreeSet<String>,
    pub(super) active: Vec<PullSubscription>,
    /// Subscriptions whose hosted cursor boundary a full scan could not find. The boundary names a
    /// row the deployment has already evicted, so re-scanning it every tick is 1024 `embedded:pull`
    /// queries that can never converge. Held until the key leaves the scope, which is the only event
    /// that can produce a different boundary.
    pub(super) cursor_boundary_missing: BTreeSet<String>,
    /// Subscriptions whose page already spent its one drop-and-reprocess recovery from a
    /// page-commit disclosure violation. A second violation on the same page is the failure state,
    /// not another retry.
    desync_reprocessing: BTreeSet<String>,
    pub(super) writes: WriteQueue,
    pub(super) history: History,
}

impl PullLane {
    pub(super) async fn queue_changed_results(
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
            tick.merge(self.enqueue_result(session, pushes, result, &key).await?);
        }
        self.start_next_write(session, pushes, admission);
        Ok(tick)
    }

    pub(super) async fn ensure_live(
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

    pub(super) async fn subscribe_missing(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
    ) -> RemoteResult<(Vec<(String, SubscriberId)>, RemoteTick)> {
        let mut added = Vec::new();
        let mut tick = RemoteTick::default();
        for subscription in self.scope.subscriptions.clone() {
            let key = remote_subscription_key(&subscription)?;
            if self.active.iter().any(|active| active.key == key)
                || self.cursor_boundary_missing.contains(&key)
            {
                continue;
            }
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
            self.active.push(PullSubscription {
                last_result: None,
                last_failed_result: None,
                key,
                subscriber_id,
                cursor,
            });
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

    pub(super) fn remove_retired(&mut self, session: &mut Session) -> RemoteResult<()> {
        let desired = self
            .scope
            .subscriptions
            .iter()
            .map(remote_subscription_key)
            .collect::<RemoteResult<BTreeSet<_>>>()?;
        self.scope_pending_removals
            .retain(|key| !desired.contains(key));
        self.cursor_boundary_missing
            .retain(|key| desired.contains(key));
        for key in std::mem::take(&mut self.scope_pending_removals) {
            if self.writes.is_active(&key) {
                self.scope_pending_removals.insert(key);
                continue;
            }
            if let Some(index) = self
                .active
                .iter()
                .position(|subscription| subscription.key == key)
            {
                let active = self.active.remove(index);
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
            RemoteError::Protocol(
                "pagination cursor path is missing from query arguments".to_owned(),
            )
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
            .iter()
            .filter(|subscription| !pending_keys.contains(&subscription.key))
            .filter_map(|subscription| {
                session
                    .base
                    .latest_results()
                    .get(&subscription.subscriber_id)
                    .filter(|result| self.observed_result(&subscription.key) != Some(*result))
                    .cloned()
                    .map(|result| (subscription.key.clone(), result))
            })
            .collect()
    }

    /// True while some hosted result has not yet been planned into a page write.
    pub(super) fn has_unobserved_result(&self, session: &Session) -> bool {
        self.active.iter().any(|subscription| {
            session
                .base
                .latest_results()
                .get(&subscription.subscriber_id)
                .is_some_and(|result| self.observed_result(&subscription.key) != Some(result))
        })
    }

    pub(super) fn clear(&mut self, session: &mut Session) {
        self.history.retire_window(session);
        for subscription in self.active.drain(..) {
            session.base.unsubscribe(subscription.subscriber_id);
        }
    }

    pub(super) async fn enqueue_result(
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
            RemoteError::Protocol("pull result has no active descriptor".to_owned())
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

    pub(super) fn active(&self, key: &str) -> Option<&PullSubscription> {
        self.active.iter().find(|active| active.key == key)
    }

    fn active_mut(&mut self, key: &str) -> Option<&mut PullSubscription> {
        self.active.iter_mut().find(|active| active.key == key)
    }

    /// The scope entry a subscription key was published from.
    fn descriptor(&self, key: &str) -> Option<&RemoteSubscription> {
        self.scope
            .subscriptions
            .iter()
            .find(|candidate| remote_subscription_key(candidate).is_ok_and(|found| found == key))
    }

    /// The newest hosted result the sync session holds for a subscription.
    fn latest_result(&self, session: &Session, key: &str) -> Option<FunctionResult> {
        self.active(key)
            .and_then(|active| session.base.latest_results().get(&active.subscriber_id))
            .cloned()
    }

    /// The result this lane last planned for a subscription: queued, being written, or committed.
    pub(super) fn observed_result(&self, subscription: &str) -> Option<&FunctionResult> {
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
            .or_else(|| {
                self.active(subscription)
                    .and_then(|active| active.last_result.as_ref())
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

    pub(super) async fn prepare_result(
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
                        return Err(RemoteError::Protocol(
                            "checkpoint manifest kept changing during bounded restart".to_owned(),
                        ));
                    }
                    let refreshed = self
                        .refresh_stale_result(session, pushes, subscription, descriptor, &result)
                        .await?;
                    if refreshed == result {
                        return Err(RemoteError::Protocol(
                            "live pull returned the same stale checkpoint manifest".to_owned(),
                        ));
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

    pub(super) fn prepare_write(
        &mut self,
        session: &Session,
        page: pull::PullPage,
        merge: Vec<PreparedMerge>,
        result: FunctionResult,
        subscription: &str,
    ) -> RemoteResult<PendingRemoteWrite> {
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
        let changes = page.changes;
        let projections = session.store.read(move |store| {
            let mut projections = Vec::with_capacity(changes.len());
            for change in changes {
                if change_is_settled(store, &change)? {
                    continue;
                }
                projections.push(AuthoritativeRow {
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
                });
            }
            Ok(projections)
        })?;
        let cursor = self
            .active(subscription)
            .and_then(|active| active.cursor.clone());
        let result_entry = page
            .result
            .as_ref()
            .map(|payload| {
                self.result_entry(session, subscription, payload, &projections, pulled_at)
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
        let receipt = WriteQueue::receipt(&page)?;
        Ok(PendingRemoteWrite {
            pull_changes,
            result: Some(result),
            subscription: subscription.to_owned(),
            write: RemoteWrite::Page(page, receipt),
        })
    }

    /// Assemble the retained authored-result cache entry (Cut 7 §2/§3) for the writing pull page. The
    /// skeleton is the Convex-value codec with matched subtrees encoded as `null`; `paths` is the codec of `resultRows`,
    /// and `skeleton_hash` covers BOTH so a paths-only change still leaves the zero-write fast path.
    fn result_entry(
        &self,
        session: &Session,
        subscription: &str,
        payload: &pull::PullResult,
        projections: &[storage::AuthoritativeRow],
        pulled_at: i64,
    ) -> RemoteResult<storage::ResultEntry> {
        let descriptor = self.descriptor(subscription).ok_or_else(|| {
            RemoteError::Protocol("retained result has no live subscription descriptor".to_owned())
        })?;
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

    pub(super) fn start_next_write(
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

    pub(super) async fn complete_write(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
        apply: Result<storage::RemotePageWriteResult, storage::StorageError>,
    ) -> RemoteResult<RemoteTick> {
        #[cfg(test)]
        session.trace("remote_write");
        let active = self.writes.active.take().ok_or_else(|| {
            RemoteError::Protocol("remote write completed without active work".to_owned())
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

/// Whether the store already holds what this delivered change carries, and may therefore skip it.
///
/// Acceptance must never be derived from `last_result`: Convex delivers subscription
/// *transitions*, so a driver whose in-memory acceptance outlives the data it described is never
/// woken to reconsider, and a store emptied underneath it (devtools reset, storage clearing, OPFS
/// eviction) can never be refilled. One indexed point read per changed row in the delivered page
/// keeps the decision a statement about durable state, bounded by page size.
fn change_is_settled(store: &EmbeddedStore, change: &pull::PullChange) -> RemoteResult<bool> {
    let row = &change.row;
    let Some(projection) = store.remote().projection().read(&row.table, &row.id)? else {
        return Ok(false);
    };
    if projection.server_base.as_deref() != Some(change.plain_hash.as_str())
        || projection.current_root_id.is_some()
    {
        return Ok(false);
    }
    if row.row.is_none() {
        return Ok(true);
    }
    // A membership exit retains the projection metadata but drops the materialized document, so
    // an equal hash alone does not mean the row is readable. Re-entry must rematerialize it.
    Ok(store
        .doc()
        .read(&row.table, &projection.local_document_id)?
        .is_some())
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
