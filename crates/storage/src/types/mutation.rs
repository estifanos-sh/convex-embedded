use super::doc::{MergeFieldKind, RowChange};

/// A queued push.
#[derive(Debug, Clone, PartialEq)]
pub struct QueuedPush {
    pub push: super::push::Push,
}

impl MergeFieldKind {
    /// The `merge` `RowChange` / `mergeOps` wire spelling.
    #[must_use]
    pub fn as_wire(self) -> &'static str {
        match self {
            MergeFieldKind::Text => "text",
            MergeFieldKind::Count => "count",
            MergeFieldKind::Doc => "doc",
            MergeFieldKind::Set => "set",
        }
    }

    #[must_use]
    pub fn decode(value: &str) -> Option<MergeFieldKind> {
        match value {
            "text" => Some(MergeFieldKind::Text),
            "count" => Some(MergeFieldKind::Count),
            "doc" => Some(MergeFieldKind::Doc),
            "set" => Some(MergeFieldKind::Set),
            _ => None,
        }
    }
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
    #[expect(
        clippy::too_many_arguments,
        reason = "one argument per field of the flat commit options the binding passes"
    )]
    #[must_use]
    pub fn decode(
        source: Option<&str>,
        mutation_id: Option<String>,
        mutation_name: Option<String>,
        mutation_args: Option<value::Value>,
        mutation_result: Option<value::Value>,
        push: Option<Vec<u8>>,
        push_now_ms: Option<i64>,
        include_changes: bool,
    ) -> Option<Self> {
        let source = match source.unwrap_or("local") {
            "local" => CommitSource::Local,
            "remote" => CommitSource::Remote,
            "device" => CommitSource::Device,
            _ => return None,
        };
        let push = match (push, push_now_ms, mutation_id.as_ref()) {
            (None, None, _) => None,
            (Some(bytes), Some(now_ms), Some(mutation_id)) => {
                let mut input = value::Reader::new(&bytes);
                let record = super::push::Push::decode(&mut input).ok()?;
                input.finish().ok()?;
                Some(CommitPush {
                    mutation_id: mutation_id.clone(),
                    record,
                    now_ms,
                    after_images_commit_ts: false,
                })
            }
            _ => return None,
        };
        let mutation = match (
            mutation_id,
            mutation_name,
            mutation_args,
            mutation_result,
            push.is_some(),
        ) {
            (None, None, None, None, false) | (Some(_), None, None, None, true) => {
                CommitMutation::None
            }
            (Some(mutation_id), Some(name), Some(args), Some(result), _) => {
                CommitMutation::Terminal {
                    call: MutationCall {
                        args,
                        mutation_id,
                        name,
                    },
                    result,
                }
            }
            _ => return None,
        };
        // A device-placement mutation never pushes, and keeps a receipt like any other call a
        // worker may replay; a remote commit is no mutation of this device's.
        let mutates = mutation != CommitMutation::None;
        if (push.is_some() && source != CommitSource::Local)
            || (mutates && source == CommitSource::Remote)
        {
            return None;
        }
        Some(Self {
            source,
            mutation,
            push,
            changes: if include_changes {
                CommitChanges::Include
            } else {
                CommitChanges::Omit
            },
            commit_ts: false,
            mutation_result_commit_ts: false,
        })
    }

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
    /// step the host queues behind the jobs already queued, or 0 for none. The commit already paid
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
}

impl MutationStatus {
    #[must_use]
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Accepted => "accepted",
            Self::Committed => "committed",
            Self::Failed => "failed",
            Self::Rejected => "rejected",
        }
    }

    #[must_use]
    pub(crate) fn decode(value: &str) -> Option<Self> {
        match value {
            "accepted" => Some(Self::Accepted),
            "committed" => Some(Self::Committed),
            "failed" => Some(Self::Failed),
            "rejected" => Some(Self::Rejected),
            _ => None,
        }
    }
}

/// The zero-loss lifecycle of one acknowledged local write — a mutation and the field groups its
/// push envelope carries — decoded from the durable facts that survive a crash. It is the
/// fault-class contract of `docs/content/features/guarantees/+page.md`:
///
/// ```text
///   call ──accept──▶ (memory only) ──commit──▶ Queued ──apply──▶ Committed ──ack──▶ Absent
///                         │                    │ (replayed under replay_id)
///                         └──fail──▶ Failed    └──reject──▶ Rejected ──ack──▶ Absent
///   local-only commit, no push envelope ──────────────────────▶ Committed
/// ```
///
/// Acceptance is not durable: a crash before commit leaves `Absent`, and the caller was never
/// acknowledged. Commit writes rows, the receipt, field groups, and the push envelope in one
/// transaction, so no crash leaves a partial `Queued`. A receipt (status, result or error, and its
/// owner) is kept only for a call a worker may replay under its id, and answers that replay until
/// the worker acknowledges the answer or ends (`ack`, from any state); a call no worker replays
/// keeps none, and reads `Absent` once its envelope settles. A rejecting settlement rewrites the
/// receipt as its closed code in the same transaction that re-roots its rows and marks its field
/// groups `Rejected`.
#[derive(Debug, Clone, PartialEq)]
pub enum Disposition {
    /// No durable trace: never acknowledged here, settled with no receipt kept, or acknowledged by
    /// the worker that could replay it.
    Absent,
    /// The handler failed locally; nothing it wrote committed.
    Failed { error: String },
    /// Committed locally with its push envelope queued. The deployment has not settled it; after
    /// a restart the driver replays the same bytes under `replay_id`.
    Queued { commit_seq: i64, replay_id: String },
    /// Committed locally and no longer queued, with its receipt kept: applied by the deployment, or
    /// never replicated, as a device-placement mutation never is.
    Committed {
        commit_seq: i64,
        result: Option<value::Value>,
    },
    /// Committed locally, then settled without being applied. `error` is the closed
    /// [`crate::Rejection`] as [`crate::Rejection::record`] spells it, an inadmissible append's
    /// refusal included, and `data` the `ConvexError` data its settlement carried; a replay of
    /// the id answers both instead of the local result.
    Rejected {
        commit_seq: i64,
        error: String,
        data: Option<value::Value>,
    },
}

/// A SHA-256 digest, as a record names it.
pub type Digest = value::Digest;
