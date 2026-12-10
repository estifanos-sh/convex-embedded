//! What a jump or a re-cut moves in the view, and the folds it takes again.

use crate::error::StorageError;
use crate::held::fine::Stance;
use crate::held::flush::relaid;
use crate::held::record::Dot;
use crate::held::view::lost;
use rustc_hash::{FxHashMap, FxHashSet};
use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::{self, Content, Doc as Read, Touch};
use sequence::chunk::items::{Ids, Item, ItemId, Placed};
use sequence::chunk::key::{Inc, Run};
use sequence::chunk::keyed::{Slot, Slots};
use sequence::chunk::pages::Pages;
use sequence::chunk::text::{Span, Text};
use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::sync::Arc;
use value::Value;

use super::{
    Adds, Containers, Docs, Effects, Layer, Move, Moved, Rank, Traces, keyed, names, reach, rejoin,
    rekeyed, routed, standing_key,
};

impl Containers {
    /// What the landed records did to each name of a container, `named` and `clashed` taking the
    /// containers whose names they read and those where a pending record below a landed one read a
    /// name it touched.
    pub(super) fn adding<'a>(
        &self,
        traced: &'a Traces,
        ranks: &FxHashMap<Dot, Rank>,
        named: &mut FxHashSet<usize>,
        clashed: &mut FxHashSet<usize>,
    ) -> Adds<'a> {
        let mut adds: Adds<'a> = FxHashMap::default();
        for (dot, at, name, touch) in traced.each() {
            let rank = ranks.get(&dot).copied().unwrap_or_default();
            named.insert(at);
            if self.fine.disagrees_name(at, rank, name, touch) {
                clashed.insert(at);
            }
            let (only, top) = adds
                .entry(at)
                .or_default()
                .entry(&**name)
                .or_insert((true, rank));
            *only &= touch == Touch::Sum;
            *top = (*top).max(rank);
        }
        adds
    }

    /// The containers whose items the landed records touched, `last` naming each document by the
    /// rank of the last that read it; of those, the ones where a pending record below a landed
    /// one read an item it touched go in `clashed`.
    pub(super) fn itemized(
        &self,
        last: &FxHashMap<(usize, Read), Rank>,
        written: &FxHashSet<(usize, ItemId)>,
        clashed: &mut FxHashSet<usize>,
    ) -> FxHashSet<usize> {
        let mut itemized = FxHashSet::default();
        for ((at, doc), landed) in last {
            let Read::Entry(id) = doc else {
                continue;
            };
            itemized.insert(*at);
            let crossed = if written.contains(&(*at, *id)) {
                self.readers
                    .first(&(*at, *doc))
                    .is_some_and(|reader| reader < *landed)
            } else {
                self.fine.written(*at, *id, *landed)
            };
            if crossed {
                clashed.insert(*at);
            }
        }
        itemized
    }

    /// Each container's index chunks a jump replaced, cut again at the head's; the items whose
    /// entries they leave apart from the head's.
    pub(super) fn recuts(
        &mut self,
        was: &Layer,
        over: &Layer,
        replaced: &mut FxHashSet<(usize, Read)>,
    ) -> Result<FxHashSet<(usize, ItemId)>, StorageError> {
        let mut changed: FxHashSet<(usize, ItemId)> = FxHashSet::default();
        for (&at, before) in was {
            let Some(folded) = over.get(&at) else {
                continue;
            };
            let numbers: Vec<Inc> = replaced
                .iter()
                .filter_map(|(each, doc)| match doc {
                    Read::Ids(number) if *each == at => Some(*number),
                    _ => None,
                })
                .collect();
            for number in &numbers {
                replaced.remove(&(at, Read::Ids(*number)));
            }
            if !numbers.is_empty() || !folded.ids.is_empty() {
                self.recut(at, before, folded, &numbers, &mut changed)?;
            }
        }
        Ok(changed)
    }

    /// Each item of a list or a tree whose key or value the head holds apart from the head the
    /// view was folded over with the landed records folded into it (`over`), by its container; an
    /// item the old chunk held twice is apart. Where the view held each is kept for its reset.
    pub(super) fn items_changed(
        &mut self,
        was: &Layer,
        over: &Layer,
        replaced: &FxHashSet<(usize, Read)>,
    ) -> Result<FxHashSet<(usize, ItemId)>, StorageError> {
        let mut changed = FxHashSet::default();
        let slots: BTreeSet<usize> = over
            .keys()
            .copied()
            .chain(replaced.iter().filter_map(|(at, doc)| match doc {
                Read::Chunk(_) => Some(*at),
                _ => None,
            }))
            .collect();
        for at in slots {
            let container = self.containers.get(&at).ok_or_else(|| lost("container"))?;
            if !matches!(container.content, Content::List | Content::Tree) {
                continue;
            }
            let head = &container.head;
            let folded = over.get(&at);
            let view = self.view.get(&at);
            let mut incs: BTreeSet<Inc> = replaced
                .iter()
                .filter_map(|(each, doc)| match doc {
                    Read::Chunk(inc) if *each == at => Some(*inc),
                    _ => None,
                })
                .collect();
            incs.extend(
                folded
                    .into_iter()
                    .flat_map(|docs| docs.chunks.keys().copied()),
            );
            if incs.is_empty() {
                continue;
            }
            let mut then: FxHashMap<ItemId, (Span, &Item)> = FxHashMap::default();
            let mut apart: Vec<(ItemId, Option<Span>)> = Vec::new();
            for chunk in folded.into_iter().flat_map(|docs| docs.chunks.values()) {
                let retired = !head.router.holds(chunk.inc);
                for (run, off, item) in keyed(chunk) {
                    let mut key = Span {
                        run: Run::clone(run),
                        off,
                        len: 1,
                    };
                    if retired {
                        key = standing_key(
                            &head.maps,
                            &Placed {
                                id: item.id,
                                run: key.run,
                                off,
                                node: None,
                                floor: None,
                            },
                        )?;
                    }
                    self.folds.walked += 1;
                    if let Some((twice, _)) = then.insert(item.id, (key, item)) {
                        apart.push((item.id, Some(twice)));
                    }
                }
            }
            for inc in &incs {
                if !head.router.holds(*inc) {
                    continue;
                }
                let Some(chunk) = head.chunks.get(inc) else {
                    continue;
                };
                self.folds.chunks += 1;
                for (run, off, item) in keyed(chunk) {
                    self.folds.walked += 1;
                    match then.remove(&item.id) {
                        Some((key, was))
                            if key.run == *run
                                && key.off == off
                                && was.value == item.value
                                && was.keyed == item.keyed => {}
                        Some((key, _)) => apart.push((item.id, Some(key))),
                        None => apart.push((item.id, None)),
                    }
                }
            }
            apart.extend(then.into_iter().map(|(id, (key, _))| (id, Some(key))));
            let index = was.get(&at).map_or(&head.index, |before| &before.index);
            for (id, key) in apart {
                let number = index.find(&id).map_err(crate::fields::engine)?;
                let shown = match view.and_then(|view| view.ids.get(&number)) {
                    Some(ids) => ids.get(&id).cloned(),
                    None => key.map(|key| Placed {
                        id,
                        run: key.run,
                        off: key.off,
                        node: None,
                        floor: None,
                    }),
                };
                self.folds.items.resets.insert((at, id), shown);
                changed.insert((at, id));
            }
        }
        Ok(changed)
    }

    /// The containers whose keyed documents the jump cut, each [`Containers::split`] the view
    /// takes up where every pending record that read one folded after the landed records
    /// ([`Containers::after`]), whether or not records left pending: the documents it took of
    /// those the jump replaced or added (`moved`), which leave the landing's candidates
    /// (docs/spec/fields/log.yaml, Repointed).
    pub(super) fn resplit(
        &mut self,
        was: &Layer,
        over: &Layer,
        moved: [&FxHashSet<(usize, Read)>; 2],
        landing: &Effects<'_>,
    ) -> FxHashSet<(usize, Read)> {
        let mut taken = FxHashSet::default();
        for &at in was.keys() {
            let cut = was
                .get(&at)
                .zip(self.containers.get(&at))
                .is_some_and(|(before, now)| relaid(&before.directory, &now.head.directory));
            if !cut {
                continue;
            }
            let group: BTreeSet<Inc> = moved
                .iter()
                .flat_map(|docs| docs.iter())
                .filter_map(|doc| match doc {
                    (held, Read::Slots(number)) if *held == at => Some(*number),
                    _ => None,
                })
                .collect();
            let after = group.iter().all(|number| {
                let doc = (at, Read::Slots(*number));
                !self.readers.read(&doc) || self.after(landing, doc)
            });
            if after && self.split(was, over, at, &group, landing) {
                taken.extend(group.into_iter().map(|number| (at, Read::Slots(number))));
            }
        }
        taken
    }

    /// Whether every pending record that read `doc` folded after each landed record that touched
    /// it: by container where the landed records touched its items or names, none clashing, else
    /// by the rank of the last landed record that read it.
    pub(super) fn after(&self, landing: &Effects<'_>, doc: (usize, Read)) -> bool {
        match doc {
            (at, Read::Chunk(_)) if landing.itemized.contains(&at) => {
                !landing.clashed.contains(&at)
            }
            (at, Read::Slots(_)) if landing.named.contains(&at) => !landing.clashed.contains(&at),
            _ => {
                let first = self.readers.first(&doc);
                landing
                    .last
                    .get(&doc)
                    .is_none_or(|landed| first.is_some_and(|reader| reader > *landed))
            }
        }
    }

    /// What a jump that left name `name` of container `at` apart from the view's base (`now`
    /// against the head's `then`) does to the view: nothing where a pending record overwrites
    /// it over the floors the head holds ([`Containers::overwrites`]); the head's entry where no
    /// pending record touched it, or where they only read it and it stands in both; the view's
    /// sum moved by the difference where they only add to it and it stands in both; else its
    /// readers fold again.
    pub(super) fn jumped(
        &self,
        at: usize,
        name: &[u8],
        now: Option<&Value>,
        then: Option<&Value>,
    ) -> Moved {
        if !self.fine.whole(at) {
            return Moved::Fold;
        }
        match (self.fine.standing(at, name), now, then) {
            (Stance::Put, _, _) if self.overwrites(at, name) => Moved::Keep,
            (Stance::Sums, Some(Value::Int64(now)), Some(Value::Int64(then))) => {
                match now.checked_sub(*then) {
                    Some(difference) => Moved::Put(None, difference),
                    None => Moved::Fold,
                }
            }
            (Stance::Free, _, _) | (Stance::Reads, Some(_), Some(_)) => {
                Moved::Put(then.cloned(), 0)
            }
            _ => Moved::Fold,
        }
    }

    /// What a landing does to name `name` of container `at`, which the landed records' fold
    /// (`now`) leaves apart from the head's (`then`): with no record leaving, as
    /// [`Containers::jumped`] says; with records leaving, the view's sum moved by the difference
    /// where the landed records only added to it and the pending ones only add to it, the view's
    /// entry kept where a pending record above every landed one overwrites it, else the head's
    /// entry where no pending record read it. Any other name folds its readers again.
    fn landed(
        &self,
        at: usize,
        name: &[u8],
        now: Option<&Value>,
        then: Option<&Value>,
        landing: &Effects<'_>,
    ) -> Moved {
        if !landing.leaving {
            return self.jumped(at, name, now, then);
        }
        let top = landing.adds.get(&at).and_then(|names| names.get(name));
        if let (Some((true, _)), Some(Value::Int64(now)), Some(Value::Int64(then))) =
            (top, now, then)
            && self.fine.sums(at, name)
        {
            return now
                .checked_sub(*then)
                .map_or(Moved::Fold, |difference| Moved::Put(None, difference));
        }
        if !self.fine.whole(at) {
            return Moved::Fold;
        }
        let rank = top.map_or_else(Rank::default, |(_, rank)| *rank);
        if then.is_some() && self.fine.shadowed(at, name, rank) {
            return Moved::Keep;
        }
        if self.fine.read(at, name) {
            return Moved::Fold;
        }
        Moved::Put(then.cloned(), 0)
    }

    /// docs/spec/fields/conflicts.yaml, Framed: whether the last pending record to overwrite
    /// `name` in container `at` stands over the floors the head holds at it and at each map above
    /// it, so its fold over the head leaves it, or the floor is its own, the jump having landed
    /// it. A jump that landed a framed reset of the name ranked above it leaves the head's floor
    /// there, which the record's op no longer passes.
    fn overwrites(&self, at: usize, name: &[u8]) -> bool {
        let Some(record) = self
            .fine
            .last_put(at, name)
            .and_then(|dot| self.pending(dot))
        else {
            return false;
        };
        let Some(rank) = record.framing() else {
            return true;
        };
        let Some(container) = self.containers.get(&at) else {
            return false;
        };
        let (head, kind, address) = (&container.head, &container.kind, &container.address);
        let floor = |container: &[u8]| {
            let number = head.directory.find(container).ok()?;
            head.slots.get(&number)?.slot(container)
        };
        record
            .edits
            .iter()
            .filter(|edited| edited.address == *address)
            .flat_map(|edited| edited.ops.iter().enumerate())
            .filter_map(|(op, each)| match each {
                sequence::chunk::op::Op::Keyed {
                    item: None,
                    path,
                    edit,
                } => Some((op, sequence::chunk::keyed::names(kind, path, edit).ok()??)),
                _ => None,
            })
            .rev()
            .find(|(_, names)| names.last().is_some_and(|last| **last == *name))
            .is_some_and(|(op, names)| {
                let rank = rank.at(u32::try_from(op).unwrap_or(u32::MAX));
                names.iter().all(|container| {
                    floor(container).is_none_or(|slot| {
                        (**container != *name && !slot.strip)
                            || rank.admits(slot.floor.as_ref())
                            || slot.floor.is_some_and(|floor| floor.at(0) == rank.at(0))
                    })
                })
            })
    }

    /// Keyed documents a jump cut: each old document kept its first name and the documents made
    /// from it (`group`, with every one the jump replaced) hold what it held. The view's copies
    /// of the old documents, moved by what the jump changed as [`Containers::jumped`] says, are
    /// cut again at the head's directory, and each record that read an old document reads the
    /// documents its names stand in now. Answers whether the view stands so; it is left as it
    /// was when not.
    pub(super) fn split(
        &mut self,
        was: &Layer,
        over: &Layer,
        at: usize,
        group: &BTreeSet<Inc>,
        landing: &Effects<'_>,
    ) -> bool {
        let Some(before) = was.get(&at) else {
            return false;
        };
        let Some(head) = self.containers.get(&at).map(|held| &held.head) else {
            return false;
        };
        let refines = before.directory.shelves().iter().all(|old| {
            head.directory
                .get(old.number)
                .is_some_and(|now| now.first == old.first)
        }) && head.directory.shelves().iter().all(|now| {
            group.contains(&now.number)
                || before
                    .directory
                    .get(now.number)
                    .is_some_and(|old| old.first == now.first)
        });
        if !refines {
            return false;
        }
        let stood: Vec<Inc> = group
            .iter()
            .copied()
            .filter(|number| {
                before.directory.get(*number).is_some()
                    && self
                        .view
                        .get(&at)
                        .is_some_and(|docs| docs.slots.contains_key(number))
            })
            .collect();
        let Some(moves) = self.cut_moves(before, over, at, group, &stood, landing) else {
            return false;
        };
        let Some(reads) = self.cut_reads(before, at, group) else {
            return false;
        };
        if !self.cut_view(at, &stood, moves) {
            return false;
        }
        for (dot, number, stands) in reads {
            let rank = self.rank_of(dot);
            self.readers.replace(
                rank,
                dot,
                (at, Read::Slots(number)),
                stands.into_iter().map(|each| (at, Read::Slots(each))),
            );
        }
        true
    }

    /// What the jump changed in the names of `group`'s documents, as [`Containers::jumped`]
    /// moves each one, for the old documents the view holds (`stood`); none when a name must fold
    /// its readers again.
    pub(super) fn cut_moves(
        &self,
        before: &Docs,
        over: &Layer,
        at: usize,
        group: &BTreeSet<Inc>,
        stood: &[Inc],
        landing: &Effects<'_>,
    ) -> Option<Vec<Move>> {
        let (now_docs, folded) = (&self.containers.get(&at)?.head, over.get(&at)?);
        let mut moves = Vec::new();
        let (mut left, mut right) = (
            ordered(folded, group).peekable(),
            ordered(now_docs, group).peekable(),
        );
        loop {
            let order = match (left.peek(), right.peek()) {
                (None, None) => break,
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (Some(a), Some(b)) => a.0.cmp(b.0),
            };
            let (a, b) = match order {
                Ordering::Less => (left.next(), None),
                Ordering::Greater => (None, right.next()),
                Ordering::Equal => (left.next(), right.next()),
            };
            let Some(name) = a.or(b).map(|entry| entry.0) else {
                break;
            };
            let (a, b) = (a.map(|entry| entry.1), b.map(|entry| entry.1));
            if a == b || !stood.contains(&before.directory.find(name).ok()?) {
                continue;
            }
            match self.landed(at, name, a, b, landing) {
                Moved::Fold => return None,
                Moved::Keep => {}
                Moved::Put(value, difference) => moves.push((Arc::from(name), value, difference)),
            }
        }
        Some(moves)
    }

    /// Each record that read an old document of `group`, with that document and the documents
    /// the names of its ops stand in now; none when an op names a range.
    pub(super) fn cut_reads(
        &self,
        before: &Docs,
        at: usize,
        group: &BTreeSet<Inc>,
    ) -> Option<Vec<(Dot, Inc, Vec<Inc>)>> {
        let container = self.containers.get(&at)?;
        let (head, address, kind) = (&container.head, &container.address, &container.kind);
        let mut reads = Vec::new();
        for number in group {
            if before.directory.get(*number).is_none() {
                continue;
            }
            for dot in self.readers.of(&(at, Read::Slots(*number))) {
                let mut stands: Vec<Inc> = Vec::new();
                for op in self
                    .pending(dot)?
                    .edits
                    .iter()
                    .filter(|edited| edited.address == *address)
                    .flat_map(|edited| edited.ops.iter())
                {
                    let sequence::chunk::op::Op::Keyed {
                        item: None,
                        path,
                        edit,
                    } = op
                    else {
                        return None;
                    };
                    for name in sequence::chunk::keyed::names(kind, path, edit).ok()?? {
                        let found = head.directory.find(&name).ok()?;
                        if !stands.contains(&found) {
                            stands.push(found);
                        }
                    }
                }
                reads.push((dot, *number, stands));
            }
        }
        Some(reads)
    }

    /// The view's copies of the old documents `stood` with `moves` applied, cut at the head's
    /// directory, their pages shared with the cut parts but for the one page each cut falls in;
    /// they are left as they were when a sum cannot move.
    pub(super) fn cut_view(&mut self, at: usize, stood: &[Inc], moves: Vec<Move>) -> bool {
        let Some(heads) = self.containers.get(&at).map(|held| &held.head) else {
            return false;
        };
        let view = self.view.entry(at).or_default();
        let mut taken: Vec<Slots> = stood
            .iter()
            .filter_map(|number| view.slots.remove(number))
            .collect();
        taken.sort_by(|a, b| {
            let (a, b) = (a.entries.first(), b.entries.first());
            a.map(|slot| &slot.name).cmp(&b.map(|slot| &slot.name))
        });
        let mut cutting = Slots {
            number: 0,
            entries: Pages::joined(taken.iter().map(|slots| &slots.entries)),
        };
        let applied = moves.into_iter().all(|(name, value, difference)| {
            let value = match (value, cutting.get(&name)) {
                (None, Some(Value::Int64(standing))) if difference != 0 => {
                    standing.checked_sub(difference).map(Value::Int64)
                }
                (None, _) if difference != 0 => return false,
                (value, _) => value,
            };
            if value.is_none() && difference != 0 {
                return false;
            }
            let held = heads
                .directory
                .find(&name)
                .ok()
                .and_then(|number| heads.slots.get(&number))
                .and_then(|slots| slots.slot(&name));
            rejoin(&mut cutting, held, name, value);
            true
        });
        let mut plan: Vec<(Inc, usize)> = Vec::new();
        let rest = cutting.entries;
        let parted = applied && {
            let mut from = 0;
            loop {
                let Some(first) = rest.get(from) else {
                    break true;
                };
                let Ok(number) = heads.directory.find(&first.name) else {
                    break false;
                };
                from = match heads.directory.next(number) {
                    Some(next) => rest.partition_point(|slot| *slot.name < *next.first),
                    None => rest.len(),
                };
                plan.push((number, from));
            }
        };
        if !parted {
            for slots in taken {
                view.slots.insert(slots.number, slots);
            }
            return false;
        }
        let mut cut: Vec<Slots> = Vec::with_capacity(plan.len());
        parted_at(rest, &plan, 0, &mut cut);
        for slots in cut {
            view.slots.insert(slots.number, slots);
        }
        true
    }

    /// Whether keyed document `number` of container `at` stands as the view holds it, each name
    /// the landed records' fold over it (`over`) leaves apart from the head's one of three ways:
    /// landed records only added to it and no pending record overwrote or read it, the view
    /// holding the sum with the landed adds counted again over the head, which the head's sum
    /// already holds, so it is put back by the difference; a pending record above every landed
    /// one overwrites it in the document the head holds it in, so the view shows what that one
    /// leaves; or no pending record read it, so the view holds the head's. Any other name folds
    /// its readers again.
    pub(super) fn settled(
        &mut self,
        was: &Layer,
        over: &Layer,
        at: usize,
        number: Inc,
        landing: &Effects<'_>,
    ) -> bool {
        let (Some(head), Some(folded)) = (
            self.containers
                .get(&at)
                .and_then(|held| held.head.slots.get(&number)),
            over.get(&at).and_then(|docs| docs.slots.get(&number)),
        ) else {
            return false;
        };
        let cut = was
            .get(&at)
            .zip(self.containers.get(&at))
            .is_some_and(|(before, now)| relaid(&before.directory, &now.head.directory));
        if cut {
            return false;
        }
        let mut apart: Vec<(&[u8], Option<&Value>, Option<&Value>)> = Vec::new();
        let (mut now, mut then) = (
            folded.entries.iter().peekable(),
            head.entries.iter().peekable(),
        );
        loop {
            let order = match (now.peek(), then.peek()) {
                (None, None) => break,
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (Some(left), Some(right)) => left.name.cmp(&right.name),
            };
            let (left, right) = match order {
                Ordering::Less => (now.next(), None),
                Ordering::Greater => (None, then.next()),
                Ordering::Equal => (now.next(), then.next()),
            };
            let name = left.or(right).map(|slot| &*slot.name);
            let (left, right) = (
                left.and_then(|slot| slot.value.as_ref()),
                right.and_then(|slot| slot.value.as_ref()),
            );
            if let (Some(name), true) = (name, left != right) {
                apart.push((name, left, right));
            }
        }
        let mut moves: Vec<Move> = Vec::with_capacity(apart.len());
        for (name, now, then) in apart {
            match self.landed(at, name, now, then, landing) {
                Moved::Fold => return false,
                Moved::Keep => {}
                Moved::Put(value, difference) => moves.push((Arc::from(name), value, difference)),
            }
        }
        let Some(view) = self
            .view
            .get_mut(&at)
            .and_then(|docs| docs.slots.get_mut(&number))
        else {
            return false;
        };
        let mut puts = Vec::with_capacity(moves.len());
        for (name, value, difference) in moves {
            let value = match (value, view.get(&name)) {
                (None, Some(Value::Int64(standing))) if difference != 0 => {
                    let Some(sum) = standing.checked_sub(difference) else {
                        return false;
                    };
                    Some(Value::Int64(sum))
                }
                (None, _) if difference != 0 => return false,
                (value, _) => value,
            };
            puts.push((name, value));
        }
        for (name, value) in puts {
            let landed = head.slot(&name);
            rejoin(view, landed, name, value);
        }
        true
    }

    /// docs/spec/fields/log.yaml, Paged: each chunk a jump retired since the view's last fold,
    /// which a re-key of the deployment's fold wrote again as new incarnations. When the landed
    /// records' fold of it as it stood (`over`), cut by the head's maps, is the head's new
    /// incarnations, and no pending record before one of them read it, the view's copy is cut the
    /// same way ([`fold::cut`]) and each record that read it reads the parts its keys translate
    /// into; else its readers fold again, unless the chunk is a list's or a tree's, whose view
    /// is cut whatever the head's parts hold (docs/spec/fields/log.yaml, Itemized). A chunk made
    /// and retired since that fold is cut through with the one it was made from.
    pub(super) fn retire(
        &mut self,
        was: &Layer,
        over: &mut Layer,
        last: &mut FxHashMap<(usize, Read), Rank>,
        retired: BTreeSet<(usize, Inc)>,
    ) -> Result<(), StorageError> {
        for (at, inc) in retired {
            let doc = (at, Read::Chunk(inc));
            let landed = last.remove(&doc);
            let stood = was
                .get(&at)
                .is_some_and(|before| before.router.entries().iter().any(|entry| entry.inc == inc));
            if !stood {
                continue;
            }
            let after = landed.is_none_or(|landed| {
                self.readers
                    .first(&doc)
                    .is_none_or(|reader| reader > landed)
            });
            let (Some(container), Some(folded)) = (self.containers.get(&at), over.get(&at)) else {
                return Err(lost("container"));
            };
            let head = &container.head;
            let empty = Chunk::new(inc, Text::default());
            let parts = fold::cut(
                folded.chunks.get(&inc).unwrap_or(&empty),
                &head.maps,
                &head.router,
            )
            .map_err(crate::fields::engine)?;
            let mut alike = after;
            for part in &parts {
                if !alike {
                    break;
                }
                alike = match head.chunks.get(&part.inc) {
                    Some(now) => {
                        part.encode().map_err(crate::fields::engine)?
                            == now.encode().map_err(crate::fields::engine)?
                    }
                    None => false,
                };
            }
            if !alike && !self.itemwise(at, &doc.1) {
                self.dirty.insert(doc);
                continue;
            }
            let incs: Vec<Inc> = parts.iter().map(|part| part.inc).collect();
            // Parts equal to the head's are what the landed records' fold left, so the candidates
            // loop finds them alike and leaves their readers unfolded.
            if alike
                && !self.itemwise(at, &doc.1)
                && let Some(folded) = over.get_mut(&at)
            {
                for part in &parts {
                    folded.chunks.insert(part.inc, part.clone());
                }
            }
            let itemwise = matches!(
                self.containers.get(&at).map(|container| &container.content),
                Some(Content::List | Content::Tree)
            );
            let view = self.view.entry(at).or_default();
            self.folds.recut += u64::from(itemwise);
            if let Some(container) = view.chunks.remove(&inc) {
                for part in fold::cut(&container, &head.maps, &head.router)
                    .map_err(crate::fields::engine)?
                {
                    view.chunks.insert(part.inc, part);
                }
            }
            self.reread(at, inc, &incs)?;
        }
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Repointed: each record that read retired chunk `inc` of
    /// container `at`, cut into `incs`, reads the one part of a chunk cut whole, in place of the
    /// chunk it read; else those its ops' spans translate into, and every part for a record that
    /// names an item by id ([`names`]).
    pub(super) fn reread(&mut self, at: usize, inc: Inc, incs: &[Inc]) -> Result<(), StorageError> {
        let doc = (at, Read::Chunk(inc));
        if !self.readers.read(&doc) {
            return Ok(());
        }
        if let [part] = incs {
            self.readers.rename(&doc, (at, Read::Chunk(*part)));
            return Ok(());
        }
        let readers = self.readers.take(&doc);
        let head = &self
            .containers
            .get(&at)
            .ok_or_else(|| lost("container"))?
            .head;
        let mut reached = Vec::new();
        for dot in readers {
            let ops = || {
                self.pending(dot)
                    .into_iter()
                    .flat_map(|record| record.edits.iter().map(move |edited| (record, edited)))
                    .filter(|(record, edited)| self.slot_in(record, edited) == Some(at))
                    .flat_map(|(_, edited)| edited.ops.iter())
            };
            reached.clear();
            if ops().any(names) {
                reached.extend_from_slice(incs);
            } else {
                let mut spans = ops().flat_map(|op| op.spans().iter());
                let own = self
                    .pending(dot)
                    .map_or_else(|| self.own_index(), |record| self.names_of(record));
                reach(&head.maps, inc, incs, &mut spans, own, &mut reached)?;
            }
            let rank = self.rank_of(dot);
            self.readers.replace(
                rank,
                dot,
                doc,
                reached.iter().map(|part| (at, Read::Chunk(*part))),
            );
            if self.itemwise(at, &doc.1) {
                self.folds.items.loose.insert(dot);
            }
        }
        Ok(())
    }

    /// The view's index chunks of container `at` that a jump replaced (`numbers`, as the head now
    /// holds them), cut again at the head's: each holding the head's entries, and the view's own
    /// where the view's index chunk that held the item before held it. `before` is the container
    /// as it stood at the view's last fold, `folded` its index chunks the landed records changed
    /// or a jump replaced as they left them; an item whose entry they leave apart from the head's
    /// is `changed`, and holds the head's.
    pub(super) fn recut(
        &mut self,
        at: usize,
        before: &Docs,
        folded: &Docs,
        numbers: &[Inc],
        changed: &mut FxHashSet<(usize, ItemId)>,
    ) -> Result<(), StorageError> {
        let container = self.containers.get(&at).ok_or_else(|| lost("container"))?;
        let (head, itemwise) = (
            &container.head,
            matches!(container.content, Content::List | Content::Tree),
        );
        let view = self.view.entry(at).or_default();
        let mut was: FxHashMap<ItemId, &Placed> = FxHashMap::default();
        for ids in folded.ids.values() {
            for placed in &ids.entries {
                was.insert(placed.id, placed);
            }
        }
        let mut now: FxHashMap<ItemId, &Placed> = FxHashMap::default();
        for number in numbers {
            for placed in head
                .ids
                .get(number)
                .into_iter()
                .flat_map(|ids| ids.entries.iter())
            {
                now.insert(placed.id, placed);
            }
        }
        let mut kept: Vec<(ItemId, Option<Placed>)> = Vec::new();
        for (id, placed) in &was {
            let standing = now.get(id).copied();
            if standing != Some(*placed) && !rekeyed(&head.maps, placed, standing)? {
                changed.insert((at, *id));
                kept.push((*id, Some((*placed).clone())));
            }
        }
        for id in now.keys() {
            if !was.contains_key(id) {
                changed.insert((at, *id));
                kept.push((*id, None));
            }
        }
        if itemwise {
            for (id, stood) in kept {
                let number = before.index.find(&id).map_err(crate::fields::engine)?;
                let shown = match view.ids.get(&number) {
                    Some(ids) => ids.get(&id).cloned(),
                    None => stood,
                };
                self.folds.items.resets.insert((at, id), shown);
            }
        }
        let covered: FxHashSet<Inc> = before
            .ids
            .keys()
            .copied()
            .filter(|number| view.ids.contains_key(number))
            .collect();
        if covered.is_empty() {
            return Ok(());
        }
        let taken: Vec<Ids> = covered
            .iter()
            .filter_map(|number| view.ids.remove(number))
            .collect();
        let (mut cut, mut grafts) = routed(at, &taken, &head.index, changed)?;
        for number in numbers {
            let Some(standing) = head.ids.get(number) else {
                continue;
            };
            let mut ids = standing.clone();
            for placed in &standing.entries {
                let held_before = before
                    .index
                    .find(&placed.id)
                    .map_err(crate::fields::engine)?;
                if covered.contains(&held_before) && !changed.contains(&(at, placed.id)) {
                    ids.remove(&placed.id);
                }
            }
            for placed in cut.remove(number).unwrap_or_default() {
                ids.set(placed);
            }
            for page in grafts.remove(number).unwrap_or_default() {
                if let Some(first) = page.items().first() {
                    let at = ids
                        .entries
                        .partition_point(|placed| placed.id.order(&first.id) == Ordering::Less);
                    ids.entries.graft(at, &page);
                }
            }
            if ids != *standing {
                view.ids.insert(*number, ids);
            }
        }
        Ok(())
    }

    /// Whether document `doc` stands in `over`, or where `over` does not hold it the head, as the
    /// head holds it now.
    pub(super) fn alike(
        &self,
        over: &Layer,
        (at, doc): (usize, Read),
    ) -> Result<bool, StorageError> {
        let head = &self.at(at)?.head;
        let over = over.get(&at);
        Ok(match doc {
            Read::Chunk(inc) => match (
                over.and_then(|over| over.chunks.get(&inc)),
                head.chunks.get(&inc),
            ) {
                // A record that left keyed on a seed a foreign answer replaced folds its keys
                // over the log's under one index and two ties, which no chunk spells: not the
                // head's (docs/spec/fields/log.yaml, Unlanded).
                (Some(was), Some(now)) => match was.encode() {
                    Ok(was) => was == now.encode().map_err(crate::fields::engine)?,
                    Err(_) => false,
                },
                (None, Some(_)) => true,
                _ => false,
            },
            Read::Ids(number) => match (
                over.and_then(|over| over.ids.get(&number)),
                head.ids.get(&number),
            ) {
                (Some(was), Some(now)) => was == now,
                (None, Some(_)) => true,
                _ => false,
            },
            Read::Slots(number) => match (
                over.and_then(|over| over.slots.get(&number)),
                head.slots.get(&number),
            ) {
                (Some(was), Some(now)) => was == now,
                (None, Some(_)) => true,
                _ => false,
            },
            Read::Map(_) | Read::Entry(_) | Read::Scan | Read::Item(_) => true,
        })
    }
}

/// The live entries of `group`'s documents in `docs`, in name order: the documents hold ranges
/// of names apart, so they are read one after another by their first.
fn ordered<'a>(
    docs: &'a Docs,
    group: &BTreeSet<Inc>,
) -> impl Iterator<Item = (&'a [u8], &'a Value)> {
    let mut held: Vec<&Slots> = group
        .iter()
        .filter_map(|number| docs.slots.get(number))
        .collect();
    held.sort_by(|a, b| {
        let first = |slots: &&'a Slots| slots.entries.first().map(|slot| &*slot.name);
        first(a).cmp(&first(b))
    });
    held.into_iter()
        .flat_map(Slots::live)
        .filter_map(|slot| Some((&*slot.name, slot.value.as_ref()?)))
}

/// `rest`, whose first element is element `base` of the whole, cut into the documents `plan` ends
/// at, halving so the pages are looked at once a level of the plan, not once a document.
fn parted_at(rest: Pages<Slot>, plan: &[(Inc, usize)], base: usize, cut: &mut Vec<Slots>) {
    match plan {
        [] => {}
        [(number, _)] => cut.push(Slots {
            number: *number,
            entries: rest,
        }),
        _ => {
            let (head, tail) = plan.split_at(plan.len() / 2);
            let at = head.last().map_or_default(|(_, end)| end - base);
            let mut left = rest;
            let right = left.split_off(at);
            parted_at(left, head, base, cut);
            parted_at(right, tail, base + at, cut);
        }
    }
}
