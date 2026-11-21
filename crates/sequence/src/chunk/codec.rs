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
//! `uv(position + 1) uv(writer << 1 | deployment)`, its writer the place of a name (`key::Who`)
//! below the call's table's length and the index in the field's dictionary past it
//! (`writers.rs`). A call's table holds one place, its own writer, so a record spells `0` for it
//! and an index plus one, as a chunk does, which names no writer by name. Its offset is the
//! gap from the segment before when the run is the same. A span (an insert's place, a delete's or a
//! mark's target) is spelled by the same element codec, its incarnation included and its offset
//! whole, so spans stand in any offset order (spikes-review F12).

use std::rc::Rc;

use value::{Reader, Refusal, Value, Writer as Bytes};

use super::items::{Item, Items};
use super::key::{Author, El, Inc, Minter, Run, Who};
use super::marks::Marks;
use super::pages::Weighed;
use super::router::Router;
use super::text::{Seg, Span, Text};

fn element(out: &mut Bytes, element: &El, names: Names) -> Result<(), crate::Error> {
    match element {
        El::Inc(inc) => out.u32(*inc),
        El::Off(off) => out.i64(*off),
        El::Escape(inc) => {
            out.u32(0);
            out.u32(*inc);
        }
        El::At(position, author) => {
            out.u32(position.saturating_add(1));
            slot(out, author, names)?;
        }
    }
    Ok(())
}

/// An author as a place spells it: `writer << 1 | deployment`, its writer the place of a name
/// below the table `names` holds and an index past it. A name the table does not hold is refused,
/// for its place would read back as an index.
pub(super) fn slot(out: &mut Bytes, author: &Author, names: Names) -> Result<(), crate::Error> {
    let writer = match author.who {
        Who::Named(place) if place < names.names() => place,
        Who::Named(place) => return Err(unspelled(place)),
        Who::Index(index) => index.saturating_add(names.past()),
    };
    let deployed = u32::from(author.minter == Minter::Deployment);
    out.u32(writer << 1 | deployed);
    Ok(())
}

pub(super) fn read_slot(reader: &mut Reader<'_>, names: Names) -> Result<Author, Refusal> {
    let at = reader.at();
    let slot = reader.u32()?;
    let writer = slot >> 1;
    let who = if writer < names.names() {
        Who::Named(writer)
    } else {
        match writer.checked_sub(names.past()) {
            Some(index) => Who::Index(index),
            None => return Err(reader.refusal_at(at, "a writer the field's dictionary indexes")),
        }
    };
    let minter = if slot & 1 == 1 {
        Minter::Deployment
    } else {
        Minter::Device
    };
    Ok(Author { who, minter })
}

/// How a run names its writers: a record's by name below its call's table of `n` places and by
/// index past them (`Named(n)`, docs/spec/fields/ids.yaml, Named); a chunk's, an index's or a
/// map's by index alone, past one place, as a call of one place spells an index.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Names {
    Named(u32),
    Indexed,
}

impl Names {
    /// The places a name may take.
    const fn names(self) -> u32 {
        match self {
            Self::Named(places) => places,
            Self::Indexed => 0,
        }
    }

    /// What an index is spelled past.
    const fn past(self) -> u32 {
        match self {
            Self::Named(places) => places,
            Self::Indexed => 1,
        }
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

fn read_element(reader: &mut Reader<'_>, index: usize, names: Names) -> Result<El, Refusal> {
    if index == 0 {
        return Ok(El::Inc(reader.u32()?));
    }
    if index % 2 == 1 {
        return Ok(El::Off(reader.i64()?));
    }
    match reader.u32()? {
        0 => Ok(El::Escape(reader.u32()?)),
        place => Ok(El::At(place - 1, read_slot(reader, names)?)),
    }
}

/// A run against the one before it, from element `from`.
pub(super) fn run(
    out: &mut Bytes,
    run: &[El],
    prev: Option<&[El]>,
    from: usize,
    names: Names,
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
    names: Names,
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
    let mut run: Vec<El> = head.to_vec();
    run.extend(before.iter().take(shared).cloned());
    for _ in 0..more {
        let element = read_element(reader, run.len(), names)?;
        run.push(element);
    }
    Ok((Rc::from(run), false))
}

/// A chunk's or a map's segments, its incarnation not spelled.
pub fn segments(out: &mut Bytes, segs: &[Seg]) -> Result<(), crate::Error> {
    segments_as(out, segs.len(), segs.iter(), Names::Indexed)
}

/// `count` segments in order.
fn segments_as<'a>(
    out: &mut Bytes,
    count: usize,
    segs: impl Iterator<Item = &'a Seg>,
    names: Names,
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
    read_segments_as(reader, inc, Names::Indexed)
}

fn read_segments_as(reader: &mut Reader<'_>, inc: Inc, names: Names) -> Result<Vec<Seg>, Refusal> {
    let n = reader.count()?;
    let head = [El::Inc(inc)];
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
            text: String::new(),
        });
    }
    Ok(segs)
}

pub fn spans(out: &mut Bytes, spans: &[Span], names: Names) -> Result<(), crate::Error> {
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

pub fn read_spans(reader: &mut Reader<'_>, names: Names) -> Result<Vec<Span>, Refusal> {
    let n = reader.count()?;
    let mut spans: Vec<Span> = Vec::with_capacity(n);
    for _ in 0..n {
        let (run, _) = read_run(reader, spans.last().map(|prev| &prev.run), &[], names)?;
        spans.push(Span {
            run,
            off: reader.i64()?,
            // A length, not a count of items after it: a final delete's span names chars the
            // message does not carry.
            len: usize::try_from(reader.u32()?).unwrap_or(usize::MAX),
        });
    }
    Ok(spans)
}

/// What takes a list chunk back over one put, take or change of an item: the segments a put or a
/// take replaced, `lo..lo + len` now, as they stood, and the items as they stood. A fold keeps
/// one for each change of a record it may put back whole, so what it keeps is what the record
/// changed, never the chunk it changed it in.
#[derive(Debug)]
pub struct Patch {
    inc: Inc,
    lo: usize,
    len: usize,
    segs: Vec<Seg>,
    items: Was,
}

#[derive(Debug)]
enum Was {
    Put { at: usize, count: usize },
    Taken { at: usize, item: Item },
    Changed { at: usize, item: Item },
}

impl Patch {
    #[must_use]
    pub const fn inc(&self) -> Inc {
        self.inc
    }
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
    /// as it is. Answers whether it placed them; `journal` takes what takes it back.
    pub fn put(
        &mut self,
        router: &Router,
        keys: Seg,
        items: Vec<Item>,
        journal: Option<&mut Vec<Patch>>,
    ) -> Result<bool, crate::Error> {
        self.listed()?;
        let window = match journal {
            Some(_) => {
                let at = self.text.upper(router, &keys.key())?;
                let lo = at.saturating_sub(1);
                let hi = (at + 1).min(self.text.segs.len());
                let segs: Vec<Seg> = self.text.segs.slice(lo..hi);
                Some((lo, segs, self.text.segs.len()))
            }
            None => None,
        };
        let Some(at) = self.text.place(router, keys)? else {
            return Ok(false);
        };
        let count = items.len();
        let list = &mut self.listed()?.list;
        if at > list.len() {
            return Err(crate::Error::mismatch(
                "a chunk's items as many as its keys",
            ));
        }
        list.splice(at..at, items);
        if let (Some(journal), Some((lo, segs, before))) = (journal, window) {
            let len = segs.len() + self.text.segs.len() - before;
            journal.push(Patch {
                inc: self.inc,
                lo,
                len,
                segs,
                items: Was::Put { at, count },
            });
        }
        Ok(true)
    }

    /// The item at `key`, taken out with its key; none when no item stands there. `journal`
    /// takes what takes it back.
    pub fn take(
        &mut self,
        router: &Router,
        key: &Span,
        journal: Option<&mut Vec<Patch>>,
    ) -> Result<Option<Item>, crate::Error> {
        self.listed()?;
        let held = self.text.held(router, key)?;
        let (Some(piece), Some(last)) = (held.pieces.first(), held.pieces.last()) else {
            return Ok(None);
        };
        let (lo, at) = (piece.index, piece.at);
        let window = journal.is_some().then(|| {
            let segs: Vec<Seg> = self.text.segs.slice(lo..last.index + 1);
            (segs, self.text.segs.len())
        });
        if at >= self.listed()?.list.len() {
            return Err(unlisted());
        }
        self.text.remove(&held);
        let item = self.listed()?.list.remove(at).ok_or_else(unlisted)?;
        if let (Some(journal), Some((segs, before))) = (journal, window) {
            let len = segs.len() + self.text.segs.len() - before;
            journal.push(Patch {
                inc: self.inc,
                lo,
                len,
                segs,
                items: Was::Taken {
                    at,
                    item: item.clone(),
                },
            });
        }
        Ok(Some(item))
    }

    /// The item at `key`, if one stands there; `journal` takes it as it stands, for a change of it.
    pub fn item(
        &mut self,
        router: &Router,
        key: &Span,
        journal: Option<&mut Vec<Patch>>,
    ) -> Result<Option<&mut Item>, crate::Error> {
        let held = self.text.held(router, key)?;
        let at = held.pieces.first().map(|piece| piece.at);
        let inc = self.inc;
        let list = &mut self.listed()?.list;
        let Some(at) = at else {
            return Ok(None);
        };
        if let (Some(journal), Some(item)) = (journal, list.get(at)) {
            journal.push(Patch {
                inc,
                lo: 0,
                len: 0,
                segs: Vec::new(),
                items: Was::Changed {
                    at,
                    item: item.clone(),
                },
            });
        }
        Ok(list.get_mut(at))
    }

    /// The chunk as it stood before the change `patch` took back.
    pub fn revert(&mut self, patch: Patch) -> Result<(), crate::Error> {
        let list = &mut self.listed()?.list;
        match patch.items {
            Was::Put { at, count } => {
                if at + count > list.len() {
                    return Err(unlisted());
                }
                list.splice(at..at + count, []);
            }
            Was::Taken { at, item } => {
                if at > list.len() {
                    return Err(unlisted());
                }
                list.insert(at, item);
            }
            Was::Changed { at, item } => {
                *list.get_mut(at).ok_or_else(unlisted)? = item;
            }
        }
        if patch.lo + patch.len > self.text.segs.len() {
            return Err(unlisted());
        }
        self.text
            .segs
            .splice(patch.lo..patch.lo + patch.len, patch.segs);
        Ok(())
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
                    text: String::new(),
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

    /// The chars of a span it holds take `value` under mark `key`, or lose the key when there is
    /// none. Answers the segments its walk read.
    pub fn paint(
        &mut self,
        router: &Router,
        span: &Span,
        key: &str,
        value: Option<&Value>,
    ) -> Result<usize, crate::Error> {
        let held = self.text.held(router, span)?;
        let ranges: Vec<(usize, usize)> = held
            .pieces
            .iter()
            .map(|piece| (piece.at, piece.len))
            .collect();
        self.marks.paint(&ranges, key, value);
        Ok(held.walked)
    }

    /// Its bytes; a mark section that names a char it does not hold is refused.
    pub fn write(&self, out: &mut Bytes) -> Result<(), crate::Error> {
        self.write_spelled(out, Names::Indexed)
    }

    fn write_spelled(&self, out: &mut Bytes, names: Names) -> Result<(), crate::Error> {
        segments_as(out, self.text.segs.len(), self.text.segs.iter(), names)?;
        if let Some(items) = &self.items {
            return items.write(out);
        }
        segments_as(out, self.ahead.segs.len(), self.ahead.segs.iter(), names)?;
        self.marks.write(out, self.text.chars())?;
        out.str(&self.text.render());
        Ok(())
    }

    pub fn encode(&self) -> Result<Vec<u8>, crate::Error> {
        let mut out = Bytes::new();
        self.write(&mut out)?;
        Ok(out.finish())
    }

    /// Its bytes as a device's store keeps them: a key of the device's own writer named by name
    /// before the field gave it an index, as a call's table of one place spells it, every index
    /// spelled as [`Self::encode`] spells it (docs/spec/mutations/scheduler.yaml, Unreplicated).
    pub fn store(&self) -> Result<Vec<u8>, crate::Error> {
        let mut out = Bytes::new();
        self.write_spelled(&mut out, Names::Named(1))?;
        Ok(out.finish())
    }

    /// A chunk [`Self::store`] wrote, of incarnation `inc`.
    pub fn stored(bytes: &[u8], inc: Inc) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let chunk = Self::read_spelled(&mut reader, inc, Names::Named(1))?;
        reader.finish()?;
        Ok(chunk)
    }

    /// A chunk [`Self::write`] wrote, of incarnation `inc`; it reads alone, and what follows it
    /// is the caller's.
    pub fn read(reader: &mut Reader<'_>, inc: Inc) -> Result<Self, Refusal> {
        Self::read_spelled(reader, inc, Names::Indexed)
    }

    fn read_spelled(reader: &mut Reader<'_>, inc: Inc, names: Names) -> Result<Self, Refusal> {
        let mut segs = read_segments_as(reader, inc, names)?;
        let chars: usize = segs.iter().map(|seg| seg.len).sum();
        let ahead = Text::new(read_segments_as(reader, inc, names)?);
        let marks = Marks::read(reader, chars)?;
        let at = reader.at();
        let text = reader.text()?;
        let mut rest = text;
        for seg in &mut segs {
            let cut = super::text::byte(rest, seg.len);
            let (head, tail) = rest.split_at(cut);
            if head.chars().count() != seg.len {
                return Err(reader.refusal_at(at, "a text as long as its segments"));
            }
            head.clone_into(&mut seg.text);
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
            Names::Indexed,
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
}
