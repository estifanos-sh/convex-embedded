//! docs/spec/runtime/dispatch.yaml, Run, Port

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use binding::Failure;
use runtime::RunId;
use rustc_hash::{FxHashMap, FxHashSet};
use storage::push::{Call, Checkpoint, File};
use storage::{
    Bound, ColValue, FileMetadata, JobCompletion, Order, RunPushed, ScheduledJob, TableDef,
};
use value::{Digest, Tag, Value, Writer};

use super::meter::{Mark, Meter};
use super::registry::{Placement, Scope, scope_of};
use super::tracker::Tracker;

/// docs/spec/runtime/dispatch.yaml, Run
pub(crate) struct Frame {
    pub(crate) name: String,
    pub(crate) scope: Scope,
    pub(crate) placement: Placement,
    /// docs/spec/runtime/dispatch.yaml, Run
    pub(crate) mark: Option<(u32, Mark, EffectsMark, Staged)>,
    /// docs/spec/mutations/nested.yaml, Framed
    pub(crate) call: Option<(Call, usize)>,
    /// docs/spec/runtime/dispatch.yaml, Run
    pub(crate) calls: FxHashMap<String, u32>,
    /// docs/spec/runtime/dispatch.yaml, Run
    pub(crate) limits: Option<[u64; super::meter::COUNT]>,
    /// docs/spec/runtime/dispatch.yaml, Run
    pub(crate) stale: Option<(bool, Meter)>,
    /// docs/spec/runtime/dispatch.yaml, Run
    pub(crate) paged: Option<bool>,
}

/// docs/spec/runtime/dispatch.yaml, Revised
pub(crate) struct Replay {
    pub(crate) created_at: f64,
    pub(crate) mutation_id: String,
    pub(crate) checkpoints: Vec<Checkpoint>,
    /// docs/spec/runtime/dispatch.yaml, Run, Fetched
    pub(crate) files: Vec<File>,
}

/// docs/spec/runtime/dispatch.yaml, Nested, Revised
#[derive(Clone, Copy)]
pub(crate) struct Staged {
    pub(crate) checkpoints: usize,
    pub(crate) files: usize,
}

/// docs/spec/runtime/dispatch.yaml, Run
#[derive(Default)]
pub(crate) struct Effects {
    pub(crate) schedules: Keyed<ScheduledJob>,
    pub(crate) cancels: Keyed<JobCompletion>,
    pub(crate) deletes: Keyed<String>,
    pub(crate) uploads: u32,
    /// docs/spec/runtime/dispatch.yaml, Run, Fetched
    pub(crate) files: Keyed<(FileMetadata, Vec<u8>)>,
}

/// docs/spec/runtime/dispatch.yaml, Run
pub(crate) struct Keyed<T> {
    items: Vec<T>,
    first: FxHashMap<Arc<str>, usize>,
    /// docs/spec/runtime/dispatch.yaml, Run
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

    /// docs/spec/runtime/dispatch.yaml, Run, Fetched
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

/// docs/spec/runtime/dispatch.yaml, Streamed
pub(crate) struct Stream {
    pub(crate) def: Arc<TableDef>,
    pub(crate) system: bool,
    pub(crate) index: Option<String>,
    pub(crate) index_fields: Vec<String>,
    pub(crate) bounds: Vec<Bound>,
    pub(crate) order: Order,
    pub(crate) filters: Vec<storage::query::Expression>,
    /// docs/spec/queries/watches.yaml, Rebuilt
    pub(crate) filtered: String,
    /// docs/spec/queries/watches.yaml, Rebuilt
    pub(crate) proves: Option<super::Proves>,
    /// docs/spec/queries/watches.yaml, Rebuilt
    pub(crate) given: Buffer,
    /// docs/spec/queries/watches.yaml, Rebuilt
    pub(crate) before: Option<Vec<ColValue>>,
    pub(crate) limit: Option<usize>,
    pub(crate) search: Option<Search>,
    pub(crate) after: Option<Vec<ColValue>>,
    pub(crate) last: Option<Vec<ColValue>>,
    pub(crate) buffer: Buffer,
    /// docs/spec/runtime/dispatch.yaml, Streamed
    pub(crate) hint: usize,
    pub(crate) emitted: usize,
    pub(crate) exhausted: bool,
    pub(crate) tracked: bool,
    pub(crate) system_read: SystemRead,
}

/// docs/spec/runtime/dispatch.yaml, Systems
#[derive(Default)]
pub(crate) struct SystemRead {
    pub(crate) time: Option<i64>,
    pub(crate) id: Option<String>,
    pub(crate) inclusive: bool,
    pub(crate) walked: bool,
    pub(crate) ahead: VecDeque<super::query::Written>,
    pub(crate) staged: Option<VecDeque<super::query::Written>>,
}

/// docs/spec/runtime/dispatch.yaml, Handed
#[derive(Default)]
pub(crate) struct Buffer {
    bytes: Vec<u8>,
    ends: Vec<usize>,
    /// docs/spec/fields/disclosure.yaml, Accessors
    pub(crate) handed: runtime::Handed,
}

impl Buffer {
    /// docs/spec/runtime/dispatch.yaml, Handed
    pub(crate) fn adopt(objects: storage::Objects) -> Self {
        let (bytes, ends) = objects.into_parts();
        Self {
            bytes,
            ends,
            handed: runtime::Handed::default(),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Handed
    pub(crate) fn append(&mut self, rows: Self) {
        if self.is_empty() {
            *self = rows;
            return;
        }
        let base = self.bytes.len();
        self.bytes.extend_from_slice(&rows.bytes);
        self.ends.extend(rows.ends.iter().map(|end| base + end));
        self.handed.stands.extend_from_slice(&rows.handed.stands);
        self.handed.table = rows.handed.table;
        self.handed.roots = rows.handed.roots;
    }

    /// docs/spec/runtime/dispatch.yaml, Handed
    pub(crate) fn rows(&self) -> impl Iterator<Item = &[u8]> {
        self.ends.iter().enumerate().map(|(place, &end)| {
            let start = place
                .checked_sub(1)
                .map_or_default(|before| self.ends[before]);
            self.bytes.get(start..end).unwrap_or_default()
        })
    }

    /// docs/spec/runtime/dispatch.yaml, Handed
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

    /// docs/spec/runtime/dispatch.yaml, Handed
    pub(crate) fn row(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
        self.ends.push(self.bytes.len());
    }

    /// docs/spec/runtime/dispatch.yaml, Handed
    pub(crate) fn bytes(self) -> Vec<u8> {
        self.bytes
    }

    /// docs/spec/runtime/dispatch.yaml, Handed
    pub(crate) fn write_rows(&self, out: &mut Writer) {
        out.byte(Tag::ARRAY);
        out.count(self.ends.len());
        out.raw(&self.bytes);
    }

    /// docs/spec/fields/disclosure.yaml, Accessors
    pub(crate) fn handing(&self) -> Option<runtime::Handed> {
        (!self.handed.roots.is_empty()).then(|| self.handed.clone())
    }
}

/// docs/spec/runtime/dispatch.yaml, Searched
pub(crate) struct Search {
    pub(crate) index: String,
    pub(crate) query: String,
    pub(crate) filters: Vec<(String, Value)>,
    /// docs/spec/search/rank.yaml, Cursor
    pub(crate) after: Option<storage::SearchHit>,
    /// docs/spec/search/rank.yaml, Cursor; docs/spec/queries/pagination.yaml, Pass
    pub(crate) until: Option<storage::SearchHit>,
    /// docs/spec/search/rank.yaml, Candidates
    pub(crate) resumed: bool,
    /// docs/spec/runtime/dispatch.yaml, Searched
    pub(crate) inputs: Option<SearchInputs>,
}

/// docs/spec/runtime/dispatch.yaml, Searched
pub(crate) struct SearchInputs {
    pub(crate) filters: Vec<String>,
    pub(crate) values: Vec<u8>,
    pub(crate) staged: Vec<(String, f64, Vec<u8>)>,
    pub(crate) deleted: Vec<String>,
}

/// docs/spec/runtime/dispatch.yaml, Run
pub(crate) enum Finished {
    Returned(Vec<u8>),
    Threw(Box<Failure>),
    Exceeded(String),
}

/// docs/spec/runtime/dispatch.yaml, Pinned, Copied
#[derive(Default, Clone, PartialEq, Eq)]
pub(crate) enum Ends {
    #[default]
    Unpinned,
    Copied(Arc<str>),
    Named(Named),
}

/// docs/spec/runtime/dispatch.yaml, Pinned
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct End {
    /// docs/spec/runtime/dispatch.yaml, Pinned
    pub(crate) read: Digest,
    pub(crate) text: Arc<str>,
    /// docs/spec/runtime/dispatch.yaml, Pinned
    pub(crate) seam: Digest,
    /// docs/spec/queries/pagination.yaml, Provisional
    pub(crate) provisional: Digest,
}

/// docs/spec/runtime/dispatch.yaml, Pinned
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Named(Box<[End]>);

impl Named {
    pub(crate) fn get(&self, read: &Digest) -> Option<&End> {
        let at = self.0.binary_search_by(|end| end.read.cmp(read)).ok()?;
        self.0.get(at)
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &End> {
        self.0.iter()
    }

    pub(crate) fn retain(&mut self, keep: impl FnMut(&End) -> bool) {
        let mut ends = std::mem::take(&mut self.0).into_vec();
        ends.retain(keep);
        self.0 = ends.into_boxed_slice();
    }
}

impl Ends {
    pub(crate) fn named(ends: BTreeMap<Digest, End>) -> Self {
        Self::kept(Named(ends.into_values().collect()))
    }

    pub(crate) fn kept(ends: Named) -> Self {
        if ends.0.is_empty() {
            Self::Unpinned
        } else {
            Self::Named(ends)
        }
    }

    pub(crate) const fn is_empty(&self) -> bool {
        matches!(self, Self::Unpinned)
    }

    pub(crate) fn retain_open(&mut self) {
        let open = |end: &str| super::cursor::Cursor::decode(end).is_some_and(|end| !end.is_end());
        match self {
            Self::Unpinned => {}
            Self::Copied(end) => {
                if !open(end) {
                    *self = Self::Unpinned;
                }
            }
            Self::Named(ends) => {
                ends.retain(|end| open(&end.text));
                if ends.0.is_empty() {
                    *self = Self::Unpinned;
                }
            }
        }
    }
}

/// docs/spec/runtime/dispatch.yaml, Pinned
#[derive(Default, Clone)]
pub(crate) struct Pins {
    pub(crate) ends: Ends,
    pub(crate) starts: BTreeMap<String, Arc<str>>,
    /// docs/spec/sync/pages.yaml, Stand
    pub(crate) from: Vec<Arc<str>>,
    pub(crate) bounds: Vec<Arc<str>>,
    /// docs/spec/queries/pagination.yaml, Split
    pub(crate) split: Split,
}

/// docs/spec/queries/pagination.yaml, Split
#[derive(Default, Clone, PartialEq, Eq)]
pub(crate) struct Split {
    pub(crate) status: Option<String>,
    pub(crate) cursor: Option<String>,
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
    /// docs/spec/runtime/dispatch.yaml, Run
    pub(crate) mutation: bool,
    /// docs/spec/queries/watches.yaml, Rebuilt
    pub(crate) based: bool,
    /// docs/spec/fields/disclosure.yaml, Withheld
    pub(crate) forwarded: bool,
    /// docs/spec/sync/keys.yaml, Added
    pub(crate) members: bool,
    /// docs/spec/runtime/dispatch.yaml, Run
    pub(crate) removed: Vec<(String, Value)>,
    /// docs/spec/sync/keys.yaml, Gone
    pub(crate) unhoused: Vec<(String, String)>,
    /// docs/spec/runtime/dispatch.yaml, Run
    pub(crate) moved: Vec<(String, String, Value)>,
    /// docs/spec/sync/peers.yaml, Departed
    pub(crate) audienced: Vec<(String, String, Value, bool)>,
    /// docs/spec/fields/sealed.yaml, Opened, Image
    pub(crate) kept: crate::sealer::Kept,
    /// docs/spec/runtime/dispatch.yaml, Run
    pub(crate) device: bool,
    /// docs/spec/runtime/dispatch.yaml, Run
    pub(crate) unready: Option<super::Unready>,
    pub(crate) meter: Meter,
    pub(crate) tracker: Tracker,
    pub(crate) pins: Pins,
    pub(crate) streams: FxHashMap<u64, Stream>,
    pub(crate) next_stream: u64,
    pub(crate) effects: Effects,
    /// docs/spec/runtime/dispatch.yaml, Fetched
    pub(crate) fetched: FxHashSet<String>,
    /// docs/spec/runtime/dispatch.yaml, Reached
    pub(crate) hosted: FxHashMap<String, usize>,
    pub(crate) replay: Option<Replay>,
    /// docs/spec/runtime/limits/transactions.yaml, Carried
    pub(crate) late: Option<String>,
    pub(crate) logs: usize,
    pub(crate) finished: Option<Finished>,
    pub(crate) snapshot: Option<i64>,
    pub(crate) request_id: String,
    pub(crate) job: Option<String>,
    pub(crate) token: Option<String>,
}

impl State {
    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/fields/sealed.yaml, Looked
    pub(crate) fn waits(&mut self, unready: super::Unready) {
        use super::Unready::Unmapped;
        match (&mut self.unready, unready) {
            (Some(Unmapped(rows)), Unmapped(more)) => rows.extend(more),
            (Some(Unmapped(_)), _) => {}
            (slot, unready) => *slot = Some(unready),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Run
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
            based: false,
            forwarded: false,
            members: false,
            removed: Vec::new(),
            unhoused: Vec::new(),
            moved: Vec::new(),
            audienced: Vec::new(),
            kept: crate::sealer::Kept::default(),
            device: placement == Placement::Local,
            unready: None,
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

    /// docs/spec/runtime/dispatch.yaml, Run
    pub(crate) fn outcome(&mut self) -> Option<Finished> {
        self.late
            .take()
            .map(Finished::Exceeded)
            .or_else(|| self.finished.take())
    }

    /// docs/spec/runtime/dispatch.yaml, Run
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
            sealed: Vec::new(),
            seals: storage::Seals::default(),
            args: None,
        };
        (Some(replay.mutation_id), Some(Box::new(pushed)))
    }

    pub(crate) fn top(&self) -> Option<&Frame> {
        self.frames.last()
    }

    /// docs/spec/mutations/nested.yaml, Framed
    pub(crate) fn frame(&self) -> Vec<Call> {
        self.frames
            .iter()
            .filter_map(|frame| frame.call.as_ref().map(|(call, _)| call.clone()))
            .collect()
    }

    /// docs/spec/runtime/dispatch.yaml, Run
    pub(crate) fn mutating(&mut self) {
        self.mutation = true;
        if let Some(frame) = self.frames.first_mut() {
            frame.paged = None;
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Run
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

/// docs/spec/runtime/dispatch.yaml, Run
pub(crate) struct Grant {
    pub(crate) identity: Option<Value>,
    pub(crate) partition: String,
    pub(crate) pins: Pins,
    pub(crate) job: Option<String>,
    pub(crate) token: Option<String>,
}
