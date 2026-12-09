/// A scheduled local runtime job.
///
/// A running job is held under the `Lease` of the stay that took it: no later lease takes it
/// while that stay lasts, and any later one does, since the stay that took it ended before it
/// could complete, fail or cancel the job.
#[derive(Debug, Clone, PartialEq)]
pub struct ScheduledJob {
    pub job_id: String,
    pub kind: ScheduledFunctionKind,
    pub name: String,
    pub args: value::Value,
    pub due_time: i64,
    pub state: ScheduledState,
    pub created_time: i64,
    pub updated_time: i64,
    /// A failed job's error, as Convex's `_scheduled_functions` reports it.
    pub error: Option<String>,
}

/// How long Convex keeps a finished job (`SCHEDULED_JOB_RETENTION`, one week, in
/// `convex-backend/crates/common/src/knobs.rs`): from the time it succeeded, failed or was
/// canceled.
pub const SCHEDULED_JOB_RETENTION_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// The namespace of the device-only functions, as the runtime names them (`LOCAL_FUNCTION_PREFIX`
/// in `runtime/registry.ts`).
const LOCAL_FUNCTION_PREFIX: &str = "local/";

impl ScheduledJob {
    /// Whether the job runs a device-only function: the device runs it whether or not it
    /// replicates, while every other job belongs to the deployment once the device replicates.
    #[must_use]
    pub fn local(&self) -> bool {
        self.name.starts_with(LOCAL_FUNCTION_PREFIX)
    }
}

/// The scheduled job a commit completes: the job whose mutation the commit's batch is, completed
/// at `now_ms` in the same transaction, so a crash leaves the job either unrun or complete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobCompletion {
    pub job_id: String,
    pub now_ms: i64,
}

/// Convex function kind supported by the local scheduler.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScheduledFunctionKind {
    Mutation,
    Action,
}

impl ScheduledFunctionKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mutation => "mutation",
            Self::Action => "action",
        }
    }

    #[must_use]
    pub fn decode(value: &str) -> Option<Self> {
        match value {
            "mutation" => Some(Self::Mutation),
            "action" => Some(Self::Action),
            _ => None,
        }
    }
}

/// Scheduled job lifecycle state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScheduledState {
    // ast-grep-ignore: no-ing-name -- Convex's `_scheduled_functions` state spells it "pending".
    Pending,
    /// Running under `lease`; a job written running by no lease is held by no stay.
    InProgress {
        lease: super::Lease,
    },
    Complete,
    Canceled,
    Failed,
}

impl ScheduledState {
    pub(crate) const CANCELED: &'static str = "canceled";
    pub(crate) const COMPLETE: &'static str = "complete";
    pub(crate) const FAILED: &'static str = "failed";
    pub(crate) const PENDING: &'static str = "pending";
    pub(crate) const IN_PROGRESS: &'static str = "inProgress";

    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => Self::PENDING,
            Self::InProgress { .. } => Self::IN_PROGRESS,
            Self::Complete => Self::COMPLETE,
            Self::Canceled => Self::CANCELED,
            Self::Failed => Self::FAILED,
        }
    }

    /// The state `value` names; a running one is owned by no store instance.
    #[must_use]
    pub fn decode(value: &str) -> Option<Self> {
        match value {
            Self::PENDING => Some(Self::Pending),
            Self::IN_PROGRESS => Some(Self::InProgress {
                lease: super::Lease::Free,
            }),
            Self::COMPLETE => Some(Self::Complete),
            Self::CANCELED => Some(Self::Canceled),
            Self::FAILED => Some(Self::Failed),
            _ => None,
        }
    }

    /// The state as the store keeps it: its name, and a running job's owner.
    pub(crate) fn decode_stored(value: &str, owner: Option<&[u8]>) -> Option<Self> {
        match (Self::decode(value)?, owner) {
            (Self::InProgress { .. }, owner) => Some(Self::InProgress {
                lease: super::Lease::decode(owner)?,
            }),
            (state, None) => Some(state),
            (_, Some(_)) => None,
        }
    }

    /// Whether the job ended: succeeded, failed or was canceled.
    #[must_use]
    pub const fn finished(&self) -> bool {
        matches!(self, Self::Complete | Self::Canceled | Self::Failed)
    }

    /// The lease a running job is held under.
    #[must_use]
    pub fn lease(&self) -> super::Lease {
        match self {
            Self::InProgress { lease } => *lease,
            _ => super::Lease::Free,
        }
    }
}

/// One page of the jobs or files the device holds, read by creation time (`created`) or by id,
/// in `order` and strictly past `time` and `id`, or at or past them with `inclusive`. By creation
/// time, a `time` with no `id` names every entry created then; by id, `time` is ignored.
#[derive(Debug, Clone)]
pub struct Walk<'a> {
    pub created: bool,
    pub order: super::Order,
    pub time: Option<i64>,
    pub id: Option<&'a str>,
    pub inclusive: bool,
    pub limit: usize,
}
