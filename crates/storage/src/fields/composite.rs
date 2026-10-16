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
    /// Pending records the overlay leaves out: they name what a record that left placed.
    doomed: BTreeSet<u64>,
    stage: Option<Stage>,
    /// The meta as the store last held it: an operation that leaves it writes nothing of it.
    saved: Vec<u8>,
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
        let paged = Paged::new(keys, prefix, meta.generation);
        let canonical = if meta.tops.is_empty() {
            Field::new(&meta.kind)
        } else {
            Field::open(&meta.kind, &paged, &meta.tops)
        }
        .map_err(engine)?;
        let records = Records::open(keys, prefix)?;
        let saved = meta.encode();
        let mut field = Self {
            meta,
            records,
            overlay: canonical.clone(),
            canonical,
            doomed: BTreeSet::new(),
            stage: None,
            saved,
        };
        field.fold(writer)?;
        Ok(field)
    }

    /// The overlay again: the canonical version with every pending record folded on in counter
    /// order, each on its writer's branch at its own floor, as the deployment folds them for a
    /// later record's `B`. A record whose edits name what the overlay does not hold stood on a
    /// record that left; it stays out.
    fn fold(&mut self, writer: Option<Writer>) -> Result<(), StorageError> {
        self.overlay = self.canonical.clone();
        self.doomed.clear();
        let Some(writer) = writer else {
            return Ok(());
        };
        for (counter, held) in self.records.all() {
            let mut next = self.overlay.clone();
            let placing = Self::placing(writer, counter, held);
            match next.place(&held.resolved, &placing, &mut Mint::new(writer, held.clock)) {
                Ok(_) => self.overlay = next,
                Err(sequence::Error::Mismatch(_)) => {
                    self.doomed.insert(counter);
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

    /// The canonical version with the pending records the overlay holds folded on through
    /// `through`, each handed to `each` as the fold stands once it is placed: what the device
    /// showed once it authored it, since a record that has no kept after-image was authored on
    /// this canonical version, after every record still before it.
    fn replay(
        &self,
        writer: Writer,
        through: u64,
        each: &mut dyn FnMut(u64, &Field) -> Result<(), StorageError>,
    ) -> Result<(), StorageError> {
        let mut field = self.canonical.clone();
        for (counter, held) in self.records.all() {
            if counter > through {
                break;
            }
            if self.doomed.contains(&counter) {
                continue;
            }
            let placing = Self::placing(writer, counter, held);
            field
                .place(&held.resolved, &placing, &mut Mint::new(writer, held.clock))
                .map_err(engine)?;
            each(counter, &field)?;
        }
        Ok(())
    }

    /// Before a step moves what the overlay folds the pending records on (a canonical step, or a
    /// record that leaves), every pending record that has no after-image kept, but those the
    /// step resolves (`gone`), keeps the one the device showed, so a fold on what the step
    /// leaves, or a reopen, archives it. No clone of the overlay lives across edits for it.
    fn keep(
        &mut self,
        prefix: &Prefix,
        staged: &mut Writes,
        writer: Option<Writer>,
        gone: &dyn Fn(u64) -> bool,
    ) -> Result<(), StorageError> {
        let Some(writer) = writer else {
            return Ok(());
        };
        let lacking: BTreeSet<u64> = self
            .records
            .all()
            .filter(|(counter, held)| {
                held.image.is_none() && !gone(*counter) && !self.doomed.contains(counter)
            })
            .map(|(counter, _)| counter)
            .collect();
        let Some(&through) = lacking.last() else {
            return Ok(());
        };
        let mut kept = Vec::new();
        self.replay(writer, through, &mut |counter, field| {
            if lacking.contains(&counter) {
                if let Some(image) = Self::rendered(field)? {
                    kept.push((counter, image));
                }
            }
            Ok(())
        })?;
        for (counter, image) in kept {
            self.records.update(prefix, staged, counter, &mut |held| {
                held.image = Some(image.clone());
            });
        }
        Ok(())
    }

    /// The placements and scalars the canonical version holds that no longer render.
    pub(crate) fn tombstones(&self) -> u64 {
        self.canonical.tombstones()
    }

    /// The overlay: what a handler reads.
    pub(crate) fn overlay(&self) -> Result<Value, StorageError> {
        self.overlay.value().map_err(engine)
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
        let base = self.overlay.project().map_err(engine)?;
        let mut changes = Diff::edits(&base, written, writer, clock).map_err(engine)?;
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
        let resolved = self
            .overlay
            .resolve(&changes, &placing, &mut Mint::new(writer, clock))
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
                ..Pending::default()
            },
        );
        Ok(Some(resolved))
    }

    /// Pending record `counter`'s after-image (§2.7): the one kept with it, else the fold through
    /// it on the canonical version it was authored on, which is the one the field holds; none
    /// when that crosses Convex's nesting bound (`rendered`).
    pub(crate) fn image(
        &self,
        writer: Option<Writer>,
        counter: u64,
    ) -> Result<Option<Value>, StorageError> {
        let Some(held) = self.records.pending(counter) else {
            return Ok(None);
        };
        if let Some(image) = &held.image {
            return Ok(Some(image.clone()));
        }
        let (Some(writer), false) = (writer, self.doomed.contains(&counter)) else {
            return Ok(None);
        };
        let mut image = None;
        self.replay(writer, counter, &mut |at, field| {
            if at == counter {
                image = Self::rendered(field)?;
            }
            Ok(())
        })?;
        Ok(image)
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
        prefix: &Prefix,
        staged: &mut Writes,
        writer: Option<Writer>,
        counter: u64,
    ) -> Result<bool, StorageError> {
        if self.records.pending(counter).is_none() {
            return Ok(false);
        }
        self.keep(prefix, staged, writer, &|held| held == counter)?;
        self.records.remove(prefix, staged, counter);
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
        self.keep(prefix, staged, showed, &|_| false)?;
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
            self.canonical.reattribute(from, to).map_err(engine)?;
            self.persist(keys, prefix, staged)?;
        }
        self.fold(writer)
    }

    /// The floor a record authored now takes: the lowest base among the pending records, else the
    /// seq the device holds, which its own base is.
    fn floor(&self) -> u64 {
        self.records
            .all()
            .map(|(_, held)| held.base)
            .min()
            .unwrap_or(self.meta.seq)
            .min(self.meta.seq)
    }

    /// The pin this replica's records hold the field at (§8.1): the lowest floor a pending
    /// record's `B` folds a record at, else the seq the device holds.
    pub(crate) fn pin(&self) -> u64 {
        self.records
            .all()
            .map(|(_, held)| held.pin)
            .min()
            .unwrap_or(self.meta.seq)
    }

    /// Write the canonical version's changed pages at the field's next version and its tops to
    /// the meta: one canonical step.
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
        paged.finish(staged, None)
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
        let fresh = |entry: &&Entry| entry.seq > self.meta.seq;
        if entries.iter().any(|entry| fresh(&entry)) {
            let gone: BTreeSet<u64> = entries
                .iter()
                .filter(fresh)
                .filter_map(|entry| {
                    let writer = author?;
                    if entry.writer == writer {
                        return Some(entry.counter);
                    }
                    entry
                        .head_of
                        .filter(|(of, _)| *of == writer)
                        .map(|(_, counter)| counter)
                })
                .collect();
            self.keep(prefix, staged, author, &|counter| gone.contains(&counter))?;
        }
        let mut own = Vec::new();
        let mut root = None;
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
            match self.entry(author, entry, heads, &mut own) {
                Ok(()) => {}
                Err(sequence::Error::Mismatch(what)) => return Ok(Fed::Mismatch(what)),
                Err(error) => return Err(engine(error)),
            }
            self.meta.seq = entry.seq;
            root = Some(entry.root);
        }
        let seq = self.meta.seq;
        let applied = |own| Fed::Applied {
            seq,
            own,
            archived: crate::types::AuthoritativeApplyResult::default(),
        };
        let Some(root) = root else {
            return Ok(applied(own));
        };
        if self
            .canonical
            .root(&mut Hashes::default())
            .map_err(engine)?
            != root
        {
            return Ok(Fed::Mismatch("the visible root".to_owned()));
        }
        for counter in &own {
            self.records.remove(prefix, staged, *counter);
        }
        let pin = self.pin();
        if let Some(writer) = author {
            self.canonical.expire(writer, pin).map_err(engine)?;
        }
        self.canonical.purge(pin).map_err(engine)?;
        self.persist(keys, prefix, staged)?;
        self.fold(author)?;
        Ok(applied(own))
    }

    /// One canonical entry on the canonical version.
    fn entry(
        &mut self,
        author: Option<Writer>,
        entry: &Entry,
        heads: &BTreeMap<u64, Own>,
        own: &mut Vec<u64>,
    ) -> Result<(), sequence::Error> {
        if entry.resolved.is_empty() && !entry.ops.is_empty() {
            return Err(sequence::Error::mismatch(
                "an entry the field does not hold",
            ));
        }
        let Some(writer) = author else {
            return self.apply(entry, entry.head_of.map(|(of, _)| of));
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
                return self.own(&edits, &placing, Mint::new(writer, clock), entry);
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
                return self.own(&head.resolved.clone(), &placing, mint, entry);
            }
        }
        self.apply(entry, entry.head_of.map(|(of, _)| of))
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
    fn apply(&mut self, entry: &Entry, owner: Option<Writer>) -> Result<(), sequence::Error> {
        for (index, op) in entry.resolved.iter().enumerate() {
            let tag = Tag::new(entry.seq, u32::try_from(index).unwrap_or(u32::MAX));
            self.canonical.apply(op, tag, owner)?;
        }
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
        if field.root(&mut Hashes::default()).map_err(engine)? != root {
            prefix.clear(next, staged);
            return Ok(Err("the snapshot's root".to_owned()));
        }
        self.keep(prefix, staged, writer, &|counter| held.contains(&counter))?;
        let old = self.meta.generation;
        self.meta.generation = next;
        self.meta.seq = seq;
        self.meta.tops = tops.to_vec();
        self.meta.version = self.meta.version.max(stage.version).max(seq);
        staging.stamp(self.meta.version);
        staging.drop_generation(old);
        staging.finish(staged, None)?;
        self.canonical = field;
        let mut out = Vec::new();
        for counter in held {
            if self.records.pending(*counter).is_some() {
                self.records.remove(prefix, staged, *counter);
                out.push(*counter);
            }
        }
        self.fold(writer)?;
        Ok(Ok(Some(out)))
    }
}
