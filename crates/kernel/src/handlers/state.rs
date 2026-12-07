//! What one run holds while its handler runs: the function frames it is inside, its meter and
//! tracker, the streams its queries opened, and what its commit carries beside its rows.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use binding::Failure;
use runtime::RunId;
use rustc_hash::{FxHashMap, FxHashSet};
use storage::push::{Call, Checkpoint, File};
use storage::{
    Bound, ColValue, FileMetadata, JobCompletion, Order, RunPushed, ScheduledJob, TableDef,
};
use value::{Tag, Value, Writer};

use super::meter::{Mark, Meter};
use super::registry::{Placement, Scope, scope_of};
use super::tracker::Tracker;

/// One function the run is inside: the one it was called as, then each nested call.
pub(crate) struct Frame {
    pub(crate) name: String,
    pub(crate) scope: Scope,
    pub(crate) placement: Placement,
    /// The point a nested mutation's failure rolls back to.
    pub(crate) mark: Option<(u32, Mark, EffectsMark, Staged)>,
    /// For a call of an application mutation, the call it is of its caller's and the bytes of its
    /// arguments (docs/spec/mutations/nested.yaml, Framed).
    pub(crate) call: Option<(Call, usize)>,
    /// How many times the function called each application mutation.
    pub(crate) calls: FxHashMap<String, u32>,
    /// The limits in force before this call narrowed them.
    pub(crate) limits: Option<[u64; super::meter::COUNT]>,
    /// For a query run on a stale snapshot: whether the caller was a mutation, and the meter it
    /// held, which come back when the call ends.
    pub(crate) stale: Option<(bool, Meter)>,
    /// For a query function, whether it read a page, itself or through a query it called; a
    /// mutation holds none, Convex allowing it any number (`MultiplePaginatedDatabaseQueries`).
    pub(crate) paged: Option<bool>,
}

/// The revision calls a replicated mutation made, which its push names so the deployment's run
/// holds each revision under the id the device gave it.
pub(crate) struct Replay {
    pub(crate) created_at: f64,
    pub(crate) mutation_id: String,
    pub(crate) checkpoints: Vec<Checkpoint>,
    /// Each file the run stored, by its ordinal among them.
    pub(crate) files: Vec<File>,
}

/// How many checkpoints and files a replay held.
#[derive(Clone, Copy)]
pub(crate) struct Staged {
    pub(crate) checkpoints: usize,
    pub(crate) files: usize,
}

/// What a mutation defers to its outermost commit: the jobs, cancels, file deletes and files
/// stored it carries, and the upload URLs its push counts.
#[derive(Default)]
pub(crate) struct Effects {
    pub(crate) schedules: Keyed<ScheduledJob>,
    pub(crate) cancels: Keyed<JobCompletion>,
    pub(crate) deletes: Keyed<String>,
    pub(crate) uploads: u32,
    /// Each file stored, by the id the device minted for it: its metadata and bytes.
    pub(crate) files: Keyed<(FileMetadata, Vec<u8>)>,
}

/// Items in the order they were pushed, each found by its id in O(1): the first pushed under an id
/// answers for it.
pub(crate) struct Keyed<T> {
    items: Vec<T>,
    first: FxHashMap<Arc<str>, usize>,
    /// The ids in `first`, in the order of the positions they hold, so a truncation removes only
    /// the ids it drops.
    firsts: Vec<Arc<str>>,
}

impl<T> Default for Keyed<T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            first: FxHashMap::default(),
            firsts: Vec::new(),
        }
    }
}

impl<T> Keyed<T> {
    pub(crate) fn push(&mut self, id: &str, item: T) {
        if !self.first.contains_key(id) {
            let id: Arc<str> = Arc::from(id);
            self.first.insert(Arc::clone(&id), self.items.len());
            self.firsts.push(id);
        }
        self.items.push(item);
    }

    pub(crate) fn get(&self, id: &str) -> Option<&T> {
        self.items.get(*self.first.get(id)?)
    }

    pub(crate) fn contains(&self, id: &str) -> bool {
        self.first.contains_key(id)
    }

    pub(crate) fn iter(&self) -> std::slice::Iter<'_, T> {
        self.items.iter()
    }

    pub(crate) fn len(&self) -> usize {
        self.items.len()
    }

    fn truncate(&mut self, len: usize) {
        self.items.truncate(len);
        while let Some(id) = self
            .firsts
            .pop_if(|id| self.first.get(id).is_some_and(|at| *at >= len))
        {
            self.first.remove(&id);
        }
    }

    pub(crate) fn take(&mut self) -> Vec<T> {
        self.first.clear();
        self.firsts.clear();
        std::mem::take(&mut self.items)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct EffectsMark {
    schedules: usize,
    cancels: usize,
    deletes: usize,
    uploads: u32,
    files: usize,
}

impl Effects {
    pub(crate) fn mark(&self) -> EffectsMark {
        EffectsMark {
            schedules: self.schedules.len(),
            cancels: self.cancels.len(),
            deletes: self.deletes.len(),
            uploads: self.uploads,
            files: self.files.len(),
        }
    }

    /// The files the run stored that it did not delete again, and the deletes of the files it
    /// did not store, which its commit carries out.
    pub(crate) fn files_kept(&mut self) -> (Vec<(FileMetadata, Vec<u8>)>, Vec<String>) {
        let (files, unstored): (Vec<_>, Vec<_>) = self
            .files
            .take()
            .into_iter()
            .partition(|(file, _)| !self.deletes.contains(&file.storage_id));
        let unstored: FxHashSet<String> = unstored
            .into_iter()
            .map(|(file, _)| file.storage_id)
            .collect();
        let deletes = self
            .deletes
            .take()
            .into_iter()
            .filter(|id| !unstored.contains(id))
            .collect();
        (files, deletes)
    }

    pub(crate) fn rewind(&mut self, mark: EffectsMark) {
        self.schedules.truncate(mark.schedules);
        self.cancels.truncate(mark.cancels);
        self.deletes.truncate(mark.deletes);
        self.uploads = mark.uploads;
        self.files.truncate(mark.files);
    }
}

/// A query being iterated: its source, the position it walked to, and the rows read ahead.
pub(crate) struct Stream {
    pub(crate) def: Arc<TableDef>,
    pub(crate) system: bool,
    pub(crate) index: Option<String>,
    pub(crate) index_fields: Vec<String>,
    pub(crate) bounds: Vec<Bound>,
    pub(crate) order: Order,
    pub(crate) filters: Vec<storage::query::Expression>,
    pub(crate) limit: Option<usize>,
    pub(crate) search: Option<Search>,
    pub(crate) after: Option<Vec<ColValue>>,
    pub(crate) last: Option<Vec<ColValue>>,
    pub(crate) buffer: Buffer,
    /// The rows its next read asks for, doubling from one while it is iterated: a chunk goes to
    /// the handler whole, and Convex charges and files only the rows its iterator returned
    /// (convex-backend `IndexRange::start_next`), so a handler that stops early is charged at
    /// most twice what it took. A read that consumes all it asks for (`collect`, `take`, a
    /// search's page) asks for its limit at once.
    pub(crate) hint: usize,
    pub(crate) emitted: usize,
    pub(crate) exhausted: bool,
    pub(crate) tracked: bool,
    pub(crate) system_read: SystemRead,
}

/// How far a system table's stream has walked the store, and the documents it holds past that: the
/// store's rows read ahead, then the mutation's own, each in the stream's order. The walk resumes
/// past the creation time and id it stopped at, or at them where it sought its range's near end.
#[derive(Default)]
pub(crate) struct SystemRead {
    pub(crate) time: Option<i64>,
    pub(crate) id: Option<String>,
    pub(crate) inclusive: bool,
    pub(crate) walked: bool,
    pub(crate) ahead: VecDeque<super::query::Written>,
    pub(crate) staged: Option<VecDeque<super::query::Written>>,
}

/// Rows read and not yet handed to the handler, each as the value encoding writes the document
/// it receives, with `width` flags a row of which collaborative keys stand in it unbuilt
/// (`Session::hand`).
#[derive(Default)]
pub(crate) struct Buffer {
    bytes: Vec<u8>,
    ends: Vec<usize>,
    pub(crate) unbuilt: Vec<bool>,
    pub(crate) width: usize,
}

impl Buffer {
    /// The rows of `objects`, their bytes taken as they stand.
    pub(crate) fn adopt(objects: storage::Objects) -> Self {
        let (bytes, ends) = objects.into_parts();
        Self {
            bytes,
            ends,
            unbuilt: Vec::new(),
            width: 0,
        }
    }

    /// Appends `rows`, taking them whole while this holds none.
    pub(crate) fn append(&mut self, rows: Self) {
        if self.is_empty() {
            *self = rows;
            return;
        }
        let base = self.bytes.len();
        self.bytes.extend_from_slice(&rows.bytes);
        self.ends.extend(rows.ends.iter().map(|end| base + end));
        self.unbuilt.extend_from_slice(&rows.unbuilt);
        self.width = rows.width;
    }

    /// Each row's bytes, in order.
    pub(crate) fn rows(&self) -> impl Iterator<Item = &[u8]> {
        self.ends.iter().enumerate().map(|(place, &end)| {
            let start = place
                .checked_sub(1)
                .map_or_default(|before| self.ends[before]);
            self.bytes.get(start..end).unwrap_or_default()
        })
    }

    /// Replaces the rows with those `bytes` holds, ending at `ends`.
    pub(crate) fn replace(&mut self, bytes: Vec<u8>, ends: Vec<usize>) {
        self.bytes = bytes;
        self.ends = ends;
    }

    pub(crate) fn len(&self) -> usize {
        self.ends.len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.ends.is_empty()
    }

    /// Appends a row as its bytes stand.
    pub(crate) fn row(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
        self.ends.push(self.bytes.len());
    }

    /// The rows' bytes, end to end: a lone row's encoding.
    pub(crate) fn bytes(self) -> Vec<u8> {
        self.bytes
    }

    /// Drops the first `rows` rows.
    pub(crate) fn skip(&mut self, rows: usize) {
        let rows = rows.min(self.ends.len());
        let Some(cut) = rows.checked_sub(1).map(|at| self.ends[at]) else {
            return;
        };
        self.bytes.drain(..cut);
        self.ends.drain(..rows);
        for end in &mut self.ends {
            *end -= cut;
        }
        self.unbuilt
            .drain(..(rows * self.width).min(self.unbuilt.len()));
    }

    /// Keeps the first `rows` rows.
    pub(crate) fn truncate(&mut self, rows: usize) {
        if rows >= self.ends.len() {
            return;
        }
        self.bytes
            .truncate(rows.checked_sub(1).map_or_default(|at| self.ends[at]));
        self.ends.truncate(rows);
        self.unbuilt.truncate(rows * self.width);
    }

    /// Writes the rows as an array of them.
    pub(crate) fn write_rows(&self, out: &mut Writer) {
        out.byte(Tag::ARRAY);
        out.count(self.ends.len());
        out.raw(&self.bytes);
    }

    /// Writes the flags as an array of booleans.
    pub(crate) fn write_unbuilt(&self, out: &mut Writer) {
        out.byte(Tag::ARRAY);
        out.count(self.unbuilt.len());
        for flag in &self.unbuilt {
            out.byte(if *flag { Tag::TRUE } else { Tag::FALSE });
        }
    }

    pub(crate) fn clear(&mut self) {
        self.bytes.clear();
        self.ends.clear();
        self.unbuilt.clear();
    }
}

/// A search query: its index, its text, and its equality filters.
pub(crate) struct Search {
    pub(crate) index: String,
    pub(crate) query: String,
    pub(crate) filters: Vec<(String, Value)>,
    /// How many ranked results this stream has taken.
    pub(crate) taken: usize,
    /// What every chunk's read is handed, encoded at the stream's first.
    pub(crate) inputs: Option<SearchInputs>,
}

/// A search's store inputs: its filter fields, their values' encoding, and the rows the mutation
/// staged over the table and the ids it deleted, each staged row its id, creation time and
/// fields' encoding. They are the mutation's writes as the stream's first read finds them: Convex's
/// `SearchQuery` ranks once, at its first `next`, so a write between chunks reaches a later
/// stream and never this one, and every chunk re-ranks over the same rows.
pub(crate) struct SearchInputs {
    pub(crate) filters: Vec<String>,
    pub(crate) values: Vec<u8>,
    pub(crate) staged: Vec<(String, f64, Vec<u8>)>,
    pub(crate) deleted: Vec<String>,
}

/// How a run ended.
pub(crate) enum Finished {
    Returned(Vec<u8>),
    Threw(Box<Failure>),
    Exceeded(String),
}

/// What a watch's earlier runs pinned its paginated reads at: Convex's query journal.
#[derive(Default, Clone)]
pub(crate) struct Pins {
    pub(crate) ends: BTreeMap<String, String>,
    pub(crate) starts: BTreeMap<String, String>,
    /// docs/spec/sync/pages.yaml, Stand
    pub(crate) from: Vec<String>,
    pub(crate) bounds: Vec<String>,
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "each is an independent fact of one run, not a state"
)]
pub(crate) struct State {
    pub(crate) run: RunId,
    pub(crate) frames: Vec<Frame>,
    pub(crate) identity: Option<Value>,
    pub(crate) partition: String,
    /// Whether the store's run is open: the handler is a mutation, and reads see its writes.
    pub(crate) mutation: bool,
    /// docs/spec/fields/disclosure.yaml, Withheld
    pub(crate) forwarded: bool,
    /// The run inserted into or deleted from a membership table, so the deployment never decides
    /// its call (docs/spec/sync/keys.yaml, Added).
    pub(crate) members: bool,
    /// Each membership row the run deleted, by table, as it was before.
    pub(crate) removed: Vec<(String, Value)>,
    /// Each membership row the run patched or replaced and did not delete, by table and id, as it
    /// was before the run first wrote it.
    pub(crate) moved: Vec<(String, String, Value)>,
    /// docs/spec/sync/peers.yaml, Departed: each row of a table with sealed fields the run wrote an
    /// audience field of, by table and id, as it was before the run first wrote it, and whether
    /// the application's own scope wrote it.
    pub(crate) audienced: Vec<(String, String, Value, bool)>,
    /// The run is a device-only function's.
    pub(crate) device: bool,
    /// The run's `_embedded/keys` act waits on an answer, which runs it again once it lands.
    pub(crate) keyed: bool,
    pub(crate) meter: Meter,
    pub(crate) tracker: Tracker,
    pub(crate) pins: Pins,
    pub(crate) streams: FxHashMap<u64, Stream>,
    pub(crate) next_stream: u64,
    pub(crate) effects: Effects,
    /// The files the run read whose bytes it counted, by the device's id: Convex counts a
    /// transaction's download of a file once.
    pub(crate) fetched: FxHashSet<String>,
    /// The length of each replicated table's hosted ids, read once a run: only a page or
    /// settlement, which never lands inside a run, changes it.
    pub(crate) hosted: FxHashMap<String, usize>,
    pub(crate) replay: Option<Replay>,
    /// docs/spec/runtime/limits/transactions.yaml, Carried: the refusal that fails the run whole,
    /// whatever its handler caught.
    pub(crate) late: Option<String>,
    pub(crate) logs: usize,
    pub(crate) finished: Option<Finished>,
    pub(crate) snapshot: Option<i64>,
    pub(crate) request_id: String,
    pub(crate) job: Option<String>,
    pub(crate) token: Option<String>,
}

impl State {
    /// The run of the function `name` in `placement`, for the identity and partition it was
    /// granted in.
    pub(crate) fn new(
        run: RunId,
        name: &str,
        placement: Placement,
        grant: Grant,
        request_id: String,
    ) -> Self {
        Self {
            run,
            frames: vec![Frame {
                name: name.to_owned(),
                scope: scope_of(name),
                placement,
                mark: None,
                call: None,
                calls: FxHashMap::default(),
                limits: None,
                stale: None,
                paged: Some(false),
            }],
            identity: grant.identity,
            partition: grant.partition,
            mutation: false,
            forwarded: false,
            members: false,
            removed: Vec::new(),
            moved: Vec::new(),
            audienced: Vec::new(),
            device: placement == Placement::Local,
            keyed: false,
            meter: Meter::new(placement == Placement::Replicated),
            tracker: Tracker::default(),
            pins: grant.pins,
            streams: FxHashMap::default(),
            next_stream: 0,
            effects: Effects::default(),
            fetched: FxHashSet::default(),
            hosted: FxHashMap::default(),
            replay: None,
            late: None,
            logs: 0,
            finished: None,
            snapshot: None,
            request_id,
            job: grant.job,
            token: grant.token,
        }
    }

    /// How the handler ended, but for a refusal that failed the run whole.
    pub(crate) fn outcome(&mut self) -> Option<Finished> {
        self.late
            .take()
            .map(Finished::Exceeded)
            .or_else(|| self.finished.take())
    }

    /// The record's mutation and what its push carries beside its rows: the checkpoints, and the
    /// files the run kept among those it stored.
    pub(crate) fn pushed(&mut self) -> (Option<String>, Option<Box<RunPushed>>) {
        let Some(replay) = self.replay.take() else {
            return (None, None);
        };
        let files = replay
            .files
            .into_iter()
            .filter(|file| !self.effects.deletes.contains(&file.storage_id))
            .collect();
        let pushed = RunPushed {
            checkpoints: replay.checkpoints,
            files,
            swaps: Vec::new(),
        };
        (Some(replay.mutation_id), Some(Box::new(pushed)))
    }

    pub(crate) fn top(&self) -> Option<&Frame> {
        self.frames.last()
    }

    /// The calls of application mutations the run is inside, outermost first
    /// (docs/spec/mutations/nested.yaml, Framed).
    pub(crate) fn frame(&self) -> Vec<Call> {
        self.frames
            .iter()
            .filter_map(|frame| frame.call.as_ref().map(|(call, _)| call.clone()))
            .collect()
    }

    /// The run is a mutation's: its own function reads any number of pages.
    pub(crate) fn mutating(&mut self) {
        self.mutation = true;
        if let Some(frame) = self.frames.first_mut() {
            frame.paged = None;
        }
    }

    /// Whether the function now running is a query that read its page already.
    pub(crate) fn spent(&self) -> bool {
        self.frames
            .last()
            .is_some_and(|frame| frame.paged == Some(true))
    }

    pub(crate) fn spend(&mut self) {
        if let Some(paged) = self
            .frames
            .last_mut()
            .and_then(|frame| frame.paged.as_mut())
        {
            *paged = true;
        }
    }
}

/// What a call was granted: who it runs as, where, and what its run is of a watch or a job.
pub(crate) struct Grant {
    pub(crate) identity: Option<Value>,
    pub(crate) partition: String,
    pub(crate) pins: Pins,
    pub(crate) job: Option<String>,
    pub(crate) token: Option<String>,
}
