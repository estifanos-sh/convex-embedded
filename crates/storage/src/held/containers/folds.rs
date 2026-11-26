//! The view's fold of the pending records over the head, and its landing.

use crate::error::StorageError;
use crate::held::BOUND;
use crate::held::fine::Reading;
use crate::held::record::Dot;
use crate::held::undo::{self, Undo};
use crate::held::view::{inc_of, lost};
use rustc_hash::{FxHashMap, FxHashSet};
use sequence::chunk::fold::{Content, Doc as Read, Fold};
use sequence::chunk::items::ItemId;
use sequence::chunk::key::Inc;
use sequence::chunk::rank::Rank as Framed;
use sequence::chunk::text::Seg;
use std::collections::BTreeSet;

use super::{Containers, Docs, Draft, Over, Rank, Traces, UNBOUNDED, holds, item_at, standing_key};

impl Containers {
    /// Folds `records` into `over`, the containers' overlay of `ground` (none, or the view a fold
    /// leaves as it is) over the head, in the order given, each
    /// document a record's fold read named in `traced` beside its counter and container; answers
    /// the first refusal a record's fold answered, having folded nothing of it. A container
    /// `before` holds folds through the maps it held. `undos`, when the fold is the view's, takes
    /// what takes the view back over each record.
    pub(super) fn fold_into(
        &self,
        before: &[Option<Docs>],
        ground: &[Docs],
        over: &mut [Docs],
        records: &[&Draft],
        traced: &mut Traces,
        undos: Option<&mut FxHashMap<Dot, Vec<(usize, Undo)>>>,
    ) -> Result<Option<StorageError>, StorageError> {
        self.fold_cut(before, ground, over, records, traced, undos, None)
    }

    /// [`Containers::fold_into`], each container finished under [`BOUND`] with its re-keys and
    /// splits numbered from the field's counter `next` when one is given: a first state's cut
    /// (docs/spec/fields/merge.yaml, Born). Without one it never re-keys.
    #[expect(
        clippy::too_many_arguments,
        clippy::too_many_lines,
        reason = "one fold body behind fold_into and a first state's cut"
    )]
    pub(super) fn fold_cut(
        &self,
        before: &[Option<Docs>],
        ground: &[Docs],
        over: &mut [Docs],
        records: &[&Draft],
        traced: &mut Traces,
        mut undos: Option<&mut FxHashMap<Dot, Vec<(usize, Undo)>>>,
        mut next: Option<&mut Inc>,
    ) -> Result<Option<StorageError>, StorageError> {
        let mut refusal = None;
        let own = self.own_index();
        if let Some(undos) = undos.as_deref_mut() {
            for record in records {
                undos.remove(&record.dot());
            }
        }
        for (at, head) in self.head.iter().enumerate() {
            let address = self.addresses.get(at).ok_or_else(|| lost("container"))?;
            let edits: Vec<(Dot, Option<Framed>, &[sequence::chunk::op::Op])> = records
                .iter()
                .flat_map(|record| {
                    let rank = self.framing(record);
                    record
                        .edits
                        .iter()
                        .map(move |edited| (record.dot(), rank, edited))
                })
                .filter(|(_, _, edited)| edited.address == *address)
                .map(|(dot, rank, edited)| (dot, rank, edited.ops.as_slice()))
                .collect();
            if edits.is_empty() {
                continue;
            }
            let docs = over.get_mut(at).ok_or_else(|| lost("container"))?;
            let content = *self.contents.get(at).ok_or_else(|| lost("container"))?;
            let kind = self.kinds.get(at).ok_or_else(|| lost("container"))?.clone();
            let under = ground.get(at);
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
            let maps = before
                .get(at)
                .and_then(Option::as_ref)
                .map_or(&head.maps, |was| &was.maps);
            let mut reader = Over {
                view: docs,
                ground: under,
                head,
                moved: FxHashSet::default(),
            };
            let mut fold = Fold::new(content, router, maps, &mut reader)
                .tracing(std::mem::take(&mut traced.names));
            fold = match content {
                Content::List | Content::Tree => fold.indexed(index),
                Content::Keyed => fold.keyed(directory, kind),
                Content::Text | Content::Marks => fold,
            };
            for (dot, rank, ops) in &edits {
                fold.ranked(*rank);
                let refused = match undos.as_deref_mut() {
                    Some(undos) => {
                        let (refused, undo) = undo::folded(&mut fold, content, ops, &[own])
                            .map_err(crate::fields::engine)?;
                        undos.entry(*dot).or_default().push((at, undo));
                        refused
                    }
                    None => fold.record(ops, &[own]).map_err(crate::fields::engine)?,
                };
                if let Some(refused) = refused {
                    refusal.get_or_insert_with(|| crate::fields::engine(refused));
                }
                traced.add(*dot, at, &mut fold);
            }
            traced.names = fold.take_names();
            let mut never = Inc::MAX;
            let (bound, counter) = match next.as_deref_mut() {
                Some(next) => (&BOUND, next),
                None => (&UNBOUNDED, &mut never),
            };
            let folded = fold
                .finish(bound, counter, 0)
                .map_err(crate::fields::engine)?;
            for chunk in folded.chunks {
                docs.chunks.insert(chunk.inc, chunk);
            }
            for ids in folded.ids {
                docs.ids.insert(ids.number, ids);
            }
            for slots in folded.slots {
                docs.slots.insert(slots.number, slots);
            }
            docs.router = folded.router;
            docs.index = folded.index;
            docs.directory = folded.directory;
        }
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
        self.stale |= freshened.is_err();
        freshened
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
        self.was = vec![None; self.head.len()];
    }

    pub(super) fn refresh(&mut self) -> Result<(), StorageError> {
        if self.stale {
            let mut over = vec![Docs::default(); self.head.len()];
            let records = self.ranked();
            let mut traced = Traces::default();
            let mut undos = FxHashMap::default();
            self.fold_into(&[], &[], &mut over, &records, &mut traced, Some(&mut undos))?;
            let whole = records.len() as u64;
            self.folds.records += whole;
            if std::mem::take(&mut self.naming) {
                self.folds.named += whole;
            } else {
                self.folds.whole += whole;
            }
            self.folds.rebuilt += 1;
            self.view = over;
            self.undos = undos;
            self.readers.clear();
            self.fine.clear();
            self.note(&traced);
            self.stale = false;
            self.cleared();
            return Ok(());
        }
        self.land()?;
        if self.dirty.is_empty() && self.reshaped.is_empty() && self.folds.items.tighten.is_empty()
        {
            self.folds.items.resets.clear();
            return Ok(());
        }
        let mut docs = std::mem::take(&mut self.dirty);
        let mut seeds: Vec<(usize, Read)> = docs.iter().copied().collect();
        let moved: BTreeSet<Dot> = seeds.iter().flat_map(|doc| self.readers.of(doc)).collect();
        let mut again = BTreeSet::new();
        for dot in std::mem::take(&mut self.folds.items.tighten) {
            if again.insert(dot) {
                self.folds.tightened += 1;
                for read in self.unnote(dot) {
                    if !self.itemwise(read.0, &read.1) && docs.insert(read) {
                        seeds.push(read);
                    }
                }
            }
        }
        let mut reshaped = std::mem::take(&mut self.reshaped);
        loop {
            while let Some(doc) = seeds.pop() {
                let readers: Vec<Dot> = self.readers.of(&doc).collect();
                for dot in readers {
                    if !again.insert(dot) {
                        continue;
                    }
                    for read in self.unnote(dot) {
                        if !self.itemwise(read.0, &read.1) && docs.insert(read) {
                            seeds.push(read);
                        }
                    }
                }
            }
            for (at, doc) in &docs {
                reshaped.insert(*at);
                self.unfold(*at, *doc)?;
            }
            for at in &reshaped {
                self.reshape(*at)?;
            }
            let mut view = std::mem::take(&mut self.view);
            let mut undos = std::mem::take(&mut self.undos);
            let mut records: Vec<&Draft> =
                again.iter().filter_map(|dot| self.pending(*dot)).collect();
            records.sort_by_key(|record| self.rank(record));
            let count = records.len() as u64;
            let mut traced = Traces::default();
            let folded =
                self.fold_into(&[], &[], &mut view, &records, &mut traced, Some(&mut undos));
            drop(records);
            self.view = view;
            self.undos = undos;
            self.stale |= folded.is_err();
            folded?;
            self.folds.records += count;
            self.folds.rebuilt += 1;
            for (_, at, doc) in &traced.docs {
                let doc = (*at, *doc);
                if !self.itemwise(doc.0, &doc.1) && !docs.contains(&doc) && self.readers.read(&doc)
                {
                    docs.insert(doc);
                    seeds.push(doc);
                }
            }
            if seeds.is_empty() {
                self.note(&traced);
                self.folds.items.resets.clear();
                self.folds.moved += moved.len() as u64;
                self.folds.spread += again.len().saturating_sub(moved.len()) as u64;
                return Ok(());
            }
        }
    }

    /// Document `doc` of container `at` in the view put back to the head's: an index entry to the
    /// head's entry for its item, in the view's index chunk that holds it.
    pub(super) fn unfold(&mut self, at: usize, doc: Read) -> Result<(), StorageError> {
        let (Some(view), Some(head)) = (self.view.get_mut(at), self.head.get(at)) else {
            return Err(lost("container"));
        };
        match doc {
            Read::Chunk(inc) => drop(view.chunks.remove(&inc)),
            Read::Ids(number) => drop(view.ids.remove(&number)),
            Read::Slots(number) => drop(view.slots.remove(&number)),
            Read::Entry(id) => {
                let number = head.index.find(&id).map_err(crate::fields::engine)?;
                let standing = head.ids.get(&number).and_then(|held| held.get(&id));
                let itemwise = matches!(self.contents.get(at), Some(Content::List | Content::Tree));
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
                            chunk
                                .take(&head.router, &key)
                                .map_err(crate::fields::engine)?;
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
                                text: String::new(),
                            };
                            chunk
                                .put(&head.router, keys, vec![item.clone()])
                                .map_err(crate::fields::engine)?;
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
                        match head.ids.get(&number).and_then(|held| held.awaits(&id)) {
                            Some(kept) => ids.keep(kept.clone()),
                            None => drop(ids.met(&id)),
                        }
                    }
                }
            }
            Read::Map(_) | Read::Scan | Read::Item(_) => {}
        }
        Ok(())
    }

    /// What the jumps since the view's last fold moved under it. The records that left pending
    /// since, folded or refused, are folded again over the head as it stood then (`was`): a
    /// document they
    /// read or a jump replaced that they leave as the head holds it now, which no pending record
    /// before one of them read, stands in the view as it is (every pending record that read it
    /// folded after them already); any other folds again. An index is compared entry by entry,
    /// and the view's index chunks a jump replaced are cut again at the head's.
    pub(super) fn land(&mut self) -> Result<(), StorageError> {
        let was = std::mem::replace(&mut self.was, vec![None; self.head.len()]);
        let landed = std::mem::take(&mut self.landed);
        let leaving = !landed.is_empty();
        let mut replaced = std::mem::take(&mut self.replaced);
        let mut added = std::mem::take(&mut self.added);
        let mut over: Vec<Docs> = was
            .iter()
            .map(|before| before.clone().unwrap_or_default())
            .collect();
        let mut records: Vec<&Draft> = landed.iter().collect();
        records.sort_by_key(|record| self.rank(record));
        let mut traced = Traces::default();
        if !records.is_empty() {
            self.fold_into(&was, &[], &mut over, &records, &mut traced, None)?;
            self.folds.records += records.len() as u64;
        }
        let moved = self.items_changed(&was, &over, &replaced)?;
        let mut changed = self.recuts(&was, &over, &mut replaced)?;
        changed.extend(moved);
        self.folds.changed += changed.len() as u64;
        let ranks: FxHashMap<Dot, Rank> = landed
            .iter()
            .map(|record| (record.dot(), self.rank(record)))
            .collect();
        let mut last: FxHashMap<(usize, Read), Rank> = FxHashMap::default();
        let mut named: FxHashSet<usize> = FxHashSet::default();
        let mut named_items: FxHashSet<(usize, ItemId)> = FxHashSet::default();
        let mut clashed: FxHashSet<usize> = FxHashSet::default();
        for &(dot, at, doc) in &traced.docs {
            let rank = ranks.get(&dot).copied().unwrap_or_default();
            match Reading::decode(&doc) {
                Some(Reading::Item(id)) => {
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
        if !leaving {
            self.resplit(&was, &over, &mut replaced, &mut added);
        }
        let candidates: Vec<(usize, Read)> = replaced
            .into_iter()
            .chain(last.keys().copied())
            .chain(changed.iter().map(|(at, id)| (*at, Read::Entry(*id))))
            .collect();
        for doc in candidates {
            if self.itemwise(doc.0, &doc.1) {
                continue;
            }
            if !self.readers.read(&doc) {
                self.dirty.insert(doc);
                continue;
            }
            let after = match doc {
                (at, Read::Chunk(_)) if itemized.contains(&at) => !clashed.contains(&at),
                (at, Read::Slots(_)) if named.contains(&at) => !clashed.contains(&at),
                _ => {
                    let first = self.readers.first(&doc);
                    last.get(&doc)
                        .is_none_or(|landed| first.is_some_and(|reader| reader > *landed))
                }
            };
            let mut alike = match doc {
                (at, Read::Entry(id)) => !changed.contains(&(at, id)),
                _ => (!added.contains(&doc) || holds(&over, doc)) && self.alike(&over, doc)?,
            };
            if let (false, true, (at, Read::Slots(number))) = (alike, after, doc) {
                alike = self.settled(&was, &over, at, number, &adds, leaving);
            }
            if !(after && alike) {
                self.dirty.insert(doc);
            }
        }
        self.folds.widest = self.folds.widest.max(self.readers.widest());
        Ok(())
    }
}
