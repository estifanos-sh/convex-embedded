//! The pull lane: live subscriptions, their cursors, and the page writes their results become.

use std::collections::BTreeSet;

use convex::base_client::FunctionResult;
use sha2::{Digest, Sha256};
use storage::{AuthoritativeRow, WIRE_ENDPOINT_PULL};

use super::{
    history::PreparedMerge, remote_subscription_key, session::function_result_error,
    ActiveRemoteWrite, PendingRemoteWrite, PullSubscription, RemoteDriver, RemoteSubscription,
    RemoteWrite, WriteAdmission,
};
use crate::{
    codec,
    config::RemoteFunction,
    protocol, pull,
    store::{RemoteClock, RemoteStore},
    transport::RemoteTransport,
    upload::RemoteUploader,
    RemoteError, RemoteResult, RemoteTick,
};

/// What resolving one subscription's hosted cursor boundary produced.
///
/// `Missing` is a status, not a fault of the turn: the wire already reports it as `CursorPage.found`,
/// and an evicted boundary is gone for good. Carrying it as a value rather than an error is what lets
/// the pull settle this one subscription and leave every other subscription, the settlement write,
/// and the push lane to finish the turn.
enum CursorResolution {
    Resolved {
        pull_args: serde_json::Value,
        cursor: Option<String>,
    },
    Missing,
}

/// The pull lane: the published scope as live subscriptions, their results as queued page writes.
pub(super) struct Subscriptions<'a, T: RemoteTransport, S, C, U> {
    pub(super) driver: &'a mut RemoteDriver<T, S, C, U>,
}

impl<T, S, C, U> Subscriptions<'_, T, S, C, U>
where
    T: RemoteTransport,
    S: RemoteStore,
    C: RemoteClock,
    U: RemoteUploader,
{
    pub(super) async fn queue_changed_results(
        &mut self,
        admission: WriteAdmission,
    ) -> RemoteResult<RemoteTick> {
        if self.driver.remote_write_active.is_some() {
            return Ok(RemoteTick::default());
        }
        let pending = self.pull_changed_results(&BTreeSet::new());
        let mut tick = RemoteTick::default();
        for (key, result) in pending {
            tick.pull_attempted += 1;
            tick.merge(self.enqueue_pull_result(result, &key).await?);
        }
        tick.merge(self.start_next_write(admission));
        Ok(tick)
    }

    pub(super) async fn ensure_live(&mut self) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        let (added, subscribed) = self.subscribe_missing().await?;
        tick.merge(subscribed);
        tick.merge(self.remove_retired()?);
        tick.sent += self.driver.session().flush_outbound().await?;

        let mut pending = Vec::new();
        for (key, subscriber_id) in added {
            let deadline = self
                .driver
                .deadline_after(self.driver.config.timing.operation_timeout);
            let (result, query_tick) = self
                .driver
                .session()
                .wait_for_query_result_with_tick(subscriber_id, deadline)
                .await?;
            tick.merge(query_tick);
            pending.push((key, result));
        }
        let pending_keys = pending
            .iter()
            .map(|(key, _)| key.clone())
            .collect::<std::collections::BTreeSet<_>>();
        pending.extend(self.pull_changed_results(&pending_keys));
        for (key, result) in pending {
            tick.pull_attempted += 1;
            tick.merge(self.enqueue_pull_result(result, &key).await?);
        }
        tick.merge(self.start_next_write(WriteAdmission::Next));
        tick.sent += self.driver.session().flush_outbound().await?;
        Ok(tick)
    }

    pub(super) async fn subscribe_missing(
        &mut self,
    ) -> RemoteResult<(Vec<(String, convex::base_client::SubscriberId)>, RemoteTick)> {
        let mut added = Vec::new();
        let mut tick = RemoteTick::default();
        for subscription in self.driver.scope.subscriptions.clone() {
            let key = remote_subscription_key(&subscription)?;
            if self
                .driver
                .pull_subscriptions
                .iter()
                .any(|active| active.key == key)
                || self.driver.cursor_boundary_missing.contains(&key)
            {
                continue;
            }
            let (active, subscribed) = self.pull_subscribe(subscription, key.clone()).await?;
            tick.merge(subscribed);
            let Some(active) = active else {
                tick.merge(self.report_missing_cursor_boundary(key));
                continue;
            };
            added.push((key, active.subscriber_id));
            self.driver.pull_subscriptions.push(active);
        }
        Ok((added, tick))
    }

    /// Settle one subscription whose hosted cursor boundary is gone, as a diagnostic on this tick
    /// rather than a failure of it.
    ///
    /// The boundary cannot come back, so the subscription is held exactly as
    /// [`Self::pull_result_already_failed`] holds a manifest that can never apply — reported once,
    /// then silent. It is survivable for the same reason: the failure is scoped to the one
    /// subscription whose args named the evicted boundary, and every other subscription, the
    /// settlement write, and the push lane still have work this turn that is unaffected by it.
    fn report_missing_cursor_boundary(&mut self, key: String) -> RemoteTick {
        let error = RemoteError::Protocol(format!(
            "hosted cursor boundary was not found for subscription {key}"
        ));
        self.driver.cursor_boundary_missing.insert(key);
        RemoteTick {
            pull_attempted: 1,
            pull_diagnostics: 1,
            pull_error: Some(error.describe()),
            ..RemoteTick::default()
        }
    }

    pub(super) fn remove_retired(&mut self) -> RemoteResult<RemoteTick> {
        let desired = self
            .driver
            .scope
            .subscriptions
            .iter()
            .map(remote_subscription_key)
            .collect::<RemoteResult<BTreeSet<_>>>()?;
        self.driver
            .scope_pending_removals
            .retain(|key| !desired.contains(key));
        self.driver
            .cursor_boundary_missing
            .retain(|key| desired.contains(key));
        let tick = RemoteTick::default();
        for key in std::mem::take(&mut self.driver.scope_pending_removals) {
            if self
                .driver
                .remote_write_active
                .as_ref()
                .is_some_and(|active| active.subscription == key)
            {
                self.driver.scope_pending_removals.insert(key);
                continue;
            }
            if let Some(index) = self
                .driver
                .pull_subscriptions
                .iter()
                .position(|subscription| subscription.key == key)
            {
                let active = self.driver.pull_subscriptions.remove(index);
                self.driver.base.unsubscribe(active.subscriber_id);
            }
            self.driver.remote_write_pending.remove(&key);
            self.driver
                .remote_write_order
                .retain(|queued| queued != &key);
            self.stage_write(PendingRemoteWrite {
                pull_changes: 0,
                result: None,
                subscription: key,
                write: RemoteWrite::SubscriptionDelete {
                    now_ms: self.driver.clock.now_ms()?,
                },
            });
        }
        Ok(tick)
    }

    async fn pull_subscribe(
        &mut self,
        subscription: RemoteSubscription,
        key: String,
    ) -> RemoteResult<(Option<PullSubscription>, RemoteTick)> {
        let (resolution, mut tick) = self
            .resolve_subscription_cursor(&subscription, &key)
            .await?;
        let CursorResolution::Resolved { pull_args, cursor } = resolution else {
            return Ok((None, tick));
        };
        let args = pull::args(&self.driver.config.runtime, &pull_args)?;
        tick.sent += self.driver.session().ensure_connected().await?;
        let path = RemoteFunction::parse(&subscription.pull_fn)?.into_udf_path();
        let subscriber_id = self.driver.base.subscribe(path, args);
        match self.driver.session().flush_outbound().await {
            Ok(sent) => tick.sent += sent,
            Err(e) => {
                self.driver.base.unsubscribe(subscriber_id);
                self.driver.session().flush_outbound().await.ok();
                return Err(e);
            }
        }
        Ok((
            Some(PullSubscription {
                last_result: None,
                last_failed_result: None,
                key,
                subscriber_id,
                cursor,
            }),
            tick,
        ))
    }

    async fn resolve_subscription_cursor(
        &mut self,
        subscription: &RemoteSubscription,
        key: &str,
    ) -> RemoteResult<(CursorResolution, RemoteTick)> {
        let Some(request) = &subscription.cursor else {
            return Ok((
                CursorResolution::Resolved {
                    pull_args: subscription.pull_args.clone(),
                    cursor: None,
                },
                RemoteTick::default(),
            ));
        };
        let mut tick = RemoteTick::default();
        let hosted = if let Some(cursor) = self.driver.store.remote().cursor().read(key)? {
            cursor
        } else {
            let mut cursor = None;
            let mut resolved = None;
            for _ in 0..1_024 {
                let args = pull::cursor_args(
                    &self.driver.config.runtime,
                    &subscription.pull_fn,
                    &subscription.pull_args,
                    &request.path,
                    &request.boundary,
                    cursor.as_deref(),
                )?;
                let (result, queried) = self
                    .driver
                    .session()
                    .query_with_tick(protocol::pull_function()?, args)
                    .await?;
                tick.merge(queried);
                let FunctionResult::Value(value) = result else {
                    return Err(function_result_error(WIRE_ENDPOINT_PULL, &result));
                };
                let page = pull::decode_cursor(value)?;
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
                return Ok((CursorResolution::Missing, tick));
            };
            resolved
        };
        let mut args = subscription.pull_args.clone();
        json_pointer_write(
            &mut args,
            &request.path,
            serde_json::Value::String(hosted.clone()),
        )?;
        Ok((
            CursorResolution::Resolved {
                pull_args: args,
                cursor: Some(hosted),
            },
            tick,
        ))
    }

    fn pull_changed_results(
        &self,
        pending_keys: &BTreeSet<String>,
    ) -> Vec<(String, FunctionResult)> {
        self.driver
            .pull_subscriptions
            .iter()
            .filter(|subscription| !pending_keys.contains(&subscription.key))
            .filter_map(|subscription| {
                self.driver
                    .base
                    .latest_results()
                    .get(&subscription.subscriber_id)
                    .filter(|result| {
                        self.driver.observed_result(&subscription.key) != Some(*result)
                    })
                    .cloned()
                    .map(|result| (subscription.key.clone(), result))
            })
            .collect()
    }

    pub(super) fn clear(&mut self) {
        self.driver.history().retire_window();
        for subscription in self.driver.pull_subscriptions.drain(..) {
            self.driver.base.unsubscribe(subscription.subscriber_id);
        }
    }

    pub(super) async fn enqueue_pull_result(
        &mut self,
        result: FunctionResult,
        subscription: &str,
    ) -> RemoteResult<RemoteTick> {
        if self
            .driver
            .observed_result(subscription)
            .is_some_and(|observed| observed == &result)
        {
            return Ok(RemoteTick::default());
        }
        if self.pull_result_already_failed(subscription, &result) {
            return Ok(RemoteTick::default());
        }
        let descriptor = self.descriptor(subscription).cloned().ok_or_else(|| {
            RemoteError::Protocol("pull result has no active descriptor".to_owned())
        })?;
        match self
            .stage_prepared_pull_result(result.clone(), subscription, &descriptor)
            .await
        {
            Ok(()) => {
                self.clear_pull_failure(subscription);
                Ok(RemoteTick::default())
            }
            Err(error) if error.is_transient() => Err(error),
            Err(error) => {
                self.record_pull_failure(subscription, result);
                Ok(RemoteTick {
                    pull_diagnostics: 1,
                    pull_error: Some(error.describe()),
                    ..RemoteTick::default()
                })
            }
        }
    }

    async fn stage_prepared_pull_result(
        &mut self,
        result: FunctionResult,
        subscription: &str,
        descriptor: &RemoteSubscription,
    ) -> RemoteResult<()> {
        let (page, merge, result) = self
            .prepare_pull_result(result, subscription, descriptor)
            .await?;
        let prepared = self.prepare_write(&page, merge, result, subscription)?;
        self.stage_write(prepared);
        Ok(())
    }

    fn active(&self, key: &str) -> Option<&PullSubscription> {
        self.driver
            .pull_subscriptions
            .iter()
            .find(|active| active.key == key)
    }

    fn active_mut(&mut self, key: &str) -> Option<&mut PullSubscription> {
        self.driver
            .pull_subscriptions
            .iter_mut()
            .find(|active| active.key == key)
    }

    /// The scope entry a subscription key was published from.
    fn descriptor(&self, key: &str) -> Option<&RemoteSubscription> {
        self.driver
            .scope
            .subscriptions
            .iter()
            .find(|candidate| remote_subscription_key(candidate).is_ok_and(|found| found == key))
    }

    /// The newest hosted result the sync session holds for a subscription.
    fn latest_result(&self, key: &str) -> Option<FunctionResult> {
        self.active(key)
            .and_then(|active| self.driver.base.latest_results().get(&active.subscriber_id))
            .cloned()
    }

    /// A retained result whose application already failed permanently is not re-attempted until the
    /// live manifest changes. Without this gate a checkpoint prefix the server can no longer supply
    /// (e.g. after a component wipe) re-issues a fresh one-shot pull on every tick — an unbounded hot
    /// loop with no convergence.
    fn pull_result_already_failed(&self, subscription: &str, result: &FunctionResult) -> bool {
        self.active(subscription)
            .and_then(|active| active.last_failed_result.as_ref())
            .is_some_and(|failed| {
                // A query that throws is re-run on every change to what it read and its
                // message names a fresh request each time; it stays held until it returns a
                // value again.
                failed == result || !matches!(result, FunctionResult::Value(_))
            })
    }

    fn record_pull_failure(&mut self, subscription: &str, result: FunctionResult) {
        if let Some(active) = self.active_mut(subscription) {
            active.last_failed_result = Some(result);
        }
    }

    fn clear_pull_failure(&mut self, subscription: &str) {
        if let Some(active) = self.active_mut(subscription) {
            active.last_failed_result = None;
        }
    }

    pub(super) fn stage_write(&mut self, pending: PendingRemoteWrite) {
        if !self
            .driver
            .remote_write_pending
            .contains_key(&pending.subscription)
        {
            self.driver
                .remote_write_order
                .push_back(pending.subscription.clone());
        }
        self.driver
            .remote_write_pending
            .insert(pending.subscription.clone(), pending);
    }

    pub(super) async fn prepare_pull_result(
        &mut self,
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
            let page = pull::decode(value)?;
            let prepared_merge = match self
                .driver
                .history()
                .prepare_page(descriptor, &page.merge, &mut carried)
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
                        .refresh_stale_pull_result(subscription, descriptor, &result)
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
                .latest_result(subscription)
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

    async fn refresh_stale_pull_result(
        &mut self,
        subscription: &str,
        descriptor: &RemoteSubscription,
        current: &FunctionResult,
    ) -> RemoteResult<FunctionResult> {
        if let Some(latest) = self
            .latest_result(subscription)
            .filter(|latest| latest != current)
        {
            return Ok(latest);
        }
        let args = pull::live_args(
            &self.driver.config.runtime,
            &descriptor.pull_fn,
            &descriptor.pull_args,
        )?;
        let (result, _) = self
            .driver
            .session()
            .query_with_tick(protocol::pull_function()?, args)
            .await?;
        Ok(result)
    }

    pub(super) fn prepare_write(
        &mut self,
        page: &pull::PullPage,
        merge: Vec<PreparedMerge>,
        result: FunctionResult,
        subscription: &str,
    ) -> RemoteResult<PendingRemoteWrite> {
        let page_members = page
            .members
            .iter()
            .cloned()
            .map(remote_member)
            .collect::<Vec<_>>();
        let pulled_at = self.driver.clock.now_ms()?;
        // Every row in this result is authoritative as of the transition that last moved the
        // results; a settlement that committed later carries a later clock and wins in the store.
        let authoritative_at = self.driver.results_ts;
        let mut projections = Vec::new();
        for change in &page.changes {
            let pull::PullChangeBody::Row(row) = &change.body;
            if self.pull_change_is_settled(change, row)? {
                continue;
            }
            projections.push(AuthoritativeRow {
                table: row.table.clone(),
                server_document_id: row.id.clone(),
                projection_hash: pull_change_hash(row),
                plain_hash: change.plain_hash.clone(),
                row: row.row.clone(),
                current_root_id: change.rev.clone(),
                current_node_id: None,
                local_document_id: None,
                logical_clock: authoritative_at,
                received_time: pulled_at,
            });
        }
        let merge_changes = merge
            .into_iter()
            .filter_map(|prepared| prepared.change)
            .collect::<Vec<_>>();
        let cursor = self
            .active(subscription)
            .and_then(|active| active.cursor.clone());
        let result_entry = page
            .result
            .as_ref()
            .map(|payload| self.result_entry(subscription, payload, &projections, pulled_at))
            .transpose()?;
        let pull_changes = projections.len();
        Ok(PendingRemoteWrite {
            pull_changes,
            result: Some(result),
            subscription: subscription.to_owned(),
            write: RemoteWrite::Page(storage::RemotePageWrite {
                subscription: subscription.to_owned(),
                members: page_members,
                projections,
                merge: merge_changes,
                blobs: Vec::new(),
                cursor,
                received_time: pulled_at,
                result: result_entry.map(Box::new),
            }),
        })
    }

    /// Assemble the retained authored-result cache entry (Cut 7 §2/§3) for the writing pull page. The
    /// skeleton is the Convex-value codec with matched subtrees encoded as `null`; `paths` is the codec of `resultRows`,
    /// and `skeleton_hash` covers BOTH so a paths-only change still leaves the zero-write fast path.
    fn result_entry(
        &self,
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
        let key = descriptor.result_cache_key.clone().ok_or_else(|| {
            RemoteError::Protocol(
                "retained result subscription is missing its TS-authoritative cache key".to_owned(),
            )
        })?;
        let skeleton = serde_json::to_vec(&codec::canonical_json(&serde_json::Value::from(
            payload.skeleton.clone(),
        )))
        .map_err(|error| {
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
        let mut digest_input = skeleton.clone();
        digest_input.extend_from_slice(&paths);
        let skeleton_hash = codec::sha256_hex(&digest_input);
        let clock = projections
            .iter()
            .filter_map(|record| record.logical_clock)
            .filter(|value| value.is_finite())
            .fold(None, |acc, value| {
                Some(acc.map_or(value, |current: f64| current.max(value)))
            })
            .unwrap_or(codec::Number::encode(pulled_at));
        Ok(storage::ResultEntry {
            key,
            function: descriptor.pull_fn.clone(),
            args: args_key,
            schema_hash: self.driver.config.runtime.schema_hash.clone(),
            module_hash: self.driver.config.runtime.module_graph_hash.clone(),
            skeleton,
            paths,
            skeleton_hash,
            clock,
        })
    }

    /// Whether the store already holds what this delivered change carries, and may therefore skip it.
    ///
    /// Acceptance must never be derived from `last_result`: Convex delivers subscription
    /// *transitions*, so a driver whose in-memory acceptance outlives the data it described is never
    /// woken to reconsider, and a store emptied underneath it (devtools reset, storage clearing, OPFS
    /// eviction) can never be refilled. One indexed point read per changed row in the delivered page
    /// keeps the decision a statement about durable state, bounded by page size.
    fn pull_change_is_settled(
        &self,
        change: &pull::PullChange,
        row: &storage::RowChange,
    ) -> RemoteResult<bool> {
        let Some(projection) = self
            .driver
            .store
            .remote()
            .projection()
            .read(&row.table, &row.id)?
        else {
            return Ok(false);
        };
        if projection.server_base.as_deref() != Some(change.plain_hash.as_str())
            || projection.current_root_id != change.rev
        {
            return Ok(false);
        }
        if row.row.is_none() {
            return Ok(true);
        }
        // A membership exit retains the projection metadata but drops the materialized document, so
        // an equal hash alone does not mean the row is readable. Re-entry must rematerialize it.
        Ok(self
            .driver
            .store
            .doc()
            .read(&row.table, &projection.local_document_id)?
            .is_some())
    }

    pub(super) fn start_next_write(&mut self, admission: WriteAdmission) -> RemoteTick {
        let tick = RemoteTick::default();
        if admission == WriteAdmission::ActiveOnly || !self.driver.inflight_remote_push.is_empty() {
            return tick;
        }
        while self.driver.remote_write_active.is_none() {
            let Some(subscription) = self.driver.remote_write_order.pop_front() else {
                break;
            };
            let Some(pending) = self.driver.remote_write_pending.remove(&subscription) else {
                continue;
            };
            let future = match pending.write {
                RemoteWrite::Page(page) => self.driver.store.remote().page().write(page),
                RemoteWrite::SubscriptionDelete { now_ms } => self
                    .driver
                    .store
                    .remote()
                    .subscription()
                    .delete(subscription, now_ms),
            };
            self.driver.remote_write_started_at = self.driver.clock.monotonic_ms();
            self.driver.remote_write_active = Some(ActiveRemoteWrite {
                future,
                pull_changes: pending.pull_changes,
                result: pending.result,
                subscription: pending.subscription,
            });
        }
        tick
    }

    pub(super) async fn finish_active_write_before_replay(&mut self) -> RemoteResult<RemoteTick> {
        if self.driver.remote_write_active.is_none() {
            return Ok(RemoteTick::default());
        }
        self.driver
            .drive_remote_write(WriteAdmission::ActiveOnly)
            .await
    }

    pub(super) async fn complete_write(
        &mut self,
        apply: Result<storage::RemotePageWriteResult, storage::StorageError>,
    ) -> RemoteResult<RemoteTick> {
        #[cfg(test)]
        self.driver
            .actor_trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push("remote_write");
        let active = self.driver.remote_write_active.take().ok_or_else(|| {
            RemoteError::Protocol("remote write completed without active work".to_owned())
        })?;
        let apply = match apply {
            Ok(apply) => apply,
            Err(error @ storage::StorageError::Desync { .. }) => {
                return self
                    .recover_remote_page_desync(active.subscription, active.result, error)
                    .await;
            }
            // The store refused this page and rolled it back: held as this subscription's
            // failure, the way a manifest that can never apply is held, so the other
            // subscriptions, the settlements, and the push lane keep their turn. A page the
            // deployment delivers again identically stays refused without a retry.
            Err(error) if !error.is_transient() => {
                let error = RemoteError::from(error);
                if let Some(result) = active.result {
                    self.record_pull_failure(&active.subscription, result);
                    self.driver.replay_lane = self.driver.replay_lane.release_remote_write_wait();
                }
                return Ok(RemoteTick {
                    pull_diagnostics: 1,
                    pull_error: Some(error.describe()),
                    ..RemoteTick::default()
                });
            }
            Err(error) => return Err(error.into()),
        };
        self.driver.desync_reprocessing.remove(&active.subscription);
        let mut tick = RemoteTick::default();
        tick.pull_snapshots += 1;
        let merge_rows = apply.merge.clone();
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
        for change in &merge_rows {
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
            self.commit_remote_result(&active.subscription, result);
        }
        tick.merge(self.remove_retired()?);
        if page_committed {
            self.driver.replay_lane = self.driver.replay_lane.release_remote_write_wait();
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
    async fn recover_remote_page_desync(
        &mut self,
        subscription: String,
        result: Option<FunctionResult>,
        error: storage::StorageError,
    ) -> RemoteResult<RemoteTick> {
        let descriptor = self.descriptor(&subscription).cloned();
        let (Some(result), Some(descriptor)) = (result, descriptor) else {
            return Err(error.into());
        };
        if self.driver.desync_reprocessing.insert(subscription.clone()) {
            if let Some(active) = self.active_mut(&subscription) {
                active.last_result = None;
                active.last_failed_result = None;
            }
            match self
                .stage_prepared_pull_result(result.clone(), &subscription, &descriptor)
                .await
            {
                Ok(()) => return Ok(RemoteTick::default()),
                Err(reprocess) if reprocess.is_transient() => return Err(reprocess),
                Err(_) => {}
            }
        }
        self.driver.desync_reprocessing.remove(&subscription);
        self.record_pull_failure(&subscription, result);
        Ok(RemoteTick {
            pull_diagnostics: 1,
            pull_error: Some(RemoteError::from(error).describe()),
            ..RemoteTick::default()
        })
    }

    fn commit_remote_result(&mut self, subscription: &str, result: FunctionResult) {
        if let Some(active) = self.active_mut(subscription) {
            active.last_result = Some(result);
        }
    }
}

fn json_pointer_write(
    value: &mut serde_json::Value,
    pointer: &str,
    replacement: serde_json::Value,
) -> RemoteResult<()> {
    let slot = value.pointer_mut(pointer).ok_or_else(|| {
        RemoteError::Protocol("pagination cursor path is missing from query arguments".to_owned())
    })?;
    *slot = replacement;
    Ok(())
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

fn remote_member(member: pull::PullMember) -> storage::RemoteMember {
    storage::RemoteMember {
        table: member.table,
        server_document_id: member.id,
    }
}
