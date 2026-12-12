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
    pub error: Option<String>,
}

pub const SCHEDULED_JOB_RETENTION_MS: i64 = 7 * 24 * 60 * 60 * 1000;

const LOCAL_FUNCTION_PREFIX: &str = "local/";

impl ScheduledJob {
    #[must_use]
    pub fn local(&self) -> bool {
        self.name.starts_with(LOCAL_FUNCTION_PREFIX)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobCompletion {
    pub job_id: String,
    pub now_ms: i64,
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScheduledState {
    // ast-grep-ignore: no-ing-name -- docs/spec/mutations/scheduler.yaml, Unleased
    Pending,
    InProgress { lease: super::Lease },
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

    pub(crate) fn decode_stored(value: &str, owner: Option<&[u8]>) -> Option<Self> {
        match (Self::decode(value)?, owner) {
            (Self::InProgress { .. }, owner) => Some(Self::InProgress {
                lease: super::Lease::decode(owner)?,
            }),
            (state, None) => Some(state),
            (_, Some(_)) => None,
        }
    }

    #[must_use]
    pub const fn finished(&self) -> bool {
        matches!(self, Self::Complete | Self::Canceled | Self::Failed)
    }

    #[must_use]
    pub fn lease(&self) -> super::Lease {
        match self {
            Self::InProgress { lease } => *lease,
            _ => super::Lease::Free,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Walk<'a> {
    pub created: bool,
    pub order: super::Order,
    pub time: Option<i64>,
    pub id: Option<&'a str>,
    pub inclusive: bool,
    pub limit: usize,
}
