//! The chunk codec (keys.md, wmarkspike.md, build3.md §9):
//!
//! ```text
//! chunk    = segments | ahead | marks | text
//!          | segments | items                     -- a list's (`items.rs`)
//! ahead    = segments                            -- keys kept ahead of their insert; 0: none, 1 B
//! segments = uv(n) segment*
//! segment  = uv(shared) uv(more) element* zig(offset) uv(length)
//! marks    = uv(entries) [entry* uv(stretches) stretch*]   -- 0: no marks, 1 B
//! text     = lp(the chunk's chars)               -- length-prefixed, not the document's tail
//! ```
//!
//! A segment spells only the elements its run does not share with the run before it; a run's
//! incarnation is the chunk's and is not spelled. A place is `uv(0) uv(inc)` for an escape or
//! `uv(position + 1) uv(writer << 1 | deployment) [raw(tie 8)]`, its writer the place of a name
//! (`key::Who`) below the call's table's length and the index in the field's dictionary past it
//! (`writers.rs`), its writer's tie spelled the first time its section ([`Names`]) names the
//! writer and never for a row's own, which every reader of the row knows
//! (docs/spec/sync/peers.yaml, Indexed). A position is below 2^28. A call's table holds one place,
//! its own writer, so a record spells `0` for it and for every place of its writer's tie, and an
//! index plus one, as a chunk does, which names no writer by name. Its offset is the
//! gap from the segment before when the run is the same. A span (an insert's place, a delete's or a
//! mark's target) is spelled by the same element codec, its incarnation included and its offset
//! whole, so spans stand in any offset order (spikes-review F12).

use std::rc::Rc;

use value::{Reader, Refusal, Writer as Bytes};

use super::items::{Item, Items};
use rustc_hash::FxHashMap;

use super::key::{Author, El, Inc, Minter, POSITIONS, Part, Run, Tie, Who};
use super::marks::Marks;
use super::pages::Weighed;
use super::router::Router;
use super::text::{Chars, Seg, Span, Text};

fn element(out: &mut Bytes, element: &El, names: &mut Names) -> Result<(), crate::Error> {
    match element.part() {
        Part::Inc(inc) => out.u32(inc),
        Part::Off(off) => out.i64(off),
        Part::Escape(inc) => {
            out.u32(0);
            out.u32(inc);
        }
        Part::At(position, author, tie) => {
            out.u32(position.saturating_add(1));
            let author = match names.own {
                Some(own) if own == tie && names.renames => Author::new(Who::OWN, author.minter()),
                _ => author,
            };
            let writer = spelled(author, names)?;
            slot_as(out, writer, author);
            names.tie(out, writer, tie)?;
        }
    }
    Ok(())
}

/// The writer a slot spells for `author`: the place of a name below the table `names` holds and
/// an index past it. A name the table does not hold is refused, for its place would read back as
/// an index. It is 64 bits wide, so a device's own indexes past the dictionary's
/// (`fold::DICTIONARY`), which its store spells, read back as they were written.
fn spelled(author: Author, names: &Names) -> Result<u64, crate::Error> {
    match author.who() {
        Who::Named(place) if place < names.names() => Ok(u64::from(place)),
        Who::Named(place) => Err(unspelled(place)),
        Who::Index(index) => Ok(u64::from(index) + u64::from(names.past())),
    }
}

fn slot_as(out: &mut Bytes, writer: u64, author: Author) {
    let deployed = u64::from(author.minter() == Minter::Deployment);
    out.u64(writer << 1 | deployed);
}

/// An author as an id spells it: `writer << 1 | deployment` ([`spelled`]). An id carries no tie.
pub(super) fn slot(out: &mut Bytes, author: Author, names: &Names) -> Result<(), crate::Error> {
    slot_as(out, spelled(author, names)?, author);
    Ok(())
}

pub(super) fn read_slot(reader: &mut Reader<'_>, names: &Names) -> Result<Author, Refusal> {
    let at = reader.at();
    let slot = reader.u64()?;
    let writer = slot >> 1;
    let who = match u32::try_from(writer) {
        Ok(place) if place < names.names() => Who::Named(place),
        _ => match writer
            .checked_sub(u64::from(names.past()))
            .and_then(|index| u32::try_from(index).ok())
        {
            Some(index) => Who::Index(index),
            None => return Err(reader.refusal_at(at, "a writer the field's dictionary indexes")),
        },
    };
    let minter = if slot & 1 == 1 {
        Minter::Deployment
    } else {
        Minter::Device
    };
    Ok(Author::new(who, minter))
}

/// How a run names its writers: a record's by name below its call's table of `n` places and by
/// index past them (`Named(n)`, docs/spec/fields/ids.yaml, Named); a chunk's, an index's or a
/// map's by index alone, past one place, as a call of one place spells an index.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Spelled {
    Named(u32),
    Indexed,
}

/// The spelling of the bytes being written or read: how a slot names its writers, and the ties
/// spelled so far (docs/spec/sync/peers.yaml, Indexed). A place spells its writer's tie once, as
/// `u64be(tie)` after its slot, at the first place of that slot in the bytes; a row's own
/// writer's places, those that carry the tie `own`, are spelled as name place 0 and spell none,
/// for every reader of a row knows its writer. A tie is never read from a row's author for its
/// own places.
#[derive(Debug)]
pub struct Names {
    spelled: Spelled,
    own: Option<Tie>,
    /// Whether a place of the tie `own` under any name is spelled as place 0: a push's, whose
    /// reader reads place 0 as the pusher's index; a frame's keeps an index as an index, for a
    /// member reads its place 0 as the author's session place.
    renames: bool,
    ties: FxHashMap<u64, Tie>,
    weighed: bool,
    /// The run a read is spelling, kept between runs so each run read allocates only itself.
    run: Vec<El>,
}

impl Names {
    /// A chunk's, an index's or a map's: every writer by index, every tie spelled.
    #[must_use]
    pub fn indexed() -> Self {
        Self {
            spelled: Spelled::Indexed,
            own: None,
            renames: true,
            ties: FxHashMap::default(),
            weighed: false,
            run: Vec::new(),
        }
    }

    /// A record's, against a call's table of `places` names, its writer's tie `own`: none where
    /// a device keeps it in its own store, which spells every tie.
    #[must_use]
    pub fn named(places: u32, own: Option<Tie>) -> Self {
        Self {
            spelled: Spelled::Named(places),
            own,
            renames: true,
            ties: FxHashMap::default(),
            weighed: false,
            run: Vec::new(),
        }
    }

    /// [`Self::named`] again, in place: a reader of many rows keeps one table, its ties cleared and
    /// the room its ties and runs took kept, so a row it reads allocates only what the row holds.
    pub fn reset(&mut self, places: u32, own: Option<Tie>) {
        self.spelled = Spelled::Named(places);
        self.own = own;
        self.renames = true;
        self.ties.clear();
        self.weighed = false;
    }

    /// A session frame's, against a table of `places` names, its author's tie `own`: its places
    /// named place 0 spell no tie, and an index stays an index.
    #[must_use]
    pub fn framed(places: u32, own: Tie) -> Self {
        Self {
            renames: false,
            ..Self::named(places, Some(own))
        }
    }

    /// A device store's: its own writer by name place 0 until the field indexes it, every tie
    /// spelled (docs/spec/mutations/scheduler.yaml, Unreplicated).
    #[must_use]
    pub fn stored() -> Self {
        Self {
            spelled: Spelled::Named(1),
            own: None,
            renames: true,
            ties: FxHashMap::default(),
            weighed: false,
            run: Vec::new(),
        }
    }

    /// A segment's weight: a chunk's spelling with no tie counted, which its chunk spells once.
    pub(super) fn weighed() -> Self {
        Self {
            weighed: true,
            ..Self::indexed()
        }
    }

    /// The places a name may take.
    const fn names(&self) -> u32 {
        match self.spelled {
            Spelled::Named(places) => places,
            Spelled::Indexed => 0,
        }
    }

    /// What an index is spelled past.
    const fn past(&self) -> u32 {
        match self.spelled {
            Spelled::Named(places) => places,
            Spelled::Indexed => 1,
        }
    }

    /// Whether `writer`'s places are its row's own, which spell no tie.
    fn own(&self, writer: u64) -> Option<Tie> {
        self.own.filter(|_| writer == 0 && self.names() > 0)
    }

    fn tie(&mut self, out: &mut Bytes, writer: u64, tie: Tie) -> Result<(), crate::Error> {
        if self.weighed {
            return Ok(());
        }
        let held = match self.own(writer) {
            Some(own) => Some(own),
            None => self.ties.get(&writer).copied(),
        };
        match held {
            Some(held) if held == tie => Ok(()),
            Some(_) => Err(crate::Error::mismatch("one writer's places under two ties")),
            None => {
                self.ties.insert(writer, tie);
                out.raw(&tie.to_be_bytes());
                Ok(())
            }
        }
    }

    fn read_tie(&mut self, reader: &mut Reader<'_>, writer: u64) -> Result<Tie, Refusal> {
        if let Some(own) = self.own(writer) {
            return Ok(own);
        }
        if let Some(tie) = self.ties.get(&writer) {
            return Ok(*tie);
        }
        let tie = u64::from_be_bytes(reader.array()?);
        self.ties.insert(writer, tie);
        Ok(tie)
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unspelled(place: u32) -> crate::Error {
    crate::Error::mismatch(format!(
        "a name at place {place}, past the table its bytes name"
    ))
}

fn read_element(reader: &mut Reader<'_>, index: usize, names: &mut Names) -> Result<El, Refusal> {
    if index == 0 {
        return Ok(El::inc(reader.u32()?));
    }
    if index % 2 == 1 {
        return Ok(El::off(reader.i64()?));
    }
    let at = reader.at();
    match reader.u32()? {
        0 => Ok(El::escape(reader.u32()?)),
        place if place > POSITIONS => Err(reader.refusal_at(at, "a position below 2^28")),
        place => {
            let author = read_slot(reader, names)?;
            let writer = match author.who() {
                Who::Named(place) => u64::from(place),
                Who::Index(index) => u64::from(index) + u64::from(names.past()),
            };
            let tie = names.read_tie(reader, writer)?;
            Ok(El::at(place - 1, author, tie))
        }
    }
}

/// A run against the one before it, from element `from`.
pub(super) fn run(
    out: &mut Bytes,
    run: &[El],
    prev: Option<&[El]>,
    from: usize,
    names: &mut Names,
) -> Result<bool, crate::Error> {
    let tail = run.get(from..).unwrap_or_default();
    let before = prev.and_then(|prev| prev.get(from..)).unwrap_or_default();
    let shared = tail.iter().zip(before).take_while(|(a, b)| a == b).count();
    out.count(shared);
    out.count(tail.len() - shared);
    for each in tail.iter().skip(shared) {
        element(out, each, names)?;
    }
    Ok(prev.is_some() && shared == before.len() && shared == tail.len())
}

pub(super) fn read_run(
    reader: &mut Reader<'_>,
    prev: Option<&Run>,
    head: &[El],
    names: &mut Names,
) -> Result<(Run, bool), Refusal> {
    let at = reader.at();
    // An element count, not bytes: a run sharing its whole prefix spells none of it.
    let shared = usize::try_from(reader.u32()?).unwrap_or(usize::MAX);
    let more = reader.count()?;
    let from = head.len();
    let before = prev.map_or(&[][..], |prev| prev.get(from..).unwrap_or_default());
    if shared > before.len() {
        return Err(reader.refusal_at(at, "a run sharing what the one before it holds"));
    }
    if prev.is_some()
        && more == 0
        && shared == before.len()
        && let Some(prev) = prev
    {
        return Ok((Run::clone(prev), true));
    }
    let mut run = std::mem::take(&mut names.run);
    run.clear();
    run.reserve(head.len() + shared + more);
    run.extend_from_slice(head);
    run.extend(before.iter().take(shared).cloned());
    for _ in 0..more {
        let element = read_element(reader, run.len(), names)?;
        run.push(element);
    }
    let read = Rc::from(run.as_slice());
    names.run = run;
    Ok((read, false))
}

/// A chunk's or a map's segments, its incarnation not spelled.
pub fn segments(out: &mut Bytes, segs: &[Seg]) -> Result<(), crate::Error> {
    segments_as(out, segs.len(), segs.iter(), &mut Names::indexed())
}

/// `count` segments in order.
fn segments_as<'a>(
    out: &mut Bytes,
    count: usize,
    segs: impl Iterator<Item = &'a Seg>,
    names: &mut Names,
) -> Result<(), crate::Error> {
    out.count(count);
    let mut prev: Option<&Seg> = None;
    for seg in segs {
        let same = run(out, &seg.run, prev.map(|prev| &*prev.run), 1, names)?;
        match prev.filter(|_| same) {
            Some(prev) => out.i64(seg.off - prev.end()),
            None => out.i64(seg.off),
        }
        out.count(seg.len);
        prev = Some(seg);
    }
    Ok(())
}

/// Segments [`segments`] wrote, their text empty.
pub fn read_segments(reader: &mut Reader<'_>, inc: Inc) -> Result<Vec<Seg>, Refusal> {
    read_segments_as(reader, inc, &mut Names::indexed())
}

fn read_segments_as(
    reader: &mut Reader<'_>,
    inc: Inc,
    names: &mut Names,
) -> Result<Vec<Seg>, Refusal> {
    let n = reader.count()?;
    let head = [El::inc(inc)];
    let mut segs: Vec<Seg> = Vec::with_capacity(n);
    for _ in 0..n {
        let prev = segs.last();
        let (run, same) = read_run(reader, prev.map(|prev| &prev.run), &head, names)?;
        let raw = reader.i64()?;
        let off = match prev.filter(|_| same) {
            Some(prev) => prev.end() + raw,
            None => raw,
        };
        // A length, not a count of items after it: a map's segments carry no text.
        let len = usize::try_from(reader.u32()?).unwrap_or(usize::MAX);
        segs.push(Seg {
            run,
            off,
            len,
            text: Chars::default(),
        });
    }
    Ok(segs)
}

pub fn spans(out: &mut Bytes, spans: &[Span], names: &mut Names) -> Result<(), crate::Error> {
    out.count(spans.len());
    let mut prev: Option<&Span> = None;
    for span in spans {
        run(out, &span.run, prev.map(|prev| &*prev.run), 0, names)?;
        out.i64(span.off);
        out.count(span.len);
        prev = Some(span);
    }
    Ok(())
}

pub fn read_spans(reader: &mut Reader<'_>, names: &mut Names) -> Result<Vec<Span>, Refusal> {
    let n = reader.count()?;
    let mut spans: Vec<Span> = Vec::with_capacity(n);
    for _ in 0..n {
        let span = read_span(reader, spans.last(), names)?;
        spans.push(span);
    }
    Ok(spans)
}

/// One span of [`spans`], after `prev`.
pub fn read_span(
    reader: &mut Reader<'_>,
    prev: Option<&Span>,
    names: &mut Names,
) -> Result<Span, Refusal> {
    let (run, _) = read_run(reader, prev.map(|prev| &prev.run), &[], names)?;
    Ok(Span {
        run,
        off: reader.i64()?,
        // A length, not a count of items after it: a final delete's span names chars the
        // message does not carry.
        len: usize::try_from(reader.u32()?).unwrap_or(usize::MAX),
    })
}

/// One chunk: an incarnation's live text and its marks, or a list's keys and their items, its
/// segments then holding no text.
#[derive(Clone, Debug, Default)]
pub struct Chunk {
    pub inc: Inc,
    pub text: Text,
    pub marks: Marks,
    pub items: Option<Items>,
    /// The chars a delete named ahead of the insert that holds them, in key order, of the chunk's
    /// own incarnation, none a char it holds and none sorting inside another
    /// (docs/spec/sync/peers.yaml, Ahead); their segments hold no text.
    pub ahead: Text,
}

impl Chunk {
    #[must_use]
    pub fn new(inc: Inc, text: Text) -> Self {
        Self {
            inc,
            text,
            marks: Marks::default(),
            items: None,
            ahead: Text::default(),
        }
    }

    /// A list chunk: `keys`' segments, one key a position of `items`.
    #[must_use]
    pub fn list(inc: Inc, keys: Text, items: Items) -> Self {
        Self {
            inc,
            text: keys,
            marks: Marks::default(),
            items: Some(items),
            ahead: Text::default(),
        }
    }

    fn listed(&mut self) -> Result<&mut Items, crate::Error> {
        self.items.as_mut().ok_or_else(unlisted)
    }

    /// Places items at the keys of `keys`, a segment holding no text; a key held already is left
    /// as it is. Answers whether it placed them.
    pub fn put(
        &mut self,
        router: &Router,
        keys: Seg,
        items: impl IntoIterator<Item = Item>,
    ) -> Result<bool, crate::Error> {
        self.listed()?;
        let Some(at) = self.text.place(router, keys)? else {
            return Ok(false);
        };
        let list = &mut self.listed()?.list;
        if at > list.len() {
            return Err(crate::Error::mismatch(
                "a chunk's items as many as its keys",
            ));
        }
        list.splice(at..at, items);
        Ok(true)
    }

    /// The item at `key`, taken out with its key; none when no item stands there.
    pub fn take(&mut self, router: &Router, key: &Span) -> Result<Option<Item>, crate::Error> {
        self.listed()?;
        let held = self.text.held(router, key)?;
        let Some(at) = held.pieces.first().map(|piece| piece.at) else {
            return Ok(None);
        };
        if at >= self.listed()?.list.len() {
            return Err(unlisted());
        }
        self.text.remove(&held);
        self.listed()?
            .list
            .remove(at)
            .ok_or_else(unlisted)
            .map(Some)
    }

    /// The item at `key` changed by `change`, if one stands there.
    pub fn item<R>(
        &mut self,
        router: &Router,
        key: &Span,
        change: impl FnOnce(&mut Item) -> R,
    ) -> Result<Option<R>, crate::Error> {
        let held = self.text.held(router, key)?;
        let at = held.pieces.first().map(|piece| piece.at);
        let list = &mut self.listed()?.list;
        Ok(at.and_then(|at| list.update(at, change)))
    }

    /// Places an insert's chars, unmarked (docs/spec/fields/conflicts.yaml, Marks): a char an
    /// ahead span names is not placed and leaves the span, and the rest is placed in the parts
    /// [`Text::cut`] makes. Answers whether it placed any.
    pub fn place(&mut self, router: &Router, ins: Seg) -> Result<bool, crate::Error> {
        if self.ahead.segs.is_empty() {
            return self.fitted(router, ins);
        }
        let span = Span {
            run: Rc::clone(&ins.run),
            off: ins.off,
            len: ins.len,
        };
        let held = self.ahead.held(router, &span)?;
        if held.pieces.is_empty() {
            return self.fitted(router, ins);
        }
        let gaps = self.ahead.gaps(&span, &held);
        self.ahead.remove(&held);
        let mut placed = false;
        for (lo, hi) in gaps {
            let from = usize::try_from(lo - ins.off).unwrap_or(0);
            let to = usize::try_from(hi - ins.off).unwrap_or(0);
            placed |= self.fitted(router, ins.part(from, to))?;
        }
        Ok(placed)
    }

    fn fitted(&mut self, router: &Router, ins: Seg) -> Result<bool, crate::Error> {
        let mut placed = false;
        let mut rest = Some(ins);
        while let Some(ins) = rest.take() {
            let cut = self.text.cut(router, &ins)?;
            let part = if cut < ins.len {
                rest = Some(ins.part(cut, ins.len));
                ins.part(0, cut)
            } else {
                ins
            };
            let n = part.len;
            if let Some(at) = self.text.place(router, part)? {
                self.marks.open(at, n);
                placed = true;
            }
        }
        Ok(placed)
    }

    /// Drops the chars of a span it holds, and their marks with them. Answers the segments its
    /// walk read.
    pub fn strike(&mut self, router: &Router, span: &Span) -> Result<usize, crate::Error> {
        let held = self.text.strike(router, span)?;
        for piece in held.pieces.iter().rev() {
            self.marks.close(piece.at, piece.len);
        }
        Ok(held.walked)
    }

    /// A delete that may fold before the insert of what it names (docs/spec/sync/peers.yaml,
    /// Ahead): drops what it holds of `span`, and keeps the rest ahead for that insert. Answers
    /// the segments its walk read and the chars it kept that it did not keep already.
    pub fn defer(&mut self, router: &Router, span: &Span) -> Result<(usize, usize), crate::Error> {
        let held = self.text.held(router, span)?;
        let gaps = self.text.gaps(span, &held);
        self.text.remove(&held);
        for piece in held.pieces.iter().rev() {
            self.marks.close(piece.at, piece.len);
        }
        let mut kept = 0;
        for (lo, hi) in gaps {
            let len = usize::try_from(hi - lo).unwrap_or(0);
            let gap = Span {
                run: Rc::clone(&span.run),
                off: lo,
                len,
            };
            let had: usize = self
                .ahead
                .strike(router, &gap)?
                .pieces
                .iter()
                .map(|piece| piece.len)
                .sum();
            kept += len.saturating_sub(had);
            self.keep(
                router,
                Seg {
                    run: gap.run,
                    off: lo,
                    len,
                    text: Chars::default(),
                },
            )?;
        }
        Ok((held.walked, kept))
    }

    /// Keeps `seg`'s keys ahead, in the parts [`Text::cut`] makes against what it keeps already.
    pub fn keep(&mut self, router: &Router, seg: Seg) -> Result<(), crate::Error> {
        let mut rest = Some(seg);
        while let Some(seg) = rest.take() {
            let cut = self.ahead.cut(router, &seg)?;
            let part = if cut < seg.len {
                rest = Some(seg.part(cut, seg.len));
                seg.part(0, cut)
            } else {
                seg
            };
            self.ahead.place(router, part)?;
        }
        Ok(())
    }

    /// The chars of a span it holds take the value of `id` under mark `key`, or lose the key when
    /// there is none. Answers the segments its walk read.
    pub fn paint(
        &mut self,
        router: &Router,
        span: &Span,
        key: &str,
        id: Option<u32>,
    ) -> Result<usize, crate::Error> {
        let held = self.text.held(router, span)?;
        let ranges: Vec<(usize, usize)> = held
            .pieces
            .iter()
            .map(|piece| (piece.at, piece.len))
            .collect();
        self.marks.paint(&ranges, key, id);
        Ok(held.walked)
    }

    /// The ids of mark `key`'s stretches that touch or cover the chars of a span it holds, by
    /// start.
    pub fn touching(
        &self,
        router: &Router,
        span: &Span,
        key: &str,
    ) -> Result<Vec<u32>, crate::Error> {
        let held = self.text.held(router, span)?;
        let ranges: Vec<(usize, usize)> = held
            .pieces
            .iter()
            .map(|piece| (piece.at, piece.len))
            .collect();
        Ok(self.marks.touching(&ranges, key))
    }

    /// Its bytes; a mark section that names a char it does not hold is refused.
    pub fn write(&self, out: &mut Bytes) -> Result<(), crate::Error> {
        self.write_spelled(out, &mut Names::indexed())
    }

    fn write_spelled(&self, out: &mut Bytes, names: &mut Names) -> Result<(), crate::Error> {
        segments_as(out, self.text.segs.len(), self.text.segs.iter(), names)?;
        if let Some(items) = &self.items {
            return items.write(out);
        }
        segments_as(out, self.ahead.segs.len(), self.ahead.segs.iter(), names)?;
        self.marks.write(out, self.text.chars())?;
        out.count(self.text.segs.iter().map(|seg| seg.text.len()).sum());
        for seg in &self.text.segs {
            out.raw(seg.text.as_bytes());
        }
        Ok(())
    }

    pub fn encode(&self) -> Result<Vec<u8>, crate::Error> {
        let mut out = Bytes::new();
        self.write(&mut out)?;
        Ok(out.finish())
    }

    /// The length [`Self::encode`] answers, counted with nothing written.
    pub fn measured(&self) -> Result<usize, crate::Error> {
        let mut out = Bytes::measure();
        self.write(&mut out)?;
        Ok(out.size())
    }

    /// Its bytes as a device's store keeps them: a key of the device's own writer named by name
    /// before the field gave it an index, as a call's table of one place spells it, every index
    /// spelled as [`Self::encode`] spells it (docs/spec/mutations/scheduler.yaml, Unreplicated).
    pub fn store(&self) -> Result<Vec<u8>, crate::Error> {
        let mut out = Bytes::new();
        self.write_spelled(&mut out, &mut Names::stored())?;
        Ok(out.finish())
    }

    /// A chunk [`Self::store`] wrote, of incarnation `inc`.
    pub fn stored(bytes: &[u8], inc: Inc) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let chunk = Self::read_spelled(&mut reader, inc, &mut Names::stored())?;
        reader.finish()?;
        Ok(chunk)
    }

    /// A chunk [`Self::write`] wrote, of incarnation `inc`; it reads alone, and what follows it
    /// is the caller's.
    pub fn read(reader: &mut Reader<'_>, inc: Inc) -> Result<Self, Refusal> {
        Self::read_spelled(reader, inc, &mut Names::indexed())
    }

    fn read_spelled(reader: &mut Reader<'_>, inc: Inc, names: &mut Names) -> Result<Self, Refusal> {
        let mut segs = read_segments_as(reader, inc, names)?;
        let chars: usize = segs.iter().map(|seg| seg.len).sum();
        let ahead = Text::new(read_segments_as(reader, inc, names)?);
        let marks = Marks::read(reader, chars)?;
        let at = reader.at();
        let text = reader.text()?;
        let whole = (!text.is_empty()).then(|| Rc::new(text.to_owned()));
        let (mut rest, mut from) = (text, 0);
        for seg in &mut segs {
            let cut = super::text::byte(rest, seg.len);
            let (head, tail) = rest.split_at(cut);
            if head.chars().count() != seg.len {
                return Err(reader.refusal_at(at, "a text as long as its segments"));
            }
            seg.text = whole
                .as_ref()
                .map_or_default(|whole| Chars::shared(whole, from, from + cut));
            from += cut;
            rest = tail;
        }
        if !rest.is_empty() {
            return Err(reader.refusal_at(at, "a text as long as its segments"));
        }
        Ok(Self {
            inc,
            text: Text::new(segs),
            marks,
            items: None,
            ahead,
        })
    }

    /// A list chunk [`Self::write`] wrote, of incarnation `inc`.
    pub fn read_list(reader: &mut Reader<'_>, inc: Inc) -> Result<Self, Refusal> {
        let segs = read_segments(reader, inc)?;
        let n = segs.iter().map(|seg| seg.len).sum();
        let items = Items::read(reader, n)?;
        Ok(Self::list(inc, Text::new(segs), items))
    }

    pub fn decode_list(bytes: &[u8], inc: Inc) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let chunk = Self::read_list(&mut reader, inc)?;
        reader.finish()?;
        Ok(chunk)
    }

    pub fn decode(bytes: &[u8], inc: Inc) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let chunk = Self::read(&mut reader, inc)?;
        reader.finish()?;
        Ok(chunk)
    }

    /// Its runs, and its deepest key's levels: what the run bound counts (k4fix.md, fix 2).
    #[must_use]
    pub fn runs(&self) -> (usize, usize) {
        let deep = self
            .text
            .segs
            .iter()
            .map(|seg| super::key::levels(&seg.run))
            .max()
            .unwrap_or(0);
        (self.text.segs.len(), deep)
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unlisted() -> crate::Error {
    crate::Error::mismatch("a list's op on a chunk that holds no items")
}

impl Weighed for Seg {
    fn bytes(&self, prev: Option<&Self>) -> usize {
        let mut out = Bytes::measure();
        run(
            &mut out,
            &self.run,
            prev.map(|prev| &*prev.run),
            1,
            &mut Names::weighed(),
        )
        .map_or_default(|same| {
            match prev.filter(|_| same) {
                Some(prev) => out.i64(self.off - prev.end()),
                None => out.i64(self.off),
            }
            out.count(self.len);
            out.size() + self.text.len()
        })
    }

    fn chars(&self) -> usize {
        self.len
    }
}
