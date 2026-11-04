use std::collections::BTreeMap;

use sequence::{Answer, Capability, Entry, Failure, Kind, Own, Record, Writer};
use value::Value;

use super::scoped;
use crate::fields::{Authored, Disclosed, Fed, Field, Pinned, Replica};
use crate::keyspace::holders::Mark;
use crate::store::StorageError;
use crate::AuthoritativeApplyResult;

scoped! {
    /// The device's collaborative fields under the sequenced protocol (`crate::fields`): what a
    /// mutation's handler reads and authors, and what the replica sends and applies. Each call is
    /// one store transaction.
    Fields
}

impl Fields<'_> {
    /// The writer this partition's records are named by.
    pub fn bind(&self, writer: Writer) -> Result<(), StorageError> {
        self.store.lock().fields_bind(writer)
    }

    /// A push of the replica was answered reclaimed or acked: the deployment settled it through
    /// counter `through`, as the device keeps its counters. The store takes a fresh replica
    /// (`Replica::rotate`) once every record through it is answered.
    pub fn reclaimed(&self, through: u64) -> Result<(), StorageError> {
        self.store.lock().fields_reclaimed(through)
    }

    /// The replica's pins as the deployment took them from its pushes, by field name.
    pub fn pins(&self) -> Result<Vec<Pinned>, StorageError> {
        self.store.lock().fields_pins()
    }

    /// The deployment took these pins: each field's pin is kept, or forgotten with no seq.
    pub fn pinned(&self, pins: &[(String, Option<u64>)]) -> Result<(), StorageError> {
        self.store.lock().fields_pinned(pins)
    }

    /// docs/spec/fields/pins.yaml, Opened
    pub fn unpin(&self, names: &[(String, bool)]) -> Result<(), StorageError> {
        self.store.lock().fields_mark(Mark::Unpinned, names)
    }

    /// docs/spec/fields/feeds.yaml, Parked
    pub fn park(&self, names: &[(String, bool)]) -> Result<(), StorageError> {
        self.store.lock().fields_mark(Mark::Parked, names)
    }

    /// The replica: its writer, the counter its next record takes, and its clock.
    pub fn replica(&self) -> Result<Replica, StorageError> {
        self.store.lock().fields_replica()
    }

    /// A field a row this device inserts creates: held empty at seq 0.
    #[cfg(feature = "bench")]
    pub fn create(&self, field: &Field<'_>) -> Result<(), StorageError> {
        self.store.lock().fields_create(field)
    }

    /// A page disclosed the field at `seq`, minting `cap`: answers the seq the device holds it
    /// at, which its feed follows from, whether it reads there and its mark. The field reads once
    /// it holds `seq`; one the device created reads from its start.
    pub fn hold(
        &self,
        field: &Field<'_>,
        seq: u64,
        cap: Option<[u8; 16]>,
    ) -> Result<(u64, bool, Option<[u8; 16]>), StorageError> {
        self.store.lock().fields_hold(field, seq, cap)
    }

    /// The overlay: canonical(S) and the pending records, by the rank law. `FieldPending` when the
    /// device does not hold the field, or has not reached the seq its page disclosed.
    #[cfg(feature = "bench")]
    pub fn read(&self, field: &Field<'_>) -> Result<Value, StorageError> {
        self.store.lock().fields_read(field)
    }

    /// The overlay as the store keeps it and as a fold of every pending record gives it again,
    /// each with its root: the bench's parity check, never shipped.
    #[cfg(feature = "bench")]
    pub fn parity(&self, field: &Field<'_>) -> Result<crate::fields::Parity, StorageError> {
        self.store.lock().fields_parity(field)
    }

    /// Whether every search index over `field` holds the terms its text renders: the bench's
    /// audit, never shipped.
    #[cfg(feature = "bench")]
    pub fn audit(&self, field: &Field<'_>) -> Result<bool, StorageError> {
        self.store.lock().fields_audit(field)
    }

    /// Whether any field `places` names (table, row, field) holds a record of this replica its
    /// feed has not brought back.
    pub fn ahead(&self, places: &[(String, String, String)]) -> Result<bool, StorageError> {
        self.store.lock().fields_ahead(places)
    }

    /// The field of row `row` named `field` as the deployment renders it at exactly `seq`, which a
    /// retained result names by reference, each id in it named as a run's read names it, and the
    /// minted ids it left unnamed (docs/spec/storage/ids.md, Unnamed): none while the device holds
    /// it at another seq.
    pub fn canonical(
        &self,
        table: &str,
        row: &str,
        field: &str,
        seq: u64,
    ) -> Result<Option<(Value, Vec<String>)>, StorageError> {
        let txn = self.store.lock();
        let Some(mut value) = txn.fields_canonical(table, row, field, seq)? else {
            return Ok(None);
        };
        let def = txn.store().def(table)?;
        txn.localize_ids(&def, field, &mut value)?;
        Ok(Some((value, txn.unnamed())))
    }

    /// A mutation's writes to collaborative fields, each value diffed against its field's overlay
    /// (model A's write law): one record under the mutation's `counter`, held unsent, of no field
    /// when every value equals its base or the mutation wrote none. Every replicated mutation
    /// takes one, in commit order, in the transaction that queues its push; `mutation` is the
    /// queued push's mutation id, which pairs them when the replica sends it.
    #[cfg(feature = "bench")]
    pub fn author(
        &self,
        counter: u64,
        mutation: &str,
        written: &[(Field<'_>, Value)],
    ) -> Result<Record, StorageError> {
        self.store
            .lock()
            .fields_author(counter, mutation, written)
            .map(|(record, _)| record)
    }

    /// Every record the replica holds unresolved, oldest first, as last sent or authored, with
    /// its mutation and whether its push answered it: a record leaves once answered and, merged,
    /// once the feed brought its entries, so until its answer it can be sent again unchanged.
    #[cfg(feature = "bench")]
    pub fn records(&self) -> Result<Vec<Authored>, StorageError> {
        self.store.lock().fields_records()
    }

    /// Where record `counter`, which the replica holds unresolved, writes the field named
    /// `name`: its table, row and field.
    pub fn place(
        &self,
        counter: u64,
        name: &[u8],
    ) -> Result<Option<(String, String, String)>, StorageError> {
        self.store.lock().fields_place(counter, name)
    }

    /// The kind the schema declares for `table`'s collaborative `field`.
    pub fn kind(&self, table: &str, field: &str) -> Result<Kind, StorageError> {
        self.store.lock().fields_kind(table, field)
    }

    /// How many reads met a field a held page disclosed that the device has not reached yet: a
    /// mutation refused `FieldPending` while it moved waits, online, for the field to land.
    #[must_use]
    pub fn loads(&self) -> u64 {
        self.store.lock().fields_loads()
    }

    /// How many reads met a field the device does not hold, disclosed by a held page or not.
    #[must_use]
    pub fn met(&self) -> u64 {
        self.store.lock().fields_met()
    }

    /// How many times a collaborative field's value was rendered from its engine state.
    #[cfg(feature = "bench")]
    #[must_use]
    pub fn renders(&self) -> u64 {
        self.store.lock().fields_renders()
    }

    /// Whether a record the replica's push answered awaits its entries through the feed.
    pub fn answered(&self) -> Result<bool, StorageError> {
        self.store.lock().fields_answered()
    }

    /// Whether a Head entry the replica's receipt waits for has not landed (`Mark::Heading`).
    pub fn heading(&self) -> Result<bool, StorageError> {
        self.store.lock().fields_heading()
    }

    /// The lowest floor each field of `names` is held at, in their order: of the device's
    /// unresolved records there and of the reads its queued mutations fold. None for a field
    /// neither holds.
    pub fn floors(&self, names: &[String]) -> Result<Vec<Option<u64>>, StorageError> {
        self.store.lock().fields_floors(names)
    }

    /// Whether a device record or a queued mutation's read holds each field of `names`, in order.
    pub fn unresolved(&self, names: &[String]) -> Result<Vec<bool>, StorageError> {
        self.store.lock().fields_unresolved(names)
    }

    /// Whether any record of `counters` is one the replica holds and its push has not answered.
    pub fn unanswered(&self, counters: &[u64]) -> Result<bool, StorageError> {
        self.store.lock().fields_unanswered(counters)
    }

    /// The newest counter of the replica's writer, as the wire counts it, whose push the store
    /// holds answered (docs/spec/mutations/admission.yaml, Partitioned).
    pub fn acked(&self) -> Result<Option<u64>, StorageError> {
        self.store.lock().fields_acked()
    }

    /// Whether a record through counter `through` is one the replica holds and its push has not
    /// answered.
    pub fn behind(&self, through: u64) -> Result<bool, StorageError> {
        self.store.lock().fields_behind(through)
    }

    /// Whether a record the replica sent awaits its push's answer.
    pub fn awaiting(&self) -> Result<bool, StorageError> {
        self.store.lock().fields_awaiting()
    }

    /// The records the replica's push answered, then the next `limit` of [`Self::records`], from
    /// counter `from`, each
    /// not in flight as it goes now, at the seq it was authored on. None is marked sent:
    /// [`Self::send`] marks what the replica sends.
    pub fn batch(&self, from: u64, limit: usize) -> Result<Vec<Authored>, StorageError> {
        self.store.lock().fields_batch(from, limit)
    }

    /// docs/spec/mutations/admission.yaml, Based
    pub fn based(
        &self,
        mutation: &str,
        bases: &[crate::types::push::Base],
    ) -> Result<Vec<Option<Capability>>, StorageError> {
        self.store.lock().fields_based(mutation, bases)
    }

    /// The replica sends `sent`, records [`Self::batch`] answered, each kept as it went and
    /// marked sent.
    pub fn send(&self, sent: &[&Record]) -> Result<(), StorageError> {
        self.store.lock().fields_send(sent)
    }

    /// Records of `counters` a call carried whose answer admitted none of them (rolled back, cut,
    /// or out of order): each goes again, as one the deployment never held.
    pub fn again(&self, counters: &[u64]) -> Result<(), StorageError> {
        self.store.lock().fields_again(counters)
    }

    /// docs/spec/fields/disclosure.yaml, Receipt
    pub fn placing(&self, names: &[(String, bool)]) -> Result<(), StorageError> {
        self.store.lock().fields_mark(Mark::Placing, names)
    }

    /// docs/spec/fields/disclosure.yaml, Receipt
    pub fn receipts(&self) -> Result<Vec<(String, u64, bool)>, StorageError> {
        self.store.lock().fields_receipts()
    }

    pub fn dropped(&self) -> Result<Vec<Disclosed>, StorageError> {
        self.store.lock().fields_marked(Mark::Dropped)
    }

    pub fn draining(&self) -> Result<Vec<Disclosed>, StorageError> {
        self.store.lock().fields_marked(Mark::Draining)
    }

    pub fn followed(&self) -> Result<Vec<Disclosed>, StorageError> {
        self.store.lock().fields_marked(Mark::Followed)
    }

    pub fn unpinned(&self) -> Result<Vec<String>, StorageError> {
        self.store.lock().fields_names(Mark::Unpinned)
    }

    pub fn parked(&self) -> Result<Vec<String>, StorageError> {
        self.store.lock().fields_names(Mark::Parked)
    }

    pub fn pinning(&self) -> Result<Vec<Disclosed>, StorageError> {
        self.store.lock().fields_marked(Mark::Pinning)
    }

    pub fn every(&self) -> Result<Vec<Disclosed>, StorageError> {
        self.store.lock().fields_every()
    }

    pub fn disclosed(&self, name: &str) -> Result<bool, StorageError> {
        self.store.lock().fields_disclosed(name)
    }

    /// Whether a page disclosed the field named `name` lazily, the reference its merge carries
    /// (docs/spec/fields/disclosure.yaml, Absent).
    pub fn started(&self, name: &str) -> Result<bool, StorageError> {
        self.store.lock().fields_lazy(name)
    }

    /// The first page, by the order pages were first held, that discloses the field
    /// (docs/spec/fields/feeds.yaml, Joined).
    pub fn discloser(&self, name: &str) -> Result<Option<u64>, StorageError> {
        self.store.lock().fields_discloser(name)
    }

    pub fn disclosers(&self, name: &str) -> Result<Vec<(u64, String)>, StorageError> {
        self.store.lock().fields_disclosers(name)
    }

    pub fn sealed(&self, field: &Field<'_>) -> Result<bool, StorageError> {
        self.store.lock().fields_sealed(field)
    }

    pub fn pin_of(&self, name: &str) -> Result<Option<u64>, StorageError> {
        self.store.lock().fields_pin_of(name)
    }

    /// Each record of `counters`' after-image of `field`
    /// (docs/spec/mutations/revisions.yaml, `AfterImage`), what an archive of it holds: `None` for
    /// one that is not pending there.
    #[cfg(feature = "bench")]
    pub fn images(
        &self,
        field: &Field<'_>,
        counters: &[u64],
    ) -> Result<Vec<Option<Value>>, StorageError> {
        self.store
            .lock()
            .fields_images((field.at.table, field.at.row_id, field.at.field), counters)
    }

    /// Whether the store holds the field at all, disclosed or created.
    pub fn held(&self, field: &Field<'_>) -> Result<bool, StorageError> {
        self.store
            .lock()
            .fields_held(field.at.table, field.at.row_id, field.at.field)
    }

    /// Forgets a field no held page discloses any more: whether it left the store. One that this
    /// replica's records are still pending in stays until they resolve.
    pub fn release(&self, field: &Field<'_>) -> Result<bool, StorageError> {
        self.store
            .lock()
            .fields_release(field, None)
            .map(|(released, ..)| released)
    }

    /// docs/spec/fields/disclosure.yaml, Follow
    pub fn let_go(
        &self,
        field: &Field<'_>,
        heads: &[(u64, Option<Failure>)],
    ) -> Result<(bool, AuthoritativeApplyResult, bool), StorageError> {
        self.store.lock().fields_release(field, Some(heads))
    }

    /// docs/spec/fields/disclosure.yaml, Shown
    pub fn shown(&self) -> Result<Vec<crate::fields::Shown>, StorageError> {
        self.store.lock().fields_shown_list()
    }

    /// docs/spec/sync/push.yaml, Forward
    pub fn reshow(
        &self,
        shown: &[(String, Value)],
    ) -> Result<Vec<crate::fields::Shown>, StorageError> {
        self.store.lock().fields_reshow(shown)
    }

    pub fn unshow(&self, names: &[String]) -> Result<Vec<String>, StorageError> {
        self.store.lock().fields_unshow(names)
    }

    /// docs/spec/fields/sequencer.yaml, Lag
    pub fn headed(
        &self,
        name: &str,
        counter: u64,
    ) -> Result<Option<(String, String, String)>, StorageError> {
        self.store.lock().fields_headed(name, counter)
    }

    /// docs/spec/mutations/delete.yaml, Gone
    pub fn gone(&self, field: &Field<'_>) -> Result<(), StorageError> {
        self.store.lock().fields_gone(field)
    }

    /// A push's answer for one record: a merge waits for the feed; a Head stays shown as written
    /// until the feed brings the deployment's write for it (`Entry::head_of`), and leaves then,
    /// its after-image archived; `none` and a refusal archive its after-image and take it out of
    /// the pending set; `OutOfOrder` settles nothing and writes nothing; `Clock` has it
    /// and every record after it mint again past `clock`, and sends them again at the next
    /// batch.
    pub fn settle(&self, answer: &Answer) -> Result<(), StorageError> {
        self.store
            .lock()
            .fields_settle(answer, None, &[], &[])
            .map(|_| ())
    }

    pub fn seq(&self, field: &Field<'_>) -> Result<u64, StorageError> {
        self.store.lock().fields_seq(field)
    }

    /// The highest seq the replica's pin of the field may stand at: the lowest floor of its
    /// pending records there, else the seq the store holds it at. None when the store holds no
    /// such field.
    pub fn pin(&self, field: &Field<'_>) -> Result<Option<u64>, StorageError> {
        self.store.lock().fields_pin(field)
    }

    /// One feed answer page, with each Head entry's record as the deployment wrote it, by seq,
    /// and the capability it hands (its seq and seal) and its seq's mark, kept with the entries
    /// it applies so a reopened store follows the field under the newest.
    pub fn answer(
        &self,
        field: &Field<'_>,
        entries: &[Entry],
        heads: &BTreeMap<u64, Own>,
        capability: Option<(u64, [u8; 16])>,
        mark: Option<(u64, [u8; 16])>,
    ) -> Result<Fed, StorageError> {
        self.store
            .lock()
            .fields_answer(field, entries, heads, capability, mark)
    }

    /// The counters of the field's pending records, oldest first: what `snapshot.open` takes.
    pub fn pending(&self, field: &Field<'_>) -> Result<Vec<u64>, StorageError> {
        self.store.lock().fields_pending(field)
    }

    /// One page of snapshot answer `answer` (the id its open answered): a plain text's pages
    /// are each a page's key and the page (its order and view pages), any other
    /// kind's entries of the ops that build its visible state from empty. The last (`root`, with
    /// a plain text's tops, `v2::Roots` encoded) installs it. A page of another answer than the
    /// one staged clears what that one staged first. Answers, on the last page, the records the
    /// snapshot holds, or `Err` naming a root that did not check. The last keeps `capability`,
    /// the one the snapshot's open handed, and `mark`, its seq's, with what it installs.
    #[expect(clippy::too_many_arguments, reason = "one snapshot page's parts")]
    pub fn stage(
        &self,
        field: &Field<'_>,
        answer: &[u8],
        seq: u64,
        pages: &[Vec<u8>],
        root: Option<([u8; 32], &[u8])>,
        held: &[u64],
        capability: Option<(u64, [u8; 16])>,
        mark: Option<[u8; 16]>,
    ) -> Result<Result<Option<Vec<u64>>, String>, StorageError> {
        self.store
            .lock()
            .fields_stage(field, answer, seq, pages, root, held, capability, mark)
    }
}
