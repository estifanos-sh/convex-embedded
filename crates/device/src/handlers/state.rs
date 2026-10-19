//! What one run holds while its handler runs: the function frames it is inside, its meter and
//! tracker, the streams its queries opened, and what its commit carries beside its rows.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use rustc_hash::FxHashMap;
use script::RunId;
use storage::push::Checkpoint;
use storage::{Bound, ColValue, JobCompletion, Order, ScheduledJob, StagedRow, TableDef};
use value::Value;

use super::meter::{Mark, Meter};
use super::registry::{scope_of, Placement, Scope};
use super::tracker::Tracker;

/// One function the run is inside: the one it was called as, then each nested call.
pub(crate) struct Frame {
    pub(crate) name: String,
    pub(crate) scope: Scope,
    pub(crate) placement: Placement,
    /// The point a nested mutation's failure rolls back to.
    pub(crate) mark: Option<(u32, Mark, EffectsMark, usize)>,
    /// The limits in force before this call narrowed them.
    pub(crate) limits: Option<[u64; 7]>,
    /// For a query run on a stale snapshot: whether the caller was a mutation, and the meter it
    /// held, which come back when the call ends.
    pub(crate) stale: Option<(bool, Meter)>,
}

/// The revision calls a replicated mutation made, which its push names so the deployment's run
/// holds each revision under the id the device gave it.
pub(crate) struct Replay {
    pub(crate) created_at: f64,
    pub(crate) mutation_id: String,
    pub(crate) checkpoints: Vec<Checkpoint>,
}

/// What a mutation defers to its outermost commit: the jobs, cancels and file deletes it carries,
/// and the upload URLs its push counts.
#[derive(Default)]
pub(crate) struct Effects {
    pub(crate) schedules: Vec<ScheduledJob>,
    pub(crate) cancels: Vec<JobCompletion>,
    pub(crate) deletes: Vec<String>,
    pub(crate) uploads: u32,
}

#[derive(Clone, Copy)]
pub(crate) struct EffectsMark {
    schedules: usize,
    cancels: usize,
    deletes: usize,
    uploads: u32,
}

impl Effects {
    pub(crate) fn mark(&self) -> EffectsMark {
        EffectsMark {
            schedules: self.schedules.len(),
            cancels: self.cancels.len(),
            deletes: self.deletes.len(),
            uploads: self.uploads,
        }
    }

    pub(crate) fn rewind(&mut self, mark: EffectsMark) {
        self.schedules.truncate(mark.schedules);
        self.cancels.truncate(mark.cancels);
        self.deletes.truncate(mark.deletes);
        self.uploads = mark.uploads;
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
    pub(crate) buffer: VecDeque<Value>,
    pub(crate) staged: Option<Vec<StagedRow>>,
    pub(crate) shadowed: Vec<String>,
    pub(crate) hint: usize,
    pub(crate) emitted: usize,
    pub(crate) exhausted: bool,
    pub(crate) tracked: bool,
    /// The rows a system table's read answers, in the read's order.
    pub(crate) rows: Option<VecDeque<Value>>,
}

/// A search query: its index, its text, and its equality filters.
pub(crate) struct Search {
    pub(crate) index: String,
    pub(crate) query: String,
    pub(crate) filters: Vec<(String, Value)>,
    /// How many ranked results this stream has taken.
    pub(crate) taken: usize,
}

/// How a run ended.
pub(crate) enum Finished {
    Returned(Vec<u8>),
    Threw {
        name: String,
        message: String,
        data: Option<Vec<u8>>,
    },
    Exceeded(String),
}

/// What a watch's earlier runs pinned its paginated reads at: Convex's query journal.
#[derive(Default, Clone)]
pub(crate) struct Pins {
    pub(crate) ends: BTreeMap<String, String>,
    pub(crate) starts: BTreeMap<String, String>,
}

pub(crate) struct State {
    pub(crate) run: RunId,
    pub(crate) frames: Vec<Frame>,
    pub(crate) identity: Option<Value>,
    pub(crate) partition: String,
    /// Whether the store's run is open: the handler is a mutation, and reads see its writes.
    pub(crate) mutation: bool,
    /// The run is a device-only function's.
    pub(crate) device: bool,
    pub(crate) meter: Meter,
    pub(crate) tracker: Tracker,
    pub(crate) pins: Pins,
    pub(crate) anchored: Vec<String>,
    pub(crate) streams: FxHashMap<u64, Stream>,
    pub(crate) next_stream: u64,
    pub(crate) paged: bool,
    pub(crate) effects: Effects,
    pub(crate) replay: Option<Replay>,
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
                limits: None,
                stale: None,
            }],
            identity: grant.identity,
            partition: grant.partition,
            mutation: false,
            device: placement == Placement::Local,
            meter: Meter::new(),
            tracker: Tracker::default(),
            pins: grant.pins,
            anchored: Vec::new(),
            streams: FxHashMap::default(),
            next_stream: 0,
            paged: false,
            effects: Effects::default(),
            replay: None,
            logs: 0,
            finished: None,
            snapshot: None,
            request_id,
            job: grant.job,
            token: grant.token,
        }
    }

    pub(crate) fn top(&self) -> Option<&Frame> {
        self.frames.last()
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
