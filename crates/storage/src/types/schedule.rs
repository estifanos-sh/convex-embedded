use crate::row::Row;
use crate::StorageError;
use serde::{de, Deserialize, Deserializer};

/// A scheduled local runtime job.
///
/// Running jobs carry `lease_until`; another runtime may reclaim and re-run them after the lease
/// expires if the prior owner crashed before completing/failing/canceling the job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledJob {
    pub job_id: String,
    pub kind: ScheduledFunctionKind,
    pub name: String,
    pub args: String,
    pub due_time: i64,
    pub state: ScheduledState,
    pub created_time: i64,
    pub updated_time: i64,
}

impl ScheduledJob {
    pub(crate) fn decode(row: Row<'_>) -> Result<Self, StorageError> {
        let kind_text = row.text(1)?;
        let kind = ScheduledFunctionKind::decode(&kind_text).ok_or(StorageError::Decode {
            expected: "scheduled function kind",
            index: 1,
            got: kind_text,
        })?;
        let state_text = row.text(5)?;
        let lease_until = row.optional_int(6)?;
        let state =
            ScheduledState::decode(&state_text, lease_until).ok_or(StorageError::Decode {
                expected: "scheduled job state",
                index: 5,
                got: state_text,
            })?;
        Ok(Self {
            job_id: row.text(0)?,
            kind,
            name: row.text(2)?,
            args: row.text(3)?,
            due_time: row.int(4)?,
            state,
            created_time: row.int(7)?,
            updated_time: row.int(8)?,
        })
    }
}

impl<'de> Deserialize<'de> for ScheduledJob {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Wire {
            job_id: String,
            kind: String,
            name: String,
            args: String,
            due_time: i64,
            state: String,
            lease_until: Option<i64>,
            created_time: i64,
            updated_time: i64,
        }

        let wire = Wire::deserialize(deserializer)?;
        let state = ScheduledState::decode(&wire.state, wire.lease_until)
            .ok_or_else(|| de::Error::custom(format!("invalid schedule state {}", wire.state)))?;
        let kind = ScheduledFunctionKind::decode(&wire.kind)
            .ok_or_else(|| de::Error::custom(format!("invalid schedule kind {}", wire.kind)))?;
        Ok(ScheduledJob {
            job_id: wire.job_id,
            kind,
            name: wire.name,
            args: wire.args,
            due_time: wire.due_time,
            state,
            created_time: wire.created_time,
            updated_time: wire.updated_time,
        })
    }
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
    Running { lease_until: i64 },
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

    #[must_use]
    pub fn decode(value: &str, lease_until: Option<i64>) -> Option<Self> {
        match (value, lease_until) {
            (Self::PENDING, None) => Some(Self::Pending),
            (Self::RUNNING, Some(lease_until)) => Some(Self::Running { lease_until }),
            (Self::COMPLETE, None) => Some(Self::Complete),
            (Self::CANCELED, None) => Some(Self::Canceled),
            (Self::FAILED, None) => Some(Self::Failed),
            _ => None,
        }
    }

    #[must_use]
    pub fn lease_until(&self) -> Option<i64> {
        match self {
            Self::Running { lease_until } => Some(*lease_until),
            _ => None,
        }
    }
}
