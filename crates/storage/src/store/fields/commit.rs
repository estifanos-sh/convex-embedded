//! docs/spec/fields/ids.yaml, Prefix

use sequence::{Kind, SAFE};

use super::writer::Minted;
use crate::error::StorageError;
use crate::store::Txn;
use crate::types::Claim;

#[cold]
#[optimize(size)]
#[inline(never)]
fn unclaimed() -> StorageError {
    StorageError::Invariant("a call's claim lays a clock below zero".to_owned())
}

/// docs/spec/runtime/limits/fields.yaml, Counter
#[cold]
#[optimize(size)]
#[inline(never)]
fn exhausted() -> StorageError {
    StorageError::Inadmissible(
        crate::types::Refusal::LimitExceeded,
        "a record whose counter or clock passes 2^53 - 1".to_owned(),
    )
}

impl Txn<'_> {
    pub(crate) fn fields_kind(&self, table: &str, field: &str) -> Result<Kind, StorageError> {
        let runtime = self.store().runtime(table)?;
        runtime
            .def
            .merge_fields
            .iter()
            .position(|def| def.field == field)
            .and_then(|at| runtime.kinds.get(at).cloned())
            .ok_or_else(|| {
                StorageError::InvalidArgument(format!(
                    "{table}.{field}: the schema declares no collaborative kind for it"
                ))
            })
    }

    /// docs/spec/storage/outbox.md, Claim, Reconcile
    pub(in crate::store) fn fields_numbered(
        &self,
        (mut replica, own): Minted,
        claim: Option<&Claim>,
    ) -> Result<(u64, i64, i64), StorageError> {
        let (writer, counter, first) = match claim {
            Some(claim) => (
                crate::Replica {
                    id: claim.writer,
                    key: claim.key,
                }
                .writer(),
                claim.counter,
                u64::try_from(claim.clock).map_err(|_| unclaimed())?,
            ),
            None => (own, replica.next, replica.clock),
        };
        let dot = counter + 1;
        if dot > SAFE || first > SAFE {
            return Err(exhausted());
        }
        if writer == own {
            replica.next = replica.next.max(dot);
            replica.clock = replica.clock.max(first);
        }
        self.fields_replica_write(&replica)?;
        Ok(match claim {
            Some(claim) => (counter, claim.clock, claim.minted),
            None => (counter, i64::try_from(first).unwrap_or(i64::MAX), 0),
        })
    }
}
