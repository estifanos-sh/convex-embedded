//! The feed lane (docs/spec/fields/feeds.yaml, Feed; docs/spec/fields/disclosure.yaml, Capability): the
//! fields' feeds, their snapshots and their release. docs/spec/fields/feeds.yaml, Joined

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;
use std::sync::Arc;

use sequence::Kind;
use storage::{Fed, Field, FieldAt, WIRE_ENDPOINT_PULL, WIRE_ENDPOINT_PUSH};
use value::Limits;

use super::{
    dispatch::{local_id_of, PushLane},
    ops::Waiter,
    session::{capability_refusal, capability_refused, function_result_error, Session},
    subscription::{Disclosure, Row},
};
use crate::{
    feed::FeedPage,
    protocol,
    pull::{Capability, Disclosed, PullMerge},
    snapshot::{Opened, Snapshot, SnapshotPage},
    sync::{FunctionResult, QueryId, SubscriberId, Value},
    ChangedRow, ConvexArgs, RemoteError, RemoteResult, RemoteTick,
};

/// A field as the store's jobs address it: where the store files it, its `fieldRef` and its
/// kind, owned so a job can carry it.
#[derive(Clone)]
struct Place {
    table: String,
    row: String,
    field: String,
    reference: String,
    kind: Kind,
}

impl Place {
    fn field(&self) -> Field<'_> {
        Field::new(
            FieldAt::new(&self.table, &self.row, &self.field),
            self.reference.as_bytes(),
            &self.kind,
        )
    }

    fn changed(&self) -> ChangedRow {
        ChangedRow {
            table: self.table.clone(),
            id: self.row.clone(),
            fields: vec![self.field.clone()],
        }
    }
}

/// One field the device holds: where, the seq it holds, the newest capability a disclosure or
/// answer handed it (none for a field a page disclosed unsealed, at seq 0) and its feed.
struct Feed {
    place: Place,
    seq: u64,
    /// Whether the device reads the field at `seq`: one it created holds its log from its start,
    /// so its feed goes on from there rather than installing a snapshot.
    ready: bool,
    capability: Option<Capability>,
    follows: bool,
    tails: Option<u64>,
    /// The oldest seq the field keeps but for pins, as its feed last answered.
    kept: u64,
}

struct Tails {
    subscriber: SubscriberId,
    fields: Vec<String>,
}

/// The fields a page write's manifests hold, each by the index of its row, and the rows of those
/// released.
type Holds = (Vec<(usize, Held)>, Vec<ChangedRow>);

/// A field as a page disclosed it, held by the store.
struct Held {
    reference: String,
    feed: Feed,
}

/// The feeds a replica follows (docs/spec/fields/feeds.yaml, `HeldFields`).
#[derive(Default)]
pub(crate) struct Feeds {
    /// Every field the device holds, by `fieldRef`.
    held: BTreeMap<String, Feed>,
    tails: BTreeMap<u64, Tails>,
    queries: BTreeMap<QueryId, u64>,
    numbered: u64,
    joining: BTreeSet<String>,
    /// docs/spec/fields/feeds.yaml, Split
    ending: BTreeMap<u64, Option<usize>>,
    /// The newest result stamp the lane has looked through.
    seen: u64,
    /// The fields whose feed cannot continue the seq the device holds: each installs a snapshot.
    due: BTreeSet<String>,
    /// The due fields to look at for their snapshot: all but those parked in `waiting` until a push
    /// answer names them.
    looking: BTreeSet<String>,
    /// The fields each held page discloses, sorted, by the page's store subscription and the row
    /// each is a field of: each page write replaces what it discloses of the rows it carries. One
    /// map over every page and row, so no page or row keeps a tree of its own.
    pages: BTreeMap<(Arc<str>, Row), Vec<String>>,
    /// The held pages that disclose each field, by `fieldRef` and store subscription, each page's
    /// key the one `pages` keeps.
    holders: BTreeSet<(String, Arc<str>)>,
    /// Fields no held page discloses that a record of this replica is still pending in: each
    /// is followed until its records resolve, then released.
    draining: BTreeSet<String>,
    /// The identity partition the feeds were rebuilt in from the store, once they were.
    partition: Option<String>,
    /// The pages to read again: each discloses a field whose feed the deployment refused under
    /// the capability the device holds (its log moved past it), so it discloses a newer one.
    stale: BTreeSet<String>,
    /// The fields whose pin the push lane looks at again: held or released since it last took
    /// them, or whose feed answered a `kept` past the one before.
    pinning: BTreeSet<String>,
    /// The fields whose first pin the deployment refused, with the capability it refused: each is
    /// pinned again once a page discloses it under another.
    redisclosing: BTreeMap<String, Capability>,
    /// The fields whose feed answer, or whose snapshot, waits for the push of a record of this
    /// replica its entries name, or that the snapshot would name, to be answered: whether the
    /// deployment's record under this writer and counter is this store's only the answer tells.
    /// The answer stays unread until then, and the push lane sends meanwhile.
    waiting: BTreeSet<String>,
    /// The fields whose snapshot waits for every record this replica sent to be answered: a Head
    /// one names may place in the field before the open lands, which only the answer tells
    /// (docs/spec/fields/feeds.yaml, Snapshot). The push lane sends meanwhile.
    behind: BTreeSet<String>,
    /// The fields whose snapshot the deployment refused to open under the capability named (its
    /// log moved past it before the open landed): each opens again once a page discloses it
    /// under another.
    reopening: BTreeMap<String, Capability>,
    /// The snapshots being installed, by field, each at the request it owes or has on the wire.
    /// Every field that owes one opens at once, and the fields at one step go in one request: the
    /// deployment holds each replica's snapshot of each field apart, and the store stages each
    /// field's pages apart, so a page that discloses many fields waits for one install's round
    /// trips, not their sum.
    installs: BTreeMap<String, (Install, Step)>,
    /// Each snapshot request on the wire, by the number its answer names: its endpoint, the key
    /// its answers stand under, and the fields it names, in its order.
    asking: BTreeMap<u32, (&'static str, &'static str, Vec<String>)>,
    /// The installs whose next request is not yet on the wire.
    owing: BTreeSet<String>,
    /// The number the next snapshot request answers under.
    next: u32,
    /// The reads whose hold answered, numbered as the rows lane numbered them: a snapshot opened
    /// ahead of one whose disclosure is not held once its page writes land lets go.
    decided: BTreeSet<u64>,
}

/// A snapshot install under way: its field and where the store files it, the capability its open
/// showed, the counters of the pending records the open named, and whether the disclosure that
/// showed it is held.
struct Install {
    reference: String,
    capability: Capability,
    place: Place,
    pending: Vec<u64>,
    disclosing: Disclosing,
}

/// Where the disclosure an install opened under stands (docs/spec/fields/feeds.yaml, Snapshot).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Disclosing {
    /// Held in the store with the page that discloses it.
    Held,
    /// Read, opened beside its hold, the read numbered as the rows lane numbered it.
    Read(u64),
    /// Never held: its hold answered and its page writes landed without it.
    Lost,
}

/// Which of an install's requests is on the wire.
enum Step {
    /// `open`.
    Opening,
    /// `open` answered, at `at`, before the disclosure was held: its answer waits for it.
    Parked { opened: Value, at: Option<f64> },
    /// A page `read` under `hold`, from `after`.
    Reading {
        opened: Opened,
        hold: String,
        after: Vec<u8>,
    },
    /// `close` of `hold`, with what staging answered: the records the snapshot installed or what
    /// did not check, or nothing when a read was refused.
    Closing {
        opened: Opened,
        hold: String,
        staged: Option<Result<Option<Vec<u64>>, String>>,
    },
}

impl Feeds {
    /// Whether a snapshot is being installed: no batch is authored meanwhile, since the snapshot
    /// authors the device's pending records again on what it installs.
    pub(crate) fn installing(&self) -> bool {
        !self.installs.is_empty()
    }

    /// Whether a field's feed answer or snapshot waits for a record's push to be answered.
    pub(crate) fn waiting(&self) -> bool {
        !self.waiting.is_empty() || !self.behind.is_empty()
    }

    /// Whether the feeds stand rebuilt from what the store holds.
    pub(crate) fn restored(&self) -> bool {
        self.partition.is_some()
    }

    /// The fields whose pin may have moved since the push lane last took them.
    pub(crate) fn pinning(&mut self) -> BTreeSet<String> {
        std::mem::take(&mut self.pinning)
    }

    /// Every field the device holds, for a replica the store took on, which pins none of them.
    pub(crate) fn repin(&mut self) {
        self.pinning.extend(self.held.keys().cloned());
    }

    /// The deployment refused the first pin of each of `refused` under the capability named: each
    /// page that discloses the field is read again, and its pin is looked at once a page discloses
    /// it under another capability, so a refusal costs a page's read, never a pin a turn.
    pub(crate) fn refused(&mut self, refused: BTreeMap<String, Capability>) {
        for (reference, capability) in refused {
            if !self.held.contains_key(&reference) {
                continue;
            }
            self.stale.extend(self.disclosing(&reference));
            self.redisclosing.insert(reference, capability);
        }
    }

    /// How many fields' pins wait for the push lane to look at them.
    pub(crate) fn unpinned(&self) -> usize {
        self.pinning.len()
    }

    /// What the device holds of `reference` for its pin: the seq it holds the field at, the
    /// oldest seq the field keeps but for pins, and the capability that shows a page disclosed it.
    /// Nothing once the field left the device, or while no page has disclosed it under a
    /// capability. A field at seq 0 is pinned too: a record standing on base 0 merges only with
    /// the field's log since its start, which only a pin keeps.
    pub(crate) fn pin(&self, reference: &str) -> Option<(u64, u64, &Capability)> {
        let feed = self.held.get(reference)?;
        Some((feed.seq, feed.kept, feed.capability.as_ref()?))
    }

    /// The highest seq the store lets the replica pin `reference` at: the lowest floor of its
    /// pending records there, else the seq the store holds it at (`fields().pin`). The feed's own
    /// seq can run ahead of the store's, so a pin never stands on it. None once the field left.
    pub(crate) fn ceiling(&self, session: &Session, reference: &str) -> RemoteResult<Option<u64>> {
        let Some(feed) = self.held.get(reference) else {
            return Ok(None);
        };
        let place = feed.place.clone();
        session
            .store
            .read(move |store| Ok(store.fields().pin(&place.field())?))
    }

    /// Where each of `references` is filed, of those the device follows under a page's
    /// capability past seq 0: its feed is subscribed, or its snapshot owed. A Head'ed record waits
    /// only in those for the entries its run queued beyond the fields it writes, and follows no
    /// other (docs/spec/fields/disclosure.yaml, Follow).
    pub(crate) fn followed(&self, references: &[String]) -> Vec<(String, String, String)> {
        references
            .iter()
            .filter_map(|reference| {
                let feed = self.held.get(reference)?;
                let live = feed.follows || self.due.contains(reference);
                let sealed = feed
                    .capability
                    .as_ref()
                    .is_some_and(|capability| capability.seq > 0);
                (live && sealed).then(|| {
                    let place = &feed.place;
                    (place.table.clone(), place.row.clone(), place.field.clone())
                })
            })
            .collect()
    }

    /// Whether a field waits for its snapshot.
    pub(crate) fn owed(&self) -> bool {
        !self.due.is_empty()
    }

    /// The page whose store subscription was `from` is held under `to`: its hold named the page
    /// its read staged (docs/spec/sync/pages.yaml, Staged).
    pub(crate) fn named(&mut self, from: &str, to: &str) {
        let staged = self.page(from);
        let named = self.page(to);
        let rows = self
            .rows(&staged)
            .map(|(row, _)| (Arc::clone(&staged), row.clone()))
            .collect::<Vec<_>>();
        for key in rows {
            let Some(references) = self.pages.remove(&key) else {
                continue;
            };
            for reference in &references {
                let mut holder = (reference.clone(), Arc::clone(&staged));
                if self.holders.remove(&holder) {
                    holder.1 = Arc::clone(&named);
                    self.holders.insert(holder);
                }
            }
            self.pages.insert((Arc::clone(&named), key.1), references);
        }
        if self.stale.remove(from) {
            self.stale.insert(to.to_owned());
        }
    }

    /// The pages whose fields' feeds were refused since the last call, by store subscription.
    pub(crate) fn stale(&mut self) -> BTreeSet<String> {
        std::mem::take(&mut self.stale)
    }

    /// Rebuilds the feeds, once per partition, from what the store holds
    /// (docs/spec/fields/feeds.yaml, Durable).
    pub(crate) fn restore(&mut self, session: &mut Session) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        if self.partition.is_some() {
            return Ok(tick);
        }
        let (partition, pages, disclosed) = session.store.read(|store| {
            let mut pages = Vec::new();
            for page in store.remote().held().list()? {
                let rows = store.remote().held().disclosed(&page.subscription)?;
                pages.push((page.subscription, rows));
            }
            Ok((store.identity().key(), pages, store.fields().list()?))
        })?;
        self.partition = Some(partition);
        let mut restored = Vec::new();
        for field in disclosed {
            let reference = String::from_utf8_lossy(&field.name).into_owned();
            let feed = Feed {
                place: Place {
                    table: field.table,
                    row: field.row,
                    field: field.field,
                    reference: reference.clone(),
                    kind: field.kind,
                },
                seq: field.seq,
                ready: field.ready,
                capability: Some(Capability {
                    seq: field.due,
                    cap: value::Hex::encode(&field.cap),
                }),
                follows: false,
                tails: None,
                kept: 0,
            };
            if !self.held.contains_key(&reference) {
                self.pinning.insert(reference.clone());
            }
            self.held.entry(reference.clone()).or_insert(feed);
            restored.push(reference);
        }
        for (page, rows) in pages {
            let rows = rows
                .into_iter()
                .map(|(member, references)| {
                    (
                        (member.table, member.server_document_id),
                        references.into_iter().collect(),
                    )
                })
                .collect();
            self.adopt(session, &mut tick, &page, None, rows, &[])?;
        }
        for reference in restored {
            if self.held.contains_key(&reference) && self.holding(&reference).next().is_none() {
                self.release(session, &mut tick, &reference)?;
            }
        }
        Ok(tick)
    }

    /// The session's identity negotiation moved the store to `partition`: the feeds of the one it
    /// left end, and are rebuilt from the store in the new one.
    pub(crate) fn moved(&mut self, session: &mut Session, partition: &str) {
        if self
            .partition
            .as_deref()
            .is_none_or(|held| held == partition)
        {
            return;
        }
        for tails in std::mem::take(&mut self.tails).into_values() {
            session.base.unsubscribe(tails.subscriber);
        }
        // `next` goes on: a snapshot request the left partition put on the wire answers under
        // its number later, and must find no request of this one under it.
        *self = Self {
            seen: self.seen,
            next: self.next,
            numbered: self.numbered,
            ..Self::default()
        };
    }

    /// A page write under the store subscription `page` landed: the fields it discloses of the
    /// rows it carries are each held in the store at the seq and under the capability the page
    /// disclosed, and followed from the seq the store holds it at, and the ones the page disclosed
    /// of those rows, or of the rows it let go of, that it no longer does lose it as a holder; the
    /// rows it does not carry keep what they disclosed. A field the device holds nothing of while
    /// the page discloses a later seq installs a snapshot of the head rather than read the whole
    /// log, whatever its kind. A field at seq 0 is held empty and followed only while it drains,
    /// since its start runs the page again. A field a page discloses lazily that the device holds
    /// with no page behind it (one of a row it inserted, or one it held before it reopened)
    /// leaves it as a field no page discloses does, so it is never read empty.
    pub(crate) fn disclose(
        &mut self,
        session: &mut Session,
        page: &str,
        disclosure: Disclosure,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = self.restore(session)?;
        let Disclosure {
            members,
            rows,
            removed,
        } = disclosure;
        let mut carried = Vec::with_capacity(rows.len());
        let mut merges = Vec::new();
        for (index, (row, row_merges)) in rows.into_iter().enumerate() {
            let mut references = BTreeSet::new();
            for merge in row_merges {
                if self.known(&merge) {
                    references.insert(merge.reference);
                } else if !matches!(merge.disclosed, Disclosed::Lazy)
                    || !self.held.contains_key(&merge.reference)
                {
                    merges.push((index, merge));
                }
            }
            carried.push((row, references));
        }
        let (held, released) = Self::hold(session, merges)?;
        for row in released {
            tick.row(row);
        }
        for (index, Held { reference, feed }) in held {
            if let Some((_, references)) = carried.get_mut(index) {
                references.insert(reference.clone());
            }
            // docs/spec/fields/feeds.yaml, Arrives
            if feed.ready && !self.held.contains_key(&reference) {
                tick.row(feed.place.changed());
            }
            self.held_again(reference, feed);
        }
        self.adopt(
            session,
            &mut tick,
            page,
            members.as_ref(),
            carried,
            &removed,
        )?;
        Ok(tick)
    }

    /// Holds each field `merges` discloses in the store at the seq and under the capability
    /// disclosed, by the index of the row it is a field of, and releases each one disclosed lazily
    /// that the store holds with no page behind it, answering its row.
    fn hold(session: &Session, merges: Vec<(usize, PullMerge)>) -> RemoteResult<Holds> {
        if merges.is_empty() {
            return Ok((Vec::new(), Vec::new()));
        }
        session.store.write(move |store| {
            let mut held = Vec::new();
            let mut released = Vec::new();
            for (index, merge) in merges {
                let place = Place {
                    row: local_id_of(store, &merge.table, &merge.id)?,
                    kind: store.fields().kind(&merge.table, &merge.field)?,
                    table: merge.table,
                    field: merge.field,
                    reference: merge.reference,
                };
                let capability = match merge.disclosed {
                    Disclosed::Lazy => {
                        let field = place.field();
                        if store.fields().held(&field)? && store.fields().release(&field)? {
                            released.push(place.changed());
                        }
                        continue;
                    }
                    Disclosed::Unsealed => None,
                    Disclosed::Sealed(capability) => Some(capability),
                };
                let (at, cap) = capability
                    .as_ref()
                    .map_or((0, None), |capability| (capability.seq, capability.bytes()));
                let (seq, ready) = store.fields().hold(&place.field(), at, cap)?;
                held.push((
                    index,
                    Held {
                        reference: place.reference.clone(),
                        feed: Feed {
                            place,
                            seq,
                            ready,
                            capability,
                            follows: false,
                            tails: None,
                            kept: 0,
                        },
                    },
                ));
            }
            Ok((held, released))
        })
    }

    /// `reference`, as a page disclosed it, is held: a field the driver already follows takes up
    /// a newer capability, and any other is followed from here.
    fn held_again(&mut self, reference: String, feed: Feed) {
        if let Some(known) = self.held.get_mut(&reference) {
            if let Some(capability) = feed.capability {
                match &known.capability {
                    Some(held) if held.seq > capability.seq => {}
                    Some(_) => known.capability = Some(capability),
                    None => {
                        known.capability = Some(capability);
                        self.pinning.insert(reference.clone());
                    }
                }
            }
            if self
                .redisclosing
                .get(&reference)
                .is_some_and(|refused| known.capability.as_ref() != Some(refused))
            {
                self.redisclosing.remove(&reference);
                self.pinning.insert(reference.clone());
            }
            self.raised(&reference);
        } else {
            self.pinning.insert(reference.clone());
            self.held.insert(reference, feed);
        }
    }

    /// Whether the driver already follows the field `merge` discloses at the seq it discloses,
    /// or past it: holding it again changes nothing in the store or here, and it only stays
    /// among the page's.
    fn known(&self, merge: &PullMerge) -> bool {
        let Some(feed) = self.held.get(&merge.reference) else {
            return false;
        };
        if self.redisclosing.contains_key(&merge.reference) {
            return false;
        }
        match &merge.disclosed {
            Disclosed::Lazy => false,
            Disclosed::Unsealed => true,
            Disclosed::Sealed(capability) => feed
                .capability
                .as_ref()
                .is_some_and(|held| held.seq >= capability.seq),
        }
    }

    /// `page` now discloses `rows`' fields in place of what it disclosed of them, and nothing of
    /// the rows `removed`, nor, when `members` names every row it holds, of any other: each field
    /// it newly discloses gains it as a holder, each it no longer does loses it, and a field no
    /// page holds any more is released. Every field the rows carried disclose that is not
    /// followed is followed again: a refused read waits for this. Only the rows named are looked
    /// at, never the page's others.
    fn adopt(
        &mut self,
        session: &mut Session,
        tick: &mut RemoteTick,
        page: &str,
        members: Option<&BTreeSet<Row>>,
        rows: Vec<(Row, BTreeSet<String>)>,
        removed: &[Row],
    ) -> RemoteResult<()> {
        let page = self.page(page);
        let mut lost = Vec::new();
        let mut gained = Vec::new();
        let mut followed = Vec::new();
        let mut gone = removed.to_vec();
        if let Some(members) = members {
            gone.extend(
                self.rows(&page)
                    .filter(|(row, _)| !members.contains(*row))
                    .map(|(row, _)| row.clone()),
            );
        }
        for row in gone {
            lost.extend(
                self.pages
                    .remove(&(Arc::clone(&page), row))
                    .unwrap_or_default(),
            );
        }
        for (row, references) in rows {
            let key = (Arc::clone(&page), row);
            let before = self.pages.remove(&key).unwrap_or_default();
            gained.extend(
                references
                    .iter()
                    .filter(|reference| before.binary_search(reference).is_err())
                    .cloned(),
            );
            lost.extend(
                before
                    .into_iter()
                    .filter(|reference| !references.contains(reference)),
            );
            followed.extend(references.iter().cloned());
            if !references.is_empty() {
                self.pages.insert(key, references.into_iter().collect());
            }
        }
        for reference in &gained {
            if self.held.contains_key(reference) {
                self.holders.insert((reference.clone(), Arc::clone(&page)));
                self.draining.remove(reference);
            }
        }
        for reference in followed {
            let Some(feed) = self.held.get(&reference) else {
                continue;
            };
            // A field at seq 0 has nothing to follow: its start runs every page holding its row
            // again, which discloses the seq it reached.
            let Some(capability) = feed
                .capability
                .as_ref()
                .filter(|capability| capability.seq > 0)
            else {
                continue;
            };
            if feed.follows || self.due.contains(&reference) {
                continue;
            }
            if feed.seq == 0 && !feed.ready && capability.seq > 0 {
                self.owe(reference);
            } else {
                self.subscribe(&reference);
            }
        }
        for reference in lost {
            if !self.held.contains_key(&reference) {
                continue;
            }
            let key = (reference, Arc::clone(&page));
            self.holders.remove(&key);
            if !self.shared(&key) {
                self.release(session, tick, &key.0)?;
            }
        }
        Ok(())
    }

    /// A field no held page discloses leaves the device with its feed (the Held law), unless a
    /// record of this replica is still pending in it: that one is followed until its records
    /// resolve, so a merged record's entries still come back.
    fn release(
        &mut self,
        session: &mut Session,
        tick: &mut RemoteTick,
        reference: &str,
    ) -> RemoteResult<()> {
        let Some(feed) = self.held.get(reference) else {
            return Ok(());
        };
        let place = feed.place.clone();
        let released = session
            .store
            .write(move |store| Ok(store.fields().release(&place.field())?))?;
        if !released {
            self.draining.insert(reference.to_owned());
            if !feed.follows && !self.due.contains(reference) {
                self.subscribe(reference);
            }
            return Ok(());
        }
        self.unsubscribe(reference);
        self.cleared(reference);
        self.draining.remove(reference);
        self.redisclosing.remove(reference);
        self.reopening.remove(reference);
        self.waiting.remove(reference);
        if let Some(feed) = self.held.remove(reference) {
            self.pinning.insert(reference.to_owned());
            tick.row(feed.place.changed());
        }
        Ok(())
    }

    /// Each field a merged or Head'ed record of this replica writes, under the capability its push
    /// answered: the replica authored the write, so it follows the field until the record
    /// resolves, whether or not a page discloses it, and the field is released then if none does.
    /// A field the device holds with no page behind it (one of a row it inserted, or held from
    /// before it reopened) is found by the record that writes it.
    pub(crate) fn own(
        &mut self,
        session: &mut Session,
        owned: Vec<(String, Capability, u64)>,
    ) -> RemoteResult<()> {
        for (reference, capability, counter) in owned {
            // A field already followed under a capability as new reads its own entries already.
            if self.held.get(&reference).is_some_and(|feed| {
                feed.follows
                    && feed
                        .capability
                        .as_ref()
                        .is_some_and(|held| held.seq >= capability.seq)
            }) {
                continue;
            }
            let known = self.held.get(&reference).map(|feed| feed.place.clone());
            let name = reference.clone();
            let cap = capability.clone();
            let held = session.store.write(move |store| {
                let place = if let Some(place) = known {
                    place
                } else {
                    let Some((table, row, field)) =
                        store.fields().place(counter, name.as_bytes())?
                    else {
                        return Ok(None);
                    };
                    Place {
                        kind: store.fields().kind(&table, &field)?,
                        table,
                        row,
                        field,
                        reference: name,
                    }
                };
                let held = store.fields().hold(&place.field(), cap.seq, cap.bytes())?;
                Ok(Some((place, held)))
            })?;
            let Some((place, (seq, ready))) = held else {
                continue;
            };
            if let Some(feed) = self.held.get_mut(&reference) {
                match &feed.capability {
                    Some(held) if held.seq >= capability.seq => {}
                    Some(_) => feed.capability = Some(capability),
                    None => {
                        feed.capability = Some(capability);
                        self.pinning.insert(reference.clone());
                    }
                }
                self.raised(&reference);
            } else {
                self.pinning.insert(reference.clone());
                self.draining.insert(reference.clone());
                self.held.insert(
                    reference.clone(),
                    Feed {
                        place,
                        seq,
                        ready,
                        capability: Some(capability),
                        follows: false,
                        tails: None,
                        kept: 0,
                    },
                );
            }
            let followed = self.held.get(&reference).is_some_and(|feed| feed.follows);
            if !followed && !self.due.contains(&reference) {
                self.subscribe(&reference);
            }
        }
        Ok(())
    }

    /// Releases each of `references` that is held only for its pending records, once its records
    /// have resolved: the fields a push settled records of, or a feed or snapshot resolved.
    pub(crate) fn drain(
        &mut self,
        session: &mut Session,
        references: &BTreeSet<String>,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        for reference in references {
            self.drained(session, &mut tick, reference)?;
        }
        Ok(tick)
    }

    fn drained(
        &mut self,
        session: &mut Session,
        tick: &mut RemoteTick,
        reference: &str,
    ) -> RemoteResult<()> {
        if self.draining.contains(reference) {
            self.release(session, tick, reference)?;
        }
        Ok(())
    }

    /// `reference` owes a snapshot.
    fn owe(&mut self, reference: String) {
        self.looking.insert(reference.clone());
        self.due.insert(reference);
    }

    /// `reference` owes no snapshot any more.
    fn cleared(&mut self, reference: &str) {
        self.due.remove(reference);
        self.looking.remove(reference);
        self.behind.remove(reference);
    }

    fn subscribe(&mut self, reference: &str) {
        let Some(feed) = self.held.get_mut(reference) else {
            return;
        };
        if feed.capability.is_none() {
            return;
        }
        feed.follows = true;
        match feed.tails {
            Some(number) => {
                self.ending.entry(number).or_insert(None);
            }
            None => {
                self.joining.insert(reference.to_owned());
            }
        }
    }

    fn unsubscribe(&mut self, reference: &str) {
        if let Some(feed) = self.held.get_mut(reference) {
            feed.follows = false;
            if let Some(number) = feed.tails.take() {
                self.ending.entry(number).or_insert(None);
            }
        }
        self.joining.remove(reference);
    }

    /// docs/spec/fields/feeds.yaml, Split
    pub(crate) fn follow(&mut self, session: &mut Session) -> RemoteResult<()> {
        let mut begun = Vec::new();
        for (number, cut) in std::mem::take(&mut self.ending) {
            let Some(tails) = self.tails.remove(&number) else {
                continue;
            };
            self.queries.remove(&tails.subscriber.query());
            session.base.unsubscribe(tails.subscriber);
            let mut rest = tails
                .fields
                .into_iter()
                .filter(|reference| {
                    self.held
                        .get_mut(reference)
                        .filter(|feed| feed.tails == Some(number))
                        .is_some_and(|feed| {
                            feed.tails = None;
                            true
                        })
                })
                .collect::<Vec<_>>();
            let size = cut.unwrap_or_else(|| rest.len().div_ceil(2)).max(1);
            while rest.len() > size {
                let tail = rest.split_off(size);
                begun.push(rest);
                rest = tail;
            }
            begun.push(rest);
        }
        begun.push(
            std::mem::take(&mut self.joining)
                .into_iter()
                .filter(|reference| {
                    self.held
                        .get(reference)
                        .is_some_and(|feed| feed.follows && feed.tails.is_none())
                })
                .collect(),
        );
        for fields in begun {
            self.begin(session, fields)?;
        }
        Ok(())
    }

    fn begin(&mut self, session: &mut Session, fields: Vec<String>) -> RemoteResult<()> {
        let entries = fields
            .into_iter()
            .filter_map(|reference| {
                let feed = self.held.get(&reference)?;
                let capability = feed.capability.as_ref()?;
                let field = FeedPage::field(&reference, feed.seq, capability);
                Some((field, reference))
            })
            .collect::<Vec<_>>();
        if entries.is_empty() {
            return Ok(());
        }
        let runtime = &session.config.runtime;
        let chunks = Self::chunks(entries, &|fields| FeedPage::args(runtime, fields));
        for (values, fields) in chunks {
            let args = FeedPage::args(&session.config.runtime, values);
            let subscriber = session
                .base
                .subscribe(protocol::pull_function()?.into_udf_path(), args);
            let number = self.numbered;
            self.numbered += 1;
            for reference in &fields {
                if let Some(feed) = self.held.get_mut(reference) {
                    feed.tails = Some(number);
                }
            }
            self.queries.insert(subscriber.query(), number);
            self.tails.insert(number, Tails { subscriber, fields });
        }
        Ok(())
    }

    /// Apply each feed answer that arrived since the lane last looked: the entries past the seq
    /// the device holds, then the feed again from the seq they reach. A page that does not
    /// continue what the device holds installs a snapshot. A refused read (a capability the log
    /// has outgrown) is reported, and the feed waits for the page that discloses the field again.
    /// A field that waits for a push to be answered is looked at again only when a record of
    /// `settled`'s fields is, or when its own feed answers.
    pub(crate) fn take_up(
        &mut self,
        session: &mut Session,
        settled: &BTreeSet<String>,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        let results = session.base.latest_results();
        let mut looked = results
            .since(self.seen)
            .filter_map(|query| self.queries.get(&query).map(|number| (*number, None)))
            .collect::<BTreeMap<u64, Option<BTreeSet<String>>>>();
        self.seen = results.latest();
        for reference in settled {
            if !self.waiting.contains(reference) || self.due.contains(reference) {
                continue;
            }
            let Some(number) = self.held.get(reference).and_then(|feed| feed.tails) else {
                continue;
            };
            if let Some(only) = looked
                .entry(number)
                .or_insert_with(|| Some(BTreeSet::new()))
            {
                only.insert(reference.clone());
            }
        }
        for (number, only) in looked {
            self.look(session, &mut tick, number, only.as_ref())?;
        }
        Ok(tick)
    }

    fn look(
        &mut self,
        session: &mut Session,
        tick: &mut RemoteTick,
        number: u64,
        only: Option<&BTreeSet<String>>,
    ) -> RemoteResult<()> {
        let Some(tails) = self.tails.get(&number) else {
            return Ok(());
        };
        let subscriber = tails.subscriber;
        let fields = tails.fields.clone();
        let Some(result) = session.base.latest_results().get(&subscriber).cloned() else {
            return Ok(());
        };
        let FunctionResult::Value(value) = result else {
            session.base.settle(subscriber);
            Self::report(tick, WIRE_ENDPOINT_PULL, &result);
            for reference in fields {
                if self.rides(&reference, number) {
                    self.unsubscribe(&reference);
                    self.stale.extend(self.disclosing(&reference));
                }
            }
            return Ok(());
        };
        let slots = Snapshot::answers(value, "tails")?;
        if slots.len() < fields.len() {
            self.ending.insert(number, Some(slots.len()));
        }
        for (reference, slot) in fields.iter().zip(slots) {
            if only.is_some_and(|only| !only.contains(reference)) || !self.rides(reference, number)
            {
                continue;
            }
            if !self.due.contains(reference) {
                self.waiting.remove(reference);
            }
            match slot {
                FunctionResult::Value(Value::Null) => {}
                FunctionResult::Value(page) => {
                    self.answer(session, tick, reference, FeedPage::decode(page)?)?;
                    self.raised(reference);
                    // docs/spec/fields/feeds.yaml, Split
                    if !self.waiting.contains(reference) && self.rides(reference, number) {
                        self.subscribe(reference);
                    }
                }
                refused => {
                    Self::report(tick, WIRE_ENDPOINT_PULL, &refused);
                    self.unsubscribe(reference);
                    // docs/spec/fields/feeds.yaml, Collected
                    if capability_refused(&refused)
                        .is_some_and(|(refusal, _)| refusal == "capabilityStale")
                    {
                        self.owe(reference.clone());
                    } else {
                        self.stale.extend(self.disclosing(reference));
                    }
                }
            }
        }
        if !fields
            .iter()
            .any(|reference| self.waiting.contains(reference) && self.rides(reference, number))
        {
            session.base.settle(subscriber);
        }
        Ok(())
    }

    fn rides(&self, reference: &str, number: u64) -> bool {
        self.held
            .get(reference)
            .is_some_and(|feed| feed.tails == Some(number))
    }

    fn answer(
        &mut self,
        session: &mut Session,
        tick: &mut RemoteTick,
        reference: &str,
        mut page: FeedPage,
    ) -> RemoteResult<()> {
        let Some(feed) = self.held.get_mut(reference) else {
            return Ok(());
        };
        let named = std::mem::take(&mut page.named);
        session
            .store
            .write(move |store| Ok(store.id().name(&named)?))?;
        let reaches = page.capability.seq;
        let capability = page.capability.bytes().map(|cap| (reaches, cap));
        if feed
            .capability
            .as_ref()
            .is_none_or(|held| page.capability.seq > held.seq)
        {
            feed.capability = Some(page.capability);
        }
        if page.kept > feed.kept {
            feed.kept = page.kept;
            self.pinning.insert(reference.to_owned());
        }
        // The log holds every entry from the floor to the head, and the capability's seq is one
        // the field reached: a page with no entries past what the device holds, though the
        // capability reaches past it, names entries the floor has collected.
        if page.entries.is_empty() && reaches > feed.seq {
            self.unsubscribe(reference);
            self.owe(reference.to_owned());
            return Ok(());
        }
        if page.seq <= feed.seq {
            return Ok(());
        }
        let place = feed.place.clone();
        let FeedPage { entries, heads, .. } = page;
        let applied = session.store.write(move |store| {
            Ok(store
                .fields()
                .answer(&place.field(), &entries, &heads, capability)?)
        })?;
        match applied {
            Fed::Applied {
                seq,
                own,
                archived,
                moved,
            } => {
                // A record its push answered merged that the deployment wrote a Head for
                // archived its write as its device showed it, in the page's transaction.
                tick.rows_applied += archived.committed.len();
                for commit in &archived.committed {
                    tick.committed(commit);
                }
                tick.revisions(archived.reroots.iter().cloned());
                if seq > feed.seq {
                    feed.seq = seq;
                    if moved {
                        tick.row(feed.place.changed());
                    }
                    self.subscribe(reference);
                }
                if !own.is_empty() {
                    tick.placed += own.len();
                    self.pinning.insert(reference.to_owned());
                    self.drained(session, tick, reference)?;
                }
            }
            Fed::Wait(_) => {
                self.waiting.insert(reference.to_owned());
            }
            Fed::Gap { .. } => {
                self.unsubscribe(reference);
                self.owe(reference.to_owned());
            }
            Fed::Mismatch(what) => {
                tick.notice(format!(
                    "field {reference}: {what}; installing its snapshot"
                ));
                self.unsubscribe(reference);
                self.owe(reference.to_owned());
            }
        }
        Ok(())
    }

    /// Starts the snapshot of every field that waits for one and is not being installed; no batch
    /// is authored meanwhile. Every one waits while a record this replica sent is unanswered, a
    /// field whose snapshot would name a record whose push is unanswered waits for that answer,
    /// and one the deployment refused under the capability it holds waits for a page to disclose
    /// another.
    pub(crate) fn install(
        &mut self,
        session: &mut Session,
        settled: &BTreeSet<String>,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        for reference in settled {
            if self.waiting.contains(reference) && self.due.contains(reference) {
                self.looking.insert(reference.clone());
            }
        }
        let awaiting = (!self.looking.is_empty() || !self.behind.is_empty())
            && session.store.read(|store| Ok(store.fields().awaiting()?))?;
        if !awaiting {
            self.looking.append(&mut self.behind);
        }
        let due = self
            .looking
            .iter()
            .filter(|reference| !self.installs.contains_key(*reference))
            .cloned()
            .collect::<Vec<_>>();
        for reference in due {
            if awaiting {
                self.looking.remove(&reference);
                self.behind.insert(reference);
                continue;
            }
            if self.unanswered(session, &reference)? {
                self.looking.remove(&reference);
                self.waiting.insert(reference);
                continue;
            }
            self.waiting.remove(&reference);
            let current = self
                .held
                .get(&reference)
                .and_then(|feed| feed.capability.as_ref());
            if current.is_some() && self.reopening.get(&reference) == current {
                continue;
            }
            self.reopening.remove(&reference);
            self.open(session, &mut tick, &reference)?;
        }
        self.send(session)?;
        Ok(tick)
    }

    /// The deployment refused `reference`'s snapshot under `capability`: it opens again once a
    /// page discloses the field under another, and the pages that disclose it are read again.
    fn refuse(&mut self, reference: &str, capability: Capability) {
        let current = self
            .held
            .get(reference)
            .and_then(|feed| feed.capability.as_ref());
        if current == Some(&capability) {
            self.looking.remove(reference);
        }
        self.reopening.insert(reference.to_owned(), capability);
        self.stale.extend(self.disclosing(reference));
    }

    /// The pages that disclose `reference`.
    fn disclosing(&self, reference: &str) -> Vec<String> {
        self.holding(reference)
            .map(|page| page.as_ref().to_owned())
            .collect()
    }

    /// The held pages that disclose `reference`.
    fn holding<'a>(&'a self, reference: &'a str) -> impl Iterator<Item = &'a Arc<str>> {
        self.holders
            .range((reference.to_owned(), Arc::<str>::default())..)
            .take_while(move |(held, _)| held == reference)
            .map(|(_, page)| page)
    }

    /// Whether a held page other than `key`'s discloses its field, `key` no longer among them.
    fn shared(&self, key: &(String, Arc<str>)) -> bool {
        let field = |(reference, _): &(String, Arc<str>)| *reference == key.0;
        self.holders.range(..key).next_back().is_some_and(field)
            || self
                .holders
                .range((Bound::Excluded(key), Bound::Unbounded))
                .next()
                .is_some_and(field)
    }

    /// The key `pages` keeps for the store subscription `page`, which its rows and holders share.
    fn page(&self, page: &str) -> Arc<str> {
        let page = Arc::<str>::from(page);
        let kept = self
            .pages
            .range((Arc::clone(&page), Row::default())..)
            .next()
            .filter(|((kept, _), _)| *kept == page)
            .map(|((kept, _), _)| Arc::clone(kept));
        kept.unwrap_or(page)
    }

    /// The rows `page` discloses fields of, each with the fields it discloses.
    fn rows<'a>(&'a self, page: &'a Arc<str>) -> impl Iterator<Item = (&'a Row, &'a Vec<String>)> {
        self.pages
            .range((Arc::clone(page), Row::default())..)
            .take_while(move |((held, _), _)| held == page)
            .map(|((_, row), references)| (row, references))
    }

    /// A page disclosed `reference` under a capability other than the one its snapshot was
    /// refused under: the field is looked at again.
    fn raised(&mut self, reference: &str) {
        let Some(refused) = self.reopening.get(reference) else {
            return;
        };
        let current = self
            .held
            .get(reference)
            .and_then(|feed| feed.capability.as_ref());
        if self.due.contains(reference) && current != Some(refused) {
            self.looking.insert(reference.to_owned());
        }
    }

    /// Whether a record of this replica pending in `reference` is one its push has not answered:
    /// a snapshot answers which of the records it names the deployment placed under this writer,
    /// which may be another store's under the same counter until the push answers this one.
    fn unanswered(&self, session: &Session, reference: &str) -> RemoteResult<bool> {
        let Some(feed) = self.held.get(reference) else {
            return Ok(false);
        };
        let place = feed.place.clone();
        session.store.read(move |store| {
            let fields = store.fields();
            let pending = fields.pending(&place.field())?;
            Ok(fields.unanswered(&pending)?)
        })
    }

    /// Opens `reference`'s snapshot: `open` names the device's pending records in the field, each
    /// answer page is staged in a transaction of its own, the last checks the root and installs
    /// it, and `close` releases the hold. Every request goes on the session the replica's pushes
    /// go on, in order, so `open` answers each pending record whose push went before it exactly.
    fn open(
        &mut self,
        session: &mut Session,
        tick: &mut RemoteTick,
        reference: &str,
    ) -> RemoteResult<()> {
        self.unsubscribe(reference);
        let Some((place, Some(capability))) = self
            .held
            .get(reference)
            .map(|feed| (feed.place.clone(), feed.capability.clone()))
        else {
            return self.installed(session, tick, reference);
        };
        let held = place.clone();
        let pending = session.store.read(move |store| {
            let fields = store.fields();
            let base = fields.replica()?.base;
            Ok(fields
                .pending(&held.field())?
                .into_iter()
                .map(|counter| counter.saturating_sub(base))
                .collect::<Vec<_>>())
        })?;
        let install = Install {
            reference: reference.to_owned(),
            capability,
            place,
            pending,
            disclosing: Disclosing::Held,
        };
        self.asked(install, Step::Opening);
        Ok(())
    }

    /// Opens the snapshot of each field `merges` discloses that the device holds nothing of, as
    /// the read `read` that discloses it answered, beside its hold: the open needs the capability
    /// alone. Its pages are staged only once the disclosure is held. A field whose snapshot would
    /// name a record whose push is unanswered opens once its disclosure is held, as any other.
    pub(crate) fn ahead(
        &mut self,
        session: &mut Session,
        merges: &[PullMerge],
        read: u64,
    ) -> RemoteResult<()> {
        if !self.restored() || session.epoch()?.is_none() {
            return Ok(());
        }
        let fresh = merges
            .iter()
            .filter_map(|merge| match &merge.disclosed {
                Disclosed::Sealed(capability)
                    if capability.seq > 0
                        && !self.held.contains_key(&merge.reference)
                        && !self.installs.contains_key(&merge.reference) =>
                {
                    Some((merge.reference.clone(), (merge.clone(), capability.clone())))
                }
                _ => None,
            })
            .collect::<BTreeMap<_, _>>();
        if fresh.is_empty() {
            return Ok(());
        }
        let opens = session.store.read(move |store| {
            let fields = store.fields();
            if fields.awaiting()? {
                return Ok(Vec::new());
            }
            let base = fields.replica()?.base;
            let mut opens = Vec::new();
            for (reference, (merge, capability)) in fresh {
                let place = Place {
                    row: local_id_of(store, &merge.table, &merge.id)?,
                    kind: fields.kind(&merge.table, &merge.field)?,
                    table: merge.table,
                    field: merge.field,
                    reference,
                };
                if fields.held(&place.field())? {
                    continue;
                }
                let pending = fields.pending(&place.field())?;
                if fields.unanswered(&pending)? {
                    continue;
                }
                let pending = pending
                    .into_iter()
                    .map(|counter| counter.saturating_sub(base))
                    .collect();
                opens.push((place, capability, pending));
            }
            Ok(opens)
        })?;
        for (place, capability, pending) in opens {
            let install = Install {
                reference: place.reference.clone(),
                capability,
                place,
                pending,
                disclosing: Disclosing::Read(read),
            };
            self.asked(install, Step::Opening);
        }
        self.send(session)
    }

    /// The hold of the read `read` answered.
    pub(crate) fn decided(&mut self, read: u64) {
        if self
            .installs
            .values()
            .any(|(install, _)| install.disclosing == Disclosing::Read(read))
        {
            self.decided.insert(read);
        }
    }

    /// Takes up each snapshot opened ahead of its disclosure: one whose field the store now holds
    /// owing its snapshot goes on as any install, and one whose read's hold answered with no page
    /// write left `writing` lets go, as a snapshot of a field released meanwhile does.
    pub(crate) fn landed(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
        writing: bool,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        let ahead = self
            .installs
            .iter()
            .filter_map(|(reference, (install, _))| match install.disclosing {
                Disclosing::Read(read) => Some((reference.clone(), read)),
                Disclosing::Held | Disclosing::Lost => None,
            })
            .collect::<Vec<_>>();
        for (reference, read) in ahead {
            let disclosing = if self.due.contains(&reference) {
                Disclosing::Held
            } else if !writing && self.decided.contains(&read) {
                Disclosing::Lost
            } else {
                continue;
            };
            let Some((mut install, step)) = self.installs.remove(&reference) else {
                continue;
            };
            install.disclosing = disclosing;
            if let Some(feed) = self.held.get(&reference) {
                install.place = feed.place.clone();
            }
            match step {
                Step::Parked { opened, at } => {
                    tick.merge(self.opened(
                        session,
                        pushes,
                        install,
                        FunctionResult::Value(opened),
                        at,
                    )?);
                }
                step => {
                    self.installs.insert(reference, (install, step));
                }
            }
        }
        if !writing {
            self.decided.clear();
        }
        self.send(session)?;
        Ok(tick)
    }

    /// Puts every install's owed request on the wire: one request for each step's fields, as
    /// many as Convex takes as one function's arguments, the rest in the next.
    fn send(&mut self, session: &mut Session) -> RemoteResult<()> {
        if self.owing.is_empty() {
            return Ok(());
        }
        // Opens and closes name the epoch the store replicated: they wait, owed, for the identity
        // read that names it (docs/spec/sync/reset.md, Pushed).
        let Some(epoch) = session.epoch()? else {
            return Ok(());
        };
        let mut opens = Vec::new();
        let mut reads = Vec::new();
        let mut closes = Vec::new();
        for reference in std::mem::take(&mut self.owing) {
            let Some((install, step)) = self.installs.get(&reference) else {
                continue;
            };
            match step {
                Step::Opening => opens.push((
                    Snapshot::opens(&reference, &install.pending, &install.capability),
                    reference,
                )),
                Step::Reading {
                    opened,
                    hold,
                    after,
                } => reads.push((
                    Snapshot::reads(hold, after, &opened.capability.cap),
                    reference,
                )),
                Step::Closing { opened, hold, .. } => {
                    closes.push((Snapshot::closes(hold, &opened.capability.cap), reference));
                }
                Step::Parked { .. } => {}
            }
        }
        let replica = session.replica()?;
        let runtime = session.config.runtime.clone();
        let deployment = session.config.deployment_url.origin().to_owned();
        let snapshot = Snapshot {
            runtime: &runtime,
            epoch: &epoch,
        };
        let push = protocol::push_function()?;
        let pull = protocol::pull_function()?;
        for (fields, named) in Self::chunks(opens, &|fields| {
            snapshot.open(&deployment, &replica, fields)
        }) {
            self.next = self.next.wrapping_add(1);
            session.mutation(
                Waiter::Snapshot { install: self.next },
                push.clone(),
                snapshot.open(&deployment, &replica, fields),
            )?;
            self.asking
                .insert(self.next, (WIRE_ENDPOINT_PUSH, "opened", named));
        }
        for (fields, named) in Self::chunks(reads, &|fields| snapshot.read(fields)) {
            self.next = self.next.wrapping_add(1);
            session.query(
                Waiter::Snapshot { install: self.next },
                pull.clone(),
                snapshot.read(fields),
            )?;
            self.asking
                .insert(self.next, (WIRE_ENDPOINT_PULL, "snapshots", named));
        }
        for (fields, named) in Self::chunks(closes, &|fields| snapshot.close(fields)) {
            self.next = self.next.wrapping_add(1);
            session.mutation(
                Waiter::Snapshot { install: self.next },
                push.clone(),
                snapshot.close(fields),
            )?;
            self.asking
                .insert(self.next, (WIRE_ENDPOINT_PUSH, "closed", named));
        }
        Ok(())
    }

    /// `entries` cut into requests, each as many as Convex takes as one function's arguments,
    /// with the fields each names, in order.
    fn chunks(
        entries: Vec<(Value, String)>,
        frame: &dyn Fn(Vec<Value>) -> ConvexArgs,
    ) -> Vec<(Vec<Value>, Vec<String>)> {
        let room = Limits::FUNCTION_ARGUMENT_BYTES
            .saturating_sub(Value::Array(vec![Value::Object(frame(Vec::new()))]).size());
        let mut chunks = Vec::new();
        let mut fields = Vec::new();
        let mut named = Vec::new();
        let mut used = 0;
        for (entry, reference) in entries {
            let size = entry.size();
            if !fields.is_empty() && (fields.len() == Limits::ARRAY_ITEMS || used + size > room) {
                chunks.push((std::mem::take(&mut fields), std::mem::take(&mut named)));
                used = 0;
            }
            used += size;
            fields.push(entry);
            named.push(reference);
        }
        if !fields.is_empty() {
            chunks.push((fields, named));
        }
        chunks
    }

    /// The deployment answered the snapshot request `number`, at `at` for a mutation: each field
    /// it reached goes on to its next step, and one it did not reach asks again.
    pub(crate) fn answered(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
        number: u32,
        result: FunctionResult,
        at: Option<f64>,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        let Some((endpoint, key, named)) = self.asking.remove(&number) else {
            session.ops.stale = session.ops.stale.saturating_add(1);
            return Ok(tick);
        };
        let mut answers = match result {
            FunctionResult::Value(value) => Snapshot::answers(value, key)?,
            refused @ FunctionResult::ConvexError(_) => vec![refused; named.len()],
            failed @ FunctionResult::ErrorMessage(_) => {
                return Err(function_result_error(endpoint, &failed));
            }
        }
        .into_iter();
        for reference in named {
            let Some((install, step)) = self.installs.remove(&reference) else {
                continue;
            };
            let Some(result) = answers.next() else {
                self.asked(install, step);
                continue;
            };
            tick.merge(match step {
                Step::Opening | Step::Parked { .. } => {
                    self.opened(session, pushes, install, result, at)?
                }
                Step::Reading {
                    opened,
                    hold,
                    after,
                } => self.read(
                    session,
                    pushes,
                    install,
                    opened,
                    Some(hold),
                    &after,
                    result,
                    None,
                )?,
                Step::Closing { opened, staged, .. } => {
                    self.closed(session, pushes, install, opened, staged, result, at)?
                }
            });
        }
        self.send(session)?;
        Ok(tick)
    }

    /// A refused feed read or snapshot request, reported: a capability refusal, which a page's
    /// disclosure heals, as a notice under its typed code; any other as the session's failure.
    fn report(tick: &mut RemoteTick, endpoint: &str, refused: &FunctionResult) {
        match capability_refusal(endpoint, refused) {
            Some(cause) => tick.notice(cause),
            None => tick.diagnostic(function_result_error(endpoint, refused).cause()),
        }
    }

    /// The install's next request is owed, at `step`.
    fn asked(&mut self, install: Install, step: Step) {
        self.owing.insert(install.reference.clone());
        self.installs
            .insert(install.reference.clone(), (install, step));
    }

    /// `open` answered, at `at`, with the snapshot's first page, staged as a read's is.
    fn opened(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
        install: Install,
        result: FunctionResult,
        at: Option<f64>,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        let opened = match result {
            FunctionResult::Value(opened) => opened,
            // An open ahead of its disclosure took no hold: the field opens as any other once
            // its disclosure is held.
            FunctionResult::ConvexError(_) if install.disclosing != Disclosing::Held => {
                return Ok(tick);
            }
            // The log moved past the capability the open showed before it landed: as a refused
            // feed read does, it waits for the page that discloses the field again.
            refused @ FunctionResult::ConvexError(_) => {
                Self::report(&mut tick, WIRE_ENDPOINT_PUSH, &refused);
                self.refuse(&install.reference, install.capability);
                return Ok(tick);
            }
            failed @ FunctionResult::ErrorMessage(_) => {
                return Err(function_result_error(WIRE_ENDPOINT_PUSH, &failed));
            }
        };
        match install.disclosing {
            Disclosing::Held => {}
            Disclosing::Read(_) => {
                self.installs.insert(
                    install.reference.clone(),
                    (install, Step::Parked { opened, at }),
                );
                return Ok(tick);
            }
            // docs/spec/fields/feeds.yaml, LetGo
            Disclosing::Lost => {
                let (mut opened, _, _) = Opened::decode(opened, &install.pending)?;
                if let Some(hold) = opened.hold.take() {
                    self.asked(
                        install,
                        Step::Closing {
                            opened,
                            hold,
                            staged: None,
                        },
                    );
                }
                return Ok(tick);
            }
        }
        let (mut opened, page, named) = Opened::decode(opened, &install.pending)?;
        session
            .store
            .write(move |store| Ok(store.id().name(&named)?))?;
        let hold = opened.hold.take();
        tick.merge(self.read(
            session,
            pushes,
            install,
            opened,
            hold,
            &[],
            FunctionResult::Value(page),
            at,
        )?);
        Ok(tick)
    }

    /// A page read answered, `at` for the open's: it is staged in a transaction of its own, then
    /// the next page is read under `hold`, or, once the last is in or a read was refused, the hold
    /// is closed; an open that answered its last page took none, and the install ends at once.
    #[expect(
        clippy::too_many_arguments,
        reason = "one answer page's parts, each owned"
    )]
    fn read(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
        install: Install,
        opened: Opened,
        hold: Option<String>,
        after: &[u8],
        result: FunctionResult,
        at: Option<f64>,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        let staged = match result {
            // docs/spec/fields/feeds.yaml, LetGo
            FunctionResult::Value(_) if !self.held.contains_key(&install.reference) => None,
            FunctionResult::Value(page) => {
                let SnapshotPage { pages, next, done } = SnapshotPage::decode(page)?;
                if !done && next == after {
                    return Err(RemoteError::protocol(
                        "a snapshot page that does not move on",
                    ));
                }
                let staged = Self::stage(
                    session,
                    &opened,
                    hold.as_deref(),
                    &install.place,
                    pages,
                    done,
                )?;
                if !done {
                    let Some(hold) = hold else {
                        return Err(RemoteError::protocol(
                            "a snapshot with pages left that holds none",
                        ));
                    };
                    self.asked(
                        install,
                        Step::Reading {
                            opened,
                            hold,
                            after: next,
                        },
                    );
                    return Ok(tick);
                }
                // The store reads the field from its last page on: its rows answer now, while
                // the close only releases the hold.
                if let Ok(left) = &staged {
                    tick.row(install.place.changed());
                    tick.placed += left.as_ref().map_or(0, Vec::len);
                }
                Some(staged)
            }
            refused @ FunctionResult::ConvexError(_) => {
                Self::report(&mut tick, WIRE_ENDPOINT_PULL, &refused);
                None
            }
            failed @ FunctionResult::ErrorMessage(_) => {
                return Err(function_result_error(WIRE_ENDPOINT_PULL, &failed));
            }
        };
        match hold {
            Some(hold) => self.asked(
                install,
                Step::Closing {
                    opened,
                    hold,
                    staged,
                },
            ),
            None => tick.merge(self.closed(
                session,
                pushes,
                install,
                opened,
                staged,
                FunctionResult::Value(Value::Null),
                at,
            )?),
        }
        Ok(tick)
    }

    /// `close` answered, or the open that held nothing: the next batch waits for the feeds to reach
    /// the deployment's state at that call, and the field goes on from the seq the snapshot
    /// installed.
    #[expect(clippy::too_many_arguments, reason = "one close's parts, each owned")]
    fn closed(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
        install: Install,
        opened: Opened,
        staged: Option<Result<Option<Vec<u64>>, String>>,
        result: FunctionResult,
        at: Option<f64>,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        let Install {
            reference,
            capability,
            place,
            disclosing,
            ..
        } = install;
        match result {
            FunctionResult::Value(_) => {}
            // A hold the deployment refuses to close is one its next open, or a reset, ends.
            refused @ FunctionResult::ConvexError(_) => {
                Self::report(&mut tick, WIRE_ENDPOINT_PUSH, &refused);
            }
            failed @ FunctionResult::ErrorMessage(_) => {
                return Err(function_result_error(WIRE_ENDPOINT_PUSH, &failed));
            }
        }
        pushes.wait_for(at);
        if disclosing != Disclosing::Held || !self.held.contains_key(&reference) {
            return Ok(tick);
        }
        let Some(installed) = staged else {
            self.refuse(&reference, capability);
            return Ok(tick);
        };
        if let Err(what) = installed {
            tick.diagnostic(format!(
                "field {reference}: its snapshot's root did not check: {what}"
            ));
        }
        let seq = session
            .store
            .read(move |store| Ok(store.fields().seq(&place.field())?))?;
        if let Some(feed) = self.held.get_mut(&reference) {
            feed.seq = seq;
            if feed
                .capability
                .as_ref()
                .is_none_or(|held| opened.capability.seq > held.seq)
            {
                feed.capability = Some(opened.capability);
            }
            tick.row(feed.place.changed());
        }
        // The records the snapshot held left the device: the field's pin may rise.
        self.pinning.insert(reference.clone());
        self.installed(session, &mut tick, &reference)?;
        Ok(tick)
    }

    /// `reference`'s snapshot is in: its feed goes on from the seq it installed.
    fn installed(
        &mut self,
        session: &mut Session,
        tick: &mut RemoteTick,
        reference: &str,
    ) -> RemoteResult<()> {
        self.cleared(reference);
        self.subscribe(reference);
        self.drained(session, tick, reference)
    }

    /// Stages one answer page of the snapshot `opened` read, under its hold `answer` (none for one
    /// its open answered whole), in a transaction of its own; the last checks the root and
    /// installs it, answering the records it holds, or what did not check.
    fn stage(
        session: &Session,
        opened: &Opened,
        answer: Option<&str>,
        place: &Place,
        pages: Vec<Vec<u8>>,
        done: bool,
    ) -> RemoteResult<Result<Option<Vec<u64>>, String>> {
        let place = place.clone();
        let (seq, root, tops) = (opened.seq, opened.root, opened.tops.clone());
        let capability = opened
            .capability
            .bytes()
            .map(|cap| (opened.capability.seq, cap));
        let held = if done {
            opened.held.clone()
        } else {
            Vec::new()
        };
        let answer = answer.unwrap_or_default().as_bytes().to_vec();
        session.store.write(move |store| {
            Ok(store.fields().stage(
                &place.field(),
                &answer,
                seq,
                &pages,
                done.then_some((root, &tops[..])),
                &held,
                capability,
            )?)
        })
    }
}
