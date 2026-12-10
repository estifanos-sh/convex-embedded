//! The view's fold of the pending records over the head, and its landing.

use super::Refold;
use crate::error::StorageError;
use crate::fields::engine;
use crate::held::BOUND;
use crate::held::fine::Lookup;
use crate::held::record::Dot;
use crate::held::view::{inc_of, lost};
use rustc_hash::{FxHashMap, FxHashSet};
use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::{Chunks, Content, Doc as Read, Fold, Folded, Split};
use sequence::chunk::items::{Ids, ItemId};
use sequence::chunk::key::Inc;
use sequence::chunk::keyed::Slots;
use sequence::chunk::text::{Chars, Seg, Text};
use sequence::chunk::values::Values;
use std::collections::BTreeSet;

use super::{
    Containers, Docs, Draft, Effects, Layer, Over, Rank, Scratch, Traces, holds, item_at, itemized,
    standing_key,
};

/// Where a fold's cut lands: a view, which never re-keys and whose rich texts' value chunks take
/// no counts back, or the head, whose value chunks take the counts of the chunks naming each id as
/// the deployment's fold's do, its splits numbered from the field's counter when one is given
/// (docs/spec/fields/log.yaml, Valued).
pub(super) enum Cut<'a> {
    View,
    Head(Option<&'a mut Inc>),
}

impl Containers {
    /// Folds `records` into `over`, the containers' overlay of `ground` (none, or the view a fold
    /// leaves as it is) over the head, in the order given, each
    /// document a record's fold read named in `traced` beside its counter and container; answers
    /// the first refusal a record's fold answered, having folded nothing of it. A container
    /// `before` holds folds through the maps it held.
    pub(super) fn fold_into(
        &self,
        before: &Layer,
        ground: &Layer,
        over: &mut Layer,
        records: &[&Draft],
        traced: &mut Traces,
    ) -> Result<Option<StorageError>, StorageError> {
        self.fold_cut(before, ground, over, records, traced, Cut::View)
    }

    /// [`Containers::fold_into`], each container finished under [`BOUND`] with its re-keys and
    /// splits numbered from the field's counter when `cut` gives one: a first state's cut
    /// (docs/spec/fields/merge.yaml, Born). Without one it never re-keys.
    #[expect(
        clippy::too_many_lines,
        reason = "docs/spec/fields/kinds.yaml, Composed"
    )]
    pub(super) fn fold_cut(
        &self,
        before: &Layer,
        ground: &Layer,
        over: &mut Layer,
        records: &[&Draft],
        traced: &mut Traces,
        cut: Cut<'_>,
    ) -> Result<Option<StorageError>, StorageError> {
        let (mut next, headed) = match cut {
            Cut::View => (None, false),
            Cut::Head(next) => (next, true),
        };
        let mut refusal = None;
        let mut order = std::mem::take(&mut traced.order);
        order.clear();
        for (each, record) in records.iter().enumerate() {
            for (edit, edited) in record.edits.iter().enumerate() {
                let at = self
                    .slot_in(record, edited)
                    .ok_or_else(|| lost("container"))?;
                order.push((at, each, edit));
            }
        }
        order.sort_unstable();
        for run in order.chunk_by(|left, right| left.0 == right.0) {
            let Some(&(at, _, _)) = run.first() else {
                continue;
            };
            let edits = || {
                run.iter().filter_map(|(_, each, edit)| {
                    let record = *records.get(*each)?;
                    Some((record, record.edits.get(*edit)?.ops.as_slice()))
                })
            };
            let container = self.at(at)?;
            let head = &container.head;
            let docs = over.entry(at).or_default();
            let content = container.content;
            let kind = &container.kind;
            let under = ground.get(&at);
            let router = if docs.router.entries().is_empty() && content != Content::Keyed {
                under
                    .filter(|docs| !docs.router.entries().is_empty())
                    .map_or(&head.router, |docs| &docs.router)
                    .clone()
            } else {
                std::mem::take(&mut docs.router)
            };
            let index = if docs.index.shelves().is_empty() {
                under
                    .filter(|docs| !docs.index.shelves().is_empty())
                    .map_or(&head.index, |docs| &docs.index)
                    .clone()
            } else {
                std::mem::take(&mut docs.index)
            };
            let directory = if docs.directory.shelves().is_empty() {
                under
                    .filter(|docs| !docs.directory.shelves().is_empty())
                    .map_or(&head.directory, |docs| &docs.directory)
                    .clone()
            } else {
                std::mem::take(&mut docs.directory)
            };
            let maps = before.get(&at).map_or(&head.maps, |was| &was.maps);
            let mut reader = Over {
                view: docs,
                ground: under,
                head,
                moved: std::mem::take(&mut traced.moved),
                valued: FxHashSet::default(),
            };
            let mut fold = Fold::new(content, router, maps, &mut reader)
                .reusing(std::mem::take(&mut traced.scratch))
                .tracing(std::mem::take(&mut traced.names));
            fold = match content {
                Content::List | Content::Tree => fold.indexed(index).holding(kind),
                Content::Keyed => fold.keyed(directory, kind),
                Content::Marks => fold.valued(head.valued.clone()),
                Content::Text => fold,
            };
            for (record, ops) in edits() {
                fold.ranked(record.framing());
                #[cfg(feature = "counters")]
                let recording = crate::Phase::enter("fold: record");
                let refused = fold.record(ops, &[self.names_of(record)]).map_err(engine)?;
                #[cfg(feature = "counters")]
                drop(recording);
                if let Some(refused) = refused {
                    refusal.get_or_insert_with(|| engine(refused));
                }
                traced.add(record.dot(), at, &mut fold);
            }
            traced.names = fold.take_names();
            let mut own = head.last();
            let mut split = match next.as_deref_mut() {
                Some(_) if itemized(&container.address) => Split::Past {
                    bound: &BOUND,
                    next: &mut own,
                },
                Some(next) => Split::Past {
                    bound: &BOUND,
                    next,
                },
                None => Split::Never,
            };
            let mut folded = fold.finish_under(&mut split, 0).map_err(engine)?;
            if content == Content::Marks {
                revalued(&mut folded, &mut reader, headed.then_some(&mut split))?;
            }
            traced.moved = reader.moved;
            traced.moved.clear();
            if !(folded.chunks.is_empty() && folded.ids.is_empty() && folded.slots.is_empty()) {
                self.shifted.set(true);
            }
            traced.scratch = written(docs, folded, at, &mut traced.written);
        }
        traced.order = order;
        Ok(refusal)
    }

    /// The view as head ⊕ pending once more: every record folded again when it is stale, and
    /// otherwise only the closure of what moved under it: each document a jump replaced or a
    /// record that left had read, the records that read one, the documents those read, and so on;
    /// those documents put back to the head's and those records folded again in counter order. A
    /// record that now reads a document another record outside the closure read joins it, and
    /// the closure folds again. One that fails part way leaves the view stale, so the next folds
    /// every record again.
    pub(super) fn fresh(&mut self) -> Result<(), StorageError> {
        let freshened = self.refresh();
        self.refold.mark(freshened.is_err());
        freshened?;
        self.part();
        Ok(())
    }

    /// What a jump or a leaving record moved since the view's last fold, as the view now holds it.
    pub(super) fn cleared(&mut self) {
        self.dirty.clear();
        self.replaced.clear();
        self.added.clear();
        self.reshaped.clear();
        self.retired.clear();
        self.landed.clear();
        self.folds.items.resets.clear();
        self.was.clear();
    }

    /// The view folded again from the head, every pending record in rank order, its read index
    /// and writers noted afresh.
    fn rebuild(&mut self) -> Result<(), StorageError> {
        self.unkeep();
        let mut over = Layer::new();
        let records = self.ranked();
        let mut traced = Traces::default();
        self.fold_into(
            &Layer::new(),
            &Layer::new(),
            &mut over,
            &records,
            &mut traced,
        )?;
        let whole = records.len() as u64;
        self.folds.records += whole;
        if std::mem::take(&mut self.refold) == Refold::Renamed {
            self.folds.named += whole;
        } else {
            self.folds.whole += whole;
        }
        self.folds.rebuilt += 1;
        self.view = over;
        self.shifted.set(true);
        self.readers.clear();
        self.fine.clear();
        self.note(&traced);
        self.unfolded = 0;
        self.cleared();
        Ok(())
    }

    #[expect(
        clippy::too_many_lines,
        reason = "docs/spec/fields/kinds.yaml, Composed"
    )]
    pub(super) fn refresh(&mut self) -> Result<(), StorageError> {
        if self.refold.stale() {
            return self.rebuild();
        }
        self.land()?;
        if self.dirty.is_empty() && self.reshaped.is_empty() && self.folds.items.tighten.is_empty()
        {
            self.folds.items.resets.clear();
            return Ok(());
        }
        let mut docs = std::mem::take(&mut self.dirty);
        let landed = docs.clone();
        let mut closure = self.closure.take().unwrap_or_default();
        let Closure {
            seeds,
            readers,
            again,
            joins,
        } = &mut *closure;
        seeds.extend(docs.iter().copied());
        let moved: BTreeSet<Dot> = seeds.iter().flat_map(|doc| self.readers.of(doc)).collect();
        for dot in std::mem::take(&mut self.folds.items.tighten) {
            if again.insert(dot) {
                self.folds.tightened += 1;
                self.join(dot, &mut docs, seeds, joins);
            }
        }
        let mut reshaped = std::mem::take(&mut self.reshaped);
        let mut traced = self.traces.take().unwrap_or_default();
        loop {
            while let Some(doc) = seeds.pop() {
                match doc {
                    (at, Read::Entry(id)) if !landed.contains(&doc) => {
                        self.entry_readers(at, id, &doc, joins, readers);
                    }
                    _ => readers.extend(self.readers.of(&doc)),
                }
                for dot in readers.drain(..) {
                    if again.insert(dot) {
                        self.join(dot, &mut docs, seeds, joins);
                    }
                }
            }
            for (at, doc) in &docs {
                if let Read::Entry(id) = doc
                    && !landed.contains(&(*at, *doc))
                    && !joins.taken.contains_key(&(*at, *id))
                {
                    self.folds.unwritten += 1;
                    continue;
                }
                reshaped.insert(*at);
                self.unfold(*at, *doc)?;
            }
            for at in &reshaped {
                self.reshape(*at)?;
            }
            let mut view = std::mem::take(&mut self.view);
            let mut records: Vec<&Draft> =
                again.iter().filter_map(|dot| self.pending(*dot)).collect();
            records.sort_by_key(|record| (record.rank(), record.dot()));
            let count = records.len() as u64;
            traced.empty();
            let folded = self.fold_into(
                &Layer::new(),
                &Layer::new(),
                &mut view,
                &records,
                &mut traced,
            );
            drop(records);
            self.view = view;
            self.refold.mark(folded.is_err());
            folded?;
            self.folds.records += count;
            self.folds.rebuilt += 1;
            for (dot, at, doc) in &traced.docs {
                let doc = (*at, *doc);
                if let Read::Item(id) = doc.1
                    && let Some(rank) = self.pending(*dot).map(Draft::rank)
                {
                    joins.wrote(*at, id, rank, seeds);
                }
                if !self.itemwise(doc.0, &doc.1) && !docs.contains(&doc) && self.readers.read(&doc)
                {
                    docs.insert(doc);
                    seeds.push(doc);
                }
            }
            if seeds.is_empty() {
                self.note(&traced);
                self.recycle(traced);
                self.folds.items.resets.clear();
                self.folds.moved += moved.len() as u64;
                self.folds.spread += again.len().saturating_sub(moved.len()) as u64;
                closure.clear();
                self.closure = Some(closure);
                docs.clear();
                docs.extend(self.dirty.drain());
                self.dirty = docs;
                return Ok(());
            }
        }
    }

    /// Record `dot` joins the closure: what it read leaves the index and seeds the documents it
    /// read, and each entry it wrote may lower that entry's least writer ([`Joins::wrote`]).
    fn join(
        &mut self,
        dot: Dot,
        docs: &mut FxHashSet<(usize, Read)>,
        seeds: &mut Vec<(usize, Read)>,
        joins: &mut Joins,
    ) {
        for (rank, at, id) in self.readers.wrote(dot) {
            joins.wrote(at, id, rank, seeds);
        }
        self.unnote(dot);
        let reads = std::mem::take(&mut self.unnoted);
        for &read in &reads {
            if !self.itemwise(read.0, &read.1) && docs.insert(read) {
                seeds.push(read);
            }
        }
        self.unnoted = reads;
    }

    /// docs/spec/sync/peers.yaml, Placed (flat-tree.md §4.3): pushes onto `readers` the records
    /// an entry `id` of container `at` joins, one a landing left as the head holds it: its
    /// pending writers, and its readers ranked from its least writer, those below having read the
    /// head's entry, which stands; none where no record writes it, until a joined record's fold
    /// writes it ([`Joins::wrote`]). Taken again from a lower least writer, it pushes only the
    /// readers between.
    fn entry_readers(
        &self,
        at: usize,
        id: ItemId,
        doc: &(usize, Read),
        joins: &mut Joins,
        readers: &mut Vec<Dot>,
    ) {
        let written = self.fine.writers(at, &id).next().map(|(rank, _)| rank);
        let low = [written, joins.lows.get(&(at, id)).copied()]
            .into_iter()
            .flatten()
            .min();
        let Some(low) = low else {
            joins.unwritten.insert((at, id));
            return;
        };
        let high = joins.taken.insert((at, id), low);
        if high.is_some_and(|high| high <= low) {
            return;
        }
        readers.extend(
            self.fine
                .writers(at, &id)
                .map(|(_, dot)| dot)
                .chain(self.readers.above(doc, low, high)),
        );
    }

    /// Document `doc` of container `at` in the view put back to the head's: an index entry to the
    /// head's entry for its item, in the view's index chunk that holds it.
    pub(super) fn unfold(&mut self, at: usize, doc: Read) -> Result<(), StorageError> {
        let container = self.containers.get(&at).ok_or_else(|| lost("container"))?;
        let view = self.view.entry(at).or_default();
        let head = &container.head;
        self.shifted.set(true);
        match doc {
            Read::Chunk(inc) => drop(view.chunks.remove(&inc)),
            Read::Ids(number) => drop(view.ids.remove(&number)),
            Read::Slots(number) => drop(view.slots.remove(&number)),
            Read::Entry(id) => {
                let number = head.index.find(&id).map_err(engine)?;
                let standing = head
                    .ids
                    .get(&number)
                    .and_then(|container| container.get(&id));
                let itemwise = matches!(container.content, Content::List | Content::Tree);
                if itemwise {
                    let stood = match self.folds.items.resets.remove(&(at, id)) {
                        Some(stood) => stood,
                        None => view
                            .ids
                            .get(&number)
                            .or_else(|| head.ids.get(&number))
                            .and_then(|ids| ids.get(&id))
                            .cloned(),
                    };
                    let mut taken_from = None;
                    if let Some(stood) = stood {
                        let key = standing_key(&head.maps, &stood)?;
                        taken_from = Some(inc_of(&key.run)?);
                        if let Some(chunk) = view.chunks.get_mut(&inc_of(&key.run)?) {
                            chunk.take(&head.router, &key).map_err(engine)?;
                        }
                    }
                    if let Some(placed) = standing {
                        let key = standing_key(&head.maps, placed)?;
                        let inc = inc_of(&key.run)?;
                        self.folds.across += u64::from(taken_from.is_some_and(|from| from != inc));
                        if let Some(chunk) = view.chunks.get_mut(&inc) {
                            let from = head
                                .chunks
                                .get(&inc)
                                .ok_or_else(|| lost("the head's chunk of a standing item"))?;
                            let item = item_at(from, &head.router, &key)?
                                .ok_or_else(|| lost("a standing item in its chunk"))?;
                            let keys = Seg {
                                run: key.run,
                                off: key.off,
                                len: 1,
                                text: Chars::default(),
                            };
                            chunk
                                .put(&head.router, keys, vec![item.clone()])
                                .map_err(engine)?;
                        }
                    }
                    self.folds.resets += 1;
                }
                if let Some(ids) = view.ids.get_mut(&number) {
                    match standing {
                        Some(placed) => ids.set(placed.clone()),
                        None => ids.remove(&id),
                    }
                    if itemwise {
                        match head
                            .ids
                            .get(&number)
                            .and_then(|container| container.awaits(&id))
                        {
                            Some(kept) => ids.keep(kept.clone()),
                            None => drop(ids.met(&id)),
                        }
                        ids.refloor(&id, head.ids.get(&number));
                    }
                }
            }
            Read::Map(_) | Read::Scan | Read::Item(_) => {}
        }
        Ok(())
    }

    /// What the jumps since the view's last fold moved under it. The records that left pending
    /// since, folded or refused, are folded again over the head as it stood then (`was`, each
    /// document a jump added read as absent): a document they read or a jump replaced that they
    /// leave as the head holds it now, which no pending record before one of them read, stands in the view as it is (every pending record that read it
    /// folded after them already); any other folds again. An index is compared entry by entry,
    /// the view's index chunks a jump replaced are cut again at the head's, and so are its keyed
    /// documents a jump split ([`Containers::resplit`]). With no jump and
    /// no record left since, nothing moved, and it touches nothing.
    pub(super) fn land(&mut self) -> Result<(), StorageError> {
        if self.landed.is_empty()
            && self.replaced.is_empty()
            && self.added.is_empty()
            && self.retired.is_empty()
            && self.was.is_empty()
        {
            return Ok(());
        }
        let was = std::mem::take(&mut self.was);
        let landed = std::mem::take(&mut self.landed);
        let leaving = !landed.is_empty();
        let mut replaced = std::mem::take(&mut self.replaced);
        let added = std::mem::take(&mut self.added);
        let mut over = was.clone();
        let mut records: Vec<&Draft> = landed.iter().map(|record| &**record).collect();
        records.sort_by_key(|record| record.rank());
        let mut traced = Traces::default();
        if !records.is_empty() {
            let absent = absent(&added);
            self.fold_into(&was, &absent, &mut over, &records, &mut traced)?;
            self.folds.records += records.len() as u64;
        }
        let moved = self.items_changed(&was, &over, &replaced)?;
        let mut changed = self.recuts(&was, &over, &mut replaced)?;
        changed.extend(moved);
        self.folds.changed += changed.len() as u64;
        let ranks: FxHashMap<Dot, Rank> = landed
            .iter()
            .map(|record| (record.dot(), record.rank()))
            .collect();
        let mut last: FxHashMap<(usize, Read), Rank> = FxHashMap::default();
        let mut named: FxHashSet<usize> = FxHashSet::default();
        let mut named_items: FxHashSet<(usize, ItemId)> = FxHashSet::default();
        let mut clashed: FxHashSet<usize> = FxHashSet::default();
        for &(dot, at, doc) in &traced.docs {
            let rank = ranks.get(&dot).copied().unwrap_or_default();
            match Lookup::decode(&doc) {
                Some(Lookup::Item(id)) => {
                    named_items.insert((at, id));
                }
                Some(reading) => {
                    named.insert(at);
                    if self.fine.disagrees(at, rank, &reading) {
                        clashed.insert(at);
                    }
                }
                None => {
                    let held = last.entry((at, doc)).or_insert(rank);
                    *held = (*held).max(rank);
                }
            }
        }
        let adds = self.adding(&traced, &ranks, &mut named, &mut clashed);
        let itemized = self.itemized(&last, &named_items, &mut clashed);
        let retired = std::mem::take(&mut self.retired);
        self.retire(&was, &mut over, &mut last, retired)?;
        let landing = Effects {
            last: &last,
            named: &named,
            clashed: &clashed,
            itemized: &itemized,
            adds: &adds,
            leaving,
        };
        let split = self.resplit(&was, &over, [&replaced, &added], &landing);
        let candidates: Vec<(usize, Read)> = replaced
            .into_iter()
            .chain(last.keys().copied())
            .chain(changed.iter().map(|(at, id)| (*at, Read::Entry(*id))))
            .collect();
        for doc in candidates {
            if self.itemwise(doc.0, &doc.1) || split.contains(&doc) {
                continue;
            }
            if !self.readers.read(&doc) {
                self.dirty.insert(doc);
                continue;
            }
            let after = self.after(&landing, doc);
            let mut alike = match doc {
                (at, Read::Entry(id)) => !changed.contains(&(at, id)),
                _ => (!added.contains(&doc) || holds(&over, doc)) && self.alike(&over, doc)?,
            };
            if let (false, true, (at, Read::Slots(number))) = (alike, after, doc) {
                alike = self.settled(&was, &over, at, number, &landing);
            }
            if !(after && alike) {
                self.dirty.insert(doc);
            }
        }
        self.folds.widest = self.folds.widest.max(self.readers.widest());
        Ok(())
    }
}

/// A refresh's closure as it is taken ([`Containers::refresh`]): the documents still to take,
/// the records one names, the records joined and what they wrote. Emptied and kept between
/// refreshes, so a refold allocates for them only where its closure outgrows every one before.
#[derive(Default)]
pub(super) struct Closure {
    seeds: Vec<(usize, Read)>,
    readers: Vec<Dot>,
    again: FxHashSet<Dot>,
    joins: Joins,
}

/// What a closure knows of the entries it joins through (flat-tree.md §4.3): the least rank of a
/// joined record's write of each entry, the least writer each entry's readers were taken from,
/// and the entries it reached that no record wrote.
#[derive(Default)]
struct Joins {
    lows: FxHashMap<(usize, ItemId), Rank>,
    taken: FxHashMap<(usize, ItemId), Rank>,
    unwritten: FxHashSet<(usize, ItemId)>,
}

impl Closure {
    /// Emptied for the next refresh, its buffers keeping their capacity: the seeds and readers
    /// are empty when a closure is taken.
    fn clear(&mut self) {
        self.again.clear();
        self.joins.lows.clear();
        self.joins.taken.clear();
        self.joins.unwritten.clear();
    }
}

impl Joins {
    /// A record ranked `rank` wrote entry `id` of container `at`: below the least writer the
    /// entry's readers were taken from, or where none wrote it when it was reached, the entry
    /// seeds again, so the readers between join. A move whose live fold met a node dropped above
    /// it wrote nothing there, and in rank order it moves the node, which a move under that node
    /// ranked above it reads (docs/spec/fields/conflicts.yaml, Retracted).
    fn wrote(&mut self, at: usize, id: ItemId, rank: Rank, seeds: &mut Vec<(usize, Read)>) {
        let low = self.lows.entry((at, id)).or_insert(rank);
        *low = (*low).min(rank);
        if self.taken.get(&(at, id)).is_some_and(|taken| rank < *taken)
            || self.unwritten.remove(&(at, id))
        {
            seeds.push((at, Read::Entry(id)));
        }
    }
}

/// Each document a jump added, as the head held it before the jump: absent, read empty.
fn absent(added: &FxHashSet<(usize, Read)>) -> Layer {
    let mut absent = Layer::new();
    for &(at, doc) in added {
        let docs = absent.entry(at).or_default();
        match doc {
            Read::Chunk(inc) => {
                docs.chunks.insert(inc, Chunk::new(inc, Text::default()));
            }
            Read::Ids(number) => {
                docs.ids.insert(number, Ids::new(number, Vec::new()));
            }
            Read::Slots(number) => {
                docs.slots.insert(number, Slots::new(number, Vec::new()));
            }
            Read::Map(_) | Read::Entry(_) | Read::Scan | Read::Item(_) => {}
        }
    }
    absent
}

/// `folded` written into container `at`'s `docs`, each document it wrote named in `written`;
/// answers the fold's tables for the next.
fn written(
    docs: &mut Docs,
    mut folded: Folded,
    at: usize,
    written: &mut Vec<(usize, Read)>,
) -> Scratch {
    for chunk in folded.chunks.drain(..) {
        written.push((at, Read::Chunk(chunk.inc)));
        docs.chunks.insert(chunk.inc, chunk);
    }
    for ids in folded.ids.drain(..) {
        written.push((at, Read::Ids(ids.number)));
        docs.ids.insert(ids.number, ids);
    }
    for slots in folded.slots.drain(..) {
        written.push((at, Read::Slots(slots.number)));
        docs.slots.insert(slots.number, slots);
    }
    docs.router = std::mem::take(&mut folded.router);
    docs.index = std::mem::take(&mut folded.index);
    docs.directory = std::mem::take(&mut folded.directory);
    folded.into_scratch()
}

/// The rich text's value chunks a fold entered, kept in its view, and with `head` (the split its
/// chunks take) the counts its finish names applied to them (docs/spec/fields/log.yaml, Valued).
fn revalued(
    folded: &mut Folded,
    reader: &mut Over<'_>,
    head: Option<&mut Split<'_>>,
) -> Result<(), StorageError> {
    let mut valued = std::mem::take(&mut folded.valued);
    let mut entered: FxHashMap<Inc, Values> = folded
        .values
        .drain(..)
        .map(|values| (values.number, values))
        .collect();
    if let Some(split) = head {
        let applied = valued
            .apply(
                &folded.counts,
                &mut |number| match entered.remove(&number) {
                    Some(chunk) => Ok(chunk),
                    None => reader.values(number),
                },
                split,
                0,
            )
            .map_err(engine)?;
        entered.extend(
            applied
                .written
                .into_iter()
                .map(|values| (values.number, values)),
        );
    }
    reader.view.values.extend(entered);
    reader.view.valued = valued;
    Ok(())
}
