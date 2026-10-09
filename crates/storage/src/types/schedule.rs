#[cfg(feature = "testkit")]
use serde::{de, Deserialize, Deserializer};

/// A scheduled local runtime job.
///
/// A running job names the store instance that leased it: no later lease takes it while that
/// instance holds the store, and any later instance takes it, since the one that leased it ended
/// before it could complete, fail or cancel the job.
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
}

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

#[cfg(feature = "testkit")]
impl<'de> Deserialize<'de> for ScheduledJob {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[cfg_attr(feature = "testkit", derive(Deserialize))]
        #[cfg_attr(feature = "testkit", serde(rename_all = "camelCase"))]
        struct Wire {
            job_id: String,
            kind: String,
            name: String,
            args: serde_json::Value,
            due_time: i64,
            state: String,
            created_time: i64,
            updated_time: i64,
        }

        let wire = Wire::deserialize(deserializer)?;
        let state = ScheduledState::decode(&wire.state)
            .ok_or_else(|| de::Error::custom(format!("invalid schedule state {}", wire.state)))?;
        let kind = ScheduledFunctionKind::decode(&wire.kind)
            .ok_or_else(|| de::Error::custom(format!("invalid schedule kind {}", wire.kind)))?;
        Ok(ScheduledJob {
            job_id: wire.job_id,
            kind,
            name: wire.name,
            args: crate::json::decode_pending(wire.args).map_err(de::Error::custom)?,
            due_time: wire.due_time,
            state,
            created_time: wire.created_time,
            updated_time: wire.updated_time,
        })
    }
}

/// The scheduled job a commit completes: the job whose mutation the commit's batch is, completed
/// at `now_ms` in the same transaction, so a crash leaves the job either unrun or complete.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "testkit", derive(Deserialize))]
#[cfg_attr(feature = "testkit", serde(rename_all = "camelCase"))]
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
    Pending,
    /// Leased by the store instance `owner` names; a job written running by no lease (`None`) is
    /// owned by no instance that holds the store.
    Running {
        owner: Option<[u8; 16]>,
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
    pub(crate) const RUNNING: &'static str = "running";

    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => Self::PENDING,
            Self::Running { .. } => Self::RUNNING,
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
            Self::RUNNING => Some(Self::Running { owner: None }),
            Self::COMPLETE => Some(Self::Complete),
            Self::CANCELED => Some(Self::Canceled),
            Self::FAILED => Some(Self::Failed),
            _ => None,
        }
    }

    /// The state as the store keeps it: its name, and a running job's owner.
    pub(crate) fn decode_stored(value: &str, owner: Option<&[u8]>) -> Option<Self> {
        match (Self::decode(value)?, owner) {
            (Self::Running { .. }, owner) => Some(Self::Running {
                owner: owner.map(<[u8; 16]>::try_from).transpose().ok()?,
            }),
            (state, None) => Some(state),
            (_, Some(_)) => None,
        }
    }

    /// The store instance a running job is leased to.
    #[must_use]
    pub fn owner(&self) -> Option<[u8; 16]> {
        match self {
            Self::Running { owner } => *owner,
            _ => None,
        }
    }
}
