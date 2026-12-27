use std::sync::Arc;

use super::{JobCompletion, MutationRecord, RowChangeOp, ScheduledJob};

#[derive(Debug, Clone)]
pub struct RunStart {
    pub device: bool,
    pub args: Option<value::Value>,
    pub call: Option<RunCall>,
    pub push: Option<RunPush>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RunCall {
    pub mutation_id: String,
    pub owner: String,
    pub carried: bool,
}

/// docs/spec/fields/base.yaml, Landed, Restart
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Handed {
    #[default]
    Unnamed,
    At(u64),
    /// docs/spec/storage/outbox.md, Crossed
    Lost,
}

impl Handed {
    #[must_use]
    pub const fn at(self) -> Option<u64> {
        match self {
            Self::At(at) => Some(at),
            Self::Unnamed | Self::Lost => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct RunPush {
    pub mutation_id: String,
    pub function: String,
    pub id_paths: Vec<String>,
    pub schema_hash: String,
    pub module_graph_hash: String,
    /// docs/spec/fields/base.yaml, Device
    pub handed: Handed,
    pub declared: Vec<(String, String)>,
    /// docs/spec/storage/outbox.md, Parked
    pub parked: bool,
}

#[derive(Debug, Clone)]
pub struct RunStarted {
    pub time: f64,
    pub receipt: Option<MutationRecord>,
}

#[derive(Debug)]
pub struct RunRow {
    pub row: Vec<u8>,
    pub size: usize,
}

#[derive(Debug, Clone)]
pub enum RunWrite {
    Insert {
        table: String,
        id: String,
        root: bool,
    },
    Patch {
        table: String,
        id: String,
        unset: Vec<String>,
        root: bool,
    },
    Replace {
        table: String,
        id: String,
        root: bool,
    },
    Delete {
        table: String,
        id: String,
        root: bool,
    },
}

#[derive(Debug, Clone, Copy)]
pub struct RunRoom<'a> {
    pub read: usize,
    pub written: usize,
    /// docs/spec/fields/lineage.yaml, Counted
    pub audience: Option<&'a str>,
}

#[derive(Debug, Clone)]
pub struct RunWritten {
    pub read: usize,
    pub written: usize,
    pub merged: Vec<RunMerged>,
    /// docs/spec/fields/log.yaml, Removed
    pub presence: bool,
}

/// docs/spec/fields/merge.yaml, Holds; docs/spec/runtime/limits/transactions.yaml, Replay
#[derive(Debug, Clone)]
pub struct RunMerged {
    pub field: Arc<str>,
    pub containers: usize,
    pub held: bool,
    pub keyed: bool,
}

#[derive(Debug, Clone, Default)]
pub struct RunEffects {
    pub schedules: Vec<ScheduledJob>,
    pub cancels: Vec<JobCompletion>,
    pub file_deletes: Vec<String>,
    pub completes: Option<JobCompletion>,
    pub uploads: u32,
    pub pushed: Option<Box<RunPushed>>,
    pub files: Vec<(super::FileMetadata, Vec<u8>)>,
    /// docs/spec/sync/peers.yaml, Carried
    pub read: std::collections::BTreeMap<String, std::collections::BTreeSet<std::sync::Arc<str>>>,
}

#[derive(Debug, Clone, Default)]
pub struct RunPushed {
    pub checkpoints: Vec<crate::push::Checkpoint>,
    pub files: Vec<crate::push::File>,
    /// docs/spec/fields/sealed.yaml, Image
    pub sealed: Vec<super::SealedImage>,
    /// docs/spec/storage/outbox.md, Seals
    pub seals: crate::types::Seals,
    /// docs/spec/fields/sealed.yaml, Call
    pub args: Option<value::Value>,
}

#[derive(Debug, Clone)]
#[cfg_attr(
    target_pointer_width = "64",
    expect(
        clippy::large_enum_variant,
        reason = "one a run, moved once into the store: boxing would allocate a run"
    )
)]
pub enum RunFinish {
    Returned {
        result: Option<value::Value>,
        commit_ts: bool,
        effects: RunEffects,
        changes: bool,
    },
    Threw,
}

#[derive(Debug, Clone)]
pub struct RunEdit {
    pub op: RowChangeOp,
    pub table: String,
    pub id: String,
    pub row: Option<value::Value>,
    pub fields: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default)]
pub struct RunFinished {
    #[cfg(feature = "counters")]
    pub commit_seq: i64,
    pub commit_ts: Option<i64>,
    /// docs/spec/queries/watches.yaml, Stood
    pub queued: Option<super::CommitSeq>,
    pub changes: Vec<RunEdit>,
    pub changed_tables: Vec<String>,
    pub maintenance: u64,
}

#[derive(Debug, Clone)]
pub struct OverlayRow {
    pub id: String,
    pub creation_time: f64,
    pub fields: value::Object,
}

/// docs/spec/sync/keys.yaml, Owed
#[derive(Debug, Clone)]
pub struct Touched {
    pub id: String,
    pub before: value::Object,
    pub after: Option<value::Object>,
}

#[derive(Debug, Clone, Default)]
pub struct Overlay {
    pub rows: Vec<OverlayRow>,
    pub deleted: Vec<String>,
    pub shadowed: Vec<String>,
}
