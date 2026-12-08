use std::sync::Arc;

use super::{JobCompletion, MutationRecord, RowChangeOp, ScheduledJob};

/// How a mutation's run starts: the function view it writes through (a device function writes only
/// device tables and records no mappings), its arguments, the receipt a worker may replay it by,
/// and the push it queues.
#[derive(Debug, Clone)]
pub struct RunStart {
    pub device: bool,
    pub args: Option<value::Value>,
    pub call: Option<RunCall>,
    pub push: Option<RunPush>,
}

/// The call a worker may replay under its id, whose answer is kept as that worker's receipt.
#[derive(Debug, Clone)]
pub struct RunCall {
    pub mutation_id: String,
    pub owner: String,
    pub carried: bool,
}

/// What a replicated mutation's push names beside what the store derives from its run.
#[derive(Debug, Clone)]
pub struct RunPush {
    pub mutation_id: String,
    pub function: String,
    pub id_paths: Vec<String>,
    pub schema_hash: String,
    pub module_graph_hash: String,
    /// docs/spec/fields/base.yaml, Device: the landing of the last transition the caller's client
    /// applied, none for a run no client made.
    pub handed: Option<u64>,
    /// Each argument the function declared a collaborative whole value, with its kind
    /// (`e.text()`, `e.rich()`).
    pub declared: Vec<(String, String)>,
}

/// A run's start: the store's clock, which the run reads as its time, and, for a call a worker
/// may replay, its receipt; a receipt answers the call, and no run opens.
#[derive(Debug, Clone)]
pub struct RunStarted {
    pub time: f64,
    pub receipt: Option<MutationRecord>,
}

/// A row a run reads, as its handler sees it: its document as the value encoding writes the
/// object, and its size as Convex counts the document.
#[derive(Debug)]
pub struct RunRow {
    pub row: Vec<u8>,
    pub size: usize,
}

/// One write of a run's handler. `root` names a write through the application's own tables,
/// which alone its push names.
#[derive(Debug, Clone)]
pub enum RunWrite {
    Insert {
        table: String,
        id: String,
        root: bool,
    },
    /// `unset` names each field the patch sets to `undefined`; `time`, the `_creationTime` the
    /// partial names.
    Patch {
        table: String,
        id: String,
        unset: Vec<String>,
        time: Option<f64>,
        root: bool,
    },
    Replace {
        table: String,
        id: String,
        time: Option<f64>,
        root: bool,
    },
    Delete {
        table: String,
        id: String,
        root: bool,
    },
}

/// What the transaction may still read and write, in bytes, as Convex counts them: a write past
/// either is refused by the meter before it lands, so it stages nothing.
#[derive(Debug, Clone, Copy)]
pub struct RunRoom {
    pub read: usize,
    pub written: usize,
}

/// What a write costs as Convex counts it: the row it read, and the row it left; and each
/// collaborative field it set.
#[derive(Debug, Clone)]
pub struct RunWritten {
    pub read: usize,
    pub written: usize,
    pub merged: Vec<RunMerged>,
    /// Whether a patch moves a held field's key, which makes it a plain write however few plain
    /// fields it names (docs/spec/fields/log.yaml, Removed).
    pub presence: bool,
}

/// A collaborative field a write sets, the lists and trees its kind declares, whether the device
/// holds it as chunks rather than its field log (docs/spec/fields/merge.yaml, Holds), and whether
/// it is a map, whose start a hold reads more of (docs/spec/runtime/limits/transactions.yaml,
/// Replay).
#[derive(Debug, Clone)]
pub struct RunMerged {
    pub field: Arc<str>,
    pub containers: usize,
    pub held: bool,
    pub keyed: bool,
}

/// What a run's handler deferred to its commit beside its rows.
#[derive(Debug, Clone, Default)]
pub struct RunEffects {
    pub schedules: Vec<ScheduledJob>,
    pub cancels: Vec<JobCompletion>,
    pub file_deletes: Vec<String>,
    /// The scheduled job the run is, which its commit completes.
    pub completes: Option<JobCompletion>,
    pub uploads: u32,
    /// What its push carries beside its rows, for a run that pushes.
    pub pushed: Option<Box<RunPushed>>,
    /// The files its handler stored, in the order it stored them: each one's metadata, under the
    /// id the device minted, and its bytes.
    pub files: Vec<(super::FileMetadata, Vec<u8>)>,
    /// The rows its handler read, by table: while a session is open, its frame names the record
    /// that inserted each one a session placed (docs/spec/sync/peers.yaml, Carried).
    pub read: std::collections::BTreeMap<String, std::collections::BTreeSet<std::sync::Arc<str>>>,
}

/// The revision checkpoints a pushed run takes, the files its push names, each its handler stored
/// and kept, and the sealed fields it swaps.
#[derive(Debug, Clone, Default)]
pub struct RunPushed {
    pub checkpoints: Vec<crate::push::Checkpoint>,
    pub files: Vec<crate::push::File>,
    /// docs/spec/sync/peers.yaml, Departed: the envelopes the run sealed again to a moved row's new
    /// audience.
    pub swaps: Vec<super::Swap>,
}

/// How a run's handler ended.
#[derive(Debug, Clone)]
#[cfg_attr(
    target_pointer_width = "64",
    expect(
        clippy::large_enum_variant,
        reason = "one a run, moved once into the store: boxing would allocate a run"
    )
)]
pub enum RunFinish {
    /// `result` is kept for a call a worker may replay; `commit_ts` says it holds a pending
    /// commit timestamp; `changes`, that the commit answers each row it changed.
    Returned {
        result: Option<value::Value>,
        commit_ts: bool,
        effects: RunEffects,
        changes: bool,
    },
    Threw,
}

/// A row a run's commit changed: its plain fields as the write left them, and, for a write
/// that changed only collaborative fields, those fields.
#[derive(Debug, Clone)]
pub struct RunChange {
    pub op: RowChangeOp,
    pub table: String,
    pub id: String,
    pub row: Option<value::Value>,
    pub fields: Option<Vec<String>>,
}

/// A run's commit.
#[derive(Debug, Clone, Default)]
pub struct RunFinished {
    #[cfg(feature = "counters")]
    pub commit_seq: i64,
    pub commit_ts: Option<i64>,
    pub changes: Vec<RunChange>,
    pub changed_tables: Vec<String>,
    pub maintenance: u64,
    /// docs/spec/sync/peers.yaml, Effects: what the run wrote, where its commit queued a push,
    /// which the rooms frame the record by.
    pub written: Option<crate::types::Writes>,
}

/// A row a run staged: its plain fields and each collaborative field it wrote, as its handler's
/// reads see them.
#[derive(Debug, Clone)]
pub struct OverlayRow {
    pub id: String,
    pub creation_time: f64,
    pub fields: value::Object,
}

/// What a run staged of one table: the rows it wrote, and the ids it deleted. A row of either
/// stands in for the stored row of its id.
#[derive(Debug, Clone, Default)]
pub struct Overlay {
    pub rows: Vec<OverlayRow>,
    pub deleted: Vec<String>,
    /// The ids of the stored rows the staged rows and deletes stand in for.
    pub shadowed: Vec<String>,
}
