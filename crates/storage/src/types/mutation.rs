use super::doc::RowChange;

/// A queued push.
#[derive(Debug, Clone, PartialEq)]
pub struct QueuedPush {
    pub push: super::push::Push,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CommitSource {
    Local,
    Remote,
    Device,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CommitChanges {
    Include,
    Omit,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CommitPush {
    pub(crate) mutation_id: String,
    pub(crate) record: super::push::Push,
    pub(crate) now_ms: i64,
    /// The worker whose page made the call, when it crossed to the leader from a follower's.
    pub(crate) author: Option<String>,
    /// Resolve markers only in each after-image's value, preserving the logical replay record.
    pub after_images_commit_ts: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CommitMutation {
    None,
    Terminal {
        call: MutationCall,
        result: value::Value,
    },
}

/// Exact private metadata attached to a commit.
#[derive(Debug, Clone, PartialEq)]
pub struct CommitOptions {
    pub(crate) source: CommitSource,
    pub(crate) mutation: CommitMutation,
    pub push: Option<CommitPush>,
    pub(crate) changes: CommitChanges,
    /// Request transaction-local allocation and substitution of `db.vars.commitTs`.
    /// The floor is store-global rather than identity or generation scoped.
    pub commit_ts: bool,
    /// Resolve the terminal or existing result's pending commit timestamps.
    pub mutation_result_commit_ts: bool,
}

impl Default for CommitOptions {
    fn default() -> Self {
        Self {
            source: CommitSource::Local,
            mutation: CommitMutation::None,
            push: None,
            changes: CommitChanges::Include,
            commit_ts: false,
            mutation_result_commit_ts: false,
        }
    }
}

impl CommitOptions {
    #[must_use]
    pub(crate) fn is_local(&self) -> bool {
        self.source == CommitSource::Local
    }

    #[must_use]
    pub(crate) fn is_device(&self) -> bool {
        self.source == CommitSource::Device
    }

    #[must_use]
    pub(crate) fn includes_changes(&self) -> bool {
        self.changes == CommitChanges::Include
    }

    #[must_use]
    pub(crate) fn mutation_id(&self) -> Option<&str> {
        match &self.mutation {
            CommitMutation::None => None,
            CommitMutation::Terminal { call, .. } => Some(&call.mutation_id),
        }
    }

    #[must_use]
    pub(crate) fn mutation_result(&self) -> Option<&value::Value> {
        match &self.mutation {
            CommitMutation::None => None,
            CommitMutation::Terminal { result, .. } => Some(result),
        }
    }

    #[must_use]
    pub(crate) fn terminal_call(&self) -> Option<&MutationCall> {
        match &self.mutation {
            CommitMutation::Terminal { call, .. } => Some(call),
            CommitMutation::None => None,
        }
    }
}

/// Metadata returned after a batch commits.
#[derive(Debug, Clone, PartialEq)]
pub struct CommitResult {
    pub commit_seq: i64,
    /// Allocated only for a transaction which requested `commit_ts`.
    pub commit_ts: Option<i64>,
    pub changed_tables: Vec<String>,
    /// Every row the batch wrote or deleted.
    pub rows: Vec<super::doc::RowKey>,
    pub changes: Vec<RowChange>,
    /// The engine's maintenance machine's answer to this commit: the budget in frames of one
    /// step the host runs next, or 0 for none. The commit already paid
    /// its own share of fold and merge work.
    pub maintenance: u64,
}

/// Durable mutation call metadata.
#[derive(Debug, Clone, PartialEq)]
pub struct MutationCall {
    pub args: value::Value,
    pub mutation_id: String,
    pub name: String,
}

/// A mutation's answer: accepted in memory, or the receipt a replay of its id reads.
#[derive(Debug, Clone, PartialEq)]
pub struct MutationRecord {
    /// A rejected mutation's `ConvexError` data, as its settlement carried it.
    pub data: Option<value::Value>,
    pub error: Option<String>,
    pub mutation_id: String,
    pub result: Option<value::Value>,
    pub status: MutationStatus,
}

/// Durable mutation lifecycle status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MutationStatus {
    Accepted,
    Committed,
    Failed,
    /// Committed locally, then settled by the deployment without being applied.
    Rejected,
    /// The deployment's own mutation, taken by the session of the core that wrote the receipt:
    /// only that session could send it again under its request id, so a later core's replay of it
    /// is indeterminate.
    Sent,
}

impl MutationStatus {
    /// The status as the store keeps it, one byte.
    #[must_use]
    pub(crate) const fn ordinal(self) -> i64 {
        match self {
            Self::Accepted => 0,
            Self::Committed => 1,
            Self::Failed => 2,
            Self::Rejected => 3,
            Self::Sent => 4,
        }
    }

    #[must_use]
    pub(crate) const fn decode(ordinal: i64) -> Option<Self> {
        match ordinal {
            0 => Some(Self::Accepted),
            1 => Some(Self::Committed),
            2 => Some(Self::Failed),
            3 => Some(Self::Rejected),
            4 => Some(Self::Sent),
            _ => None,
        }
    }
}

/// A SHA-256 digest, as a record names it.
pub type Digest = value::Digest;
