use super::super::items::{Hung, Ids, ItemId, Kept, Placed, Then};
use super::super::key::{Run, author, resolve};
use super::super::op::Op;
use super::super::text::{Chars, Seg, Span};
use crate::error::Error;

use super::{Content, Doc, Fold, Touched, inc_of, unbuilt, unkeyed, unkinded, unmarked, unread};

impl Fold<'_> {
    pub fn step(&mut self, op: &Op, names: &[u32]) -> Result<(), Error> {
        if matches!(self.content, Content::List | Content::Tree) {
            return self.placing(op, names);
        }
        if self.content == Content::Keyed {
            return self.entry_op(op);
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

    fn text(&mut self, op: &Op, names: &[u32], pieces: &mut Vec<Span>) -> Result<(), Error> {
        match op {
            Op::Insert { spans, text } => {
                let mut met = Vec::new();
                let mut rest = text.as_str();
                for span in spans {
                    let cut = super::super::text::byte(rest, span.len);
                    let (head, tail) = rest.split_at(cut);
                    rest = tail;
                    let mut from = head;
                    pieces.clear();
                    self.sent(span, names, pieces)?;
                    for piece in pieces.drain(..) {
                        let cut = super::super::text::byte(from, piece.len);
                        let (part, after) = from.split_at(cut);
                        from = after;
                        self.held(&piece.run)?;
                        let chunk = self.held.get_mut(inc_of(&piece.run)?);
                        let seg = Seg::new(piece.run, piece.off, part.to_owned());
                        if let Some(chunk) = chunk {
                            let ahead = chunk.ahead.chars();
                            let stood = chunk.text.chars();
                            let consumed = chunk.place(&self.router, seg)?;
                            self.met += ahead - chunk.ahead.chars();
                            if let Some(applied) = &mut self.applied {
                                met.extend(consumed);
                                applied.whole &= chunk.text.chars() - stood == piece.len;
                            }
                        }
                    }
                }
                if let Some(applied) = &mut self.applied {
                    applied.ops.push(op.clone());
                    if !met.is_empty() {
                        applied.ops.push(Op::Delete { spans: met });
                    }
                }
                Ok(())
            }
            Op::Delete { spans } => {
                for span in spans {
                    pieces.clear();
                    self.sent(span, names, pieces)?;
                    for piece in pieces.drain(..) {
                        self.held(&piece.run)?;
                        if let Some(chunk) = self.held.get_mut(inc_of(&piece.run)?) {
                            let stood = chunk.text.chars();
                            self.walked += chunk.strike(&self.router, &piece)?;
                            if let Some(applied) = &mut self.applied {
                                applied.whole &= stood - chunk.text.chars() == piece.len;
                            }
                        }
                    }
                }
                if let Some(applied) = &mut self.applied {
                    applied.ops.push(op.clone());
                }
                Ok(())
            }
            Op::Mark { key, value, spans } => {
                if self.content != Content::Marks {
                    return Err(unmarked());
                }
                pieces.clear();
                for span in spans {
                    self.sent(span, names, pieces)?;
                }
                let id = match value {
                    Some(value) => Some(self.painted(key, value, pieces)?),
                    None => None,
                };
                for piece in pieces.drain(..) {
                    self.held(&piece.run)?;
                    if let Some(chunk) = self.held.get_mut(inc_of(&piece.run)?) {
                        let (walked, met) = chunk.paint(&self.router, &piece, key, id)?;
                        self.walked += walked;
                        if let Some(applied) = &mut self.applied {
                            applied.whole &= met == piece.len;
                        }
                    }
                }
                if let Some(applied) = &mut self.applied {
                    applied.ops.push(op.clone());
                }
                Ok(())
            }
            Op::Ahead(inner) => {
                let Op::Delete { spans } = &**inner else {
                    return Err(unkinded(self.content));
                };
                self.ahead(spans, names, pieces)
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

    /// docs/spec/fields/log.yaml, Follow
    fn sent(&mut self, span: &Span, names: &[u32], pieces: &mut Vec<Span>) -> Result<(), Error> {
        let from = pieces.len();
        self.current(span, names, pieces)?;
        self.named_now(span, names, pieces.get(from..).unwrap_or_default())
    }

    /// docs/spec/fields/log.yaml, Follow
    pub(super) fn named_now(
        &mut self,
        span: &Span,
        names: &[u32],
        pieces: &[Span],
    ) -> Result<(), Error> {
        if let Some(applied) = &mut self.applied {
            let run = resolve(&span.run, names)?;
            applied.whole &= matches!(
                pieces,
                [piece] if piece.run == run && piece.off == span.off && piece.len == span.len
            );
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Ahead
    fn ahead(
        &mut self,
        spans: &[Span],
        names: &[u32],
        pieces: &mut Vec<Span>,
    ) -> Result<(), Error> {
        for span in spans {
            let writer = author(&resolve(&span.run, names)?);
            pieces.clear();
            self.sent(span, names, pieces)?;
            for piece in pieces.drain(..) {
                self.held(&piece.run)?;
                let Some(chunk) = self.held.get_mut(inc_of(&piece.run)?) else {
                    continue;
                };
                let stood = chunk.text.chars();
                if writer.is_none() || author(&piece.run) != writer {
                    self.walked += chunk.strike(&self.router, &piece)?;
                } else {
                    let (walked, kept) = chunk.defer(&self.router, &piece)?;
                    self.walked += walked;
                    self.kept += kept;
                }
                if let Some(applied) = &mut self.applied {
                    applied.whole &= stood - chunk.text.chars() == piece.len;
                }
            }
        }
        if let Some(applied) = &mut self.applied {
            applied.ops.push(Op::Delete {
                spans: spans.to_vec(),
            });
        }
        Ok(())
    }

    /// docs/spec/fields/merge.yaml, Last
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

    pub(super) fn entry(&mut self, id: &ItemId, docs: &mut Touched) -> Result<&mut Ids, Error> {
        let number = self.index.find(id)?;
        self.changed.insert(number);
        self.shelf(id, docs)?;
        self.trace(Doc::Item(*id));
        let ids = self
            .ids
            .get_mut(number)
            .ok_or_else(|| Error::mismatch("an index chunk the fold read"))?;
        Ok(ids)
    }

    pub(super) fn shelf(&mut self, id: &ItemId, docs: &mut Touched) -> Result<&mut Ids, Error> {
        let number = self.index.find(id)?;
        docs.insert(Doc::Ids(number));
        self.trace(Doc::Entry(*id));
        self.ids
            .take(number, &mut self.reads, &mut || self.reader.ids(number))
    }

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
                self.floors(true);
                return Ok(false);
            }
            self.floors(rank.is_some_and(|rank| rank.moves(floor.as_ref())));
            let to = self.one(span, names, docs)?;
            self.named_now(span, names, std::slice::from_ref(&to))?;
            let into = inc_of(&to.run)?;
            docs.insert(Doc::Chunk(into));
            self.load(into)?;
            let held = self.held.get(into).ok_or_else(unread)?;
            if held.text.held(&self.router, &to)?.pieces.is_empty() {
                let from = self.held.get_mut(inc_of(&key.run)?).ok_or_else(unread)?;
                if let Some(item) = from.take(&self.router, &key)? {
                    let keys = Seg {
                        run: Run::clone(&to.run),
                        off: to.off,
                        len: 1,
                        text: Chars::default(),
                    };
                    let chunk = self.held.get_mut(into).ok_or_else(unread)?;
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
