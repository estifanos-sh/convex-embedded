//! A put, a seat and an arrival in the fold, and its finish.

use super::super::Chosen;
use super::super::codec::Chunk;
use super::super::items::{Hung, Item, ItemId, Kept, Node, Placed, Then};
use super::super::key::{Inc, Run};
use super::super::keyed::{Edit, plan};
use super::super::map::Map;
use super::super::op::Op;
use super::super::router::Entry;
use super::super::text::{Chars, Seg, Span, count};
use super::super::values::Values;
use crate::error::Error;
use value::Value;

use super::keyed::apply;
use super::{
    Bound, Content, Doc, Fold, Folded, Scratch, Split, Touched, Unchanged, inc_of, rekey, shelve,
    unkinded, unread,
};

impl Fold<'_> {
    /// Items at the keys `spans` name, one an item, each entry holding `node`, none where an
    /// item stands already, wherever a later move took it (docs/spec/sync/peers.yaml, Once). An
    /// item an ahead drop named is not placed, and one an ahead move named is placed where
    /// [`Self::arrive`] finds; either way what was kept is met (docs/spec/sync/peers.yaml, Ahead).
    pub(super) fn put(
        &mut self,
        spans: &[Span],
        items: &[Item],
        names: &[u32],
        node: Option<&Node>,
        docs: &mut Touched,
    ) -> Result<(), Error> {
        let mut items = items.iter();
        let mut batch = std::mem::take(&mut self.batch);
        let mut pieces = std::mem::take(&mut self.pieces);
        for span in spans {
            pieces.clear();
            self.translate(span, names, docs, &mut pieces)?;
            for piece in &pieces {
                batch.clear();
                let mut start = 0;
                for at in 0..piece.len {
                    let item = items
                        .next()
                        .ok_or_else(|| Error::mismatch("a put's items as many as its keys"))?;
                    let item = Item::new(item.id.resolved(names)?, item.value.clone());
                    let entries = self.shelf(&item.id, docs)?;
                    let stands = entries.get(&item.id).is_some();
                    let kept = if stands {
                        None
                    } else {
                        entries.awaits(&item.id).cloned()
                    };
                    if stands {
                        // The item stands from this put's earlier fold or its landing: the
                        // entry is still this record's write (docs/spec/sync/peers.yaml, Waited).
                        self.trace(Doc::Item(item.id));
                    }
                    if !stands && kept.is_none() {
                        batch.push(item);
                        continue;
                    }
                    self.seat(&piece.run, piece.off + count(start), &mut batch, node, docs)?;
                    start = at + 1;
                    let Some(kept) = kept else {
                        continue;
                    };
                    self.met += 1;
                    let Kept { id, then, rank } = kept;
                    if let Then::Move { run, off, parent } = then {
                        self.entry(&id, docs)?.met(&id);
                        let home = (&piece.run, piece.off + count(at));
                        batch.push(item);
                        self.arrive(&mut batch, (run, off), parent, home, node, docs)?;
                        self.entry(&id, docs)?
                            .update(&id, |placed| placed.floor = rank.map(Box::new));
                    }
                }
                self.seat(&piece.run, piece.off + count(start), &mut batch, node, docs)?;
            }
        }
        self.batch = batch;
        pieces.clear();
        self.pieces = pieces;
        Ok(())
    }

    /// `items` at consecutive keys of `run` from `off`, in the parts [`Text::cut`] makes, their
    /// entries holding `node`; none where an item stands already. Leaves `items` empty; answers
    /// whether it placed any.
    pub(super) fn seat(
        &mut self,
        run: &Run,
        off: i64,
        items: &mut Vec<Item>,
        node: Option<&Node>,
        docs: &mut Touched,
    ) -> Result<bool, Error> {
        if items.is_empty() {
            return Ok(false);
        }
        let inc = inc_of(run)?;
        docs.insert(Doc::Chunk(inc));
        self.load(inc)?;
        let mut rest = Some(Seg {
            run: Run::clone(run),
            off,
            len: items.len(),
            text: Chars::default(),
        });
        let mut seated = std::mem::take(&mut self.seated);
        let mut any = false;
        while let Some(keys) = rest.take() {
            let chunk = self.held.get_mut(&inc).ok_or_else(unread)?;
            let cut = chunk.text.cut(&self.router, &keys)?;
            let keys = if cut < keys.len {
                rest = Some(keys.part(cut, keys.len));
                keys.part(0, cut)
            } else {
                keys
            };
            let n = keys.len.min(items.len());
            seated.clear();
            seated.extend(items.iter().take(n).map(|item| item.id));
            let from = keys.off;
            if !chunk.put(&self.router, keys, items.drain(..n))? {
                continue;
            }
            any = true;
            for (at, id) in seated.iter().enumerate() {
                self.entry(id, docs)?.set(Placed {
                    id: *id,
                    run: Run::clone(run),
                    off: from + count(at),
                    node: node.cloned(),
                    floor: None,
                });
            }
        }
        items.clear();
        self.seated = seated;
        Ok(any)
    }

    /// The one item in `item` whose put folds after an ahead move of it: at the key the move
    /// named, translated through the re-keys since, under the parent it named, where no item
    /// stands there and that parent stands; else at `home`, the key its put names.
    pub(super) fn arrive(
        &mut self,
        item: &mut Vec<Item>,
        to: (Run, i64),
        parent: Hung,
        home: (&Run, i64),
        node: Option<&Node>,
        docs: &mut Touched,
    ) -> Result<(), Error> {
        let span = Span {
            run: to.0,
            off: to.1,
            len: 1,
        };
        let key = self.one(&span, &[], docs)?;
        let stands = match parent {
            Hung::Under(parent) => self.standing(Some(&parent), docs)?,
            Hung::List | Hung::Root => true,
        };
        let into = inc_of(&key.run)?;
        docs.insert(Doc::Chunk(into));
        self.load(into)?;
        let free = self
            .held
            .get(&into)
            .ok_or_else(unread)?
            .text
            .held(&self.router, &key)?
            .pieces
            .is_empty();
        if !(stands && free) {
            self.seat(home.0, home.1, item, node, docs)?;
            return Ok(());
        }
        let hung = match (parent, node) {
            (Hung::List, _) | (_, None) => node.cloned(),
            (Hung::Root, Some(_)) => Some(Node { parent: None }),
            (Hung::Under(parent), Some(_)) => Some(Node {
                parent: Some(parent),
            }),
        };
        self.seat(&key.run, key.off, item, hung.as_ref(), docs)?;
        Ok(())
    }

    pub(super) fn list(&mut self, op: &Op, names: &[u32]) -> Result<(), Error> {
        let mut docs = std::mem::take(&mut self.docs);
        match op {
            Op::Put { spans, items } => {
                self.put(spans, items, names, None, &mut docs)?;
            }
            Op::Drop { id } => {
                let id = id.resolved(names)?;
                if let Some(key) = self.locate(&id, &mut docs)? {
                    let chunk = self.held.get_mut(&inc_of(&key.run)?).ok_or_else(unread)?;
                    chunk.take(&self.router, &key)?;
                    self.entry(&id, &mut docs)?.remove(&id);
                }
            }
            Op::Move { id, span } => {
                self.moved(&id.resolved(names)?, span, names, &mut docs)?;
            }
            Op::Set { id, key, value } => {
                self.assign(&id.resolved(names)?, key, value.as_ref(), &mut docs)?;
            }
            Op::Keyed {
                item: Some(id),
                path,
                edit,
            } => {
                self.nested(&id.resolved(names)?, path, edit, &mut docs)?;
            }
            Op::Ahead(inner) => match &**inner {
                Op::Drop { id } => {
                    let id = id.resolved(names)?;
                    if let Some(key) = self.locate(&id, &mut docs)? {
                        let chunk = self.held.get_mut(&inc_of(&key.run)?).ok_or_else(unread)?;
                        chunk.take(&self.router, &key)?;
                        self.entry(&id, &mut docs)?.remove(&id);
                    } else {
                        self.keep(&id, Then::Drop, &mut docs)?;
                    }
                }
                Op::Move { id, span } => {
                    let id = id.resolved(names)?;
                    if self.locate(&id, &mut docs)?.is_some() {
                        self.moved(&id, span, names, &mut docs)?;
                    } else {
                        self.keep_move(&id, span, Hung::List, names, &mut docs)?;
                    }
                }
                _ => return Err(unkinded(self.content)),
            },
            Op::Insert { .. }
            | Op::Delete { .. }
            | Op::Mark { .. }
            | Op::Nest { .. }
            | Op::Hang { .. }
            | Op::Keyed { item: None, .. } => {
                return Err(unkinded(self.content));
            }
        }
        self.tally(&mut docs);
        self.docs = docs;
        Ok(())
    }

    /// One key of `id`'s item assigned `value`, or unset when there is none, when the list holds
    /// it and a framed set's rank stands past the floor at that key, which only its principal's
    /// framed sets move (docs/spec/fields/merge.yaml, Last).
    pub(super) fn assign(
        &mut self,
        id: &ItemId,
        key: &str,
        value: Option<&Value>,
        docs: &mut Touched,
    ) -> Result<(), Error> {
        if let Some(at) = self.locate(id, docs)? {
            let rank = self.rank.map(|rank| rank.at(self.op));
            let floor = match rank {
                Some(_) => self.entry(id, docs)?.assigned(id, key).copied(),
                None => None,
            };
            if rank.is_some_and(|rank| !rank.admits(floor.as_ref())) {
                return Ok(());
            }
            if let Some(rank) = rank.filter(|rank| rank.moves(floor.as_ref())) {
                self.entry(id, docs)?.assign(*id, key, rank);
            }
            let chunk = self.held.get_mut(&inc_of(&at.run)?).ok_or_else(unread)?;
            chunk
                .item(&self.router, &at, |item| {
                    let Value::Object(object) = &mut item.value else {
                        return Err(Error::mismatch("a set on an item that is not an object"));
                    };
                    match value {
                        Some(value) => drop(object.insert(key, value.clone())),
                        None => drop(object.remove(key)),
                    }
                    Ok(())
                })?
                .transpose()?;
        }
        Ok(())
    }

    /// A keyed op on the declared keys of `id`'s object item when the list holds it, in commit
    /// order among that item's entries, a framed one where its rank stands over the floors it meets
    /// there (docs/spec/fields/merge.yaml, Holds; docs/spec/fields/conflicts.yaml, Framed).
    pub(super) fn nested(
        &mut self,
        id: &ItemId,
        path: &[String],
        edit: &Edit,
        docs: &mut Touched,
    ) -> Result<(), Error> {
        let Some(at) = self.locate(id, docs)? else {
            return Ok(());
        };
        let plan = plan(self.item_kind()?, path, edit)?;
        let rank = self.rank.map(|rank| rank.at(self.op));
        let chunk = self.held.get_mut(&inc_of(&at.run)?).ok_or_else(unread)?;
        chunk
            .item(&self.router, &at, |item| apply(item.slots(), plan, rank))?
            .transpose()?;
        Ok(())
    }

    /// The documents one op read: the router and every document in `docs`.
    pub(super) fn tally(&mut self, docs: &mut Touched) {
        #[cfg(feature = "counters")]
        {
            self.documents += docs.len() + 1;
            for doc in docs.drain() {
                let part = match doc {
                    Doc::Ids(_) | Doc::Entry(_) => 0,
                    Doc::Chunk(_) | Doc::Slots(_) => 1,
                    Doc::Map(_) => 2,
                    Doc::Scan | Doc::Item(_) => continue,
                };
                if let Some(count) = self.parts.get_mut(part) {
                    *count += 1;
                }
            }
        }
        #[cfg(not(feature = "counters"))]
        let _ = (self, docs);
    }

    /// Writes every chunk the fold touched, re-keying one past `bound`; new incarnations count
    /// from `next`, and the maps are made at `version`.
    pub fn finish(self, bound: &Bound, next: &mut Inc, version: u32) -> Result<Folded, Error> {
        self.finish_under(&mut Split::Past { bound, next }, version)
    }

    /// Writes every chunk the fold touched, re-keying one `split` passes; the maps are made at
    /// `version`.
    pub fn finish_under(mut self, split: &mut Split<'_>, version: u32) -> Result<Folded, Error> {
        let mut queue = std::mem::take(&mut self.touched);
        let (mut chunks, mut maps, mut ids, mut slots) = std::mem::take(&mut self.out);
        let (by_levels, seated) =
            self.rekeys(&mut queue, &mut chunks, &mut maps, split, version)?;
        self.rekeyed(&maps)?;
        let mut shelved = std::mem::take(&mut self.shelved);
        shelved.retain(|number| self.changed.contains(number));
        let mut splits = shelve(
            &mut self.index,
            &mut self.ids,
            &mut shelved,
            &mut ids,
            split,
            version,
        )?;
        self.restock(split, version, &mut splits, &mut slots)?;
        if self.content == Content::Marks {
            for chunk in &chunks {
                self.counts.count(chunk, 1);
            }
        }
        let mut values: Vec<Values> = self.held_values.drain().map(|(_, values)| values).collect();
        values.sort_unstable_by_key(|values| values.number);
        for (_, chunk) in self.seen.drain() {
            self.reader.unchanged(Unchanged::Chunk(chunk));
        }
        for (_, ids) in self.ids.drain().chain(self.seen_ids.drain()) {
            self.reader.unchanged(Unchanged::Ids(ids));
        }
        for (_, slots) in self.slots.drain().chain(self.seen_slots.drain()) {
            self.reader.unchanged(Unchanged::Slots(slots));
        }
        for (_, values) in self.seen_values.drain() {
            self.reader.unchanged(Unchanged::Values(values));
        }
        let translated = self.translated.len();
        self.held.clear();
        self.translated.clear();
        self.changed.clear();
        self.owned.clear();
        self.path.clear();
        self.restocked.clear();
        self.trace.clear();
        self.batch.clear();
        self.pieces.clear();
        let scratch = Scratch {
            held: self.held,
            touched: queue,
            translated: self.translated,
            ids: self.ids,
            shelved,
            changed: self.changed,
            owned: self.owned,
            path: self.path,
            slots: self.slots,
            filed: self.filed,
            restocked: self.restocked,
            seen: self.seen,
            seen_ids: self.seen_ids,
            seen_slots: self.seen_slots,
            trace: self.trace,
            docs: self.docs,
            read: self.read,
            batch: self.batch,
            seated: self.seated,
            pieces: self.pieces,
            chunks: Vec::new(),
            maps: Vec::new(),
            made: Vec::new(),
            filled: Vec::new(),
        };
        Ok(Folded {
            router: self.router,
            chunks,
            maps,
            reads: self.reads,
            translated,
            by_levels,
            seated,
            walked: self.walked,
            index: self.index,
            ids,
            splits,
            documents: self.documents,
            parts: self.parts,
            cycles: self.cycles,
            climbed: self.climbed,
            directory: self.directory,
            slots,
            valued: self.valued,
            values,
            counts: self.counts,
            kept: self.kept,
            met: self.met,
            scratch,
        })
    }

    /// The chunks of `queue` the fold holds into `chunks`, each past `bound` re-keyed and its map
    /// into `maps`, the router seated after them: answers the re-keys whose chunk passed the
    /// bound by its levels alone and the entries seated, `queue` left empty.
    fn rekeys(
        &mut self,
        queue: &mut Vec<Inc>,
        chunks: &mut Vec<Chunk>,
        maps: &mut Vec<Map>,
        split: &mut Split<'_>,
        version: u32,
    ) -> Result<(usize, usize), Error> {
        let mut by_levels = 0;
        let mut seats = Chosen::default();
        while let Some(inc) = queue.pop() {
            let Some(chunk) = self.held.remove(&inc) else {
                continue;
            };
            let chars = chunk.text.chars();
            let (runs, deep) = chunk.runs();
            let flat = chunk.text.segs.len() <= 1
                && chunk
                    .text
                    .segs
                    .first()
                    .is_none_or(|seg| seg.run.len() == 1 && seg.off == 0);
            let rekeyed = match split {
                Split::Never => None,
                Split::Past { bound, next } => {
                    let over = chars > bound.chars || chunk.measured()? > bound.bytes;
                    let parts = if over && chars >= 2 {
                        2
                    } else {
                        usize::from((over || runs > bound.runs || deep > bound.runs) && !flat)
                    };
                    if parts > 0 && !over && runs <= bound.runs {
                        by_levels += 1;
                    }
                    (parts > 0).then_some((parts, &mut **next))
                }
            };
            let Some((parts, next)) = rekeyed else {
                // A chunk this finish made is seated at its end, its entry as it was made.
                if self.router.holds(inc) {
                    let chars = u32::try_from(chars).unwrap_or(u32::MAX);
                    self.router.entry(inc, |entry| {
                        entry.version = version;
                        entry.chars = chars;
                    })?;
                }
                chunks.push(chunk);
                continue;
            };
            let (made, map) = rekey(&chunk, parts, next, version, &self.router)?;
            let entries: Vec<Entry> = made
                .iter()
                .map(|made| Entry {
                    inc: made.inc,
                    version,
                    chars: u32::try_from(made.text.chars()).unwrap_or(u32::MAX),
                })
                .collect();
            seats.insert(inc, entries);
            maps.push(map);
            for made in made {
                queue.push(made.inc);
                self.held.insert(made.inc, made);
            }
        }
        Ok((by_levels, self.router.seat(&seats)?))
    }
}
