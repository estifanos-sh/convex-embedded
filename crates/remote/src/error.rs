use thiserror::Error;

#[derive(Debug, Error)]
pub enum RemoteError {
    #[error("remote auth failed: {0}")]
    Auth(String),
    #[error("remote command channel closed")]
    Closed,
    #[error("remote command failed: {0}")]
    Command(String),
    #[error("remote deployment mismatch: {0}")]
    DeploymentMismatch(String),
    /// The resident actor ended with this error or panic while the caller's command was queued.
    #[error("remote actor exited: {}", .0.message)]
    Exited(crate::RemoteExit),
    #[error("invalid remote config: {0}")]
    InvalidConfig(String),
    #[error("remote task failed: {0}")]
    Join(String),
    #[error("remote checkpoint manifest became stale")]
    StaleCheckpoint,
    #[error("Convex protocol error: {0}")]
    Protocol(String),
    #[error("storage error: {0}")]
    Storage(#[from] storage::StorageError),
    #[error("transport error: {0}")]
    Transport(String),
}

impl RemoteError {
    /// Every refusal the driver authors is built here, out of line, so a call site passes a
    /// pointer and a length rather than inlining the allocation and copy.
    #[cold]
    #[inline(never)]
    pub(crate) fn protocol(message: &str) -> Self {
        Self::Protocol(message.to_owned())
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
            Self::DeploymentMismatch(_) => "EMBEDDED_PROTOCOL_MISMATCH",
            Self::Closed => "EMBEDDED_CLOSED",
            Self::Exited(exit) => exit.code,
            _ => "EMBEDDED_REPLICATION",
        }
    }

    /// The single-line form carried on [`crate::TickEvent::Diagnostic`], the pull lane's
    /// equivalent of [`crate::RemoteMutationCause::describe`].
    ///
    /// The `Storage` arm renders the inner [`storage::StorageError`] rather than `self`: this
    /// type's own `Display` prefixes `storage error: `, which would sit between the registered
    /// code and the text the device parses.
    ///
    /// The message is bounded like a mutation cause. A pull failure is not always driver-authored:
    /// `function_result_error(WIRE_ENDPOINT_PULL, …)` interpolates a hosted `ConvexError`'s message
    /// and data into [`Self::Protocol`], so untrusted application text of any length can reach
    /// this lane exactly as it can reach [`crate::TickEvent::PushError`].
    #[must_use]
    pub fn describe(&self) -> String {
        let message = match self {
            Self::Storage(error) => error.to_string(),
            other => other.to_string(),
        };
        format!("{}: {}", self.code(), crate::tick::bounded_cause(&message))
    }
}

/// How a driver ended: the registered code and the message of the error it returned or the panic
/// it raised, which every call after the end answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteExit {
    pub code: &'static str,
    pub message: String,
}

impl RemoteExit {
    /// A panic that ended the driver, with where it was raised when the hook saw it.
    #[must_use]
    pub fn panic(payload: &(dyn std::any::Any + Send), location: Option<String>) -> Self {
        let reason = storage::panic_message(payload).unwrap_or("non-string panic payload");
        let location = location.map_or_default(|at| format!(" at {at}"));
        Self {
            code: "EMBEDDED_REPLICATION",
            message: format!("remote actor panicked: {reason}{location}"),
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
        }
    }
}
