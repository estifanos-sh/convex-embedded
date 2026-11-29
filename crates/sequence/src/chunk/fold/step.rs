//! A fold's step over one op, and the moves it keeps.

use super::super::items::{Hung, Ids, ItemId, Kept, Placed, Then};
use super::super::key::{Run, author, resolve};
use super::super::op::Op;
use super::super::text::{Chars, Seg, Span};
use crate::error::Error;

use super::{Content, Doc, Fold, Touched, inc_of, unbuilt, unkeyed, unkinded, unmarked, unread};

impl Fold<'_> {
    /// One op of a record by a call whose table `names` gives each place its index, in commit order; a tree's folds by its
    /// record.
    pub fn step(&mut self, op: &Op, names: &[u32]) -> Result<(), Error> {
        if self.content == Content::List {
            return self.list(op, names);
        }
        if self.content == Content::Keyed {
            return self.entry_op(op);
        }
        if self.content == Content::Tree {
            return self.node(op, names);
        }
        if !matches!(self.content, Content::Text | Content::Marks) {
            return Err(unbuilt(self.content));
        }
        let mut pieces = std::mem::take(&mut self.pieces);
        let stepped = self.text(op, names, &mut pieces);
        pieces.clear();
        self.pieces = pieces;
        stepped
    }

    /// One op of a text's or a rich text's record, each span's pieces translated into `pieces`.
    fn text(&mut self, op: &Op, names: &[u32], pieces: &mut Vec<Span>) -> Result<(), Error> {
        match op {
            Op::Insert { spans, text } => {
                let mut rest = text.as_str();
                for span in spans {
                    let cut = super::super::text::byte(rest, span.len);
                    let (head, tail) = rest.split_at(cut);
                    rest = tail;
                    let mut from = head;
                    pieces.clear();
                    self.current(span, names, pieces)?;
                    for piece in pieces.drain(..) {
                        let cut = super::super::text::byte(from, piece.len);
                        let (part, after) = from.split_at(cut);
                        from = after;
                        self.held(&piece.run)?;
                        let chunk = self.held.get_mut(&inc_of(&piece.run)?);
                        let seg = Seg::new(piece.run, piece.off, part.to_owned());
                        if let Some(chunk) = chunk {
                            let ahead = chunk.ahead.chars();
                            chunk.place(&self.router, seg)?;
                            self.met += ahead - chunk.ahead.chars();
                        }
                    }
                }
                Ok(())
            }
            Op::Delete { spans } => {
                for span in spans {
                    pieces.clear();
                    self.current(span, names, pieces)?;
                    for piece in pieces.drain(..) {
                        self.held(&piece.run)?;
                        if let Some(chunk) = self.held.get_mut(&inc_of(&piece.run)?) {
                            self.walked += chunk.strike(&self.router, &piece)?;
                        }
                    }
                }
                Ok(())
            }
            Op::Mark { key, value, spans } => {
                if self.content != Content::Marks {
                    return Err(unmarked());
                }
                let id = match value {
                    Some(value) => Some(self.give(value)?),
                    None => None,
                };
                for span in spans {
                    pieces.clear();
                    self.current(span, names, pieces)?;
                    for piece in pieces.drain(..) {
                        self.held(&piece.run)?;
                        if let Some(chunk) = self.held.get_mut(&inc_of(&piece.run)?) {
                            self.walked += chunk.paint(&self.router, &piece, key, id)?;
                        }
                    }
                }
                Ok(())
            }
            Op::Ahead(inner) => {
                let Op::Delete { spans } = &**inner else {
                    return Err(unkinded(self.content));
                };
                for span in spans {
                    let writer = author(&resolve(&span.run, names)?);
                    pieces.clear();
                    self.current(span, names, pieces)?;
                    for piece in pieces.drain(..) {
                        self.held(&piece.run)?;
                        let Some(chunk) = self.held.get_mut(&inc_of(&piece.run)?) else {
                            continue;
                        };
                        // A piece the maps gave a re-key's own run was held at that re-key.
                        if writer.is_none() || author(&piece.run) != writer {
                            self.walked += chunk.strike(&self.router, &piece)?;
                            continue;
                        }
                        let (walked, kept) = chunk.defer(&self.router, &piece)?;
                        self.walked += walked;
                        self.kept += kept;
                    }
                }
                Ok(())
            }
            Op::Put { .. }
            | Op::Drop { .. }
            | Op::Move { .. }
            | Op::Set { .. }
            | Op::Nest { .. }
            | Op::Hang { .. }
            | Op::Keyed { .. } => Err(unkinded(self.content)),
        }
    }

    /// What an ahead drop or move keeps of an item the container does not hold, in the index
    /// chunk its id routes to: a drop kept already stands over a move, a later move replaces one
    /// whose rank it stands past (docs/spec/fields/merge.yaml, Last).
    pub(in super::super) fn keep(
        &mut self,
        id: &ItemId,
        then: Then,
        docs: &mut Touched,
    ) -> Result<(), Error> {
        let rank = match then {
            Then::Drop => None,
            Then::Move { .. } => self.rank.map(|rank| rank.at(self.op)),
        };
        let ids = self.entry(id, docs)?;
        let had = ids
            .awaits(id)
            .map(|kept| (kept.then == Then::Drop, kept.rank));
        match had {
            Some((true, _)) => return Ok(()),
            Some((false, floor)) if rank.is_some_and(|rank| !rank.admits(floor.as_ref())) => {
                return Ok(());
            }
            Some((false, floor)) if !rank.is_some_and(|rank| rank.moves(floor.as_ref())) => {
                ids.keep(Kept {
                    id: *id,
                    then,
                    rank: floor,
                });
                return Ok(());
            }
            _ => {}
        }
        ids.keep(Kept {
            id: *id,
            then,
            rank,
        });
        self.kept += usize::from(had.is_none());
        Ok(())
    }

    /// An ahead move of an item the container does not hold, kept at the key `span` names now,
    /// under `parent` for a tree's.
    pub(in super::super) fn keep_move(
        &mut self,
        id: &ItemId,
        span: &Span,
        parent: Hung,
        names: &[u32],
        docs: &mut Touched,
    ) -> Result<(), Error> {
        let to = self.one(span, names, docs)?;
        self.keep(
            id,
            Then::Move {
                run: to.run,
                off: to.off,
                parent,
            },
            docs,
        )
    }

    /// A span of a record by a call whose table `names` gives each place its index in the
    /// standing keys, pushed onto `out`, each map it went through named in `docs`.
    pub(super) fn translate(
        &mut self,
        span: &Span,
        names: &[u32],
        docs: &mut Touched,
        out: &mut Vec<Span>,
    ) -> Result<(), Error> {
        let span = Span {
            run: resolve(&span.run, names)?,
            off: span.off,
            len: span.len,
        };
        let mut read = std::mem::take(&mut self.read);
        let translated = self.maps.current_into(&span, u32::MAX, &mut read, out);
        for inc in read.drain() {
            docs.insert(Doc::Map(inc));
            self.translated.insert(inc);
        }
        self.read = read;
        translated
    }

    /// The one standing key `span` names ([`Self::translate`]).
    pub(super) fn one(
        &mut self,
        span: &Span,
        names: &[u32],
        docs: &mut Touched,
    ) -> Result<Span, Error> {
        let mut pieces = std::mem::take(&mut self.pieces);
        pieces.clear();
        let translated = self.translate(span, names, docs, &mut pieces);
        let key = match (translated, pieces.pop(), pieces.is_empty()) {
            (Err(error), _, _) => Err(error),
            (Ok(()), Some(key), true) => Ok(key),
            (Ok(()), _, _) => Err(unkeyed()),
        };
        pieces.clear();
        self.pieces = pieces;
        key
    }

    /// The index chunk that holds `id`'s entry, read once a fold, marked to be written again.
    pub(super) fn entry(&mut self, id: &ItemId, docs: &mut Touched) -> Result<&mut Ids, Error> {
        let number = self.index.find(id)?;
        self.changed.insert(number);
        self.shelf(id, docs)?;
        self.trace(Doc::Item(*id));
        let ids = self
            .ids
            .get_mut(&number)
            .ok_or_else(|| Error::mismatch("an index chunk the fold read"))?;
        Ok(ids)
    }

    pub(super) fn shelf(&mut self, id: &ItemId, docs: &mut Touched) -> Result<&mut Ids, Error> {
        let number = self.index.find(id)?;
        docs.insert(Doc::Ids(number));
        self.trace(Doc::Entry(*id));
        if !self.ids.contains_key(&number) {
            let ids = if let Some(ids) = self.seen_ids.remove(&number) {
                ids
            } else {
                self.reads += 1;
                self.reader.ids(number)?
            };
            self.ids.insert(number, ids);
            self.shelved.push(number);
        }
        self.ids
            .get_mut(&number)
            .ok_or_else(|| Error::mismatch("an index chunk the fold read"))
    }

    /// The key `id`'s item stands at, its chunk read; none when the list does not hold it. An
    /// entry a re-key left behind is written again at the key it translated to, so no op
    /// translates it twice.
    pub(super) fn locate(
        &mut self,
        id: &ItemId,
        docs: &mut Touched,
    ) -> Result<Option<Span>, Error> {
        let Some(placed) = self.shelf(id, docs)?.get(id).cloned() else {
            return Ok(None);
        };
        let span = Span {
            run: Run::clone(&placed.run),
            off: placed.off,
            len: 1,
        };
        let key = self.one(&span, &[], docs)?;
        if key.run != placed.run || key.off != placed.off {
            self.entry(id, docs)?.set(Placed {
                id: *id,
                run: Run::clone(&key.run),
                off: key.off,
                node: placed.node,
                floor: placed.floor,
            });
        }
        let inc = inc_of(&key.run)?;
        docs.insert(Doc::Chunk(inc));
        self.load(inc)?;
        Ok(Some(key))
    }

    /// A list's move: the item to the one key `span` names, when the list holds it, no item
    /// stands there and the move's rank stands past the item's floor; its entry keeps its node.
    /// Answers whether it moved. The key is translated only for an item the list holds, so a move
    /// of one another writer dropped reads no map.
    pub(super) fn moved(
        &mut self,
        id: &ItemId,
        span: &Span,
        names: &[u32],
        docs: &mut Touched,
    ) -> Result<bool, Error> {
        let rank = self.rank.map(|rank| rank.at(self.op));
        if let Some(key) = self.locate(id, docs)? {
            let floor = self
                .entry(id, docs)?
                .get(id)
                .and_then(|placed| placed.floor.as_deref().copied());
            if rank.is_some_and(|rank| !rank.admits(floor.as_ref())) {
                return Ok(false);
            }
            let to = self.one(span, names, docs)?;
            let into = inc_of(&to.run)?;
            docs.insert(Doc::Chunk(into));
            self.load(into)?;
            let held = self.held.get(&into).ok_or_else(unread)?;
            if held.text.held(&self.router, &to)?.pieces.is_empty() {
                let from = self.held.get_mut(&inc_of(&key.run)?).ok_or_else(unread)?;
                if let Some(item) = from.take(&self.router, &key)? {
                    let keys = Seg {
                        run: Run::clone(&to.run),
                        off: to.off,
                        len: 1,
                        text: Chars::default(),
                    };
                    let chunk = self.held.get_mut(&into).ok_or_else(unread)?;
                    chunk.put(&self.router, keys, std::iter::once(item))?;
                    let ids = self.entry(id, docs)?;
                    let node = ids.get(id).and_then(|placed| placed.node.clone());
                    ids.set(Placed {
                        id: *id,
                        run: to.run,
                        off: to.off,
                        node,
                        floor: rank
                            .filter(|rank| rank.moves(floor.as_ref()))
                            .or(floor)
                            .map(Box::new),
                    });
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
}
