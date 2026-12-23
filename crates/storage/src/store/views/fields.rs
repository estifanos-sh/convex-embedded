use sequence::Writer;

use super::scoped;
use crate::fields::{Asked, Follow, Followed, Unshown};
use crate::keyspace::fields::FieldPlace;
use crate::store::StorageError;
use crate::types::{CommitResult, RetainedRevision};

/// docs/spec/sync/pages.yaml, Rewritten
type Unprinted = Vec<(String, [u8; 8])>;

type Unlogged = (Vec<CommitResult>, Vec<RetainedRevision>);
type RowGrant = (String, String, Vec<(String, String, i64)>);
/// docs/spec/sync/reclaim.yaml, Ahead
type Transitioned<T> = (T, crate::store::Passed);

scoped! {
    Fields
}

impl Fields<'_> {
    #[must_use]
    pub fn loads(&self) -> u64 {
        self.store
            .read(|txn| Ok::<_, StorageError>(txn.fields_loads()))
            .unwrap_or(0)
    }

    #[must_use]
    pub fn met(&self) -> u64 {
        self.store
            .read(|txn| Ok::<_, StorageError>(txn.fields_met_count()))
            .unwrap_or(0)
    }

    #[must_use]
    pub fn rendered(&self) -> u64 {
        self.store
            .read(|txn| Ok::<_, StorageError>(txn.fields_rendered_count()))
            .unwrap_or(0)
    }

    #[cfg(feature = "counters")]
    #[must_use]
    pub fn writers(&self) -> u64 {
        self.store
            .read(|txn| Ok::<_, StorageError>(txn.replica_writers_count()))
            .unwrap_or(0)
    }

    #[must_use]
    pub fn replayed(&self) -> u64 {
        self.store
            .read(|txn| Ok::<_, StorageError>(txn.fields_replayed_count()))
            .unwrap_or(0)
    }

    #[must_use]
    pub fn retried(&self) -> u64 {
        self.store
            .read(|txn| Ok::<_, StorageError>(txn.fields_retried_count()))
            .unwrap_or(0)
    }

    #[must_use]
    pub fn walked(&self) -> u64 {
        self.store
            .read(|txn| Ok::<_, StorageError>(txn.fields_walked_count()))
            .unwrap_or(0)
    }

    #[must_use]
    pub fn flipped(&self) -> u64 {
        self.store
            .read(|txn| Ok::<_, StorageError>(txn.fields_flipped_count()))
            .unwrap_or(0)
    }

    #[expect(
        clippy::redundant_closure_for_method_calls,
        reason = "the method's path takes one Txn lifetime, the read a higher-ranked one"
    )]
    pub fn followed(&self) -> Result<Vec<Follow>, StorageError> {
        self.store.read(|txn| txn.fields_followed())
    }

    /// docs/spec/fields/log.yaml, Followed
    pub fn wanting(&self) -> Result<bool, StorageError> {
        self.store.read(|txn| Ok(txn.fields_wanting()))
    }

    pub fn changed(&self) -> Result<Vec<Follow>, StorageError> {
        self.store.read(|txn| {
            txn.fields_follow_wanted()?;
            txn.fields_changed()
        })
    }

    /// docs/spec/storage/end.md, Failed
    pub fn told(&self) {
        self.store.fields.lock().told();
    }

    /// docs/spec/fields/log.yaml, Unlisted
    pub fn unlisting(&self, table: &str, row: &str) -> Result<(), StorageError> {
        self.store.read(|txn| {
            let member = crate::types::RemoteMember {
                table: table.to_owned(),
                server_document_id: txn.fields_hosted(table, row)?,
            };
            txn.fields_unlisting(member, None)
        })
    }

    /// docs/spec/fields/log.yaml, Unlisted
    pub fn unlisted(&self, through: i64) -> Result<(), StorageError> {
        self.store.read(|txn| txn.fields_unlisted(through))
    }

    /// docs/spec/fields/feeds.yaml, Tail
    pub fn follows(&self, members: &[(&str, &str)]) -> Result<Vec<Followed>, StorageError> {
        self.store.read(|txn| txn.fields_follows(members))
    }

    /// docs/spec/sync/pages.yaml, Closed
    pub fn disclosed(&self, subscription: &str) -> Result<Vec<String>, StorageError> {
        self.store.read(|txn| txn.fields_disclosed(subscription))
    }

    /// docs/spec/sync/driver.yaml, Follow
    pub fn named(
        &self,
        members: &[&crate::types::RemoteMember],
    ) -> Result<Vec<String>, StorageError> {
        self.store
            .read(|txn| txn.fields_named(members.iter().copied()))
    }

    pub fn disclosers(&self, table: &str, row: &str) -> Result<Vec<String>, StorageError> {
        self.store.read(|txn| txn.fields_disclosers(table, row))
    }

    /// docs/spec/fields/log.yaml, Spent
    pub fn asking(&self, limit: usize) -> Result<Vec<Asked>, StorageError> {
        self.store.read(|txn| txn.fields_asking(limit))
    }

    /// docs/spec/fields/log.yaml, Spent
    pub fn unlogged(&self, rows: &[Asked]) -> Result<Unlogged, StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let mut flipped = Vec::new();
                let committed = txn.fields_unlogged(rows, &mut flipped)?;
                Ok((committed, flipped))
            })
        })
    }

    /// docs/spec/sync/reset.md, Denied
    pub fn denied(
        &self,
        denied: &[(Writer, String, u64, crate::types::Rejection)],
    ) -> Result<(Vec<CommitResult>, Vec<RetainedRevision>), StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let mut kept = Vec::new();
                let committed = txn.fields_denied(denied, &mut kept)?;
                Ok((committed, kept))
            })
        })
    }

    pub fn pending(&self, place: &FieldPlace) -> Result<bool, StorageError> {
        self.store.read(|txn| txn.fields_pending(place))
    }

    pub fn hosted(&self, table: &str, row: &str) -> Result<String, StorageError> {
        self.store.read(|txn| txn.fields_hosted(table, row))
    }

    /// docs/spec/mutations/online.yaml, Barrier
    pub fn unshown(&self, limit: usize) -> Result<Vec<Unshown>, StorageError> {
        self.store.read(|txn| txn.fields_unshown(limit))
    }

    /// docs/spec/mutations/online.yaml, Barrier
    pub fn owed_changes(&self) -> Result<u64, StorageError> {
        self.store
            .read(|txn| Ok::<_, StorageError>(txn.fields_owed_changes()))
    }

    /// docs/spec/mutations/online.yaml, Barrier
    pub fn confirmed(&self, rows: &[Unshown]) -> Result<(), StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.fields_confirmed(rows)))
    }

    pub fn owed(&self, place: &FieldPlace) -> Result<Option<u64>, StorageError> {
        self.store.read(|txn| txn.fields_owed(place))
    }

    /// docs/spec/sync/reclaim.yaml, Spent
    #[cfg(feature = "counters")]
    pub fn spent(&self, place: &FieldPlace) -> Result<Vec<(Writer, u64)>, StorageError> {
        self.store.read(|txn| txn.fields_spent(place))
    }

    #[expect(
        clippy::redundant_closure_for_method_calls,
        reason = "the method's path takes one Txn lifetime, the read a higher-ranked one"
    )]
    pub fn ended(&self) -> Result<Vec<String>, StorageError> {
        self.store.read(|txn| txn.fields_ended())
    }

    /// docs/spec/storage/fields/cost.md, Resident
    pub fn unfollowed(&self, place: &FieldPlace) -> Result<(), StorageError> {
        self.store.read(|txn| txn.fields_unfollowed(place))
    }

    /// docs/spec/storage/fields/cost.md, Resident
    pub fn reading(&self, places: &[FieldPlace]) -> Result<(), StorageError> {
        self.store.read(|txn| txn.fields_reading(places))
    }

    /// docs/spec/storage/fields/cost.md, Resident
    pub fn unfollowed_all(&self) -> Result<(), StorageError> {
        self.store.read(|txn| {
            txn.fields_unfollowed_all();
            Ok(())
        })
    }

    #[cfg(feature = "counters")]
    pub fn work(&self, place: &FieldPlace) -> Result<sequence::fold::Work, StorageError> {
        self.store.read(|txn| txn.fields_work(place))
    }

    /// docs/spec/fields/log.yaml, Unrendered
    #[cfg(feature = "counters")]
    pub fn window(&self, place: &FieldPlace) -> Result<(u64, bool), StorageError> {
        self.store.read(|txn| txn.fields_window_held(place))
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

    /// docs/spec/fields/log.yaml, Reread
    pub fn own(&self, place: &FieldPlace) -> Result<Option<String>, StorageError> {
        self.store.read(|txn| txn.fields_own(place))
    }

    /// docs/spec/sync/reclaim.yaml, Refused
    pub fn reclaimed(&self, through: u64) -> Result<(), StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.fields_reclaimed(through)))
    }

    pub fn grant(
        &self,
        table: &str,
        row: &str,
        field: &str,
    ) -> Result<Option<(String, i64)>, StorageError> {
        self.store.read(|txn| txn.fields_grant(table, row, field))
    }

    /// docs/spec/fields/feeds.yaml, Renewed, Reasked
    pub fn read_grant(
        &self,
        table: &str,
        row: &str,
        field: &str,
    ) -> Result<Option<(String, i64)>, StorageError> {
        self.store
            .read(|txn| txn.fields_read_grant(table, row, field))
    }

    /// docs/spec/fields/log.yaml, Born
    pub fn born(
        &self,
        table: &str,
        row: &str,
        field: &str,
    ) -> Result<Option<String>, StorageError> {
        self.store
            .read(|txn| txn.fields_seeded(&(table.to_owned(), row.to_owned(), field.to_owned())))
    }

    /// docs/spec/fields/feeds.yaml, Reasked
    pub fn grants(&self, grants: &[RowGrant]) -> Result<(), StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                for (table, server_row, caps) in grants {
                    if let Some(row) = txn.id_hosted(table, server_row)?
                        && txn.doc_has(table, &row.local_id)?
                    {
                        txn.fields_grants(table, &row.local_id, caps)?;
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
                    txn.fields_opened(table, row, field, cap, *up_to)?;
                }
                Ok(())
            })
        })
    }

    /// docs/spec/fields/log.yaml, Unlanded; docs/spec/sync/pages.yaml, Rewritten
    pub fn unreached(&self, place: &FieldPlace) -> Result<Vec<(String, [u8; 8])>, StorageError> {
        self.unprinted(&mut |txn, unprinted| txn.fields_unreached(place, unprinted))
    }

    /// docs/spec/fields/log.yaml, Seeded
    pub fn proof(&self, place: &FieldPlace) -> Result<String, StorageError> {
        self.store.read(|txn| txn.fields_proof(place))
    }

    /// docs/spec/fields/base.yaml, Landed
    #[expect(
        clippy::redundant_closure_for_method_calls,
        reason = "the method's path takes one Txn lifetime, the read a higher-ranked one"
    )]
    pub fn landed(&self) -> Result<u64, StorageError> {
        self.store.read(|txn| txn.fields_landed())
    }

    /// docs/spec/sync/driver.yaml, Follow; docs/spec/sync/pages.yaml, Closed
    pub fn listed(&self, names: Vec<String>) -> Result<Vec<String>, StorageError> {
        self.store.read(|txn| txn.held_listed(names))
    }

    /// docs/spec/fields/sequencer.yaml, Lag
    pub fn standing(&self, names: &[String]) -> Result<Vec<bool>, StorageError> {
        self.store.read(|txn| txn.held_standing(names))
    }

    /// docs/spec/fields/feeds.yaml, Reasked
    pub fn granted(&self) -> Result<Vec<(String, String)>, StorageError> {
        self.store
            .read(|txn| Ok::<_, StorageError>(txn.held_granted()))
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

    /// docs/spec/fields/merge.yaml, Holds
    pub fn waiting(
        &self,
        names: &[String],
        ts: i64,
    ) -> Result<std::collections::BTreeSet<String>, StorageError> {
        self.store.read(|txn| txn.held_waiting(names, ts))
    }

    /// docs/spec/sync/peers.yaml, Ranked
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
        ts: i64,
        work: impl Fn(&mut crate::store::Holds) -> Result<Transitioned<T>, StorageError>,
    ) -> Result<(T, crate::store::Written), StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let mut out = None;
                let committed = txn.held_taken(names, ts, &mut |holds| {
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

    /// docs/spec/fields/floor.yaml, Retained
    pub fn floor(&self, floor: Option<u64>) -> Result<(), StorageError> {
        self.store.read(|txn| txn.atomic(|| txn.held_floor(floor)))
    }

    /// docs/spec/fields/log.yaml, Unlanded
    pub fn landing(&self, push: &crate::push::Push) -> Result<bool, StorageError> {
        self.store.read(|txn| txn.fields_landing(push))
    }

    #[cfg(feature = "counters")]
    #[expect(
        clippy::redundant_closure_for_method_calls,
        reason = "the method's path takes one Txn lifetime, the read a higher-ranked one"
    )]
    pub fn stall(&self) -> Result<Vec<String>, StorageError> {
        self.store.read(|txn| txn.fields_stall())
    }

    /// docs/spec/fields/log.yaml, Born
    #[must_use]
    pub fn sown(&self) -> u64 {
        self.store
            .read(|txn| Ok::<_, StorageError>(txn.fields_sown_count()))
            .unwrap_or(0)
    }

    /// docs/spec/fields/log.yaml, Unlanded
    #[must_use]
    pub fn let_go(&self) -> u64 {
        self.store
            .read(|txn| Ok::<_, StorageError>(txn.fields_let_go_count()))
            .unwrap_or(0)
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
    pub fn unprint(&self, table: &str, row: &str) -> Result<Vec<(String, [u8; 8])>, StorageError> {
        self.unprinted(&mut |txn, unprinted| txn.remote_row_unprint(table, row, unprinted))
    }

    /// docs/spec/fields/feeds.yaml, Unrevoked; docs/spec/sync/pages.yaml, Rewritten
    pub fn ungrant(
        &self,
        place: &FieldPlace,
        refused: Option<(&str, i64)>,
    ) -> Result<Vec<(String, [u8; 8])>, StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let mut unprinted = Vec::new();
                let held = txn.fields_grant(&place.0, &place.1, &place.2)?;
                if held.as_ref().map(|(cap, up_to)| (cap.as_str(), *up_to)) != refused {
                    return Ok(unprinted);
                }
                txn.fields_unreached(place, &mut unprinted)?;
                txn.fields_ungrant(place, &mut unprinted)?;
                Ok(unprinted)
            })
        })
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

    pub fn forget(&self) {
        drop(self.store.read(|txn| {
            txn.fields_forget();
            Ok::<_, StorageError>(())
        }));
    }

    #[must_use]
    pub fn resident(&self) -> usize {
        self.store
            .read(|txn| Ok::<_, StorageError>(txn.store().fields.lock().resident()))
            .unwrap_or(0)
    }

    #[must_use]
    pub fn reads(&self) -> usize {
        self.store
            .read(|txn| Ok::<_, StorageError>(txn.store().fields.lock().reads()))
            .unwrap_or(0)
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unran() -> StorageError {
    StorageError::Invariant("a held work that never ran".to_owned())
}
