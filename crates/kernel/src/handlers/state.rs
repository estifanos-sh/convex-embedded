//! docs/spec/runtime/dispatch.yaml, Run, Port

use std::collections::{BTreeSet, VecDeque};
use std::sync::Arc;

use runtime::RunId;
use rustc_hash::{FxHashMap, FxHashSet};
use storage::push::{Call, Checkpoint, File};
use storage::{
    Bound, ColValue, FileMetadata, JobCompletion, Order, ScheduledJob, TableDef,
};
use value::Value;

use super::meter::{COUNT, Mark, Meter, Proves};
use super::registry::{Placement, Scope};
use super::tracker::Tracker;
use super::{Push, Pushed};
use binding::Failure;

/// docs/spec/runtime/kernel.yaml, Validated, Pushed: who asked for the run, and so what of its
/// arguments is the client's own and what is sent on.
pub(crate) enum Origin {
    /// docs/spec/runtime/kernel.yaml, Acked; docs/spec/fields/sealed.yaml, Laid
    Client {
        internal: bool,
        handed: storage::Handed,
        laid: bool,
        sends: Sends,
    },
    /// docs/spec/runtime/kernel.yaml, Leased
    Job { id: String },
    /// docs/spec/runtime/dispatch.yaml, Nested
    Nested { sends: Sends },
    /// docs/spec/runtime/dispatch.yaml, Pinned
    Watch { pins: Pins },
}

/// docs/spec/runtime/kernel.yaml, Pushed; docs/spec/storage/outbox.md, Parked
pub(crate) enum Sends {
    Nothing,
    Push {
        id: Pushed,
        push: Push,
        replay: Option<storage::RunCall>,
    },
}

/// docs/spec/runtime/kernel.yaml, Admitted, Gated: the caller every frame of a run shares.
pub(crate) struct Caller {
    pub(crate) identity: Option<Value>,
    pub(crate) token: Option<String>,
    pub(crate) partition: String,
}

/// docs/spec/runtime/dispatch.yaml, Run: one run in flight. A nested throw rewinds
/// [`Body::Mutation`]'s staged writes and nothing held beside the body.
pub(crate) struct State {
    pub(crate) run: RunId,
    pub(crate) caller: Caller,
    pub(crate) request_id: String,
    pub(crate) body: Body,
    /// docs/spec/runtime/dispatch.yaml, Run: the root frame first.
    pub(crate) frames: Vec<Frame>,
    pub(crate) meter: Meter,
    pub(crate) reads: ReadState,
    /// docs/spec/fields/sealed.yaml, Opened, Image
    pub(crate) kept: crate::sealer::Kept,
    /// docs/spec/runtime/kernel.yaml, Loaded
    pub(crate) needs: Needs,
    pub(crate) outcome: Outcome,
}

/// docs/spec/runtime/handlers.yaml, Owned, Action
pub(crate) enum Body {
    Query { pins: Pins },
    Mutation(Box<Mutation>),
    Action { job: Option<String> },
}

/// docs/spec/runtime/dispatch.yaml, Run
pub(crate) struct Mutation {
    pub(crate) route: Route,
    pub(crate) standing: Standing,
    /// docs/spec/sync/keys.yaml, Added: kept through a rollback.
    pub(crate) members: bool,
    /// docs/spec/sync/keys.yaml, Generation: kept through a rollback.
    pub(crate) removable: FxHashSet<(String, String)>,
    pub(crate) staged: Staged,
    pub(crate) job: Option<String>,
}

/// docs/spec/runtime/dispatch.yaml, Revised
pub(crate) enum Route {
    /// docs/spec/runtime/placement.yaml, Local
    Local,
    Unpushed,
    Pushed(Box<Replay>),
}

/// docs/spec/fields/disclosure.yaml, Withheld: `Forwarded` never goes back.
pub(crate) enum Standing {
    Deciding,
    Forwarded,
}

/// docs/spec/runtime/dispatch.yaml, Nested: what a nested throw takes back.
#[derive(Default)]
pub(crate) struct Staged {
    pub(crate) effects: Effects,
    /// docs/spec/sync/peers.yaml, Departed
    pub(crate) audienced: Vec<(String, String, Value, bool)>,
}

/// docs/spec/runtime/dispatch.yaml, Revised
pub(crate) struct Replay {
    pub(crate) created_at: f64,
    pub(crate) mutation_id: String,
    pub(crate) checkpoints: Vec<Checkpoint>,
    /// docs/spec/runtime/dispatch.yaml, Run, Fetched
    pub(crate) files: Vec<File>,
}

/// docs/spec/runtime/dispatch.yaml, Run
pub(crate) struct Frame {
    pub(crate) name: String,
    pub(crate) scope: Scope,
    pub(crate) placement: Placement,
    /// docs/spec/runtime/dispatch.yaml, Run
    pub(crate) calls: FxHashMap<String, u32>,
    pub(crate) mode: Mode,
}

/// docs/spec/runtime/dispatch.yaml, Run: what the frame may do, and how its reads see writes.
pub(crate) enum Mode {
    Query {
        paged: Paged,
        limits: Option<[u64; COUNT]>,
    },
    /// docs/spec/mutations/nested.yaml, Snapshot: a query of the stored rows inside a mutation,
    /// metered apart.
    Stale {
        paged: Paged,
        limits: Option<[u64; COUNT]>,
        outer: Box<Meter>,
    },
    Mutation(Entry),
}

/// docs/spec/runtime/dispatch.yaml, Nested
pub(crate) enum Entry {
    Root,
    Nested {
        undo: Undo,
        /// docs/spec/mutations/nested.yaml, Framed
        call: Option<(Call, usize)>,
        limits: Option<[u64; COUNT]>,
    },
}

/// docs/spec/runtime/dispatch.yaml, Nested
pub(crate) struct Undo {
    pub(crate) writes: u32,
    pub(crate) meter: Mark,
    pub(crate) effects: EffectsMark,
    pub(crate) audienced: usize,
    pub(crate) checkpoints: usize,
    pub(crate) files: usize,
}

/// docs/spec/queries/pagination.yaml, Once
#[derive(Clone, Copy)]
pub(crate) enum Paged {
    Unspent,
    Spent,
}

/// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/fields/sealed.yaml, Looked: what the run met
/// that the device has yet to hold. The first stays, further unmapped rows joining it.
pub(crate) enum Needs {
    Nothing,
    Unready(super::Unready),
}

/// docs/spec/runtime/dispatch.yaml, Run: a forecast's refusal outlasts what the script returned.
pub(crate) enum Outcome {
    Running,
    Finished(Finished),
    /// docs/spec/runtime/limits/transactions.yaml, Carried
    Exceeded(String),
}

/// docs/spec/runtime/dispatch.yaml, Run
pub(crate) enum Finished {
    Returned(Vec<u8>),
    Threw(Box<Failure>),
}

/// docs/spec/runtime/dispatch.yaml, Run: what the run's reads hold, whatever its body.
#[derive(Default)]
pub(crate) struct ReadState {
    pub(crate) tracker: Tracker,
    pub(crate) streams: FxHashMap<u64, Stream>,
    pub(crate) next_stream: u64,
    /// docs/spec/runtime/dispatch.yaml, Fetched
    pub(crate) fetched: FxHashSet<String>,
    /// docs/spec/runtime/dispatch.yaml, Reached
    pub(crate) hosted: FxHashMap<String, usize>,
    /// docs/spec/runtime/dispatch.yaml, Systems
    pub(crate) snapshot: Option<i64>,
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

/// docs/spec/runtime/dispatch.yaml, Run: items in the order written, the first of each id found
/// by it.
pub(crate) struct Keyed<T> {
    pub(super) items: Vec<T>,
    pub(super) first: FxHashMap<Arc<str>, usize>,
    pub(super) firsts: Vec<Arc<str>>,
}

#[derive(Clone, Copy)]
pub(crate) struct EffectsMark {
    pub(super) schedules: usize,
    pub(super) cancels: usize,
    pub(super) deletes: usize,
    pub(super) uploads: u32,
    pub(super) files: usize,
}

/// docs/spec/runtime/dispatch.yaml, Streamed
pub(crate) struct Stream {
    pub(crate) def: Arc<TableDef>,
    pub(crate) order: Order,
    pub(crate) filters: Vec<storage::query::Expression>,
    pub(crate) limit: Option<usize>,
    pub(crate) source: Source,
    pub(crate) buffer: Buffer,
    pub(crate) emitted: usize,
    pub(crate) exhausted: bool,
}

/// docs/spec/runtime/dispatch.yaml, Streamed, Searched, Systems
pub(crate) enum Source {
    Table(Box<Walk>),
    Search(Box<Search>),
    System(Box<SystemRead>),
}

/// docs/spec/runtime/dispatch.yaml, Streamed
pub(crate) struct Walk {
    /// The creation-time index where `None`.
    pub(crate) index: Option<Index>,
    pub(crate) after: Option<Vec<ColValue>>,
    pub(crate) last: Option<Vec<ColValue>>,
    pub(crate) hint: usize,
    /// docs/spec/queries/watches.yaml, Rebuilt
    pub(crate) coverage: Coverage,
}

/// docs/spec/runtime/dispatch.yaml, Streamed
pub(crate) struct Index {
    pub(crate) name: String,
    pub(crate) fields: Vec<String>,
    pub(crate) bounds: Vec<Bound>,
}

/// docs/spec/queries/watches.yaml, Rebuilt
pub(crate) enum Coverage {
    Unmet,
    Met {
        proves: Proves,
        filtered: String,
        given: Buffer,
        before: Option<Vec<ColValue>>,
    },
}

/// docs/spec/runtime/dispatch.yaml, Searched
pub(crate) struct Search {
    pub(crate) index: String,
    pub(crate) query: String,
    pub(crate) filters: Vec<(String, Value)>,
    /// docs/spec/search/rank.yaml, Candidates: the hit the walk stands after.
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

/// docs/spec/runtime/dispatch.yaml, Systems
pub(crate) struct SystemRead {
    pub(crate) by_id: bool,
    pub(crate) at: SystemAt,
    pub(crate) ahead: VecDeque<super::query::Written>,
}

/// docs/spec/runtime/dispatch.yaml, Systems: the staged rows first taken, then the stored rows
/// walked from a place, then neither.
pub(crate) enum SystemAt {
    Unstarted,
    Stored {
        staged: VecDeque<super::query::Written>,
        time: Option<i64>,
        id: Option<String>,
        inclusive: bool,
    },
    Walked {
        staged: VecDeque<super::query::Written>,
    },
}

/// docs/spec/runtime/dispatch.yaml, Handed
#[derive(Default)]
pub(crate) struct Buffer {
    pub(super) bytes: Vec<u8>,
    pub(super) ends: Vec<usize>,
    /// docs/spec/fields/disclosure.yaml, Accessors
    pub(crate) handed: runtime::Handed,
}

/// docs/spec/runtime/dispatch.yaml, Pinned, Copied
#[derive(Default, Clone, PartialEq, Eq)]
pub(crate) enum Ends {
    #[default]
    Unpinned,
    Copied(Arc<str>),
    /// docs/spec/queries/pagination.yaml, Pin
    Range,
}

/// docs/spec/runtime/dispatch.yaml, Pinned
#[derive(Default, Clone)]
pub(crate) struct Pins {
    pub(crate) ends: Ends,
    /// docs/spec/queries/pagination.yaml, Split
    pub(crate) split: Split,
}

/// docs/spec/queries/pagination.yaml, Split
#[derive(Default, Clone, PartialEq, Eq)]
pub(crate) struct Split {
    pub(crate) status: Option<String>,
    pub(crate) cursor: Option<String>,
}

/// docs/spec/mutations/online.yaml, Unheld; docs/spec/fields/sealed.yaml, Looked: rows named
/// hosted that map to no row here.
pub(crate) type Rows = BTreeSet<(String, String)>;
