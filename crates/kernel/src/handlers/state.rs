//! docs/spec/runtime/dispatch.yaml, Run, Port

use std::sync::Arc;

use runtime::RunId;
use rustc_hash::{FxHashMap, FxHashSet};
use storage::push::{Call, Checkpoint, File};
use storage::{FileMetadata, JobCompletion, ScheduledJob};
use value::Value;

use super::meter::{COUNT, Mark, Meter};
use super::query::Stream;
use super::registry::{Placement, Scope};
use super::tracker::Tracker;
use super::{Push, Pushed};
use binding::Failure;

/// docs/spec/runtime/kernel.yaml, Validated, Pushed
pub(crate) enum Origin {
    /// docs/spec/runtime/kernel.yaml, Acked; docs/spec/fields/sealed.yaml, Laid
    Client {
        internal: bool,
        handed: storage::Handed,
        laid: bool,
        replay: Option<storage::RunCall>,
        push: Option<(Pushed, Push)>,
    },
    /// docs/spec/runtime/kernel.yaml, Leased
    Job { id: String },
    /// docs/spec/runtime/dispatch.yaml, Nested
    Nested { push: Option<(Pushed, Push)> },
    /// docs/spec/runtime/dispatch.yaml, Pinned
    Watch { pins: Pins },
}

/// docs/spec/runtime/kernel.yaml, Admitted, Gated
pub(crate) struct Caller {
    pub(crate) identity: Option<Value>,
    pub(crate) token: Option<String>,
    pub(crate) partition: String,
}

/// docs/spec/runtime/dispatch.yaml, Run
pub(crate) struct State {
    pub(crate) run: RunId,
    pub(crate) caller: Caller,
    pub(crate) request_id: String,
    pub(crate) body: Body,
    /// docs/spec/runtime/dispatch.yaml, Run
    pub(crate) frames: Vec<Frame>,
    pub(crate) meter: Meter,
    pub(crate) reads: ReadState,
    /// docs/spec/fields/sealed.yaml, Opened, Image
    pub(crate) kept: crate::sealer::Kept,
    /// docs/spec/runtime/kernel.yaml, Loaded
    pub(crate) needs: Option<super::Unready>,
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
    pub(crate) standing: Decision,
    /// docs/spec/sync/keys.yaml, Added
    pub(crate) members: bool,
    /// docs/spec/sync/keys.yaml, Generation
    pub(crate) removable: FxHashSet<(String, String)>,
    pub(crate) staged: Staged,
    pub(crate) job: Option<String>,
}

/// docs/spec/runtime/dispatch.yaml, Revised
pub(crate) enum Route {
    /// docs/spec/runtime/dispatch.yaml, Reached
    Local,
    Unpushed,
    Pushed(Box<Replay>),
}

/// docs/spec/fields/disclosure.yaml, Withheld
pub(crate) enum Decision {
    Local,
    Forwarded,
}

/// docs/spec/runtime/dispatch.yaml, Nested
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
    pub(crate) limits: Option<[u64; COUNT]>,
}

/// docs/spec/runtime/dispatch.yaml, Run
#[expect(
    clippy::large_enum_variant,
    reason = "docs/spec/runtime/dispatch.yaml, Nested"
)]
pub(crate) enum Mode {
    Query {
        /// docs/spec/queries/pagination.yaml, Single
        paged: bool,
        /// docs/spec/runtime/meta.yaml, Stale
        stale: Option<Box<Meter>>,
    },
    Mutation(Entry),
}

/// docs/spec/runtime/dispatch.yaml, Nested
#[expect(
    clippy::large_enum_variant,
    reason = "docs/spec/runtime/dispatch.yaml, Nested"
)]
pub(crate) enum Entry {
    Root,
    Nested {
        undo: Undo,
        /// docs/spec/mutations/nested.yaml, Framed
        call: Option<(Call, usize)>,
    },
}

/// docs/spec/runtime/dispatch.yaml, Nested
pub(crate) struct Undo {
    pub(crate) writes: u32,
    pub(crate) meter: Mark,
    pub(crate) effects: EffectsMark,
    pub(crate) lengths: Lengths,
}

/// docs/spec/runtime/dispatch.yaml, Nested, Revised
#[derive(Clone, Copy)]
pub(crate) struct Lengths {
    pub(crate) audienced: usize,
    pub(crate) checkpoints: usize,
    pub(crate) files: usize,
}

/// docs/spec/runtime/dispatch.yaml, Run
pub(crate) enum Outcome {
    Unfinished,
    Finished(Finished),
    /// docs/spec/runtime/limits/transactions.yaml, Carried
    Exceeded(String),
}

/// docs/spec/runtime/dispatch.yaml, Run
pub(crate) enum Finished {
    Returned(Vec<u8>),
    Threw(Box<Failure>),
}

/// docs/spec/runtime/dispatch.yaml, Run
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
    /// docs/spec/files/storage.yaml, Delete
    pub(crate) unstored: FxHashSet<String>,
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
