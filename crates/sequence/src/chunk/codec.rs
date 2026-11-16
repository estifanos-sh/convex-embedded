//! The chunk codec (keys.md, wmarkspike.md, build3.md §9):
//!
//! ```text
//! chunk    = segments | marks | text
//! segments = uv(n) segment*
//! segment  = uv(shared) uv(more) element* zig(offset) uv(length)
//! marks    = uv(entries) [entry* uv(stretches) stretch*]   -- 0: no marks, 1 B
//! text     = lp(the chunk's chars)               -- length-prefixed, not the document's tail
//! ```
//!
//! A segment spells only the elements its run does not share with the run before it; a run's
//! incarnation is the chunk's and is not spelled. A place is `uv(0) uv(inc)` for an escape or
//! `uv(position + 1) uv(writer << 1 | deployment)`, its writer `0` for `Own` and its index in the
//! field's dictionary plus one otherwise (`writers.rs`); a chunk holds no `Own`. Its offset is the
//! gap from the segment before when the run is the same. A span (an insert's place, a delete's or a
//! mark's target) is spelled by the same element codec, its incarnation included and its offset
//! whole, so spans stand in any offset order (spikes-review F12).

use std::rc::Rc;

use value::{Reader, Refusal, Value, Writer as Bytes};

use super::key::{Author, El, Inc, Minter, Run, Who};
use super::marks::Marks;
use super::router::Router;
use super::text::{Seg, Span, Text};

fn element(out: &mut Bytes, element: &El) {
    match element {
        El::Inc(inc) => out.u32(*inc),
        El::Off(off) => out.i64(*off),
        El::Escape(inc) => {
            out.u32(0);
            out.u32(*inc);
        }
        El::At(position, author) => {
            out.u32(position.saturating_add(1));
            let writer = match author.who {
                Who::Own => 0,
                Who::Index(index) => index.saturating_add(1),
            };
            let deployed = u32::from(author.minter == Minter::Deployment);
            out.u32(writer << 1 | deployed);
        }
    }
}

/// Whether a run may name `Own`: a record's may, a chunk's or a map's may not.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Names {
    Own,
    Indexed,
}

fn read_element(reader: &mut Reader<'_>, index: usize, names: Names) -> Result<El, Refusal> {
    if index == 0 {
        return Ok(El::Inc(reader.u32()?));
    }
    if index % 2 == 1 {
        return Ok(El::Off(reader.i64()?));
    }
    let at = reader.at();
    match reader.u32()? {
        0 => Ok(El::Escape(reader.u32()?)),
        place => {
            let slot = reader.u32()?;
            let who = match slot >> 1 {
                0 if names == Names::Own => Who::Own,
                0 => return Err(reader.refusal_at(at, "a writer the field's dictionary indexes")),
                writer => Who::Index(writer - 1),
            };
            let minter = if slot & 1 == 1 {
                Minter::Deployment
            } else {
                Minter::Device
            };
            Ok(El::At(place - 1, Author { who, minter }))
        }
    }
}

/// A run against the one before it, from element `from`.
fn run(out: &mut Bytes, run: &[El], prev: Option<&[El]>, from: usize) -> bool {
    let tail = run.get(from..).unwrap_or_default();
    let before = prev.and_then(|prev| prev.get(from..)).unwrap_or_default();
    let shared = tail.iter().zip(before).take_while(|(a, b)| a == b).count();
    out.count(shared);
    out.count(tail.len() - shared);
    for each in tail.iter().skip(shared) {
        element(out, each);
    }
    prev.is_some() && shared == before.len() && shared == tail.len()
}

fn read_run(
    reader: &mut Reader<'_>,
    prev: Option<&Run>,
    head: &[El],
    names: Names,
) -> Result<(Run, bool), Refusal> {
    let at = reader.at();
    let shared = reader.count()?;
    let more = reader.count()?;
    let from = head.len();
    let before = prev.map_or(&[][..], |prev| prev.get(from..).unwrap_or_default());
    if shared > before.len() {
        return Err(reader.refusal_at(at, "a run sharing what the one before it holds"));
    }
    if prev.is_some() && more == 0 && shared == before.len() {
        if let Some(prev) = prev {
            return Ok((Run::clone(prev), true));
        }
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
pub fn segments(out: &mut Bytes, segs: &[Seg]) {
    out.count(segs.len());
    let mut prev: Option<&Seg> = None;
    for seg in segs {
        let same = run(out, &seg.run, prev.map(|prev| &*prev.run), 1);
        match prev.filter(|_| same) {
            Some(prev) => out.i64(seg.off - prev.end()),
            None => out.i64(seg.off),
        }
        out.count(seg.len);
        prev = Some(seg);
    }
}

/// Segments [`segments`] wrote, their text empty.
pub fn read_segments(reader: &mut Reader<'_>, inc: Inc) -> Result<Vec<Seg>, Refusal> {
    let n = reader.count()?;
    let head = [El::Inc(inc)];
    let mut segs: Vec<Seg> = Vec::with_capacity(n);
    for _ in 0..n {
        let prev = segs.last();
        let (run, same) = read_run(reader, prev.map(|prev| &prev.run), &head, Names::Indexed)?;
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

pub fn spans(out: &mut Bytes, spans: &[Span]) {
    out.count(spans.len());
    let mut prev: Option<&Span> = None;
    for span in spans {
        run(out, &span.run, prev.map(|prev| &*prev.run), 0);
        out.i64(span.off);
        out.count(span.len);
        prev = Some(span);
    }
}

pub fn read_spans(reader: &mut Reader<'_>) -> Result<Vec<Span>, Refusal> {
    let n = reader.count()?;
    let mut spans: Vec<Span> = Vec::with_capacity(n);
    for _ in 0..n {
        let (run, _) = read_run(reader, spans.last().map(|prev| &prev.run), &[], Names::Own)?;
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

/// One chunk: an incarnation's live text and its marks.
#[derive(Clone, Debug, Default)]
pub struct Chunk {
    pub inc: Inc,
    pub text: Text,
    pub marks: Marks,
}

impl Chunk {
    #[must_use]
    pub fn new(inc: Inc, text: Text) -> Self {
        Self {
            inc,
            text,
            marks: Marks::default(),
        }
    }

    /// Places an insert's chars, unmarked (docs/spec/fields/conflicts.yaml, Marks). Answers
    /// whether it placed them.
    pub fn place(&mut self, router: &Router, ins: Seg) -> Result<bool, crate::Error> {
        let n = ins.len;
        let Some(at) = self.text.place(router, ins)? else {
            return Ok(false);
        };
        self.marks.open(at, n);
        Ok(true)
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
        segments(out, &self.text.segs);
        self.marks.write(out, self.text.chars())?;
        out.str(&self.text.render());
        Ok(())
    }

    pub fn encode(&self) -> Result<Vec<u8>, crate::Error> {
        let mut out = Bytes::new();
        self.write(&mut out)?;
        Ok(out.finish())
    }

    /// A chunk [`Self::write`] wrote, of incarnation `inc`; it reads alone, and what follows it
    /// is the caller's.
    pub fn read(reader: &mut Reader<'_>, inc: Inc) -> Result<Self, Refusal> {
        let mut segs = read_segments(reader, inc)?;
        let chars: usize = segs.iter().map(|seg| seg.len).sum();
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
        })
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
