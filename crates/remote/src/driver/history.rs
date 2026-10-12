//! Merge history for a pull page: the manifest read that settles convergence and the bounded fetch window.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use storage::{WIRE_ENDPOINT_PULL, WIRE_HISTORY_FIELDS};

use super::{
    dispatch::PushLane,
    session::{function_result_error, Session},
    staged::StagedImage,
    MAX_CHECKPOINT_CHUNK_BYTES,
};
use crate::{
    protocol, pull,
    sync::{FunctionResult, SubscriberId},
    RemoteError, RemoteResult,
};

/// The page's write for one merge field, and the owner of the image it installs when it installs
/// one.
pub(crate) struct Prepared {
    pub change: storage::RemoteMergeChange,
    pub image: Option<StagedImage>,
}

/// The page's write for one merge field, or `None` for a field the manifest already holds.
pub(crate) type PreparedMerge = Option<Prepared>;

/// What the durable manifest read decided for one merge field, before any round trip.
pub(super) enum MergePlan {
    Converged,
    /// The field arrived on the result itself; no round trip is needed.
    Inline(storage::RemoteMergeChange),
    Fetch(MergeFetch),
}

/// One field's in-progress history transfer: the manifest it is installing, the continuation cursor
/// its next request carries, and everything assembled so far.
pub(super) struct MergeFetch {
    pub checkpoint: Option<pull::PullCheckpoint>,
    /// The commit a causal read of the field's log continues past.
    pub cursor: Option<i64>,
    /// Where the image transfer continues, once the fetch installs an image.
    pub image: Option<pull::ImageCursor>,
    /// Where the image's verified chunks are staged in the store as they arrive.
    pub staged: Staged,
    pub ordinal: usize,
    pub effects: Vec<storage::RemoteMergeEffect>,
    /// The ids of `effects`, so a page reusing one is refused at the cost of its own effects.
    pub effect_ids: BTreeSet<storage::EffectId>,
}

/// An image being fetched: the owner of the store staging its verified chunks are written to as
/// they arrive, from the first, how many bytes they hold, and the hash over them so far. No fetch
/// holds an image in memory, and a fetch dropped on any path queues its staging's discard.
pub(super) struct Staged {
    pub image: Option<StagedImage>,
    pub size: usize,
    pub hash: value::Hasher,
}

impl Staged {
    pub(super) fn new() -> Self {
        Self {
            image: None,
            size: 0,
            hash: value::Hasher::new(value::Domain::IMAGE),
        }
    }
}

/// The arguments that distinguish one merge history request from another within a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MergeRequestKey {
    table: String,
    row_id: String,
    field: String,
    checkpoint_id: Option<String>,
    cursor: Option<i64>,
    image: Option<pull::ImageCursor>,
}

/// One open history request: a causal read of the fields at these indexes, or a read of their
/// images.
enum Open {
    Causal(Vec<usize>),
    Checkpoint(Vec<usize>),
}

/// The history requests a page holds open, and those waiting for room: the fields read causally
/// and those transferring an image, each queue read a batch at a time.
struct Window {
    causal: VecDeque<usize>,
    images: VecDeque<usize>,
    open: BTreeMap<SubscriberId, (Open, u64)>,
}

impl Window {
    /// Queues the field at `index` at the front of its kind's queue.
    fn requeue(&mut self, index: usize, image: bool) {
        if image {
            self.images.push_front(index);
        } else {
            self.causal.push_front(index);
        }
    }

    /// The earliest deadline of an open request, or `None` once none is open.
    fn deadline(&self) -> Option<u64> {
        self.open.values().map(|(_, deadline)| *deadline).min()
    }
}

/// The page the history belongs to: every history request names it, and the deployment answers
/// only for a row the page holds.
pub(super) type Query<'a> = pull::HeldBy<'a>;

/// The merge history lane: the bounded window of hosted history pulls a page holds open.
#[derive(Default)]
pub(crate) struct History {
    /// Held here rather than local to the window so a close or a scope clear can retire a window
    /// whose page was abandoned.
    pub inflight: BTreeMap<SubscriberId, Vec<MergeRequestKey>>,
}

impl History {
    /// Fetch the merge history a page needs: the fields it is behind on read together, up to
    /// [`WIRE_HISTORY_FIELDS`] a request, and the images it installs read together the same way,
    /// one request outstanding at a time. Any answer may run to Convex's 16 MiB return limit
    /// (<https://docs.convex.dev/production/state/limits>), so one answer is the bound on what the
    /// window holds in flight; a count of requests would bound nothing.
    pub(crate) async fn prepare_page(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
        query: Query<'_>,
        merges: &[pull::PullMerge],
    ) -> RemoteResult<Vec<PreparedMerge>> {
        let mut prepared = (0..merges.len()).map(|_| None).collect::<Vec<_>>();
        let mut fetches = BTreeMap::new();
        let manifests = manifests(session, merges)?;
        for ((index, merge), local) in merges.iter().enumerate().zip(manifests) {
            match plan(merge, local.as_ref())? {
                MergePlan::Converged => prepared[index] = Some(None),
                MergePlan::Inline(change) => {
                    prepared[index] = Some(Some(Prepared {
                        change,
                        image: None,
                    }));
                }
                MergePlan::Fetch(fetch) => {
                    fetches.insert(index, fetch);
                }
            }
        }
        if !fetches.is_empty() {
            let window: super::rows::Step<'_, ()> = Box::pin(self.drive_merge_window(
                session,
                pushes,
                query,
                merges,
                &mut fetches,
                &mut prepared,
            ));
            let driven = window.await;
            self.retire_window(session);
            let flushed = session.flush_outbound().await;
            // On failure, every fetch and prepared field drops here with its image's owner.
            driven.and(flushed)?;
        }
        prepared
            .into_iter()
            .map(|entry| {
                entry.ok_or_else(|| RemoteError::protocol("merge prefetch left a field unresolved"))
            })
            .collect()
    }

    async fn drive_merge_window(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
        query: Query<'_>,
        merges: &[pull::PullMerge],
        fetches: &mut BTreeMap<usize, MergeFetch>,
        prepared: &mut [Option<PreparedMerge>],
    ) -> RemoteResult<()> {
        let mut window = Window {
            causal: fetches.keys().copied().collect(),
            images: VecDeque::new(),
            open: BTreeMap::new(),
        };
        loop {
            session.ensure_connected().await?;
            self.fill(session, query, merges, fetches, &mut window)?;
            session.flush_outbound().await?;
            let Some(deadline) = window.deadline() else {
                return Ok(());
            };
            if !self.harvest(session, merges, fetches, prepared, &mut window)? {
                let received = session.wait_once_for_query(pushes, deadline).await?;
                session.carry_tick(received);
            }
        }
    }

    /// Subscribes to the queued history requests the window has room for: up to
    /// [`WIRE_HISTORY_FIELDS`] causal reads together, else as many image transfers together.
    fn fill(
        &mut self,
        session: &mut Session,
        query: Query<'_>,
        merges: &[pull::PullMerge],
        fetches: &BTreeMap<usize, MergeFetch>,
        window: &mut Window,
    ) -> RemoteResult<()> {
        let mut deferred = Vec::new();
        while window.open.is_empty() {
            let mut batch: Vec<(usize, MergeRequestKey)> = Vec::new();
            let mut images = false;
            for image in [false, true] {
                images = image;
                let queue = if image {
                    &mut window.images
                } else {
                    &mut window.causal
                };
                while let Some(index) = queue.pop_front() {
                    let fetch = fetches.get(&index).ok_or_else(|| {
                        RemoteError::protocol("merge prefetch scheduled a settled field")
                    })?;
                    let key = merge_request_key(&merges[index], fetch);
                    // The window is the only guard against two identical requests being
                    // outstanding at once. `base.subscribe` folds identical arguments onto one
                    // query id, so a shared result would be harvested and unsubscribed under two
                    // subscriber ids.
                    if self.inflight.values().flatten().any(|held| held == &key) {
                        deferred.push((index, image));
                        continue;
                    }
                    batch.push((index, key));
                    if batch.len() == WIRE_HISTORY_FIELDS {
                        break;
                    }
                }
                if !batch.is_empty() {
                    break;
                }
            }
            let (args, open, keys) = if batch.is_empty() {
                break;
            } else if images {
                let reads = batch
                    .iter()
                    .map(|(index, _)| image_read(&merges[*index], &fetches[index]))
                    .collect::<RemoteResult<Vec<_>>>()?;
                let args = pull::checkpoint_args(&session.config.runtime, query, &reads)?;
                let (indexes, keys) = batch.into_iter().unzip();
                (args, Open::Checkpoint(indexes), keys)
            } else {
                let reads = batch
                    .iter()
                    .map(|(index, _)| {
                        let merge = &merges[*index];
                        pull::CausalRead {
                            table: &merge.table,
                            row_id: &merge.id,
                            field: &merge.field,
                            cursor: fetches[index].cursor,
                        }
                    })
                    .collect::<Vec<_>>();
                let args = pull::causal_args(&session.config.runtime, query, &reads)?;
                let (indexes, keys) = batch.into_iter().unzip();
                (args, Open::Causal(indexes), keys)
            };
            let subscriber_id = session
                .base
                .subscribe(protocol::pull_function()?.into_udf_path(), args);
            self.inflight.insert(subscriber_id, keys);
            window
                .open
                .insert(subscriber_id, (open, session.operation_deadline()));
        }
        for (index, image) in deferred.into_iter().rev() {
            window.requeue(index, image);
        }
        Ok(())
    }

    /// Takes up every answered request in the window; whether any was.
    fn harvest(
        &mut self,
        session: &mut Session,
        merges: &[pull::PullMerge],
        fetches: &mut BTreeMap<usize, MergeFetch>,
        prepared: &mut [Option<PreparedMerge>],
        window: &mut Window,
    ) -> RemoteResult<bool> {
        let ready = window
            .open
            .keys()
            .copied()
            .filter(|subscriber_id| session.base.latest_results().get(subscriber_id).is_some())
            .collect::<Vec<_>>();
        for subscriber_id in &ready {
            let Some(result) = session.base.take(*subscriber_id) else {
                continue;
            };
            let (open, _) = window
                .open
                .remove(subscriber_id)
                .expect("harvested ids come from the window");
            self.inflight.remove(subscriber_id);
            let answered = match open {
                Open::Checkpoint(indexes) => {
                    let FunctionResult::Value(value) = result else {
                        return Err(function_result_error(WIRE_ENDPOINT_PULL, &result));
                    };
                    let answers = pull::CheckpointAnswer::decode_batch(value)?;
                    if answers.len() != indexes.len() {
                        return Err(RemoteError::protocol(
                            "image pull answered another number of fields than it was asked",
                        ));
                    }
                    let mut done = Vec::with_capacity(indexes.len());
                    for (index, answer) in indexes.into_iter().zip(answers) {
                        let fetch = fetches.get_mut(&index).ok_or_else(|| {
                            RemoteError::protocol("merge prefetch harvested a settled field")
                        })?;
                        done.push((index, apply_checkpoint_page(session, fetch, answer)?));
                    }
                    done
                }
                Open::Causal(indexes) => {
                    let FunctionResult::Value(value) = result else {
                        return Err(function_result_error(WIRE_ENDPOINT_PULL, &result));
                    };
                    let answers = pull::CausalAnswer::decode_batch(value)?;
                    if answers.len() != indexes.len() {
                        return Err(RemoteError::protocol(
                            "causal pull answered another number of fields than it was asked",
                        ));
                    }
                    let mut done = Vec::with_capacity(indexes.len());
                    for (index, answer) in indexes.into_iter().zip(answers) {
                        let fetch = fetches.get_mut(&index).ok_or_else(|| {
                            RemoteError::protocol("merge prefetch harvested a settled field")
                        })?;
                        done.push((index, apply_causal_answer(fetch, answer)?));
                    }
                    done
                }
            };
            for (index, complete) in answered.into_iter().rev() {
                if complete {
                    let fetch = fetches
                        .remove(&index)
                        .expect("the settled fetch was just borrowed");
                    prepared[index] = Some(Some(prepared_merge(session, &merges[index], fetch)));
                } else {
                    let image = fetches
                        .get(&index)
                        .is_some_and(|fetch| fetch.checkpoint.is_some());
                    window.requeue(index, image);
                }
            }
        }
        Ok(!ready.is_empty())
    }

    pub(crate) fn retire_window(&mut self, session: &mut Session) {
        for subscriber_id in std::mem::take(&mut self.inflight).into_keys() {
            session.base.unsubscribe(subscriber_id);
        }
    }
}

fn image_read<'a>(
    merge: &'a pull::PullMerge,
    fetch: &'a MergeFetch,
) -> RemoteResult<pull::ImageRead<'a>> {
    let checkpoint = fetch
        .checkpoint
        .as_ref()
        .ok_or_else(|| RemoteError::protocol("an image transfer names no image"))?;
    Ok(pull::ImageRead {
        table: &merge.table,
        row_id: &merge.id,
        field: &merge.field,
        checkpoint_id: &checkpoint.id,
        cursor: fetch.image,
    })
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
            return Err(RemoteError::protocol("remote merge field changed kind"));
        }
    }
    // A lazy manifest only lets a replica hold a field it has never seen; a field it holds is
    // left to the subscription that discloses it, so a list of rows never fetches the history of
    // every field on them. A field with no hosted history is disclosed only for its canonical
    // lineage; there is nothing to fetch.
    let Some(latest) = merge.latest_cursor.filter(|_| !merge.lazy) else {
        return Ok(manifest_only_plan(merge, local.is_some()));
    };
    // Acceptance must never be derived from `last_result`: Convex delivers subscription
    // *transitions*, so a fresh driver holds none and would re-pull the causal history of every
    // already converged field. The manifest read above is the durable statement the law wants,
    // and it settles convergence before any round trip.
    if local.is_some_and(|local| local.held && local.accepted_cursor == Some(latest)) {
        return Ok(MergePlan::Converged);
    }
    // A replica is brought up to date by the tail it lacks, read causally from its cursor; a
    // field it has never held reads from the log's start. A field never held, a read the log no
    // longer reaches, and one whose tail runs past one page install the state image the answer
    // offers instead, when it offers one.
    Ok(MergePlan::Fetch(MergeFetch {
        checkpoint: None,
        cursor: local.and_then(|local| local.accepted_cursor),
        image: None,
        staged: Staged::new(),
        ordinal: 0,
        effects: Vec::new(),
        effect_ids: BTreeSet::new(),
    }))
}

fn merge_request_key(merge: &pull::PullMerge, fetch: &MergeFetch) -> MergeRequestKey {
    MergeRequestKey {
        table: merge.table.clone(),
        row_id: merge.id.clone(),
        field: merge.field.clone(),
        checkpoint_id: fetch
            .checkpoint
            .as_ref()
            .map(|checkpoint| checkpoint.id.clone()),
        cursor: fetch.cursor,
        image: fetch.image,
    }
}

/// Fold one field's causal answer into its fetch, reporting whether its transfer is complete.
pub(super) fn apply_causal_answer(
    fetch: &mut MergeFetch,
    answer: pull::CausalAnswer,
) -> RemoteResult<bool> {
    let MergeFetch {
        checkpoint,
        cursor,
        image,
        effects,
        effect_ids,
        ..
    } = fetch;
    let page = match answer {
        pull::CausalAnswer::Page(page) => page,
        // Collection took the log below the image's cut, where this replica reads: it installs the
        // image instead, and what it paged below the cut is the image's.
        pull::CausalAnswer::Stale(offered) => {
            let fold = offered.ok_or(RemoteError::StaleCheckpoint)?;
            effects.clear();
            effect_ids.clear();
            install(fold, checkpoint, cursor, image);
            return Ok(false);
        }
    };
    // A field this replica has never held starts from the image the deployment offers, and so
    // does one whose tail runs past this page: the image is staged in the store as it arrives and
    // the tail past its cut is bounded, where a long tail would be held whole until the page is
    // staged. A held field pages a tail that ends here.
    if (effects.is_empty() && cursor.is_none()) || !page.is_done {
        if let Some(fold) = page.checkpoint {
            effects.clear();
            effect_ids.clear();
            install(fold, checkpoint, cursor, image);
            return Ok(false);
        }
    }
    append_causal_effects(page.effects, effects, effect_ids)?;
    if page.is_done {
        if page.continue_cursor.is_some() {
            return Err(RemoteError::protocol(
                "completed causal pull returned a continuation cursor",
            ));
        }
        return Ok(true);
    }
    let Some(next) = page.continue_cursor else {
        return Err(RemoteError::protocol(
            "incomplete causal pull omitted a continuation cursor",
        ));
    };
    if *cursor == Some(next) {
        return Err(RemoteError::protocol(
            "causal pull repeated its continuation cursor",
        ));
    }
    *cursor = Some(next);
    Ok(false)
}

/// Fold one page of an image transfer into its fetch, reporting whether it is complete.
pub(super) fn apply_checkpoint_page(
    session: &Session,
    fetch: &mut MergeFetch,
    answer: pull::CheckpointAnswer,
) -> RemoteResult<bool> {
    let MergeFetch {
        checkpoint: slot,
        cursor,
        image,
        staged,
        ordinal,
        effects,
        effect_ids,
    } = fetch;
    let checkpoint = slot
        .clone()
        .ok_or_else(|| RemoteError::protocol("an image page arrived for no image"))?;
    let page = match answer {
        pull::CheckpointAnswer::Page(page) => page,
        // The image moved on mid-transfer: the fetch starts again on the newest one it offers.
        pull::CheckpointAnswer::Stale(offered) => {
            let fold = offered.ok_or(RemoteError::StaleCheckpoint)?;
            effects.clear();
            effect_ids.clear();
            *ordinal = 0;
            // The image staged so far is dropped with its owner.
            *staged = Staged::new();
            install(fold, slot, cursor, image);
            return Ok(false);
        }
    };
    if page.checkpoint != checkpoint {
        return Err(RemoteError::protocol(
            "checkpoint changed during immutable transfer",
        ));
    }
    append_checkpoint_chunks(session, page.chunks, checkpoint.bytes, staged, ordinal)?;
    append_causal_effects(page.effects, effects, effect_ids)?;
    if page.is_done {
        if page.continue_cursor.is_some() {
            return Err(RemoteError::protocol(
                "completed checkpoint pull returned a continuation cursor",
            ));
        }
        let hash: storage::Digest = staged.hash.clone().finish();
        if staged.size != checkpoint.bytes || hash != checkpoint.hash {
            return Err(RemoteError::protocol(
                "assembled checkpoint does not match its manifest",
            ));
        }
        return Ok(true);
    }
    let next_cursor = page.continue_cursor;
    if next_cursor.is_none() || next_cursor == *image {
        return Err(RemoteError::protocol(
            "incomplete checkpoint pull omitted or repeated its continuation cursor",
        ));
    }
    *image = next_cursor;
    Ok(false)
}

/// Switches a fetch to the state image a causal answer offered, read from its first chunk.
fn install(
    fold: pull::PullCheckpoint,
    checkpoint: &mut Option<pull::PullCheckpoint>,
    cursor: &mut Option<i64>,
    image: &mut Option<pull::ImageCursor>,
) {
    *checkpoint = Some(fold);
    *cursor = None;
    *image = None;
}

/// A field disclosed without history to read: a replica that holds it is converged, and any other
/// holds it now under the lineage the page names.
fn manifest_only_plan(merge: &pull::PullMerge, held: bool) -> MergePlan {
    if held {
        return MergePlan::Converged;
    }
    MergePlan::Inline(storage::RemoteMergeChange {
        lazy: merge.lazy,
        ..change(merge, None, Vec::new(), None)
    })
}

fn prepared_merge(session: &Session, merge: &pull::PullMerge, fetch: MergeFetch) -> Prepared {
    let MergeFetch {
        checkpoint,
        staged,
        effects,
        ..
    } = fetch;
    let mut image = None;
    let checkpoint = checkpoint.map(|checkpoint| {
        let owner = staged
            .image
            .unwrap_or_else(|| StagedImage::new(&session.discards));
        let id = owner.id();
        image = Some(owner);
        storage::RemoteMergeCheckpoint {
            staged: id,
            size: staged.size,
            hash: checkpoint.hash,
            through_cursor: checkpoint.through_cursor,
        }
    });
    // The history fetch reads the live tail, which may already run past the cursor the
    // subscription result named when the page was planned. Observation is what was actually
    // fetched, so the page says so; the result that names the longer tail then finds the field
    // converged instead of re-fetching it.
    let fetched_through = effects.last().map(|effect| effect.cursor);
    let accepted_cursor = match (merge.latest_cursor, fetched_through) {
        (Some(latest), Some(fetched)) => Some(latest.max(fetched)),
        (latest, fetched) => latest.or(fetched),
    };
    Prepared {
        change: change(merge, checkpoint, effects, accepted_cursor),
        image,
    }
}

fn change(
    merge: &pull::PullMerge,
    checkpoint: Option<storage::RemoteMergeCheckpoint>,
    effects: Vec<storage::RemoteMergeEffect>,
    accepted_cursor: Option<i64>,
) -> storage::RemoteMergeChange {
    storage::RemoteMergeChange {
        table: merge.table.clone(),
        document_id: merge.id.clone(),
        field: merge.field.clone(),
        kind: merge.kind,
        lineage: merge.lineage,
        checkpoint,
        effects,
        accepted_cursor,
        lazy: false,
    }
}

/// Stages a page's chunks of a checkpoint of `size` bytes: each in sequence, hash-verified, never
/// past the size the checkpoint declares, and written to the store as it is verified, so the
/// fetch holds one chunk at a time.
pub(super) fn append_checkpoint_chunks(
    session: &Session,
    chunks: Vec<pull::CheckpointChunk>,
    size: usize,
    staged: &mut Staged,
    ordinal: &mut usize,
) -> RemoteResult<()> {
    for chunk in chunks {
        if chunk.bytes.len() > MAX_CHECKPOINT_CHUNK_BYTES
            || staged.size.saturating_add(chunk.bytes.len()) > size
        {
            return Err(RemoteError::protocol(
                "checkpoint pull returned unexpected or excessive chunks",
            ));
        }
        if chunk.ordinal != *ordinal || value::Domain::IMAGE.hash(&chunk.bytes) != chunk.hash {
            return Err(RemoteError::protocol(
                "checkpoint chunk failed sequence or hash verification",
            ));
        }
        staged.hash.fixed(&chunk.bytes);
        staged.size += chunk.bytes.len();
        let id = staged
            .image
            .get_or_insert_with(|| StagedImage::new(&session.discards))
            .id();
        let (at, bytes) = (*ordinal, chunk.bytes);
        session
            .store
            .write(move |store| Ok(store.remote().image().stage(&id, at, &bytes)?))?;
        *ordinal = ordinal.saturating_add(1);
    }
    Ok(())
}

/// Appends a page's effects of a field's tail: each hash-verified, in cursor order, and none
/// reusing an id `ids` already holds.
pub(super) fn append_causal_effects(
    incoming: Vec<pull::PullEffect>,
    effects: &mut Vec<storage::RemoteMergeEffect>,
    ids: &mut BTreeSet<storage::EffectId>,
) -> RemoteResult<()> {
    for effect in incoming {
        if value::Domain::PAYLOAD.hash(&effect.bytes) != effect.hash
            || effects
                .last()
                .is_some_and(|last| effect.cursor < last.cursor)
            || !ids.insert(effect.effect_id)
        {
            return Err(RemoteError::protocol(
                "causal effect failed cursor, identity, or hash verification",
            ));
        }
        effects.push(storage::RemoteMergeEffect {
            effect_id: effect.effect_id,
            cursor: effect.cursor,
            payload: effect.bytes,
            hash: effect.hash,
            learned: effect.learned,
        });
    }
    Ok(())
}
