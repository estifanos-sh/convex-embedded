use sequence::Writer;

use super::scoped;
use crate::fields::{Asked, Fed, Follow, Followed, Tail, Unshown};
use crate::keyspace::fields::FieldPlace;
use crate::store::StorageError;
use crate::types::{CommitResult, RetainedRevision};

/// What the deployment's decision of records with no row logged did: the commits, the revisions
/// it kept, and the held records the frames it woke placed.
type Unlogged = (
    Vec<CommitResult>,
    Vec<RetainedRevision>,
    Vec<crate::PlacedHeld>,
);

/// What an own record waits on (docs/spec/sync/peers.yaml, Return).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stands {
    /// A field it wrote whose log has yet to land (docs/spec/fields/log.yaml, Unlanded): it
    /// carries no row of it yet, and the landing makes its write one, on whatever frontier.
    Unlanded,
    /// The least other member's row, `(author, turn)`, its field rows stand on that this store
    /// holds unanswered.
    Row(u32, crate::Turn),
}

scoped! {
    /// The device's field logs (`crate::fields`): what the driver follows and applies. Each call
    /// is one store transaction.
    Fields
}

impl Fields<'_> {
    /// How many writes met a field the device has not landed.
    #[must_use]
    pub fn loads(&self) -> u64 {
        self.store
            .read(|txn| Ok::<_, StorageError>(txn.fields_loads()))
            .unwrap_or(0)
    }

    /// How many reads met a field the row lacks.
    #[must_use]
    pub fn met(&self) -> u64 {
        self.store
            .read(|txn| Ok::<_, StorageError>(txn.fields_met_count()))
            .unwrap_or(0)
    }

    /// How many times a fold rendered a field's value.
    #[must_use]
    pub fn rendered(&self) -> u64 {
        self.store
            .read(|txn| Ok::<_, StorageError>(txn.fields_rendered_count()))
            .unwrap_or(0)
    }

    /// How many times a transaction read the replica's writers.
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn writers(&self) -> u64 {
        self.store
            .read(|txn| Ok::<_, StorageError>(txn.replica_writers_count()))
            .unwrap_or(0)
    }

    /// How many log rows a fold's rebuild replayed.
    #[must_use]
    pub fn replayed(&self) -> u64 {
        self.store
            .read(|txn| Ok::<_, StorageError>(txn.fields_replayed_count()))
            .unwrap_or(0)
    }

    /// How many times a fold's rebuild tried a row again after it waited.
    #[must_use]
    pub fn retried(&self) -> u64 {
        self.store
            .read(|txn| Ok::<_, StorageError>(txn.fields_retried_count()))
            .unwrap_or(0)
    }

    /// How many waits a fold's rebuild looked at to wake the rows a folded row ended.
    #[must_use]
    pub fn walked(&self) -> u64 {
        self.store
            .read(|txn| Ok::<_, StorageError>(txn.fields_walked_count()))
            .unwrap_or(0)
    }

    /// How many merged writes a feed later refused.
    #[must_use]
    pub fn flipped(&self) -> u64 {
        self.store
            .read(|txn| Ok::<_, StorageError>(txn.fields_flipped_count()))
            .unwrap_or(0)
    }

    /// Every field the device follows.
    #[expect(
        clippy::redundant_closure_for_method_calls,
        reason = "the method's path takes one Txn lifetime, the read a higher-ranked one"
    )]
    pub fn followed(&self) -> Result<Vec<Follow>, StorageError> {
        self.store.read(|txn| txn.fields_followed())
    }

    /// docs/spec/fields/log.yaml, Followed: whether a write, or a member's frame placed, waits on
    /// a field the device follows from the driver's next turn.
    pub fn wanting(&self) -> Result<bool, StorageError> {
        self.store.read(|txn| Ok(txn.fields_wanting()))
    }

    /// The followed fields that moved since the last call, the fields a write waits on among them.
    pub fn changed(&self) -> Result<Vec<Follow>, StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| txn.fields_follow_wanted())?;
            txn.fields_changed()
        })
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

    pub fn disclosers(&self, table: &str, row: &str) -> Result<Vec<String>, StorageError> {
        self.store.read(|txn| txn.fields_disclosers(table, row))
    }

    /// docs/spec/sync/peers.yaml, Return: the least other member's record, `(author, counter)`,
    /// whose row of `fields` this store holds unanswered; none where it holds none.
    pub fn needs(
        &self,
        fields: &[crate::push::FieldRow],
    ) -> Result<Option<(u32, crate::Turn)>, StorageError> {
        self.store
            .read(|txn| Ok(txn.fields_needs(fields)?.into_iter().min()))
    }

    /// docs/spec/sync/peers.yaml, Return: what this member's queued `push` waits on before the
    /// deployment may take it, none where it waits on nothing: the one rule the link machine and
    /// the driver's hold both judge by.
    pub fn stands(&self, push: &crate::push::Push) -> Result<Option<Stands>, StorageError> {
        self.store.read(|txn| {
            if txn.fields_landing(push)? {
                return Ok(Some(Stands::Unlanded));
            }
            Ok(txn
                .fields_needs(&push.fields)?
                .into_iter()
                .min()
                .map(|(author, turn)| Stands::Row(author, turn)))
        })
    }

    /// docs/spec/sync/peers.yaml, Return: the rows of other members, `(author, turn)`, this
    /// store answered since this was last asked.
    #[expect(
        clippy::redundant_closure_for_method_calls,
        reason = "the method's path takes one Txn lifetime, the read a higher-ranked one"
    )]
    pub fn answers(&self) -> Result<Vec<(u32, crate::Turn)>, StorageError> {
        self.store.read(|txn| txn.fields_answers())
    }

    /// docs/spec/sync/peers.yaml, Waited: the placed record, `(author, turn)`, a held record
    /// of `held` stands on, one the deployment has not admitted; none where none is.
    pub fn held_resting(
        &self,
        held: &[crate::push::HeldRow],
    ) -> Result<Option<(u32, crate::Turn)>, StorageError> {
        self.store.read(|txn| txn.held_resting(held))
    }

    /// docs/spec/fields/log.yaml, Spent: a link opened, or an author left the link set; answers
    /// how many rows of other members it asks the deployment's log of.
    pub fn reask(&self) -> Result<usize, StorageError> {
        self.store.read(|txn| txn.atomic(|| txn.fields_reasked()))
    }

    /// docs/spec/fields/log.yaml, Spent: the rows to ask the deployment's log of, at most `limit`.
    pub fn asking(&self, limit: usize) -> Result<Vec<Asked>, StorageError> {
        self.store.read(|txn| txn.fields_asking(limit))
    }

    /// docs/spec/fields/log.yaml, Spent: the deployment decided the records of `rows` with no
    /// row logged; with the held records the frames it woke placed (docs/spec/sync/peers.yaml,
    /// Released).
    pub fn unlogged(&self, rows: &[Asked]) -> Result<Unlogged, StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let (mut flipped, mut placed) = (Vec::new(), Vec::new());
                let committed = txn.fields_unlogged(rows, &mut flipped, &mut placed)?;
                Ok((committed, flipped, placed))
            })
        })
    }

    /// docs/spec/sync/reset.md, Denied: this replica's answered records of logged fields a reset
    /// cleared untold, each by its writer, its field's reference and counter, refused with its
    /// rejection and kept as a `rejected` revision; one the store holds no deferred row of names
    /// nothing.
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

    /// docs/spec/mutations/online.yaml, Barrier: the first `limit` rows the deployment may not
    /// show yet, in key order.
    pub fn unshown(&self, limit: usize) -> Result<Vec<Unshown>, StorageError> {
        self.store.read(|txn| txn.fields_unshown(limit))
    }

    /// docs/spec/mutations/online.yaml, Barrier: a count that moves whenever [`Self::unshown`]
    /// may answer otherwise.
    pub fn owed_changes(&self) -> Result<u64, StorageError> {
        self.store
            .read(|txn| Ok::<_, StorageError>(txn.fields_owed_changes()))
    }

    /// docs/spec/mutations/online.yaml, Barrier: the deployment shows `rows`.
    pub fn confirmed(&self, rows: &[Unshown]) -> Result<(), StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.fields_confirmed(rows)))
    }

    pub fn owed(&self, place: &FieldPlace) -> Result<Option<u64>, StorageError> {
        self.store.read(|txn| txn.fields_owed(place))
    }

    /// docs/spec/sync/reclaim.yaml, Spent: each spend the field holds, its writer and counter.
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

    /// docs/spec/fields/log.yaml, Feed: one field's feed answer, at the bound it was asked under.
    pub fn feed(
        &self,
        place: &FieldPlace,
        tail: &Tail,
        up_to: Option<i64>,
    ) -> Result<(Fed, Vec<CommitResult>, Vec<RetainedRevision>), StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let mut flipped = Vec::new();
                let (fed, committed) =
                    txn.fields_feed(place, tail, up_to, (&mut flipped, &mut Vec::new()))?;
                Ok((fed, committed, flipped))
            })
        })
    }

    /// The work the field's fold has counted since it was built.
    #[cfg(feature = "counters")]
    pub fn work(&self, place: &FieldPlace) -> Result<sequence::fold::Work, StorageError> {
        self.store.read(|txn| txn.fields_work(place))
    }

    /// The rows the field's window keeps, and whether its row waits
    /// (docs/spec/fields/log.yaml, Unrendered).
    #[cfg(feature = "counters")]
    pub fn window(&self, place: &FieldPlace) -> Result<(u64, bool), StorageError> {
        self.store.read(|txn| txn.fields_window_held(place))
    }

    /// The counter this partition's last record took and the clock its next one mints from.
    #[cfg(feature = "counters")]
    #[expect(
        clippy::redundant_closure_for_method_calls,
        reason = "the method's path takes one Txn lifetime, the read a higher-ranked one"
    )]
    pub fn counters(&self) -> Result<(u64, u64), StorageError> {
        self.store.read(|txn| txn.fields_counters())
    }

    /// Stands this partition's replica at `next` and `clock`
    /// (docs/spec/runtime/limits/fields.yaml, Counter).
    #[cfg(feature = "counters")]
    pub fn seed(&self, next: u64, clock: u64) -> Result<(), StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.fields_seed(next, clock)))
    }

    /// The writer this partition's records are named by, when it has authored one.
    pub fn writer(&self) -> Result<Option<Writer>, StorageError> {
        self.store.read(|txn| Ok(txn.fields_replica()?.writer))
    }

    /// docs/spec/fields/log.yaml, Reread: the replica a field's watch entry names, the one whose
    /// writer the field is owed rows of.
    pub fn own(&self, place: &FieldPlace) -> Result<Option<String>, StorageError> {
        self.store.read(|txn| txn.fields_own(place))
    }

    /// docs/spec/sync/reclaim.yaml, Refused
    pub fn reclaimed(&self, through: u64) -> Result<(), StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.fields_reclaimed(through)))
    }

    /// The capability and bound the device holds of a field, which a record's row carries.
    pub fn grant(
        &self,
        table: &str,
        row: &str,
        field: &str,
    ) -> Result<Option<(String, i64)>, StorageError> {
        self.store.read(|txn| {
            let row = txn.fields_row_now(table, row)?;
            txn.fields_grant(table, &row, field)
        })
    }

    /// docs/spec/fields/log.yaml, Born: the digest of the seed a record's row of a field is keyed
    /// on, which it carries while the device has not seen the deployment hold that seed.
    pub fn born(
        &self,
        table: &str,
        row: &str,
        field: &str,
    ) -> Result<Option<String>, StorageError> {
        self.store.read(|txn| {
            let row = txn.fields_row_now(table, row)?;
            txn.fields_seeded(&(table.to_owned(), row, field.to_owned()))
        })
    }

    /// Replaces the capabilities the device holds: each of a table, row and field.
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

    /// docs/spec/fields/log.yaml, Unlanded
    pub fn unreached(&self, place: &FieldPlace) -> Result<(), StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.fields_unreached(place)))
    }

    /// docs/spec/fields/log.yaml, Seeded
    pub fn proof(&self, place: &FieldPlace) -> Result<String, StorageError> {
        self.store.read(|txn| txn.fields_proof(place))
    }

    /// docs/spec/fields/base.yaml, Landed: the landing the store stands at, which a transition the
    /// core releases now is stamped with.
    #[expect(
        clippy::redundant_closure_for_method_calls,
        reason = "the method's path takes one Txn lifetime, the read a higher-ranked one"
    )]
    pub fn landed(&self) -> Result<u64, StorageError> {
        self.store.read(|txn| txn.fields_landed())
    }

    /// docs/spec/fields/sequencer.yaml, Lag: whether each of the held fields `names` renders into
    /// a row the store still holds.
    pub fn standing(&self, names: &[String]) -> Result<Vec<bool>, StorageError> {
        self.store.read(|txn| txn.held_standing(names))
    }

    /// docs/spec/storage/ids.md, Settled: each held field a settlement refiled since this last
    /// answered, as `(minted, hosted)` references.
    pub fn renamed(&self) -> Result<Vec<(String, String)>, StorageError> {
        self.store
            .read(|txn| Ok::<_, StorageError>(txn.held_renamed()))
    }

    /// docs/spec/fields/merge.yaml, Assigned: each unsent record a settlement's respelling
    /// refused since this last answered, as its field's reference and counter, which the
    /// settlement kept as a `rejected` revision.
    pub fn refused(&self) -> Result<Vec<(String, i64)>, StorageError> {
        self.store
            .read(|txn| Ok::<_, StorageError>(txn.held_refused()))
    }

    /// docs/spec/fields/sequencer.yaml, Lag: the held fields whose row a commit deleted, or a
    /// refusal put back, since this last answered.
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

    /// docs/spec/fields/merge.yaml, Holds: of the held fields `names`, those whose row waits at a
    /// bound below the transition `ts`, whose answers there stay untaken until the row renders.
    pub fn waiting(
        &self,
        names: &[String],
        ts: i64,
    ) -> Result<std::collections::BTreeSet<String>, StorageError> {
        self.store.read(|txn| txn.held_waiting(names, ts))
    }

    /// `work` over the held fields (`crate::store::Holds`) `names` in one transaction; each it
    /// moved takes the store's next landing token, and its row's document shows its view, and
    /// each refusal it hands [`crate::store::Holds::reject`] is kept as a `rejected` revision.
    /// Answers `work`'s answer and what the transaction wrote.
    pub fn held<T>(
        &self,
        names: &[String],
        work: impl FnOnce(&mut crate::store::Holds) -> Result<T, StorageError>,
    ) -> Result<(T, crate::store::Written), StorageError> {
        let mut work = Some(work);
        let mut out = None;
        let committed = self.store.read(|txn| {
            txn.atomic(|| {
                txn.held_with(names, &mut |holds| {
                    if let Some(work) = work.take() {
                        out = Some(work(holds)?);
                    }
                    Ok(())
                })
            })
        })?;
        let out = out.ok_or_else(unran)?;
        Ok((out, committed))
    }

    /// [`Self::held`] for the chunk answers a transition at `ts` took up: a moved view of a row
    /// with a landed field pins the row's round at `ts` and renders with the row
    /// (docs/spec/fields/merge.yaml, Holds).
    pub fn transition<T>(
        &self,
        names: &[String],
        ts: i64,
        work: impl FnOnce(&mut crate::store::Holds) -> Result<T, StorageError>,
    ) -> Result<(T, crate::store::Written), StorageError> {
        let mut work = Some(work);
        let mut out = None;
        let committed = self.store.read(|txn| {
            txn.atomic(|| {
                txn.held_taken(names, ts, &mut |holds| {
                    if let Some(work) = work.take() {
                        out = Some(work(holds)?);
                    }
                    Ok(())
                })
            })
        })?;
        let out = out.ok_or_else(unran)?;
        Ok((out, committed))
    }

    /// `work` over the held field `name` where it moves no view: a mint keys the records a call
    /// carries, and its store keeps them as minted, sent again byte for byte after a reopen.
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

    /// build5.md §9.2: the least landing token a live client of the core acknowledged, none with
    /// no client, below which the held fields keep no landing.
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

    /// docs/spec/fields/log.yaml, Born: how many seeds laid at an insert the feed brought back
    /// byte for byte.
    #[must_use]
    pub fn sown(&self) -> u64 {
        self.store
            .read(|txn| Ok::<_, StorageError>(txn.fields_sown_count()))
            .unwrap_or(0)
    }

    /// docs/spec/fields/log.yaml, Unlanded: how many fields let their unlanded writes run at head.
    #[must_use]
    pub fn let_go(&self) -> u64 {
        self.store
            .read(|txn| Ok::<_, StorageError>(txn.fields_let_go_count()))
            .unwrap_or(0)
    }

    /// Drops the capability the deployment no longer takes.
    pub fn ungrant(&self, place: &FieldPlace) -> Result<(), StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                txn.fields_unreached(place)?;
                txn.fields_ungrant(place)
            })
        })
    }

    /// The newest counter of the current writer whose answer the device holds: the one before its
    /// oldest queued record; none while the writer authored nothing answered.
    pub fn acked(&self) -> Result<Option<u64>, StorageError> {
        self.store.read(|txn| {
            let front = match txn.fields_front()? {
                Some(front) => front,
                None => txn.fields_replica()?.next,
            };
            Ok(front.checked_sub(1))
        })
    }

    /// docs/spec/sync/reclaim.yaml, Wait: the replica's writer and how many of its pushes the
    /// device holds answers for, each before its oldest queued record or, none queued, every one
    /// it authored; none before it authored any.
    pub fn heard(&self) -> Result<Option<(Writer, u64)>, StorageError> {
        self.store.read(|txn| {
            let replica = txn.fields_replica()?;
            let Some(writer) = replica.writer else {
                return Ok(None);
            };
            Ok(Some((writer, txn.fields_front()?.unwrap_or(replica.next))))
        })
    }

    /// docs/spec/sync/reclaim.yaml, Ahead: the deployment admitted the replica's writer through
    /// `counter`, a push, and its next record mints from `clock`; past every push the store
    /// authored, a copy's: the replica's next push moves past it, its clock past every id the
    /// copy minted, and it is reclaimed through it. Whether it was past.
    pub fn ahead(&self, counter: u64, clock: u64) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| txn.fields_past(txn.fields_replica()?, counter.saturating_add(1), clock))
        })
    }

    /// The counter a reclaim named, when one stands.
    pub fn reclaim(&self) -> Result<Option<u64>, StorageError> {
        self.store.read(|txn| Ok(txn.fields_replica()?.reclaimed))
    }

    /// docs/spec/sync/peers.yaml, Moved: the retired writer's counter the writer's push 0 is,
    /// where its rotation moved records to it, which its push 0 states.
    pub fn succeeded(&self) -> Result<Option<u64>, StorageError> {
        self.store.read(|txn| Ok(txn.fields_replica()?.from))
    }

    /// docs/spec/mutations/admission.yaml, Clock
    pub fn reclock(&self, counter: u64, clock: u64) -> Result<(), StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.fields_reclock(counter, clock)))
    }

    /// Drops every fold the device holds in memory, as a rolled-back transaction does.
    pub fn forget(&self) {
        drop(self.store.read(|txn| {
            txn.fields_forget();
            Ok::<_, StorageError>(())
        }));
    }

    /// How many folds the device holds in memory.
    #[must_use]
    pub fn resident(&self) -> usize {
        self.store
            .read(|txn| Ok::<_, StorageError>(txn.store().fields.lock().resident()))
            .unwrap_or(0)
    }

    /// How many feed reads the store holds as standing.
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
