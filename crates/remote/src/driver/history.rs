//! Merge history for a pull page: the manifest read that settles convergence and the bounded fetch window.

use std::collections::{BTreeMap, VecDeque};

use convex::base_client::FunctionResult;
use storage::WIRE_ENDPOINT_PULL;

use convex::base_client::SubscriberId;

use super::{
    dispatch::PushLane,
    session::{function_result_error, Session},
    RemoteSubscription, MAX_CHECKPOINT_BYTES, MAX_CHECKPOINT_CHUNKS, MAX_CHECKPOINT_CHUNK_BYTES,
    MAX_CHECKPOINT_PAYLOADS, MAX_CONCURRENT_HISTORY_REQUESTS,
};
use crate::{codec, protocol, pull, ConvexArgs, RemoteError, RemoteResult};

/// The page's write for one merge field, or `None` for a field the manifest already holds.
pub(super) type PreparedMerge = Option<storage::RemoteMergeChange>;

/// What the durable manifest read decided for one merge field, before any round trip.
pub(super) enum MergePlan {
    Converged,
    /// The tail this replica lacks arrived on the result itself; no round trip is needed.
    Inline(storage::RemoteMergeChange),
    Fetch(MergeFetch),
}

/// One field's in-progress history transfer: the manifest it is installing, the continuation cursor
/// its next request carries, and everything assembled so far.
pub(super) struct MergeFetch {
    pub(super) accepted_matches_latest: bool,
    pub(super) checkpoint: Option<pull::PullCheckpoint>,
    pub(super) cursor: Option<String>,
    pub(super) bytes: Vec<u8>,
    pub(super) chunk_count: usize,
    pub(super) ordinal: usize,
    pub(super) effects: Vec<storage::RemoteMergeEffect>,
}

/// The arguments that distinguish one merge history request from another within a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MergeRequestKey {
    table: String,
    row_id: String,
    field: String,
    epoch: i64,
    checkpoint_id: Option<String>,
    cursor: Option<String>,
}

/// The merge history lane: the bounded window of hosted history pulls a page holds open.
#[derive(Default)]
pub(super) struct History {
    /// Held here rather than local to the window so a close or a scope clear can retire a window
    /// whose page was abandoned.
    pub(super) inflight: BTreeMap<SubscriberId, MergeRequestKey>,
    #[cfg(test)]
    pub(super) window_trace: Vec<(usize, usize)>,
}

impl History {
    /// Fetch the merge history a page needs, keeping at most
    /// [`MAX_CONCURRENT_HISTORY_REQUESTS`] hosted requests outstanding.
    ///
    /// History `carried` over from an earlier result of the same page is moved into the fields it
    /// still covers; on failure it is put back so a restart can carry it again.
    pub(super) async fn prepare_page(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
        descriptor: &RemoteSubscription,
        merges: &[pull::PullMerge],
        carried: &mut [(pull::PullMerge, Option<PreparedMerge>)],
    ) -> RemoteResult<Vec<PreparedMerge>> {
        let mut prepared = (0..merges.len()).map(|_| None).collect::<Vec<_>>();
        let mut fetches = BTreeMap::new();
        let mut reused = Vec::new();
        let manifests = manifests(session, merges)?;
        for ((index, merge), local) in merges.iter().enumerate().zip(manifests) {
            let carry = carried.iter().position(|(planned, held)| {
                held.as_ref()
                    .is_some_and(|held| fetch_absorbs(planned, held, merge))
            });
            if let Some(carry) = carry {
                prepared[index] = carried[carry].1.take();
                reused.push((index, carry));
                continue;
            }
            match plan(merge, local.as_ref())? {
                MergePlan::Converged => prepared[index] = Some(None),
                MergePlan::Inline(inline) => prepared[index] = Some(Some(inline)),
                MergePlan::Fetch(fetch) => {
                    fetches.insert(index, fetch);
                }
            }
        }
        if !fetches.is_empty() {
            let driven = self
                .drive_merge_window(
                    session,
                    pushes,
                    descriptor,
                    merges,
                    &mut fetches,
                    &mut prepared,
                )
                .await;
            self.retire_window(session);
            let flushed = session.flush_outbound().await;
            if let Err(error) = driven.and(flushed) {
                for (index, carry) in reused {
                    carried[carry].1 = prepared[index].take();
                }
                return Err(error);
            }
        }
        prepared
            .into_iter()
            .map(|entry| {
                entry.ok_or_else(|| {
                    RemoteError::Protocol("merge prefetch left a field unresolved".to_owned())
                })
            })
            .collect()
    }

    async fn drive_merge_window(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
        descriptor: &RemoteSubscription,
        merges: &[pull::PullMerge],
        fetches: &mut BTreeMap<usize, MergeFetch>,
        prepared: &mut [Option<PreparedMerge>],
    ) -> RemoteResult<()> {
        let mut queue = fetches.keys().copied().collect::<VecDeque<_>>();
        let mut window = BTreeMap::new();
        loop {
            session.ensure_connected().await?;
            let mut deferred = Vec::new();
            while window.len() < MAX_CONCURRENT_HISTORY_REQUESTS {
                let Some(index) = queue.pop_front() else {
                    break;
                };
                let fetch = fetches.get(&index).ok_or_else(|| {
                    RemoteError::Protocol("merge prefetch scheduled a settled field".to_owned())
                })?;
                let key = merge_request_key(&merges[index], fetch);
                // The window is the only guard against two identical requests being outstanding at
                // once. `base.subscribe` folds identical arguments onto one query id, so a shared
                // result would be harvested and unsubscribed under two subscriber ids.
                if self.inflight.values().any(|held| held == &key) {
                    deferred.push(index);
                    continue;
                }
                let args = merge_history_args(session, descriptor, &merges[index], fetch)?;
                let subscriber_id = session
                    .base
                    .subscribe(protocol::pull_function()?.into_udf_path(), args);
                self.inflight.insert(subscriber_id, key);
                window.insert(subscriber_id, (index, session.operation_deadline()));
            }
            for index in deferred.into_iter().rev() {
                queue.push_front(index);
            }
            session.flush_outbound().await?;
            #[cfg(test)]
            self.window_trace.push((window.len(), queue.len()));
            if window.is_empty() {
                return Ok(());
            }
            let ready = window
                .keys()
                .copied()
                .filter(|subscriber_id| session.base.latest_results().get(subscriber_id).is_some())
                .collect::<Vec<_>>();
            if ready.is_empty() {
                let deadline = window
                    .values()
                    .map(|(_, deadline)| *deadline)
                    .min()
                    .expect("a non-empty window holds at least one deadline");
                let received = session.wait_once_for_query(pushes, deadline).await?;
                session.carry_tick(received);
                continue;
            }
            for subscriber_id in ready {
                let Some(result) = session.base.latest_results().get(&subscriber_id).cloned()
                else {
                    continue;
                };
                let (index, _) = window
                    .remove(&subscriber_id)
                    .expect("harvested ids come from the window");
                self.inflight.remove(&subscriber_id);
                session.base.unsubscribe(subscriber_id);
                let fetch = fetches.get_mut(&index).ok_or_else(|| {
                    RemoteError::Protocol("merge prefetch harvested a settled field".to_owned())
                })?;
                if apply_merge_history_page(fetch, merges[index].checkpoint.as_ref(), result)? {
                    let fetch = fetches
                        .remove(&index)
                        .expect("the settled fetch was just borrowed");
                    prepared[index] = Some(prepared_merge(&merges[index], fetch));
                } else {
                    queue.push_front(index);
                }
            }
        }
    }

    pub(super) fn retire_window(&mut self, session: &mut Session) {
        for subscriber_id in std::mem::take(&mut self.inflight).into_keys() {
            session.base.unsubscribe(subscriber_id);
        }
    }
}

fn merge_history_args(
    session: &Session,
    descriptor: &RemoteSubscription,
    merge: &pull::PullMerge,
    fetch: &MergeFetch,
) -> RemoteResult<ConvexArgs> {
    match &fetch.checkpoint {
        Some(checkpoint) => pull::checkpoint_args(
            &session.config.runtime,
            &descriptor.pull_fn,
            &descriptor.pull_args,
            &merge.table,
            &merge.id,
            &merge.field,
            &checkpoint.id,
            merge.epoch,
            fetch.cursor.as_deref(),
        ),
        None => pull::causal_args(
            &session.config.runtime,
            &descriptor.pull_fn,
            &descriptor.pull_args,
            &merge.table,
            &merge.id,
            &merge.field,
            merge.epoch,
            fetch.cursor.as_deref(),
        ),
    }
}

/// The local manifests of the fields a page discloses, in one store round trip.
fn manifests(
    session: &Session,
    merges: &[pull::PullMerge],
) -> RemoteResult<Vec<Option<storage::MergeFieldManifest>>> {
    let fields = merges
        .iter()
        .map(|merge| (merge.table.clone(), merge.id.clone(), merge.field.clone()))
        .collect::<Vec<_>>();
    session.store.read(move |store| {
        fields
            .iter()
            .map(|(table, id, field)| {
                Ok(store
                    .id()
                    .local()
                    .read(table, id)?
                    .map(|local_id| {
                        store
                            .merge()
                            .manifest()
                            .read(&storage::FieldAt::new(table, &local_id, field))
                    })
                    .transpose()?
                    .flatten())
            })
            .collect()
    })
}

/// What the durable manifest `local` settles for one field before any round trip: a field the
/// replica has already accepted costs no hosted round trip.
pub(super) fn plan(
    merge: &pull::PullMerge,
    local: Option<&storage::MergeFieldManifest>,
) -> RemoteResult<MergePlan> {
    if let Some(local) = &local {
        if local.kind != merge.kind {
            return Err(RemoteError::Protocol(
                "remote merge field changed kind".to_owned(),
            ));
        }
        if local.epoch > merge.epoch {
            return Ok(MergePlan::Converged);
        }
    }
    // A lazy manifest only lets a replica hold a field it has never seen; a field it holds is
    // left to the subscription that discloses it, including across an epoch it has not yet
    // followed, so a list of rows never fetches the history of every field on them.
    // A field with no hosted history is disclosed only for its canonical lineage; there is
    // nothing to fetch, and a causal read of it would answer `stale`.
    let history_less =
        merge.checkpoint.is_none() && merge.latest_cursor.is_none() && merge.recent.is_none();
    if merge.lazy || history_less {
        return Ok(manifest_only_plan(merge, local.is_some()));
    }
    // A hosted checkpoint is history, not a better spelling of history this replica already
    // holds. A replica with any base at this epoch — a checkpoint or an observed tail — is
    // brought up to date by the tail it lacks: the window on the result, or a causal fetch
    // from its cursor. Only a field it has never held, or one whose epoch moved on, starts
    // from the fold. Installing a fold over a held field would download and re-materialize
    // the whole history on every hosted fold, during exactly the bursts that fold most. A
    // causal fetch that turns out to run past one page switches to the fold instead, so a
    // replica far behind still pays for one checkpoint rather than the entire tail.
    let install_checkpoint = merge.checkpoint.as_ref().filter(|_| {
        local.as_ref().is_none_or(|local| {
            local.epoch != merge.epoch
                || (local.checkpoint.is_none() && local.accepted_cursor.is_none())
        })
    });
    // Acceptance must never be derived from `last_result`: Convex delivers subscription
    // *transitions*, so a fresh driver holds none and would re-pull the causal history of every
    // already converged field. The manifest read above is the durable statement the law wants,
    // and it settles convergence before any round trip.
    if install_checkpoint.is_none()
        && local.as_ref().is_some_and(|local| {
            local.held && local.epoch == merge.epoch && local.accepted_cursor == merge.latest_cursor
        })
    {
        return Ok(MergePlan::Converged);
    }
    if let Some(checkpoint) = install_checkpoint {
        if checkpoint.bytes > MAX_CHECKPOINT_BYTES {
            return Err(RemoteError::Protocol(
                "checkpoint exceeds the hosted compaction maximum".to_owned(),
            ));
        }
    }
    // The result carries the field's newest effects. When this replica's observation reaches
    // the cursor that window follows, the window is exactly the tail it lacks, and the page is
    // prepared from the result alone — the common case while two editors type, where every
    // round trip saved is a keystroke's worth of latency.
    // A field this replica has never held is in the same position when the window starts
    // at the field's first effect and no checkpoint precedes it: the result is the whole
    // history, and a device opening the field admits it without another round trip.
    if install_checkpoint.is_none() {
        if let (Some(from), Some(recent)) =
            (window_covers_from(local, merge), merge.recent.as_ref())
        {
            let accepted = match from {
                WindowFrom::Accepted(cursor) => cursor,
                WindowFrom::Beginning => None,
            };
            let mut effects = Vec::new();
            append_causal_effects(
                recent
                    .effects
                    .iter()
                    .filter(|effect| Some(&effect.cursor) > accepted)
                    .cloned()
                    .collect(),
                &mut effects,
            )?;
            return Ok(MergePlan::Inline(change(
                merge,
                None,
                effects,
                merge.latest_cursor.clone(),
            )));
        }
    }
    let start = if install_checkpoint.is_some()
        || local
            .as_ref()
            .is_some_and(|local| local.epoch != merge.epoch)
    {
        None
    } else {
        local
            .as_ref()
            .and_then(|local| local.accepted_cursor.as_deref())
    };
    Ok(MergePlan::Fetch(MergeFetch {
        accepted_matches_latest: local
            .as_ref()
            .is_some_and(|local| local.held && local.accepted_cursor == merge.latest_cursor),
        bytes: install_checkpoint
            .map_or_else(Vec::new, |checkpoint| Vec::with_capacity(checkpoint.bytes)),
        checkpoint: install_checkpoint.cloned(),
        cursor: start.map(str::to_owned),
        chunk_count: 0,
        ordinal: 0,
        effects: Vec::new(),
    }))
}

/// Where a result's window picks up from, when it covers this replica: the replica's accepted
/// cursor when the window follows it, or the field's first effect when a replica that never held
/// the field is sent its whole history.
enum WindowFrom<'a> {
    Accepted(Option<&'a String>),
    Beginning,
}

fn window_covers_from<'a>(
    local: Option<&'a storage::MergeFieldManifest>,
    merge: &pull::PullMerge,
) -> Option<WindowFrom<'a>> {
    let recent = merge.recent.as_ref()?;
    match local {
        Some(local) if local.epoch == merge.epoch && local.accepted_cursor >= recent.after => {
            Some(WindowFrom::Accepted(local.accepted_cursor.as_ref()))
        }
        None if recent.after.is_none() && merge.checkpoint.is_none() => Some(WindowFrom::Beginning),
        _ => None,
    }
}

fn merge_request_key(merge: &pull::PullMerge, fetch: &MergeFetch) -> MergeRequestKey {
    MergeRequestKey {
        table: merge.table.clone(),
        row_id: merge.id.clone(),
        field: merge.field.clone(),
        epoch: merge.epoch,
        checkpoint_id: fetch
            .checkpoint
            .as_ref()
            .map(|checkpoint| checkpoint.id.clone()),
        cursor: fetch.cursor.clone(),
    }
}

/// Fold one history page into its fetch, reporting whether the field's transfer is complete.
pub(super) fn apply_merge_history_page(
    fetch: &mut MergeFetch,
    offered: Option<&pull::PullCheckpoint>,
    result: FunctionResult,
) -> RemoteResult<bool> {
    let FunctionResult::Value(value) = result else {
        return Err(function_result_error(WIRE_ENDPOINT_PULL, &result));
    };
    let MergeFetch {
        checkpoint,
        cursor,
        bytes,
        chunk_count,
        ordinal,
        effects,
        ..
    } = fetch;
    let Some(checkpoint) = checkpoint.as_ref() else {
        let page = pull::CausalPage::decode(value)?.ok_or(RemoteError::StaleCheckpoint)?;
        // A tail that does not fit one page is a replica far behind; when the deployment offers a
        // fold, one checkpoint is cheaper than paging the rest of the tail.
        if !page.is_done && effects.is_empty() {
            if let Some(fold) = offered.cloned() {
                *bytes = Vec::with_capacity(fold.bytes);
                *checkpoint = Some(fold);
                *cursor = None;
                return Ok(false);
            }
        }
        append_causal_effects(page.effects, effects)?;
        if page.is_done {
            if page.continue_cursor.is_some() {
                return Err(RemoteError::Protocol(
                    "completed causal pull returned a continuation cursor".to_owned(),
                ));
            }
            return Ok(true);
        }
        let Some(next) = page.continue_cursor else {
            return Err(RemoteError::Protocol(
                "incomplete causal pull omitted a continuation cursor".to_owned(),
            ));
        };
        if cursor.as_deref() == Some(next.as_str()) {
            return Err(RemoteError::Protocol(
                "causal pull repeated its continuation cursor".to_owned(),
            ));
        }
        *cursor = Some(next);
        return Ok(false);
    };
    let page = pull::CheckpointPage::decode(value)?.ok_or(RemoteError::StaleCheckpoint)?;
    if page.checkpoint != *checkpoint {
        return Err(RemoteError::Protocol(
            "checkpoint changed during immutable transfer".to_owned(),
        ));
    }
    append_checkpoint_chunks(page.chunks, bytes, ordinal, chunk_count)?;
    append_causal_effects(page.effects, effects)?;
    if page.is_done {
        if page.continue_cursor.is_some() {
            return Err(RemoteError::Protocol(
                "completed checkpoint pull returned a continuation cursor".to_owned(),
            ));
        }
        if bytes.len() != checkpoint.bytes || codec::sha256_hex(bytes) != checkpoint.hash {
            return Err(RemoteError::Protocol(
                "assembled checkpoint does not match its manifest".to_owned(),
            ));
        }
        return Ok(true);
    }
    let next_cursor = page.continue_cursor;
    if next_cursor.is_none() || next_cursor == *cursor {
        return Err(RemoteError::Protocol(
            "incomplete checkpoint pull omitted or repeated its continuation cursor".to_owned(),
        ));
    }
    *cursor = next_cursor;
    Ok(false)
}

/// Whether history fetched for `planned` already covers what `newer` describes for the same field:
/// the same checkpoint, and a latest cursor no further than the tail actually read.
fn fetch_absorbs(
    planned: &pull::PullMerge,
    prepared: &PreparedMerge,
    newer: &pull::PullMerge,
) -> bool {
    newer.table == planned.table
        && newer.id == planned.id
        && newer.field == planned.field
        && newer.epoch == planned.epoch
        && newer.checkpoint == planned.checkpoint
        && prepared
            .as_ref()
            .is_some_and(|change| newer.latest_cursor <= change.accepted_cursor)
}

fn manifest_only_plan(merge: &pull::PullMerge, held: bool) -> MergePlan {
    if held {
        return MergePlan::Converged;
    }
    MergePlan::Inline(storage::RemoteMergeChange {
        lazy: merge.lazy,
        ..change(merge, None, Vec::new(), None)
    })
}

fn prepared_merge(merge: &pull::PullMerge, fetch: MergeFetch) -> PreparedMerge {
    let MergeFetch {
        accepted_matches_latest,
        checkpoint,
        bytes,
        effects,
        ..
    } = fetch;
    let checkpoint = checkpoint.map(|checkpoint| storage::RemoteMergeCheckpoint {
        bytes,
        hash: checkpoint.hash,
        through_cursor: checkpoint.through_cursor,
    });
    if checkpoint.is_none() && effects.is_empty() && accepted_matches_latest {
        return None;
    }
    // The history fetch reads the live tail, which may already run past the cursor the
    // subscription result named when the page was planned. Observation is what was actually
    // fetched, so the page says so; the result that names the longer tail then finds the field
    // converged instead of re-fetching it.
    let fetched_through = effects.last().map(|effect| effect.cursor.clone());
    let accepted_cursor = match (merge.latest_cursor.clone(), fetched_through) {
        (Some(latest), Some(fetched)) => Some(latest.max(fetched)),
        (latest, fetched) => latest.or(fetched),
    };
    Some(change(merge, checkpoint, effects, accepted_cursor))
}

fn change(
    merge: &pull::PullMerge,
    checkpoint: Option<storage::RemoteMergeCheckpoint>,
    effects: Vec<storage::RemoteMergeEffect>,
    accepted_cursor: Option<String>,
) -> storage::RemoteMergeChange {
    storage::RemoteMergeChange {
        table: merge.table.clone(),
        document_id: merge.id.clone(),
        field: merge.field.clone(),
        kind: merge.kind,
        epoch: merge.epoch,
        lineage: merge.lineage,
        checkpoint,
        effects,
        accepted_cursor,
        lazy: false,
    }
}

pub(super) fn append_checkpoint_chunks(
    chunks: Vec<pull::CheckpointChunk>,
    bytes: &mut Vec<u8>,
    ordinal: &mut usize,
    chunk_count: &mut usize,
) -> RemoteResult<()> {
    for chunk in chunks {
        *chunk_count = chunk_count.saturating_add(1);
        if *chunk_count > MAX_CHECKPOINT_CHUNKS
            || chunk.bytes.len() > MAX_CHECKPOINT_CHUNK_BYTES
            || bytes.len().saturating_add(chunk.bytes.len()) > MAX_CHECKPOINT_BYTES
        {
            return Err(RemoteError::Protocol(
                "checkpoint pull returned unexpected or excessive chunks".to_owned(),
            ));
        }
        if chunk.ordinal != *ordinal || codec::sha256_hex(&chunk.bytes) != chunk.hash {
            return Err(RemoteError::Protocol(
                "checkpoint chunk failed sequence or hash verification".to_owned(),
            ));
        }
        bytes.extend_from_slice(&chunk.bytes);
        *ordinal = ordinal.saturating_add(1);
    }
    Ok(())
}

pub(super) fn append_causal_effects(
    incoming: Vec<pull::PullEffect>,
    effects: &mut Vec<storage::RemoteMergeEffect>,
) -> RemoteResult<()> {
    for effect in incoming {
        if effects.len() >= MAX_CHECKPOINT_PAYLOADS
            || codec::sha256_hex(&effect.bytes) != effect.hash
            || effects
                .last()
                .is_some_and(|last| effect.cursor < last.cursor)
            || effects
                .iter()
                .any(|existing| existing.effect_id == effect.effect_id)
        {
            return Err(RemoteError::Protocol(
                "causal effect failed cursor, bound, or hash verification".to_owned(),
            ));
        }
        effects.push(storage::RemoteMergeEffect {
            effect_id: effect.effect_id,
            cursor: effect.cursor,
            payload: effect.bytes,
            hash: effect.hash,
        });
    }
    Ok(())
}
