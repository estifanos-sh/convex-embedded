use sequence::Writer;

use crate::store::StorageError;
use crate::store::receivers::scoped;

/// docs/spec/sync/pages.yaml, Rewritten
type Unprinted = Vec<(String, [u8; 8])>;

type RowGrant = (String, String, Vec<(String, String, i64)>);
/// docs/spec/sync/reclaim.yaml, Ahead
type Transitioned<T> = (T, crate::store::Passed);

scoped! {
    Fields
}

impl Fields<'_> {
    #[must_use]
    pub fn met(&self) -> u64 {
        self.store
            .read(|txn| Ok::<_, StorageError>(txn.fields_met_count()))
            .unwrap_or(0)
    }

    /// docs/spec/sync/pages.yaml, Abreast
    pub fn texts(&self, texts: &[(&str, &str, &str)]) -> Result<Vec<Option<String>>, StorageError> {
        self.store.read(|txn| txn.fields_texts(texts))
    }

    /// docs/spec/sync/pages.yaml, Closed
    pub fn disclosed(&self, subscription: &str) -> Result<Vec<String>, StorageError> {
        self.store.read(|txn| txn.fields_disclosed(subscription))
    }

    pub fn disclosers(&self, table: &str, row: &str) -> Result<Vec<String>, StorageError> {
        self.store.read(|txn| txn.fields_disclosers(table, row))
    }

    pub fn hosted(&self, table: &str, row: &str) -> Result<String, StorageError> {
        self.store.read(|txn| txn.fields_hosted(table, row))
    }

    #[cfg(feature = "counters")]
    #[expect(
        clippy::redundant_closure_for_method_calls,
        reason = "the method's path takes one Txn lifetime, the read a higher-ranked one"
    )]
    pub fn counters(&self) -> Result<(u64, u64), StorageError> {
        self.store.read(|txn| txn.fields_counters())
    }

    /// docs/spec/runtime/limits/fields.yaml, Counter
    #[cfg(feature = "counters")]
    pub fn seed(&self, next: u64, clock: u64) -> Result<(), StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.fields_seed(next, clock)))
    }

    /// docs/spec/fields/ids.yaml, Prefix
    #[expect(
        clippy::redundant_closure_for_method_calls,
        reason = "the method's path takes one Txn lifetime, the read a higher-ranked one"
    )]
    pub fn minting(&self) -> Result<([u8; 8], u64), StorageError> {
        self.store.read(|txn| txn.fields_minting())
    }

    pub fn writer(&self) -> Result<Option<Writer>, StorageError> {
        self.store.read(|txn| Ok(txn.fields_replica()?.writer))
    }

    /// docs/spec/sync/reclaim.yaml, Refused
    pub fn reclaimed(&self, through: u64) -> Result<(), StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.fields_reclaimed(through)))
    }

    /// docs/spec/fields/feeds.yaml, Reasked
    pub fn read_grant(
        &self,
        table: &str,
        row: &str,
        field: &str,
    ) -> Result<Option<(String, i64)>, StorageError> {
        self.store
            .read(|txn| txn.fields_read_grant(table, row, field))
    }

    /// docs/spec/fields/feeds.yaml, Reasked, Birth
    pub fn grants(&self, grants: &[RowGrant]) -> Result<(), StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                for (table, server_row, caps) in grants {
                    if let Some(row) = txn.id_hosted(table, server_row)?
                        && txn.doc_has(table, &row.local_id)?
                    {
                        txn.fields_births(table, &row.local_id, caps)?;
                    }
                }
                Ok(())
            })
        })
    }

    pub fn grant_all(
        &self,
        grants: &[(String, String, String, String, i64)],
    ) -> Result<(), StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                for (table, row, field, cap, up_to) in grants {
                    txn.fields_grants(table, row, &[(field.clone(), cap.clone(), *up_to)])?;
                }
                Ok(())
            })
        })
    }

    /// docs/spec/fields/base.yaml, Landed
    #[expect(
        clippy::redundant_closure_for_method_calls,
        reason = "the method's path takes one Txn lifetime, the read a higher-ranked one"
    )]
    pub fn landed(&self) -> Result<u64, StorageError> {
        self.store.read(|txn| txn.fields_landed())
    }

    /// docs/spec/sync/driver.yaml, Heard; docs/spec/sync/pages.yaml, Closed
    pub fn listed(&self, names: Vec<String>) -> Result<Vec<String>, StorageError> {
        self.store.read(|txn| txn.held_listed(names))
    }

    /// docs/spec/fields/sequencer.yaml, Lag
    pub fn standing(&self, names: &[String]) -> Result<Vec<bool>, StorageError> {
        self.store.read(|txn| txn.held_standing(names))
    }

    /// docs/spec/fields/sequencer.yaml, Lag
    pub fn fallen(&self) -> Result<Vec<String>, StorageError> {
        self.store
            .read(|txn| Ok::<_, StorageError>(txn.held_fallen()))
    }

    /// docs/spec/fields/log.yaml, Unlanded
    pub fn owned(&self) -> Result<Vec<String>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            let places = txn.driver.keys(&mut |keys| keys.held_owned(&identity))?;
            Ok(places
                .iter()
                .map(|(table, row, field)| crate::store::reference(table, row, field))
                .collect())
        })
    }

    /// docs/spec/sync/peers.yaml, Enrolled
    pub fn prepare(&self, rows: &[(String, String)]) -> Result<Vec<String>, StorageError> {
        self.store.read(|txn| txn.atomic(|| txn.held_prepare(rows)))
    }

    /// docs/spec/fields/log.yaml, Settled
    pub fn settled<T>(
        &self,
        names: &[String],
        work: impl FnOnce(
            &mut crate::store::Holds,
        ) -> Result<(T, Vec<crate::store::Rejected>), StorageError>,
    ) -> Result<(T, crate::store::Written), StorageError> {
        let mut work = Some(work);
        let mut out = None;
        let committed = self.store.read(|txn| {
            txn.atomic(|| {
                txn.held_settled(names, &mut |holds| {
                    let Some(work) = work.take() else {
                        return Ok(Vec::new());
                    };
                    let (value, rejected) = work(holds)?;
                    out = Some(value);
                    Ok(rejected)
                })
            })
        })?;
        let out = out.ok_or_else(unran)?;
        Ok((out, committed))
    }

    pub fn held<T>(
        &self,
        names: &[String],
        work: impl FnOnce(&mut crate::store::Holds) -> Result<T, StorageError>,
    ) -> Result<(T, crate::store::Written), StorageError> {
        self.settled(names, |holds| Ok((work(holds)?, Vec::new())))
    }

    /// docs/spec/fields/merge.yaml, Holds
    pub fn transition<T>(
        &self,
        names: &[String],
        work: impl Fn(&mut crate::store::Holds) -> Result<Transitioned<T>, StorageError>,
    ) -> Result<(T, crate::store::Written), StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let mut out = None;
                let committed = txn.held_taken(names, &mut |holds| {
                    let (value, passed) = work(holds)?;
                    out = Some(value);
                    Ok(passed)
                })?;
                Ok((out.ok_or_else(unran)?, committed))
            })
        })
    }

    pub fn minted<T>(
        &self,
        name: &String,
        work: impl FnOnce(&mut crate::store::Holds) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let mut work = Some(work);
        self.store.read(|txn| {
            txn.atomic(|| {
                let work = work.take().ok_or_else(unran)?;
                txn.held_minted(name, work)
            })
        })
    }

    /// docs/spec/runtime/kernel.yaml, Acked
    pub fn named(&self, told: &[crate::Named]) -> Result<(), StorageError> {
        self.store.read(|txn| txn.atomic(|| txn.held_names(told)))
    }

    /// docs/spec/fields/base.yaml, Unwritten
    #[cfg(feature = "counters")]
    #[expect(
        clippy::redundant_closure_for_method_calls,
        reason = "the method's path takes one Txn lifetime, the read a higher-ranked one"
    )]
    pub fn replaced(&self) -> Result<usize, StorageError> {
        self.store.read(|txn| txn.held_replaced())
    }

    /// docs/spec/sync/pages.yaml, Rewritten
    fn unprinted(
        &self,
        unprint: &mut dyn FnMut(
            &crate::store::txn::Txn<'_>,
            &mut Unprinted,
        ) -> Result<(), StorageError>,
    ) -> Result<Unprinted, StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let mut unprinted = Vec::new();
                unprint(txn, &mut unprinted)?;
                Ok(unprinted)
            })
        })
    }

    /// docs/spec/sync/pages.yaml, Rewritten
    pub fn unprint(&self, table: &str, row: &str) -> Result<Unprinted, StorageError> {
        self.unprinted(&mut |txn, unprinted| txn.remote_row_unprint(table, row, unprinted))
    }

    pub fn acked(&self) -> Result<Option<u64>, StorageError> {
        self.store.read(|txn| {
            let replica = txn.read_replica_for_identity(&txn.identity_key.read())?;
            txn.fields_acked(replica.as_ref())
        })
    }

    /// docs/spec/sync/reclaim.yaml, Wait
    pub fn heard(&self) -> Result<Option<(Writer, u64)>, StorageError> {
        self.store.read(|txn| {
            let replica = txn.fields_replica()?;
            let Some(writer) = replica.writer else {
                return Ok(None);
            };
            Ok(Some((writer, txn.fields_front()?.unwrap_or(replica.next))))
        })
    }

    pub fn reclaim(&self) -> Result<Option<u64>, StorageError> {
        self.store.read(|txn| Ok(txn.fields_replica()?.reclaimed))
    }

    /// docs/spec/sync/peers.yaml, Moved
    pub fn succeeded(&self) -> Result<Option<crate::Move>, StorageError> {
        self.store.read(|txn| Ok(txn.fields_replica()?.moved))
    }

    /// docs/spec/mutations/admission.yaml, Clock
    pub fn reclock(&self, counter: u64, clock: u64) -> Result<(), StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.fields_reclock(counter, clock)))
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unran() -> StorageError {
    StorageError::Invariant("a held work that never ran".to_owned())
}
