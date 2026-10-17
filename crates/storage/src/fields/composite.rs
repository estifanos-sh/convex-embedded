//! A field of any kind but a plain text on the device, over the v2 engine's field
//! (`arch/architecture-v2.md` §4.3-§4.7, §6): its canonical version is the field the feed builds,
//! every container with this replica's unexpired overrides and own-authored-delete marks on its
//! own items, held as pages under a generation (`Paged`) and named by its directory; its pending
//! records are their resolved edits, standing on their base and the records before them. The
//! overlay a handler reads is the canonical version with every pending record folded on, in
//! memory only, as the deployment folds a writer's in-flight records for `B`.

use std::collections::{BTreeMap, BTreeSet};

use sequence::v2::{Field, Hashes, Mint, Placing, Tag, FOLD};
use sequence::{v2, Diff, Entry, Own, Writer};
use value::Value;

use super::engine;
use super::meta::{Meta, Pending};
use super::paged::Paged;
use super::prefix::Prefix;
use super::records::Records;
use super::renames::Renames;
use super::steps::{Item, Step};
use super::writes::Writes;
use super::Fed;
use crate::error::StorageError;
use crate::keyspace::Keys;

#[cold]
#[inline(never)]
fn broken(what: &str) -> StorageError {
    StorageError::Invariant(format!("a field: {what}"))
}

#[cold]
#[inline(never)]
fn refused(refusal: &value::Refusal) -> StorageError {
    StorageError::Invariant(format!("a snapshot page: {refusal}"))
}

/// A snapshot being installed an answer page at a time, as a text's is (`shared::Stage`).
struct Stage {
    answer: Vec<u8>,
    seq: u64,
    version: u64,
}

pub(crate) struct Composite {
    pub(crate) meta: Meta,
    pub(crate) records: Records,
    canonical: Field,
    overlay: Field,
    stage: Option<Stage>,
    /// The meta as the store last held it: an operation that leaves it writes nothing of it.
    saved: Vec<u8>,
    /// After-images rendered for a read, by the pending record that has no after-image kept:
    /// an after-image never changes while its record is pending, so each is replayed once.
    shown: BTreeMap<u64, Option<Value>>,
    /// The newest pending record when the overlay holds it as authored, on the canonical version
    /// it was authored on: the overlay is its after-image.
    tip: Option<u64>,
    /// The canonical version's weight (`Field::weight`) and the containers it counted, kept as
    /// containers come and go rather than walked again each operation.
    weighed: (usize, usize),
}

impl Composite {
    /// The field `meta` describes, read from the store: its canonical version from its pages,
    /// then its pending records folded on.
    pub(crate) fn open(
        keys: &Keys<'_>,
        prefix: &Prefix,
        meta: Meta,
        writer: Option<Writer>,
    ) -> Result<Self, StorageError> {
        let canonical = Self::version(
            (keys, prefix),
            &meta,
            &meta.tops,
            meta.checkpoint,
            meta.version,
        )?;
        let records = Records::open(keys, prefix)?;
        let saved = meta.encode();
        let mut field = Self {
            meta,
            records,
            overlay: canonical.clone(),
            canonical,
            stage: None,
            saved,
            shown: BTreeMap::new(),
            tip: None,
            weighed: (0, 0),
        };
        field.weighed = (field.canonical.weight(), field.canonical.containers());
        field.fold(writer)?;
        Ok(field)
    }

    /// Canonical version `to`: the checkpoint at `from` its `tops` name, read from its pages,
    /// with the steps logged past it through `to` replayed.
    fn version(
        (keys, prefix): (&Keys<'_>, &Prefix),
        meta: &Meta,
        tops: &[u8],
        from: u64,
        to: u64,
    ) -> Result<Field, StorageError> {
        let paged = Paged::new(keys, prefix, meta.generation);
        let mut field = if tops.is_empty() {
            Field::new(&meta.kind)
        } else {
            Field::open(&meta.kind, &paged, tops)
        }
        .map_err(engine)?;
        for step in Step::read(keys, prefix, from, to)? {
            Self::replay(&mut field, &step).map_err(engine)?;
        }
        Ok(field)
    }

    /// One logged step on `field`, as its answer page applied it.
    fn replay(field: &mut Field, step: &Step) -> Result<(), sequence::Error> {
        for item in &step.items {
            match item {
                Item::Apply { seq, owner, ops } => {
                    for (index, op) in ops.iter().enumerate() {
                        let tag = Tag::new(*seq, u32::try_from(index).unwrap_or(u32::MAX));
                        field.apply(op, tag, *owner)?;
                    }
                }
                Item::Place {
                    placing,
                    minter,
                    clock,
                    edits,
                } => {
                    field.place(edits, placing, &mut Mint::new(*minter, *clock))?;
                }
            }
        }
        if let Some(writer) = step.author {
            field.expire(writer, step.pin)?;
        }
        field.purge(step.pin)
    }

    /// The overlay again: the canonical version with every pending record folded on in counter
    /// order, each on its writer's branch at its own floor, as the deployment folds them for a
    /// later record's `B`. A record whose edits name what the overlay does not hold stood on a
    /// record that left; it stays out.
    fn fold(&mut self, writer: Option<Writer>) -> Result<(), StorageError> {
        self.overlay = self.canonical.clone();
        self.tip = None;
        let Some(writer) = writer else {
            return Ok(());
        };
        // As a text's fold: on the overlay itself until a record does not hold, then on copies.
        let mut placed = Vec::new();
        let mut careful = false;
        for (counter, held) in self.records.all() {
            if !held.pending() {
                continue;
            }
            let placing = Self::placing(writer, counter, held);
            let mut mint = Mint::new(writer, held.clock);
            let outcome = if careful {
                let mut next = self.overlay.clone();
                let outcome = next.place(&held.resolved, &placing, &mut mint);
                if outcome.is_ok() {
                    self.overlay = next;
                }
                outcome
            } else {
                self.overlay.place(&held.resolved, &placing, &mut mint)
            };
            match outcome {
                Ok(_) => {
                    placed.push(counter);
                    self.tip = (held.authored == self.meta.version).then_some(counter);
                }
                Err(sequence::Error::Mismatch(_)) => {
                    self.tip = None;
                    if !careful {
                        careful = true;
                        self.overlay = self.canonical.clone();
                        for at in &placed {
                            if let Some(held) = self.records.pending(*at) {
                                let placing = Self::placing(writer, *at, held);
                                self.overlay
                                    .place(
                                        &held.resolved,
                                        &placing,
                                        &mut Mint::new(writer, held.clock),
                                    )
                                    .map_err(engine)?;
                            }
                        }
                    }
                }
                Err(error) => return Err(engine(error)),
            }
        }
        Ok(())
    }

    /// Where pending record `counter` folds: at its own floor, as it was placed when authored and
    /// as a later record's `B` folds it.
    const fn placing(writer: Writer, counter: u64, held: &Pending) -> Placing {
        Placing {
            writer,
            base: held.base,
            pin: held.pin,
            seq: FOLD + counter,
            own: true,
            names: false,
        }
    }

    /// What the device showed once it authored each pending record of `counters`, oldest first:
    /// the canonical version it was authored on, read from its pages when the field has moved
    /// past it, with every record pending then folded on through it. A record placed since was
    /// pending then; one placed at or before that version is in it. None when its own fold no
    /// longer holds, or its render crosses Convex's nesting bound (`rendered`). The records
    /// authored on one version share one replay, so a record is folded once a version, never
    /// once for each record after it.
    fn showed(
        &self,
        (keys, prefix): (&Keys<'_>, &Prefix),
        writer: Writer,
        counters: &[u64],
    ) -> Result<Vec<Option<Value>>, StorageError> {
        let mut out = Vec::with_capacity(counters.len());
        let mut from = 0;
        while from < counters.len() {
            let Some(first) = self.records.pending(counters[from]) else {
                out.push(None);
                from += 1;
                continue;
            };
            let on = first.authored;
            let mut to = from + 1;
            while counters.get(to).is_some_and(|counter| {
                self.records
                    .pending(*counter)
                    .is_some_and(|held| held.authored == on)
            }) {
                to += 1;
            }
            let group = &counters[from..to];
            let mut field = if on == self.meta.version {
                self.canonical.clone()
            } else {
                Self::version((keys, prefix), &self.meta, &first.tops, first.from, on)?
            };
            let mut wanted = group.iter().peekable();
            for (at, held) in self.records.all() {
                let Some(next) = wanted.peek() else {
                    break;
                };
                if held.settled.is_some_and(|settled| settled <= on) {
                    continue;
                }
                let shown = at == **next;
                let mut placed = field.clone();
                let placing = Self::placing(writer, at, held);
                match placed.place(&held.resolved, &placing, &mut Mint::new(writer, held.clock)) {
                    Ok(_) => {
                        field = placed;
                        if shown {
                            out.push(Self::rendered(&field)?);
                        }
                    }
                    Err(sequence::Error::Mismatch(_)) if shown => out.push(None),
                    Err(sequence::Error::Mismatch(_)) => {}
                    Err(error) => return Err(engine(error)),
                }
                if shown {
                    wanted.next();
                }
            }
            from = to;
        }
        Ok(out)
    }

    /// Before a step that a lazy after-image cannot stand across (a record that leaves, a reclaim
    /// renaming ids, a snapshot replacing the pages), every pending record that has no
    /// after-image kept, but those the step resolves (`gone`), keeps the one the device showed.
    fn keep(
        &mut self,
        (keys, prefix, staged): (&Keys<'_>, &Prefix, &mut Writes),
        writer: Option<Writer>,
        gone: &dyn Fn(u64) -> bool,
    ) -> Result<(), StorageError> {
        let Some(writer) = writer else {
            return Ok(());
        };
        let lacking: Vec<u64> = self
            .records
            .all()
            .filter(|(counter, held)| held.pending() && held.image.is_none() && !gone(*counter))
            .map(|(counter, _)| counter)
            .collect();
        self.render((keys, prefix), writer, &lacking)?;
        for counter in lacking {
            if let Some(Some(image)) = self.shown.remove(&counter) {
                self.records.update(prefix, staged, counter, &mut |held| {
                    held.image = Some(image.clone());
                });
            }
        }
        Ok(())
    }

    /// The oldest checkpoint a pending record without a kept after-image stands on: its pages
    /// stay, and so do the steps logged past it.
    fn retained(&self) -> Option<u64> {
        self.records
            .all()
            .filter(|(_, held)| held.pending() && held.image.is_none())
            .map(|(_, held)| held.from)
            .min()
    }

    /// Drop every placed record no pending record's after-image folds: one placed at or before
    /// the version every later pending record without a kept image was authored on.
    fn prune(&mut self, prefix: &Prefix, staged: &mut Writes) {
        let mut lowest = u64::MAX;
        let mut gone = Vec::new();
        for (counter, held) in self.records.all().rev() {
            match held.settled {
                None if held.image.is_none() => lowest = lowest.min(held.authored),
                Some(settled) if settled <= lowest => gone.push(counter),
                _ => {}
            }
        }
        for counter in gone {
            self.records.remove(prefix, staged, counter);
        }
        let records = &self.records;
        self.shown.retain(|counter, _| {
            records
                .pending(*counter)
                .is_some_and(|held| held.image.is_none())
        });
    }

    /// What the field holds resident: the canonical version's weight, the containers it gained
    /// or lost since it was weighed at `Field::NODE` each; the overlay shares its nodes.
    pub(crate) fn weight(&mut self) -> usize {
        let containers = self.canonical.containers();
        let (weight, counted) = &mut self.weighed;
        *weight = (*weight + containers * Field::NODE).saturating_sub(*counted * Field::NODE);
        *counted = containers;
        *weight
    }

    pub(crate) fn idle(&self) -> bool {
        self.records.count() == 0 && self.stage.is_none()
    }

    /// The placements and scalars the canonical version holds that no longer render.
    pub(crate) fn tombstones(&self) -> u64 {
        self.canonical.tombstones()
    }

    /// The overlay: what a handler reads.
    pub(crate) fn overlay(&self) -> Result<Value, StorageError> {
        self.overlay.value().map_err(engine)
    }

    pub(crate) fn canonical(&self) -> Result<Value, StorageError> {
        self.canonical.value().map_err(engine)
    }

    /// The writes an operation leaves once it succeeds: its meta, when it changed.
    pub(crate) fn finish(&mut self, prefix: &Prefix, staged: &mut Writes) {
        let meta = self.meta.encode();
        if meta != self.saved {
            staged.put(prefix.meta.clone(), meta.clone());
            self.saved = meta;
        }
    }

    /// The handler's write of `written`: the write law's changes from the overlay, resolved on
    /// it (its `B`: the canonical version and the records before it), applied as they resolve,
    /// and kept as pending record `counter`. Answers the record's edits, none when `written`
    /// is the overlay.
    pub(crate) fn edit(
        &mut self,
        prefix: &Prefix,
        staged: &mut Writes,
        counter: u64,
        written: &Value,
        writer: Writer,
        clock: u64,
    ) -> Result<Option<Vec<v2::Edit>>, StorageError> {
        let mut changes = Diff::edits(&self.overlay, written, writer, clock).map_err(engine)?;
        if changes.is_empty() {
            return Ok(None);
        }
        Mint::renumber(&mut changes, writer, clock);
        let pin = self.floor();
        let placing = Placing {
            writer,
            base: self.meta.seq,
            pin,
            seq: FOLD + counter,
            own: true,
            names: false,
        };
        self.tip = None;
        let resolved = self
            .overlay
            .resolve(changes, &placing, &mut Mint::new(writer, clock))
            .map_err(engine)?;
        if resolved.is_empty() {
            return Ok(None);
        }
        self.records.put(
            prefix,
            staged,
            counter,
            Pending {
                base: self.meta.seq,
                pin,
                clock,
                resolved: resolved.clone(),
                authored: self.meta.version,
                tops: self.meta.tops.clone(),
                from: self.meta.checkpoint,
                ..Pending::default()
            },
        );
        self.tip = Some(counter);
        Ok(Some(resolved))
    }

    /// Each pending record of `counters`' after-image (§2.7), oldest first: the one kept with it,
    /// else what the device showed (`showed`), read only when it is archived; `None` for one
    /// the field holds no such pending record for.
    pub(crate) fn images(
        &mut self,
        (keys, prefix): (&Keys<'_>, &Prefix),
        writer: Option<Writer>,
        counters: &[u64],
    ) -> Result<Vec<Option<Value>>, StorageError> {
        if let Some(writer) = writer {
            self.render((keys, prefix), writer, counters)?;
        }
        Ok(counters
            .iter()
            .map(|counter| match self.records.pending(*counter) {
                Some(Pending {
                    image: Some(image), ..
                }) => Some(image.clone()),
                Some(_) => self.shown.get(counter).cloned().flatten(),
                None => None,
            })
            .collect())
    }

    /// Renders into `shown` the after-image of each pending record of `counters` that has none
    /// kept or rendered, all in one pass (`showed`).
    fn render(
        &mut self,
        (keys, prefix): (&Keys<'_>, &Prefix),
        writer: Writer,
        counters: &[u64],
    ) -> Result<(), StorageError> {
        let lacking: Vec<u64> = counters
            .iter()
            .copied()
            .filter(|counter| {
                !self.shown.contains_key(counter)
                    && self
                        .records
                        .pending(*counter)
                        .is_some_and(|held| held.image.is_none())
            })
            .collect::<BTreeSet<u64>>()
            .into_iter()
            .collect();
        let mut lacking = lacking;
        if let Some(tip) = self.tip.filter(|tip| lacking.last() == Some(tip)) {
            lacking.pop();
            self.shown.insert(tip, Self::rendered(&self.overlay)?);
        }
        let rendered = self.showed((keys, prefix), writer, &lacking)?;
        self.shown.extend(lacking.into_iter().zip(rendered));
        Ok(())
    }

    /// What `field` renders, none when its render crosses Convex's nesting bound, which merges of
    /// writes each within it can reach: no revision can hold such an after-image, so it stays in
    /// memory alone and its record readable.
    fn rendered(field: &Field) -> Result<Option<Value>, StorageError> {
        match field.value() {
            Ok(value) => Ok(Some(value)),
            Err(sequence::Error::Limit(_)) => Ok(None),
            Err(error) => Err(engine(error)),
        }
    }

    /// A record that settled without merging leaves the overlay, and the records that named its
    /// ids with it. Answers whether it was pending here.
    pub(crate) fn refuse(
        &mut self,
        (keys, prefix, staged): (&Keys<'_>, &Prefix, &mut Writes),
        writer: Option<Writer>,
        counter: u64,
    ) -> Result<bool, StorageError> {
        if self.records.pending(counter).is_none() {
            return Ok(false);
        }
        self.keep((keys, prefix, staged), writer, &|held| held == counter)?;
        self.records.remove(prefix, staged, counter);
        self.prune(prefix, staged);
        self.fold(writer)?;
        Ok(true)
    }

    /// Records `moved` mint from new clocks (each counter with its first clock), and every id
    /// they minted is renamed by `renames`, in their edits and so in the overlay they fold to. A
    /// reclaim's fresh writer also takes the frame of the writer it replaces, in the canonical
    /// version, which is a canonical step of its own (§3.5).
    pub(crate) fn reclock(
        &mut self,
        keys: &Keys<'_>,
        prefix: &Prefix,
        staged: &mut Writes,
        writer: Option<Writer>,
        moved: &[(u64, u64)],
        renames: &Renames,
    ) -> Result<(), StorageError> {
        // What each record showed, kept before its ids are renamed: a reclaim's moves name the
        // writer the device showed them under.
        let showed = renames.writers().map_or(writer, |(from, _)| Some(from));
        self.keep((keys, prefix, staged), showed, &|_| false)?;
        self.prune(prefix, staged);
        let clocks: BTreeMap<u64, u64> = moved.iter().copied().collect();
        for counter in self.records.counters() {
            self.records.update(prefix, staged, counter, &mut |held| {
                renames.resolved(&mut held.resolved);
                if let Some(clock) = clocks.get(&counter) {
                    held.clock = *clock;
                }
            });
        }
        if let Some((from, to)) = renames.writers() {
            self.canonical.reclaim(from, to);
            self.persist(keys, prefix, staged)?;
        }
        self.fold(writer)
    }

    /// The floor a record authored now takes: the seq the device holds, which its own base is, or
    /// lower, the floor of a pending record its `B` folds, since that record is placed at its own
    /// floor (§3.5).
    fn floor(&self) -> u64 {
        self.records
            .floor()
            .map_or(self.meta.seq, |pin| pin.min(self.meta.seq))
    }

    /// The pin this replica's records hold the field at (§8.1): the lowest floor a pending
    /// record's `B` folds a record at, else the seq the device holds.
    pub(crate) fn pin(&self) -> u64 {
        self.records.floor().unwrap_or(self.meta.seq)
    }

    /// Write the canonical version's changed pages at the field's next version and its tops to
    /// the meta: one canonical step, and a checkpoint. The steps logged before it go but those
    /// a pending record's after-image replays.
    fn persist(
        &mut self,
        keys: &Keys<'_>,
        prefix: &Prefix,
        staged: &mut Writes,
    ) -> Result<(), StorageError> {
        self.meta.version += 1;
        let mut paged = Paged::new(keys, prefix, self.meta.generation);
        paged.stamp(self.meta.version);
        self.meta.tops = self
            .canonical
            .persist(&mut paged, &mut Hashes::default())
            .map_err(engine)?;
        self.meta.checkpoint = self.meta.version;
        self.meta.logged = 0;
        self.meta.cost = paged.weight();
        let retained = self.retained();
        Step::clear(prefix, staged, retained.unwrap_or(self.meta.version));
        paged.finish(staged, retained)
    }

    /// One answer page's step: logged past the checkpoint while the steps since it weigh less
    /// than it did, else written as the next checkpoint.
    fn step(
        &mut self,
        keys: &Keys<'_>,
        prefix: &Prefix,
        staged: &mut Writes,
        step: &Step,
    ) -> Result<(), StorageError> {
        if self.meta.logged >= self.meta.cost {
            return self.persist(keys, prefix, staged);
        }
        self.meta.version += 1;
        self.meta.logged += step.put(prefix, staged, self.meta.version);
        Ok(())
    }

    /// Install one answer page of canonical entries (§6.2), as a text's are (`shared::answer`):
    /// this replica's own records placed as its sequencer placed them, a Head entry for one of
    /// them as the deployment wrote it, every other entry applied by its ids, drops taken out
    /// at their seq; the root after the last entry checked, the overrides the replica's pin has
    /// passed expired, the runs it has passed purged, and the version written as one step.
    pub(crate) fn answer(
        &mut self,
        keys: &Keys<'_>,
        prefix: &Prefix,
        staged: &mut Writes,
        author: Option<Writer>,
        entries: &[Entry],
        heads: &BTreeMap<u64, Own>,
    ) -> Result<Fed, StorageError> {
        let mut own = Vec::new();
        let mut root = None;
        let shown = self.overlay.root(&mut Hashes::default()).map_err(engine)?;
        let mut step = Step {
            author,
            ..Step::default()
        };
        for entry in entries {
            if entry.seq <= self.meta.seq {
                continue;
            }
            if entry.seq != self.meta.seq + 1 {
                return Ok(Fed::Gap {
                    holds: self.meta.seq,
                    answer: entry.seq,
                });
            }
            match self.entry(author, entry, heads, (&mut own, &mut step.items)) {
                Ok(()) => {}
                Err(sequence::Error::Mismatch(what)) => return Ok(Fed::Mismatch(what)),
                Err(error) => return Err(engine(error)),
            }
            self.meta.seq = entry.seq;
            root = Some(entry.root);
        }
        let seq = self.meta.seq;
        let applied = |own, moved| Fed::Applied {
            seq,
            own,
            archived: crate::types::AuthoritativeApplyResult::default(),
            moved,
        };
        // An answer page ends at a batch's last entry, the one that carries the root.
        let Some(root) = root else {
            return Ok(applied(own, false));
        };
        let Some(root) = root else {
            return Ok(Fed::Mismatch(
                "an answer page that ends inside a batch".to_owned(),
            ));
        };
        if self
            .canonical
            .root(&mut Hashes::default())
            .map_err(engine)?
            != root
        {
            return Ok(Fed::Mismatch("the visible root".to_owned()));
        }
        // Placed at the version this step writes: kept while an after-image folds it.
        let version = self.meta.version + 1;
        for counter in &own {
            self.records.update(prefix, staged, *counter, &mut |held| {
                held.settled = Some(version);
            });
        }
        let pin = self.pin();
        if let Some(writer) = author {
            self.canonical.expire(writer, pin).map_err(engine)?;
        }
        self.canonical.purge(pin).map_err(engine)?;
        step.pin = pin;
        self.step(keys, prefix, staged, &step)?;
        self.prune(prefix, staged);
        self.fold(author)?;
        let moved = self.overlay.root(&mut Hashes::default()).map_err(engine)? != shown;
        Ok(applied(own, moved))
    }

    /// One canonical entry on the canonical version.
    fn entry(
        &mut self,
        author: Option<Writer>,
        entry: &Entry,
        heads: &BTreeMap<u64, Own>,
        (own, items): (&mut Vec<u64>, &mut Vec<Item>),
    ) -> Result<(), sequence::Error> {
        let Some(writer) = author else {
            return self.apply(entry, entry.head_of.map(|(of, _)| of), items);
        };
        if entry.writer == writer {
            if let Some(held) = self.records.pending(entry.counter) {
                own.push(entry.counter);
                let placing = Placing {
                    writer,
                    base: held.base,
                    pin: held.pin,
                    seq: entry.seq,
                    own: true,
                    names: true,
                };
                let (edits, clock) = (held.resolved.clone(), held.clock);
                self.own(&edits, &placing, Mint::new(writer, clock), entry)?;
                items.push(Item::Place {
                    placing,
                    minter: writer,
                    clock,
                    edits,
                });
                return Ok(());
            }
        }
        if let Some((of, counter)) = entry.head_of.filter(|(of, _)| *of == writer) {
            let floor = self.records.pending(counter).map(|held| held.pin);
            if floor.is_some() {
                own.push(counter);
            }
            if let Some(head) = heads
                .get(&entry.seq)
                .filter(|head| !head.resolved.is_empty())
            {
                let placing = Placing {
                    writer: of,
                    base: head.base,
                    pin: floor.unwrap_or(head.base),
                    seq: entry.seq,
                    own: true,
                    names: true,
                };
                let mint = Mint::new(head.writer, head.clock);
                self.own(&head.resolved, &placing, mint, entry)?;
                items.push(Item::Place {
                    placing,
                    minter: head.writer,
                    clock: head.clock,
                    edits: head.resolved.clone(),
                });
                return Ok(());
            }
        }
        self.apply(entry, entry.head_of.map(|(of, _)| of), items)
    }

    /// This writer's own record or Head placed on its branch, which must give the entry's ops.
    fn own(
        &mut self,
        edits: &[v2::Edit],
        placing: &Placing,
        mut mint: Mint,
        entry: &Entry,
    ) -> Result<(), sequence::Error> {
        let placed = self.canonical.place(edits, placing, &mut mint)?;
        let same = placed.len() == entry.resolved.len()
            && placed
                .iter()
                .zip(&entry.resolved)
                .all(|((path, placed), op)| op.path == *path && op.form == placed.op);
        if same {
            Ok(())
        } else {
            Err(sequence::Error::mismatch(
                "an own record placed apart from its entry",
            ))
        }
    }

    /// Another writer's entry by its ids.
    fn apply(
        &mut self,
        entry: &Entry,
        owner: Option<Writer>,
        items: &mut Vec<Item>,
    ) -> Result<(), sequence::Error> {
        for (index, op) in entry.resolved.iter().enumerate() {
            let tag = Tag::new(entry.seq, u32::try_from(index).unwrap_or(u32::MAX));
            self.canonical.apply(op, tag, owner)?;
        }
        items.push(Item::Apply {
            seq: entry.seq,
            owner,
            ops: entry.resolved.clone(),
        });
        Ok(())
    }

    /// Stage one page of snapshot answer `answer` at `seq` (§6.2), as a text's is
    /// (`shared::stage`): the last page names the version's field tops and its root; the field
    /// is opened from the staged pages and its root checked, then the field switches to the new
    /// generation; the records it holds (`held`) leave and the rest fold on it.
    #[expect(clippy::too_many_arguments, reason = "an answer page's whole place")]
    pub(crate) fn stage(
        &mut self,
        keys: &Keys<'_>,
        prefix: &Prefix,
        staged: &mut Writes,
        writer: Option<Writer>,
        answer: &[u8],
        seq: u64,
        pages: &[Vec<u8>],
        last: Option<([u8; 32], &[u8])>,
        held: &[u64],
    ) -> Result<Result<Option<Vec<u64>>, String>, StorageError> {
        let next = self.meta.generation.wrapping_add(1);
        if self
            .stage
            .as_ref()
            .is_none_or(|stage| stage.answer != answer || stage.seq != seq)
        {
            prefix.clear(next, staged);
            self.stage = Some(Stage {
                answer: answer.to_vec(),
                seq,
                version: 0,
            });
        }
        let stage = self.stage.as_mut().ok_or_else(|| broken("a stage"))?;
        let mut staging = Paged::new(keys, prefix, next);
        for bytes in pages {
            let mut reader = value::Reader::new(bytes);
            let key = v2::Key::read(&mut reader).map_err(|refusal| refused(&refusal))?;
            let rest = reader.rest();
            let page = match key.position.tree {
                v2::Tree::Order => {
                    v2::Page::Order(v2::OrderPage::decode(rest).map_err(|it| refused(&it))?)
                }
                v2::Tree::View | v2::Tree::Marks | v2::Tree::Directory => {
                    v2::Page::View(v2::ViewPage::decode(rest).map_err(|it| refused(&it))?)
                }
            };
            stage.version = stage.version.max(key.version);
            staging.put(key, page);
        }
        let Some((root, tops)) = last else {
            staging.writes.append(staged);
            return Ok(Ok(None));
        };
        let stage = self.stage.take().ok_or_else(|| broken("a stage"))?;
        let mut field = match Field::open(&self.meta.kind, &staging, tops) {
            Ok(field) => field,
            Err(sequence::Error::Mismatch(what) | sequence::Error::Store(what)) => {
                prefix.clear(next, staged);
                return Ok(Err(what));
            }
            Err(error) => return Err(engine(error)),
        };
        field.rehash();
        if field.root(&mut Hashes::default()).map_err(engine)? != root {
            prefix.clear(next, staged);
            return Ok(Err("the snapshot's root".to_owned()));
        }
        self.keep((keys, prefix, staged), writer, &|counter| {
            held.contains(&counter)
        })?;
        let old = self.meta.generation;
        self.meta.generation = next;
        self.meta.seq = seq;
        self.meta.tops = tops.to_vec();
        self.meta.version = self.meta.version.max(stage.version).max(seq);
        self.meta.checkpoint = self.meta.version;
        self.meta.logged = 0;
        self.meta.cost = 0;
        Step::clear(prefix, staged, u64::MAX);
        staging.stamp(self.meta.version);
        staging.drop_generation(old);
        staging.finish(staged, None)?;
        self.canonical = field;
        self.weighed = (self.canonical.weight(), self.canonical.containers());
        let mut out = Vec::new();
        for counter in held {
            if self.records.pending(*counter).is_some() {
                self.records.remove(prefix, staged, *counter);
                out.push(*counter);
            }
        }
        self.prune(prefix, staged);
        self.fold(writer)?;
        Ok(Ok(Some(out)))
    }
}
