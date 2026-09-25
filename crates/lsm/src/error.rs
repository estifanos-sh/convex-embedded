use thiserror::Error as ThisError;

#[derive(Debug, ThisError, Clone, PartialEq, Eq)]
pub enum Error {
    #[error("file {file}: {detail}")]
    Io { file: String, detail: String },
    #[error("{what} is corrupt: {detail}")]
    Corrupt { what: &'static str, detail: String },
    /// A durable sync failed: what it covered may or may not be durable.
    #[error("a durable sync failed; what it covered is indeterminate")]
    Indeterminate,
    /// A durable sync failed on this instance earlier; the owner reopens the same files.
    #[error("the engine ended after a failed durable sync")]
    Ended,
}

impl Error {
    pub(crate) fn corrupt(what: &'static str, detail: impl Into<String>) -> Self {
        Self::Corrupt {
            what,
            detail: detail.into(),
        }
    }
}
