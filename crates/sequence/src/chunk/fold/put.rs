use super::super::Chosen;
use super::super::codec::Chunk;
use super::super::dropped::Dropped;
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

use super::keyed::{apply, changed};
use super::{
    Bound, Content, Doc, Fold, Folded, Scratch, Split, Touched, Unchanged, inc_of, rekey, shelve,
    sized, unkinded, unread,
};

impl Fold<'_> {
    /// docs/spec/sync/peers.yaml, Once, Ahead
    pub(super) fn put(
        &mut self,
        spans: &[Span],
        items: &[Item],
        names: &[u32],
        node: Option<&Node>,
        docs: &mut Touched,
    ) -> Result<bool, Error> {
        let (met, wanted, mut seated) = (self.met, items.len(), 0);
        let mut items = items.iter();
        let mut batch = std::mem::take(&mut self.batch);
        let mut pieces = std::mem::take(&mut self.pieces);
        for span in spans {
            pieces.clear();
            self.translate(span, names, docs, &mut pieces)?;
            self.named_now(span, names, &pieces)?;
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
                        // docs/spec/sync/peers.yaml, Waited
                        self.trace(Doc::Item(item.id));
                    }
                    if !stands && kept.is_none() {
                        batch.push(item);
                        continue;
                    }
                    seated +=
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
                seated +=
                    self.seat(&piece.run, piece.off + count(start), &mut batch, node, docs)?;
            }
        }
        self.batch = batch;
        pieces.clear();
        self.pieces = pieces;
        Ok(self.met == met && seated == wanted)
    }

    pub(super) fn seat(
        &mut self,
        run: &Run,
        off: i64,
        items: &mut Vec<Item>,
        node: Option<&Node>,
        docs: &mut Touched,
    ) -> Result<usize, Error> {
        if items.is_empty() {
            return Ok(0);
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
        let mut stood = 0;
        while let Some(keys) = rest.take() {
            let chunk = self.held.get_mut(inc).ok_or_else(unread)?;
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
            stood += seated.len();
            for (at, id) in seated.iter().enumerate() {
                self.entry(id, docs)?.set(Placed {
                    id: *id,
                    run: Run::clone(run),
                    off: from + count(at),
                    node: node.cloned(),
                    floor: None,
                });
                self.hung(node.and_then(|node| node.parent), *id);
            }
        }
        items.clear();
        self.seated = seated;
        Ok(stood)
    }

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
            .get(into)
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

    /// docs/spec/fields/log.yaml, Keeps
    pub(super) fn placing(&mut self, op: &Op, names: &[u32]) -> Result<(), Error> {
        let mut docs = std::mem::take(&mut self.docs);
        let ran = match op {
            Op::Ahead(inner) => match &**inner {
                Op::Move { id, .. } | Op::Hang { id, .. } => {
                    let id = id.resolved(names)?;
                    match self.shelf(&id, &mut docs)?.get(&id) {
                        Some(_) => inner,
                        None => op,
                    }
                }
                _ => op,
            },
            _ => op,
        };
        if let Op::Ahead(inner) = ran
            && let Op::Drop { items } = &**inner
        {
            self.drop_ahead(items, names, &mut docs)?;
            self.tally(&mut docs);
            self.docs = docs;
            return Ok(());
        }
        let whole = match ran {
            _ if self.content == Content::Tree => self.noded(ran, names, &mut docs)?,
            _ => self.listed(ran, names, &mut docs)?,
        };
        self.ran(ran, whole);
        self.tally(&mut docs);
        self.docs = docs;
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Ahead
    fn drop_ahead(
        &mut self,
        items: &Dropped,
        names: &[u32],
        docs: &mut Touched,
    ) -> Result<(), Error> {
        let (mut placed, mut unplaced) = (Vec::new(), Vec::new());
        for id in items.ids() {
            let at = id.resolved(names)?;
            if self.shelf(&at, docs)?.get(&at).is_some() {
                placed.push(id);
            } else {
                unplaced.push(id);
            }
        }
        if !placed.is_empty() {
            let op = Op::Drop {
                items: placed.into_iter().collect(),
            };
            let whole = if self.content == Content::Tree {
                self.noded(&op, names, docs)?
            } else {
                self.listed(&op, names, docs)?
            };
            self.ran(&op, whole);
        }
        if !unplaced.is_empty() {
            for id in &unplaced {
                self.keep(&id.resolved(names)?, Then::Drop, docs)?;
            }
            let op = Op::Ahead(Box::new(Op::Drop {
                items: unplaced.into_iter().collect(),
            }));
            self.ran(&op, false);
        }
        Ok(())
    }

    fn listed(&mut self, op: &Op, names: &[u32], docs: &mut Touched) -> Result<bool, Error> {
        match op {
            Op::Put { spans, items } => self.put(spans, items, names, None, docs),
            Op::Drop { items } => {
                let mut whole = true;
                self.every(&mut items.ids(), &mut |fold, id| {
                    whole &= fold.dropped(&id.resolved(names)?, docs)?.is_some();
                    Ok(())
                })?;
                Ok(whole)
            }
            Op::Move { id, span } => self.moved(&id.resolved(names)?, span, names, docs),
            Op::Set { id, key, value } => {
                self.assign(&id.resolved(names)?, key, value.as_ref(), docs)
            }
            Op::Keyed {
                item: Some(id),
                path,
                edit,
            } => self.nested(&id.resolved(names)?, path, edit, docs),
            Op::Ahead(inner) => {
                let Op::Move { id, span } = &**inner else {
                    return Err(unkinded(self.content));
                };
                self.keep_move(&id.resolved(names)?, span, Hung::List, names, docs)?;
                Ok(false)
            }
            Op::Insert { .. }
            | Op::Delete { .. }
            | Op::Mark { .. }
            | Op::Nest { .. }
            | Op::Hang { .. }
            | Op::Keyed { item: None, .. } => Err(unkinded(self.content)),
        }
    }

    pub(super) fn dropped(
        &mut self,
        id: &ItemId,
        docs: &mut Touched,
    ) -> Result<Option<i64>, Error> {
        let Some(key) = self.locate(id, docs)? else {
            return Ok(None);
        };
        let chunk = self.held.get_mut(inc_of(&key.run)?).ok_or_else(unread)?;
        let bytes = chunk
            .take(&self.router, &key)?
            .map_or_default(|item| sized(&item.value));
        self.entry(id, docs)?.remove(id);
        Ok(Some(bytes))
    }

    /// docs/spec/fields/merge.yaml, Last
    pub(super) fn assign(
        &mut self,
        id: &ItemId,
        key: &str,
        value: Option<&Value>,
        docs: &mut Touched,
    ) -> Result<bool, Error> {
        let Some(at) = self.locate(id, docs)? else {
            return Ok(false);
        };
        let rank = self.rank.map(|rank| rank.at(self.op));
        let floor = match rank {
            Some(_) => self.entry(id, docs)?.assigned(id, key).copied(),
            None => None,
        };
        if rank.is_some_and(|rank| !rank.admits(floor.as_ref())) {
            self.blocked += 1;
            self.floors(true);
            return Ok(false);
        }
        if let Some(rank) = rank.filter(|rank| rank.moves(floor.as_ref())) {
            self.floors(true);
            self.entry(id, docs)?.assign(*id, key, rank);
        }
        let following = self.applied.is_some();
        let chunk = self.held.get_mut(inc_of(&at.run)?).ok_or_else(unread)?;
        let changed = chunk
            .item(&self.router, &at, |item| {
                let Value::Object(object) = &mut item.value else {
                    return Err(Error::mismatch("a set on an item that is not an object"));
                };
                let changed = following && changed(object.get(key), value);
                match value {
                    Some(value) => drop(object.insert(key, value.clone())),
                    None => drop(object.remove(key)),
                }
                Ok(changed)
            })?
            .transpose()?;
        Ok(changed == Some(true))
    }

    /// docs/spec/fields/merge.yaml, Holds; docs/spec/fields/conflicts.yaml, Framed
    pub(super) fn nested(
        &mut self,
        id: &ItemId,
        path: &[String],
        edit: &Edit,
        docs: &mut Touched,
    ) -> Result<bool, Error> {
        let Some(at) = self.locate(id, docs)? else {
            return Ok(false);
        };
        let kind = self.item_kind()?;
        let plan = plan(kind, path, edit)?;
        let rank = self.rank.map(|rank| rank.at(self.op));
        let following = self.applied.is_some();
        let chunk = self.held.get_mut(inc_of(&at.run)?).ok_or_else(unread)?;
        let ran = chunk
            .item(&self.router, &at, |item| {
                apply(item.slots(), kind, plan, rank, following)
            })?
            .transpose()?;
        let Some((judged, changed)) = ran else {
            return Ok(false);
        };
        self.floors(judged.floored);
        Ok(judged.whole && changed)
    }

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

    pub fn finish(self, bound: &Bound, next: &mut Inc, version: u32) -> Result<Folded, Error> {
        self.finish_under(&mut Split::Past { bound, next }, version)
    }

    pub fn finish_under(mut self, split: &mut Split<'_>, version: u32) -> Result<Folded, Error> {
        let mut queue = std::mem::take(&mut self.held.order);
        let (mut chunks, mut maps, mut ids, mut slots) = std::mem::take(&mut self.out);
        let (by_levels, seated) =
            self.rekeys(&mut queue, &mut chunks, &mut maps, split, version)?;
        self.rekeyed(&maps)?;
        let mut shelved = std::mem::take(&mut self.ids.order);
        shelved.retain(|number| self.changed.contains(number));
        let mut splits = shelve(
            &mut self.index,
            &mut self.ids.held,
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
        let mut values: Vec<Values> = self.values.held.drain().map(|(_, values)| values).collect();
        values.sort_unstable_by_key(|values| values.number);
        for (_, chunk) in self.held.seen.drain() {
            self.reader.unchanged(Unchanged::Chunk(chunk));
        }
        for (_, ids) in self.ids.held.drain().chain(self.ids.seen.drain()) {
            self.reader.unchanged(Unchanged::Ids(ids));
        }
        for (_, slots) in self.slots.held.drain().chain(self.slots.seen.drain()) {
            self.reader.unchanged(Unchanged::Slots(slots));
        }
        for (_, values) in self.values.seen.drain() {
            self.reader.unchanged(Unchanged::Values(values));
        }
        let translated = self.translated.len();
        self.held.held.clear();
        self.held.order = queue;
        self.ids.order = shelved;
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
            translated: self.translated,
            ids: self.ids,
            changed: self.changed,
            owned: self.owned,
            path: self.path,
            slots: self.slots,
            restocked: self.restocked,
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
            let Some(chunk) = self.held.remove(inc) else {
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
