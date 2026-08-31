//! Oplog-only Loro compaction for the Convex worker.

use std::sync::Arc;
use std::{error::Error, fmt};

use crate::{
    encoding::{
        apply_decoded_changes_to_oplog, decode_oplog_changes, export_fast_updates_in_range,
        parse_header_and_body,
    },
    sync::AtomicUsize,
    OpLog, VersionVector,
};

/// A decoded Loro blob could not be merged into the compactor oplog.
#[derive(Debug, PartialEq, Eq)]
pub enum CompactorError {
    /// The input is not a valid, supported Loro snapshot or update.
    InvalidLoro(Box<str>),
    /// The update references operations that have not been imported.
    MissingHistory,
    /// The encoded update would exceed the caller's output limit.
    OutputTooLarge,
}

impl fmt::Display for CompactorError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidLoro(message) => formatter.write_str(message),
            Self::MissingHistory => {
                formatter.write_str("Loro update depends on unavailable history")
            }
            Self::OutputTooLarge => {
                formatter.write_str("Loro compacted snapshot exceeds output limit")
            }
        }
    }
}

impl Error for CompactorError {}

/// A Loro oplog that decodes checkpoints and updates without materializing document state.
#[derive(Debug)]
pub struct Compactor {
    oplog: OpLog,
}

impl Compactor {
    /// Create an empty compactor.
    #[must_use]
    pub fn new() -> Self {
        Self {
            oplog: OpLog::new(Arc::new(AtomicUsize::new(0))),
        }
    }

    /// Decode one complete Loro snapshot or update into the oplog.
    pub fn decode(&mut self, bytes: &[u8]) -> Result<(), CompactorError> {
        let parsed = parse_header_and_body(bytes, true).map_err(display_error)?;
        self.oplog.begin_import_rollback();
        let result = (|| {
            let changes = decode_oplog_changes(&mut self.oplog, parsed).map_err(display_error)?;
            let applied = apply_decoded_changes_to_oplog(&mut self.oplog, changes);
            if applied.has_deps_before_shallow_root || applied.status.pending.is_some() {
                return Err(CompactorError::MissingHistory);
            }

            Ok(())
        })();

        match result {
            Ok(()) => self.oplog.commit_import_rollback(),
            Err(_) => self.oplog.rollback_import(),
        }
        result
    }

    /// Decode one causal span against this oplog's history and return the author peers of the
    /// operations it contributes.
    ///
    /// A span read in isolation resolves only when every operation it names travels with it, which
    /// is true of an editing session's first update and of nothing after it. Resolving against the
    /// history already decoded here is therefore the only reading that admits a real document's
    /// second write. The decode is rolled back before returning, because the caller must decide
    /// whether the span is admissible before it becomes part of the log.
    pub fn contributed_peers(
        &mut self,
        bytes: &[u8],
    ) -> Result<std::collections::BTreeSet<u64>, CompactorError> {
        let parsed = parse_header_and_body(bytes, true).map_err(display_error)?;
        let before = self.oplog.vv().clone();
        self.oplog.begin_import_rollback();
        let result = (|| {
            let changes = decode_oplog_changes(&mut self.oplog, parsed).map_err(display_error)?;
            let applied = apply_decoded_changes_to_oplog(&mut self.oplog, changes);
            if applied.has_deps_before_shallow_root || applied.status.pending.is_some() {
                return Err(CompactorError::MissingHistory);
            }

            Ok(self
                .oplog
                .vv()
                .sub_iter(&before)
                .map(|span| span.peer)
                .collect())
        })();
        self.oplog.rollback_import();
        result
    }

    /// Encode the complete oplog as a history-preserving Loro update within `max_len` bytes.
    pub fn encode_bounded(&self, max_len: usize) -> Result<Vec<u8>, CompactorError> {
        let spans = self
            .oplog
            .vv()
            .sub_iter(&VersionVector::default())
            .collect::<Vec<_>>();
        export_fast_updates_in_range(&self.oplog, &spans, max_len)
            .map_err(|_| CompactorError::OutputTooLarge)
    }
}

fn display_error(error: impl std::fmt::Display) -> CompactorError {
    CompactorError::InvalidLoro(error.to_string().into_boxed_str())
}

impl Default for Compactor {
    fn default() -> Self {
        Self::new()
    }
}
