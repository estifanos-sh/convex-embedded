//! docs/spec/runtime/dispatch.yaml, Run, Port

use std::sync::Arc;

use runtime::RunId;
use rustc_hash::{FxHashMap, FxHashSet};
use storage::push::{Checkpoint, File};
use storage::{FileMetadata, JobCompletion, ScheduledJob};
use value::Value;

use super::meter::{COUNT, Mark, Meter};
use super::query::Stream;
use super::registry::{Rules, Scope};
use super::tracker::Tracker;
use super::{Done, Push, Pushed};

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
    pub(crate) call: Call,
    /// docs/spec/runtime/dispatch.yaml, Reached
    pub(crate) rules: &'static Rules,
    /// docs/spec/runtime/kernel.yaml, Leased
    pub(crate) job: Option<String>,
    /// docs/spec/runtime/dispatch.yaml, Run
    pub(crate) frames: Frames,
    pub(crate) log: Log,
    pub(crate) meter: Meter,
    pub(crate) reads: ReadState,
    /// docs/spec/fields/sealed.yaml, Opened, Image
    pub(crate) kept: crate::sealer::Kept,
    /// docs/spec/runtime/kernel.yaml, Loaded
    pub(crate) needs: Option<super::Unready>,
    pub(crate) ended: Option<Ended>,
}

/// docs/spec/runtime/handlers.yaml, Owned, Action
pub(crate) enum Call {
    /// docs/spec/runtime/dispatch.yaml, Pinned
    Query(Pins),
    Mutation(Box<Mutation>),
    Action,
}

/// docs/spec/runtime/kernel.yaml, Acked, Pushed
pub(crate) struct Sent {
    pub(crate) call: Option<storage::RunCall>,
    pub(crate) handed: storage::Handed,
    pub(crate) push: Option<(Pushed, Push)>,
}

/// docs/spec/runtime/dispatch.yaml, Run
pub(crate) struct Mutation {
    pub(crate) sent: Sent,
    /// docs/spec/runtime/dispatch.yaml, Revised
    pub(crate) replay: Option<Box<Replay>>,
    pub(crate) standing: Decision,
    /// docs/spec/sync/keys.yaml, Added
    pub(crate) members: bool,
    /// docs/spec/sync/keys.yaml, Generation
    pub(crate) removable: FxHashSet<(String, String)>,
}

/// docs/spec/fields/disclosure.yaml, Withheld
pub(crate) enum Decision {
    Local,
    Forwarded,
}

/// docs/spec/runtime/dispatch.yaml, Revised
pub(crate) struct Replay {
    pub(crate) created_at: f64,
    pub(crate) mutation_id: String,
}

/// docs/spec/mutations/nested.yaml, Staged; docs/spec/runtime/meta.yaml, Stale
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Access {
    Reader,
    Writer,
}

/// docs/spec/runtime/dispatch.yaml, Run
pub(crate) struct Frames {
    pub(crate) root: Frame,
    pub(crate) nested: Vec<Frame>,
}

/// docs/spec/runtime/dispatch.yaml, Run
pub(crate) struct Frame {
    pub(crate) name: String,
    pub(crate) scope: Scope,
    pub(crate) mode: Mode,
    pub(crate) access: Access,
    /// docs/spec/runtime/meta.yaml, Nested
    pub(crate) limits: [u64; COUNT],
}

/// docs/spec/runtime/dispatch.yaml, Run
#[expect(
    clippy::large_enum_variant,
    reason = "docs/spec/runtime/dispatch.yaml, Nested"
)]
pub(crate) enum Mode {
    /// docs/spec/queries/pagination.yaml, Single
    Query {
        paged: bool,
        /// docs/spec/runtime/meta.yaml, Stale
        outer: Option<Box<Meter>>,
    },
    Mutation {
        entry: Entry,
        /// docs/spec/runtime/dispatch.yaml, Run
        calls: FxHashMap<String, u32>,
    },
    Action,
}

/// docs/spec/runtime/dispatch.yaml, Nested
#[expect(
    clippy::large_enum_variant,
    reason = "docs/spec/runtime/dispatch.yaml, Nested"
)]
pub(crate) enum Entry {
    Root,
    Nested {
        undo: Savepoint,
        /// docs/spec/mutations/nested.yaml, Framed
        call: Option<(storage::push::Call, usize)>,
    },
}

/// docs/spec/mutations/nested.yaml, Rollback
pub(crate) struct Savepoint {
    pub(crate) writes: u32,
    pub(crate) meter: Mark,
    pub(crate) log: LogMark,
}

/// docs/spec/runtime/dispatch.yaml, Run
pub(crate) type Ended = Result<Vec<u8>, Done>;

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
}

/// docs/spec/runtime/dispatch.yaml, Run
#[derive(Default)]
pub(crate) struct Log {
    pub(crate) schedules: Keyed<ScheduledJob>,
    pub(crate) cancels: Keyed<JobCompletion>,
    /// docs/spec/files/storage.yaml, Delete
    pub(crate) deletes: Keyed<String>,
    pub(crate) uploads: u32,
    /// docs/spec/runtime/dispatch.yaml, Run, Fetched
    pub(crate) files: Keyed<(FileMetadata, Vec<u8>)>,
    /// docs/spec/sync/peers.yaml, Departed
    pub(crate) audienced: Vec<(String, String, Value, bool)>,
    /// docs/spec/runtime/dispatch.yaml, Revised
    pub(crate) checkpoints: Vec<Checkpoint>,
    /// docs/spec/runtime/dispatch.yaml, Run, Fetched
    pub(crate) stored: Vec<File>,
}

/// docs/spec/runtime/dispatch.yaml, Run
pub(crate) struct Keyed<T> {
    pub(super) items: Vec<T>,
    pub(super) first: FxHashMap<Arc<str>, usize>,
    pub(super) firsts: Vec<Arc<str>>,
    /// docs/spec/runtime/dispatch.yaml, Systems
    pub(super) placed: storage::Placed,
}

#[derive(Clone, Copy)]
pub(crate) struct LogMark {
    pub(super) schedules: usize,
    pub(super) cancels: usize,
    pub(super) deletes: usize,
    pub(super) uploads: u32,
    pub(super) files: usize,
    pub(super) audienced: usize,
    pub(super) checkpoints: usize,
    pub(super) stored: usize,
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
