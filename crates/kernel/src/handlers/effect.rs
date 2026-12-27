//! docs/spec/runtime/kernel.yaml, Awaited, Recorded: what the section takes and what it answers.

use binding::WatchChange;
use storage::StorageError;
use value::Value;

use super::session::{Fault, Requested};
use super::{Call, Reads, Unready};
use crate::calls::CallId;

/// docs/spec/runtime/kernel.yaml, Awaited: what moves the runs in flight, taken by
/// `Handlers::step`.
pub(crate) enum Input<'a> {
    Call {
        runner: Runner,
        call: Call<'a>,
        /// docs/spec/queries/watches.yaml, Rebuilt
        given: Option<Value>,
    },
    /// docs/spec/runtime/kernel.yaml, Awaited
    Completed {
        run: u64,
        effect: u64,
        answer: Result<Value, Rejected>,
    },
    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/storage/outbox.md, Parked
    Refused(Box<Parked>),
    /// docs/spec/runtime/kernel.yaml, Awaited: the timers due by now.
    Woke,
}

/// docs/spec/runtime/kernel.yaml, Recorded
pub(crate) struct Rejected(pub(super) Fault);

/// docs/spec/runtime/kernel.yaml, Awaited
#[derive(Default)]
pub(crate) struct Advanced {
    pub(crate) settled: Vec<Settled>,
    pub(crate) waits: Vec<Wait>,
    /// docs/spec/runtime/kernel.yaml, Loaded
    pub(crate) parked: Vec<Parked>,
    /// docs/spec/runtime/kernel.yaml, Awaited
    pub(crate) commits: Vec<Commit>,
}

#[derive(Clone, Copy)]
pub(crate) enum Runner {
    Call(CallId),
    Job,
    Watch,
}

pub(crate) struct Settled {
    pub(crate) runner: Runner,
    pub(crate) ran: Ran,
}

/// docs/spec/runtime/kernel.yaml, Recorded: one variant an ending, holding what only it has.
pub(crate) enum Ran {
    Query {
        done: Done,
        reads: Box<Reads>,
        /// docs/spec/runtime/kernel.yaml, Validated
        value: Option<Value>,
        unready: Option<Unready>,
        /// docs/spec/fields/sealed.yaml, Quoted
        opened: bool,
    },
    Committed {
        done: Done,
        commit: Box<Commit>,
        value: Option<Value>,
        opened: bool,
    },
    /// A mutation or action that ended with nothing committed.
    Ended {
        done: Done,
        unready: Option<Unready>,
        /// docs/spec/runtime/kernel.yaml, Decided
        members: bool,
        /// docs/spec/mutations/online.yaml, Crossed
        unvouched: bool,
        opened: bool,
    },
}

pub(crate) enum Done {
    Returned(Vec<u8>),
    /// docs/spec/runtime/kernel.yaml, Recorded
    Threw(Fault),
    /// docs/spec/runtime/kernel.yaml, Recorded
    Failed(Fault),
    /// docs/spec/runtime/tabs.yaml, Receipt; docs/spec/runtime/kernel.yaml, Decided
    Kept(Fault),
    /// docs/spec/runtime/kernel.yaml, Recorded; docs/spec/storage/end.md, Failed
    Unread(StorageError),
    /// docs/spec/storage/end.md, Sync
    Unsettled(Vec<u8>, Option<String>),
    /// docs/spec/runtime/kernel.yaml, Recorded; docs/spec/storage/close.md, Ended
    Refused(crate::broken::Refusal),
}

/// docs/spec/runtime/kernel.yaml, Recorded
pub(crate) struct Commit {
    pub(crate) change: WatchChange,
    pub(crate) scheduled: bool,
    pub(crate) wrote: Wrote,
}

/// docs/spec/runtime/kernel.yaml, Recorded
pub(crate) enum Wrote {
    /// An action's own schedule, cancel or storage effect.
    Effect,
    Run {
        pushed: Option<String>,
        /// docs/spec/queries/watches.yaml, Stood
        queued: Option<storage::CommitSeq>,
        removed: Vec<(String, Value)>,
        moved: Vec<(String, String, Value)>,
        /// docs/spec/sync/peers.yaml, Committed, Ranked
        rendered: remote::link::room::Moved,
    },
}

/// docs/spec/runtime/kernel.yaml, Awaited
pub(crate) struct Wait {
    pub(crate) run: u64,
    pub(crate) effect: u64,
    pub(crate) request: Value,
}

/// docs/spec/runtime/kernel.yaml, Awaited, Loaded; docs/spec/storage/outbox.md, Parked
pub(crate) struct Parked {
    pub(super) run: u64,
    pub(super) request: Requested,
    pub(crate) loading: Unready,
    pub(super) failure: Fault,
    pub(crate) mutation: String,
    pub(crate) name: String,
    pub(crate) args: Vec<u8>,
}

/// docs/spec/runtime/kernel.yaml, Loaded
pub(crate) enum Rerun {
    Parked(Box<Parked>),
    Answered(binding::CoreAnswer),
    Ended,
}
