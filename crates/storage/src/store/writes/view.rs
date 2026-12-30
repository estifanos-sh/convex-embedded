//! docs/spec/sync/pages.yaml, Applied, Rejected

use value::{DocId, MutationId, Object, TableId, Time, Value};

use std::ops::ControlFlow;

use crate::error::StorageError;
use crate::keyspace::codec::{Field as _, Record as _};
use crate::keyspace::counts::Count;
use crate::keyspace::writes::{Copy, PendingWrites, UncommittedCalls};
use crate::push::Push;
use crate::store::held::RemoteVerdicts;
use crate::store::{EmbeddedStore, Written};
use crate::types::write::Uncommitted;
use crate::types::{
    Answered, CommitSeq, Facts, Queued, Record, Settled, Unreleased, Unsent, WriteOutcome,
};

#[derive(Clone, Copy)]
pub struct Writes<'a> {
    pub(in crate::store) store: &'a EmbeddedStore,
}

impl Writes<'_> {
    /// docs/spec/sync/pages.yaml, Held
    pub fn answered(self, doc: DocId) -> Result<Option<Object>, StorageError> {
        self.store.snapshot(|txn| txn.writes().answered(doc))
    }

    /// docs/spec/mutations/settlement.yaml, Atomic
    pub fn settle(
        self,
        seq: CommitSeq,
        outcome: WriteOutcome,
        session: Option<&Answered<'_>>,
        now: Time,
    ) -> Result<Settled, StorageError> {
        let now_ms = now.now_ms();
        self.store.read(|txn| {
            let settled = txn.atomic(|| txn.writes().settle(seq, outcome, session, now_ms))?;
            txn.store()
                .observe_commit_results(&settled.released.committed);
            Ok(settled)
        })
    }

    /// docs/spec/sync/reclaim.yaml, Rotate
    pub fn unsettled_through(self, counter: u64) -> Result<bool, StorageError> {
        self.store
            .read(|txn| txn.writes().unsettled_through(counter))
    }

    /// docs/spec/sync/pages.yaml, Applied
    pub fn releasable(self, through: value::Version) -> Result<bool, StorageError> {
        self.store.read(|txn| txn.writes().releasable(through))
    }

    /// docs/spec/runtime/kernel.yaml, Mapped
    pub fn unsettled(self, args: &Value) -> Result<Option<CommitSeq>, StorageError> {
        self.store.snapshot(|txn| txn.writes().unsettled(args))
    }

    /// docs/spec/sync/push.yaml, Serial
    pub fn next(self) -> Result<Option<(CommitSeq, Unreleased)>, StorageError> {
        self.store.read(|txn| txn.writes().next())
    }

    /// docs/spec/mutations/settlement.yaml, Atomic; docs/spec/fields/log.yaml, Settled
    pub fn answer(
        self,
        seq: CommitSeq,
        outcome: WriteOutcome,
        verdicts: &mut dyn RemoteVerdicts,
        session: Option<&Answered<'_>>,
        now: Time,
    ) -> Result<(Settled, Written), StorageError> {
        let now_ms = now.now_ms();
        let mut outcome = Some(outcome);
        self.store.read(|txn| {
            let answered = txn.atomic(|| {
                let outcome = outcome
                    .take()
                    .ok_or_else(|| StorageError::Invariant("a write settled twice".to_owned()))?;
                // docs/spec/mutations/revisions.yaml, Unwritten
                let gone = match &outcome {
                    WriteOutcome::Applied { receipt, .. } => {
                        txn.writes().local_rows(&receipt.gone)?
                    }
                    WriteOutcome::Heard(_) | WriteOutcome::Refused(_) => Vec::new(),
                };
                let names = verdicts.names();
                let written =
                    txn.held_settled(&names, &mut |holds| Ok(verdicts.answer(holds, &gone)?.1))?;
                let settled = txn.writes().settle(seq, outcome, session, now_ms)?;
                Ok((settled, written))
            })?;
            txn.store()
                .observe_commit_results(&answered.0.released.committed);
            Ok(answered)
        })
    }

    /// docs/spec/sync/push.yaml, Sent
    pub fn facts(self, record: &Record) -> Result<Facts, StorageError> {
        self.store.read(|txn| {
            let named = |docs: &[DocId]| {
                docs.iter()
                    .map(|&doc| txn.writes().names(doc))
                    .collect::<Result<Vec<_>, StorageError>>()
            };
            Ok(Facts {
                reads: named(&record.reads)?,
                shown: named(&record.shown)?,
                frames: txn.queued_frames(&record.push.mutation_id)?,
            })
        })
    }

    pub fn names(self, doc: DocId) -> Result<(String, String), StorageError> {
        self.store.read(|txn| txn.writes().names(doc))
    }

    /// docs/spec/queries.yaml, Shown
    pub fn unsent(self) -> Result<Unsent, StorageError> {
        self.store.read(|txn| {
            Ok(Unsent {
                first: txn.writes().first()?,
                through: txn.commit_seq_high()?.cast_unsigned(),
            })
        })
    }

    /// docs/spec/sync/status.yaml, Idle
    pub fn owed(self) -> Result<(usize, usize), StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver.keys(&mut |keys| {
                Ok((
                    keys.count_read(&identity, Count::Envelopes)?,
                    keys.count_read(&identity, Count::Uploads)?,
                ))
            })
        })
    }

    /// docs/spec/storage/durability.md, Sent
    pub fn last(self) -> Result<Option<CommitSeq>, StorageError> {
        self.store.read(|txn| {
            txn.writes().keys(&mut |keys, partition| {
                let mut last = None;
                keys.each::<PendingWrites, CommitSeq>(&|key| partition.put(key), &mut |seq, _| {
                    last = Some(seq);
                    Ok(ControlFlow::Continue(()))
                })?;
                Ok(last)
            })
        })
    }

    /// docs/spec/sync/push.yaml, Serial
    pub fn after(
        self,
        after: Option<CommitSeq>,
    ) -> Result<Option<(CommitSeq, Box<Record>)>, StorageError> {
        self.store.read(|txn| txn.writes().after(after))
    }

    pub fn seq(self, mutation_id: &str) -> Result<Option<CommitSeq>, StorageError> {
        self.store
            .read(|txn| Ok(txn.writes().queued(mutation_id)?.map(|(seq, _)| seq)))
    }

    /// docs/spec/storage/lsm.yaml, Versioned, Transacted; docs/spec/sync/auth/partitions.yaml, Clear
    pub fn version(self) -> Result<([u8; 16], u64), StorageError> {
        let owner = self
            .store
            .read(|txn| Ok::<_, StorageError>(txn.store().owner()))?;
        Ok((owner, self.store.driver.commits()?))
    }

    /// docs/spec/patterns.yaml, Readable
    pub fn inflight(self) -> Result<Queued, StorageError> {
        self.store.read(|txn| txn.writes().inflight())
    }

    /// docs/spec/sync/keys.yaml, Resealed
    pub fn resealing(self, mutation_id: &str) -> Result<Option<Push>, StorageError> {
        self.store.read(|txn| txn.queued_push(mutation_id))
    }

    /// docs/spec/sync/keys.yaml, Resealed
    pub fn resealed(
        self,
        mutation_id: &str,
        swaps: &[(Vec<u8>, Vec<u8>)],
    ) -> Result<(), StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.writes().resealed(mutation_id, swaps)))
    }

    /// docs/spec/sync/pages.yaml, Applied; docs/spec/sync/keys.yaml, Removed
    pub fn base(self, table: &str, id: &str) -> Result<Option<Object>, StorageError> {
        self.store.read(|txn| {
            let writes = txn.writes();
            let doc = writes.doc(table, id)?;
            match writes.advanced(doc)? {
                Some(row) => Ok(Some(row)),
                None => writes.held(doc),
            }
        })
    }

    /// docs/spec/queries.yaml, Offline
    pub fn sent(self, table: &str, id: &str) -> Result<Option<Object>, StorageError> {
        self.store.read(|txn| {
            let writes = txn.writes();
            writes.answered(writes.doc(table, id)?)
        })
    }

    /// docs/spec/sync/pages.yaml, Applied
    pub fn applied(self, doc: DocId) -> Result<bool, StorageError> {
        self.store.read(|txn| txn.writes().applied(doc))
    }

    /// docs/spec/queries.yaml, Proved
    pub fn unreleased(self, table: TableId) -> Result<bool, StorageError> {
        self.store
            .read(|txn| txn.writes().unreleased(&txn.table_name(table)?))
    }

    /// docs/spec/sync/hosted.yaml, Logs
    pub fn author(self, mutation_id: &str) -> Result<Option<String>, StorageError> {
        self.store.read(|txn| {
            Ok(txn
                .writes()
                .queued(mutation_id)?
                .and_then(|(_, record)| record.author))
        })
    }

    /// docs/spec/fields/log.yaml, Collected
    pub fn gone(self, table: &str, id: &str) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            let writes = txn.writes();
            let doc = writes.doc(table, id)?;
            Ok(matches!(writes.copy(doc)?, Some(Copy::Gone { .. })))
        })
    }

    /// docs/spec/mutations/online.yaml, Barrier
    pub fn barrier(self) -> Result<Option<i64>, StorageError> {
        self.store.read(|txn| {
            txn.writes().keys(&mut |keys, partition| {
                let mut barrier: Option<i64> = None;
                keys.each::<UncommittedCalls, MutationId>(
                    &|key| partition.put(key),
                    &mut |_, bytes| {
                        if let Uncommitted::Forwarded { barrier: held, .. } =
                            Uncommitted::decode(bytes)?
                        {
                            barrier = Some(barrier.map_or(held, |least| least.min(held)));
                        }
                        Ok(ControlFlow::Continue(()))
                    },
                )?;
                Ok(barrier)
            })
        })
    }
}
