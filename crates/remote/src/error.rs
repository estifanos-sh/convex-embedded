use thiserror::Error;

#[derive(Debug, Error)]
pub enum RemoteError {
    #[error("remote auth failed: {0}")]
    Auth(String),
    #[error("remote command channel closed")]
    Closed,
    #[error("remote command failed: {0}")]
    Command(String),
    /// The deployment speaks another wire contract than this build: the message, and the data the
    /// refusal carries, `expected` naming the deployment's contracts and `received` the device's.
    #[error("remote deployment mismatch: {message}")]
    DeploymentMismatch {
        message: String,
        data: Option<Box<value::Value>>,
    },
    /// The store's records are another contract's, deployment's or replica's: no deploy changes it.
    #[error("remote deployment mismatch: {0}")]
    Foreign(String),
    /// The resident driver ended with this error or panic while the caller's command was queued.
    #[error("remote driver exited: {}", .0.message)]
    Exited(crate::RemoteExit),
    #[error("invalid remote config: {0}")]
    InvalidConfig(String),
    /// Work that needs the deployment while the session cannot reach it.
    #[error("{0}")]
    Offline(String),
    #[error("Convex protocol error: {0}")]
    Protocol(String),
    /// The deployment's state is of another epoch than the store replicated: a reset ran under it
    /// (docs/spec/sync/reset.md, Epoch). The core empties the store and opens it afresh.
    #[error("the deployment's embedded state was reset under this store")]
    Epoch,
    #[error("storage error: {0}")]
    Storage(#[from] storage::StorageError),
    #[error("transport error: {0}")]
    Transport(String),
}

/// A driver failure raised inside a store job keeps its own kind: a store failure passes through
/// whole, so its code and transience survive, and any other is an invariant of the driver.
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
    /// Every refusal the driver authors is built here, out of line, so a call site passes a
    /// pointer and a length rather than inlining the allocation and copy.
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn protocol(message: &str) -> Self {
        Self::Protocol(message.to_owned())
    }

    /// The deployment answered another wire contract, with no data of its refusal to carry.
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) const fn mismatch(message: String) -> Self {
        Self::DeploymentMismatch {
            message,
            data: None,
        }
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) const fn foreign(message: String) -> Self {
        Self::Foreign(message)
    }

    /// The data a refusal carried, for the failure the application reads it from.
    #[must_use]
    pub fn data(&self) -> Option<&value::Value> {
        match self {
            Self::DeploymentMismatch { data, .. } => data.as_deref(),
            _ => None,
        }
    }

    /// Whether retrying the failed operation may succeed. Network failures and temporary local
    /// storage contention/resource failures are transient; invalid protocol data, configuration,
    /// corruption, and lifecycle errors are permanent.
    #[must_use]
    pub fn is_transient(&self) -> bool {
        matches!(self, RemoteError::Transport(_))
            || matches!(self, RemoteError::Storage(error) if error.is_transient())
    }

    /// Stable cross-binding category for the lane this failure is reported on.
    ///
    /// A narrower registered code always wins where the failure carries one, so a storage failure
    /// reports the store's own code and only a failure with no narrower category settles under the
    /// `EMBEDDED_REPLICATION` residual. The two named arms are the inverse of
    /// `function_result_error`, which builds exactly those variants from exactly those codes.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Storage(error) => error.code(),
            Self::DeploymentMismatch { .. } | Self::Foreign(_) => "EMBEDDED_PROTOCOL_MISMATCH",
            Self::Closed => "EMBEDDED_CLOSED",
            Self::Offline(_) => "EMBEDDED_OFFLINE",
            Self::Exited(exit) => exit.code,
            _ => "EMBEDDED_REPLICATION",
        }
    }

    /// The failure as a bounded cause: its registered code, and the message of the inner
    /// [`storage::StorageError`] for the `Storage` arm, whose own `Display` prefixes
    /// `storage error: `.
    ///
    /// The message is bounded like a mutation cause. A pull failure is not always driver-authored:
    /// `function_result_error(WIRE_ENDPOINT_PULL, …)` interpolates a hosted `ConvexError`'s message
    /// and data into [`Self::Protocol`], so untrusted application text of any length can reach
    /// this lane exactly as it can reach [`crate::TickEvent::PushError`].
    #[must_use]
    pub fn cause(&self) -> crate::RemoteMutationCause {
        crate::RemoteMutationCause::new(Some(self.code()), &self.message())
    }

    /// The failure's words: the inner error's for the `Storage` arm.
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::Storage(error) => error.message(),
            other => other.to_string(),
        }
    }
}

/// How a driver ended: the registered code and the message of the error it returned or the panic
/// it raised, which every call after the end answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteExit {
    pub code: &'static str,
    pub message: String,
    pub ending: Ending,
}

/// docs/spec/sync/replication.yaml, Terminal
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    Transient,
    Terminal,
    Reset,
    /// docs/spec/sync/replication.yaml, Mismatch
    Mismatch,
}

impl Ending {
    #[must_use]
    pub fn of(error: &RemoteError) -> Self {
        match error {
            RemoteError::Epoch => Self::Reset,
            RemoteError::DeploymentMismatch { .. } => Self::Mismatch,
            RemoteError::Exited(exit) => exit.ending,
            RemoteError::Transport(_)
            | RemoteError::Auth(_)
            | RemoteError::Closed
            | RemoteError::Offline(_) => Self::Transient,
            RemoteError::Storage(error)
                if error.is_transient()
                    || matches!(
                        error,
                        storage::StorageError::Ended
                            | storage::StorageError::Closed
                            | storage::StorageError::CommitIndeterminate(_)
                    ) =>
            {
                Self::Transient
            }
            RemoteError::Storage(_)
            | RemoteError::Command(_)
            | RemoteError::Foreign(_)
            | RemoteError::InvalidConfig(_)
            | RemoteError::Protocol(_) => Self::Terminal,
        }
    }
}

impl RemoteExit {
    /// A panic that ended the driver, with where it was raised when the hook saw it.
    #[must_use]
    pub fn panic(payload: &(dyn std::any::Any + Send), location: Option<String>) -> Self {
        let reason = storage::panic_message(payload).unwrap_or("non-string panic payload");
        let location = location.map_or_default(|at| format!(" at {at}"));
        Self {
            code: "EMBEDDED_REPLICATION",
            message: format!("remote driver panicked: {reason}{location}"),
            ending: Ending::Terminal,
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
            ending: Ending::of(error),
        }
    }
}
