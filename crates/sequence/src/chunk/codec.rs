//! docs/spec/sync/peers.yaml, Indexed

use std::rc::Rc;

use value::{Reader, Refusal, Writer as Bytes};

use super::Chosen;
use super::items::{Item, Items};
use super::key::{Author, El, Inc, Minter, POSITIONS, Part, Run, Tie, Who};
use super::marks::Marks;
use super::pages::Weighed;
use super::router::Router;
use super::text::{Chars, Seg, Span, Text, count};
use crate::SAFE;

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

/// docs/spec/runtime/limits/fields.yaml, Counter
pub(super) fn read_safe(reader: &mut Reader<'_>) -> Result<i64, Refusal> {
    let at = reader.at();
    let read = reader.i64()?;
    if read.unsigned_abs() > SAFE {
        return Err(reader.refusal_at(at, "an integer within 2^53 - 1"));
    }
    Ok(read)
}

/// docs/spec/fields/ids.yaml, Named
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Spelled {
    Named(u32),
    Indexed,
}

/// docs/spec/sync/peers.yaml, Indexed
#[derive(Debug)]
pub struct Names {
    spelled: Spelled,
    own: Option<Tie>,
    renames: bool,
    ties: Chosen<u64, Tie>,
    weighed: bool,
    run: Vec<El>,
    /// docs/spec/principles.yaml, Cost
    bare: Option<Run>,
}

impl Names {
    #[must_use]
    pub fn indexed() -> Self {
        Self {
            spelled: Spelled::Indexed,
            own: None,
            renames: true,
            ties: Chosen::default(),
            weighed: false,
            run: Vec::new(),
            bare: None,
        }
    }

    #[must_use]
    pub fn named(places: u32, own: Option<Tie>) -> Self {
        Self {
            spelled: Spelled::Named(places),
            own,
            renames: true,
            ties: Chosen::default(),
            weighed: false,
            run: Vec::new(),
            bare: None,
        }
    }

    pub fn reset(&mut self, places: u32, own: Option<Tie>) {
        self.spelled = Spelled::Named(places);
        self.own = own;
        self.renames = true;
        self.ties.clear();
        self.weighed = false;
    }

    #[must_use]
    pub fn framed(places: u32, own: Tie) -> Self {
        Self {
            renames: false,
            ..Self::named(places, Some(own))
        }
    }

    /// docs/spec/mutations/scheduler.yaml, Unreplicated
    #[must_use]
    pub fn stored() -> Self {
        Self {
            spelled: Spelled::Named(1),
            own: None,
            renames: true,
            ties: Chosen::default(),
            weighed: false,
            run: Vec::new(),
            bare: None,
        }
    }

    pub(super) fn weighed() -> Self {
        Self {
            weighed: true,
            ..Self::indexed()
        }
    }

    const fn names(&self) -> u32 {
        match self.spelled {
            Spelled::Named(places) => places,
            Spelled::Indexed => 0,
        }
    }

    const fn past(&self) -> u32 {
        match self.spelled {
            Spelled::Named(places) => places,
            Spelled::Indexed => 1,
        }
    }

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
        return Ok(El::off(read_safe(reader)?));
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
    let mut run = std::mem::take(&mut names.run);
    run.clear();
    run.extend_from_slice(prev.map_or(head, |prev| prev));
    let same = next_run(reader, prev.is_some(), head.len(), names, &mut run)?;
    if let Some(prev) = prev.filter(|_| same) {
        names.run = run;
        return Ok((Run::clone(prev), true));
    }
    let read: Run = match &names.bare {
        Some(bare) if **bare == *run => Run::clone(bare),
        _ => Rc::from(run.as_slice()),
    };
    if read.len() == 1 {
        names.bare = Some(Run::clone(&read));
    }
    names.run = run;
    Ok((read, false))
}

pub(super) fn next_run(
    reader: &mut Reader<'_>,
    follows: bool,
    from: usize,
    names: &mut Names,
    run: &mut Vec<El>,
) -> Result<bool, Refusal> {
    let at = reader.at();
    let shared = usize::try_from(reader.u32()?).unwrap_or(usize::MAX);
    let more = reader.count()?;
    let before = run.len().saturating_sub(from);
    if shared > before {
        return Err(reader.refusal_at(at, "a run sharing what the one before it holds"));
    }
    if follows && more == 0 && shared == before {
        return Ok(true);
    }
    run.truncate(from + shared);
    run.reserve(more);
    for _ in 0..more {
        let element = read_element(reader, run.len(), names)?;
        run.push(element);
    }
    Ok(false)
}

pub fn segments(out: &mut Bytes, segs: &[Seg]) -> Result<(), crate::Error> {
    segments_as(out, segs.len(), segs.iter(), &mut Names::indexed())
}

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

pub fn read_span(
    reader: &mut Reader<'_>,
    prev: Option<&Span>,
    names: &mut Names,
) -> Result<Span, Refusal> {
    let (run, _) = read_run(reader, prev.map(|prev| &prev.run), &[], names)?;
    Ok(Span {
        run,
        off: read_safe(reader)?,
        len: usize::try_from(reader.u32()?).unwrap_or(usize::MAX),
    })
}

#[derive(Clone, Debug, Default)]
pub struct Chunk {
    pub inc: Inc,
    pub text: Text,
    pub marks: Marks,
    pub items: Option<Items>,
    /// docs/spec/sync/peers.yaml, Ahead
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

    /// docs/spec/fields/conflicts.yaml, Marks; docs/spec/sync/peers.yaml, Ahead
    pub fn place(&mut self, router: &Router, ins: Seg) -> Result<Vec<Span>, crate::Error> {
        if self.ahead.segs.is_empty() {
            self.fitted(router, ins)?;
            return Ok(Vec::new());
        }
        let span = Span {
            run: Rc::clone(&ins.run),
            off: ins.off,
            len: ins.len,
        };
        let held = self.ahead.held(router, &span)?;
        if held.pieces.is_empty() {
            self.fitted(router, ins)?;
            return Ok(Vec::new());
        }
        let met = held
            .pieces
            .iter()
            .filter_map(|piece| {
                let seg = self.ahead.segs.get(piece.index)?;
                Some(Span {
                    run: Rc::clone(&span.run),
                    off: seg.off + count(piece.from),
                    len: piece.len,
                })
            })
            .collect();
        let gaps = self.ahead.gaps(&span, &held);
        self.ahead.remove(&held);
        for (lo, hi) in gaps {
            let from = usize::try_from(lo - ins.off).unwrap_or(0);
            let to = usize::try_from(hi - ins.off).unwrap_or(0);
            self.fitted(router, ins.part(from, to))?;
        }
        Ok(met)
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

    pub fn strike(&mut self, router: &Router, span: &Span) -> Result<usize, crate::Error> {
        let held = self.text.strike(router, span)?;
        for piece in held.pieces.iter().rev() {
            self.marks.close(piece.at, piece.len);
        }
        Ok(held.walked)
    }

    /// docs/spec/sync/peers.yaml, Ahead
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

    pub fn paint(
        &mut self,
        router: &Router,
        span: &Span,
        key: &str,
        id: Option<u32>,
    ) -> Result<(usize, usize), crate::Error> {
        let held = self.text.held(router, span)?;
        let ranges: Vec<(usize, usize)> = held
            .pieces
            .iter()
            .map(|piece| (piece.at, piece.len))
            .collect();
        self.marks.paint(&ranges, key, id);
        Ok((held.walked, ranges.iter().map(|(_, len)| len).sum()))
    }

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

    pub fn measured(&self) -> Result<usize, crate::Error> {
        let mut out = Bytes::measure();
        self.write(&mut out)?;
        Ok(out.size())
    }

    /// docs/spec/mutations/scheduler.yaml, Unreplicated
    pub fn store(&self) -> Result<Vec<u8>, crate::Error> {
        let mut out = Bytes::new();
        self.write_spelled(&mut out, &mut Names::stored())?;
        Ok(out.finish())
    }

    pub fn stored(bytes: &[u8], inc: Inc) -> Result<Self, Refusal> {
        Reader::whole(bytes, |reader| {
            Self::read_spelled(reader, inc, &mut Names::stored())
        })
    }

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

    pub fn read_list(reader: &mut Reader<'_>, inc: Inc) -> Result<Self, Refusal> {
        let segs = read_segments(reader, inc)?;
        let n = segs.iter().map(|seg| seg.len).sum();
        let items = Items::read(reader, n)?;
        Ok(Self::list(inc, Text::new(segs), items))
    }

    pub fn decode_list(bytes: &[u8], inc: Inc) -> Result<Self, Refusal> {
        Reader::whole(bytes, |reader| Self::read_list(reader, inc))
    }

    pub fn decode(bytes: &[u8], inc: Inc) -> Result<Self, Refusal> {
        Reader::whole(bytes, |reader| Self::read(reader, inc))
    }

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
