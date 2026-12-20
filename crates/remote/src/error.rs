use thiserror::Error;

#[derive(Debug, Error)]
pub enum RemoteError {
    #[error("remote auth failed: {0}")]
    Auth(String),
    #[error("remote command channel closed")]
    Closed,
    #[error("remote command failed: {0}")]
    Command(String),
    /// docs/spec/errors/codes.yaml, Mismatch; docs/spec/sync/link.yaml, Failed
    #[error("remote deployment mismatch: {message}")]
    DeploymentMismatch {
        message: String,
        data: Option<Box<value::Value>>,
        said: Said,
    },
    /// docs/spec/sync/link.yaml, Failed
    #[error("remote deployment mismatch: {0}")]
    Foreign(String),
    /// docs/spec/sync/link.yaml, Failed
    #[error("remote driver exited: {}", .0.message)]
    Exited(crate::RemoteExit),
    #[error("invalid remote config: {0}")]
    InvalidConfig(String),
    /// docs/spec/sync/link.yaml, Failed
    #[error("{0}")]
    Offline(String),
    #[error("Convex protocol error: {0}")]
    Protocol(String),
    /// docs/spec/sync/link.yaml, Failed; docs/spec/sync/replication.yaml, Terminal
    #[error("remote driver fault: {0}")]
    Fault(String),
    /// docs/spec/sync/reset.md, Epoch; docs/engineering/lexicon.yaml, Epochs
    #[error("the deployment's embedded state was reset under this store")]
    Epoch,
    #[error("storage error: {0}")]
    Storage(#[from] storage::StorageError),
    #[error("transport error: {0}")]
    Transport(String),
}

/// docs/spec/sync/link.yaml, Failed
impl From<RemoteError> for storage::StorageError {
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn from(error: RemoteError) -> Self {
        match error {
            RemoteError::Storage(inner) => inner,
            RemoteError::Closed => Self::Closed,
            other => Self::Invariant(other.to_string()),
        }
    }
}

impl RemoteError {
    /// docs/spec/sync/link.yaml, Failed
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn protocol(message: &str) -> Self {
        Self::Protocol(message.to_owned())
    }

    /// docs/spec/sync/link.yaml, Failed
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) const fn mismatch(message: String, said: Said) -> Self {
        Self::DeploymentMismatch {
            message,
            data: None,
            said,
        }
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) const fn foreign(message: String) -> Self {
        Self::Foreign(message)
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) const fn fault(message: String) -> Self {
        Self::Fault(message)
    }

    /// docs/spec/sync/link.yaml, Failed
    #[must_use]
    pub fn data(&self) -> Option<&value::Value> {
        match self {
            Self::DeploymentMismatch { data, .. } => data.as_deref(),
            _ => None,
        }
    }

    /// docs/spec/sync/link.yaml, Failed
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            // docs/spec/storage/end.md, Failed
            Self::Storage(storage::StorageError::Decode { .. }) => "EMBEDDED_REPLICATION",
            Self::Storage(error) => error.code(),
            Self::DeploymentMismatch { .. } | Self::Foreign(_) => "EMBEDDED_PROTOCOL_MISMATCH",
            Self::Closed => "EMBEDDED_CLOSED",
            Self::Offline(_) => "EMBEDDED_OFFLINE",
            Self::Exited(exit) => exit.code,
            Self::Fault(_) => "EMBEDDED_INVARIANT",
            _ => "EMBEDDED_REPLICATION",
        }
    }

    /// docs/spec/sync/link.yaml, Failed
    #[must_use]
    pub fn cause(&self) -> crate::RemoteMutationCause {
        crate::RemoteMutationCause::new(Some(self.code()), &self.message())
    }

    /// docs/spec/sync/link.yaml, Failed
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::Storage(error) => error.message(),
            other => other.to_string(),
        }
    }
}

/// docs/spec/sync/link.yaml, Failed
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteExit {
    pub code: &'static str,
    pub message: String,
    pub ending: Halt,
}

/// docs/spec/sync/replication.yaml, Terminal
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Halt {
    Transient,
    Terminal,
    Reset,
    /// docs/spec/sync/replication.yaml, Mismatch
    Mismatch(Said),
}

/// docs/spec/sync/upgrade.yaml, Behind
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Behind {
    Device,
    Deployment,
    Neither,
}

/// docs/spec/sync/upgrade.yaml, Behind
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Said {
    Envelope(Behind),
    Refusal,
}

impl Halt {
    #[must_use]
    pub fn of(error: &RemoteError) -> Self {
        match error {
            RemoteError::Epoch => Self::Reset,
            RemoteError::DeploymentMismatch { said, .. } => Self::Mismatch(*said),
            RemoteError::Exited(exit) => exit.ending,
            RemoteError::Transport(_)
            | RemoteError::Auth(_)
            | RemoteError::Closed
            | RemoteError::Offline(_)
            | RemoteError::Storage(
                storage::StorageError::Ended
                | storage::StorageError::Closed
                | storage::StorageError::CommitIndeterminate(_),
            ) => Self::Transient,
            RemoteError::Storage(_)
            | RemoteError::Command(_)
            | RemoteError::Foreign(_)
            | RemoteError::InvalidConfig(_)
            | RemoteError::Protocol(_)
            | RemoteError::Fault(_) => Self::Terminal,
        }
    }
}

impl RemoteExit {
    /// docs/spec/sync/link.yaml, Failed
    #[must_use]
    pub fn panic(payload: &(dyn std::any::Any + Send), location: Option<String>) -> Self {
        let reason = storage::panic_message(payload).unwrap_or("non-string panic payload");
        let location = location.map_or_default(|at| format!(" at {at}"));
        Self {
            code: "EMBEDDED_REPLICATION",
            message: format!("remote driver panicked: {reason}{location}"),
            ending: Halt::Terminal,
        }
    }
}

impl From<&RemoteError> for RemoteExit {
    fn from(error: &RemoteError) -> Self {
        Self {
            code: error.code(),
            message: match error {
                RemoteError::Exited(exit) => exit.message.clone(),
                other => other.to_string(),
            },
            ending: Halt::of(error),
        }
    }
}
