//! The chunk codec (keys.md, wmarkspike.md, build3.md §9):
//!
//! ```text
//! chunk    = writers | segments | marks | text
//! writers  = uv(n) writer*                       -- 17 bytes each, once a chunk
//! segments = uv(n) segment*
//! segment  = uv(shared) uv(more) element* zig(offset) uv(length)
//! marks    = uv(entries) [entry* uv(stretches) stretch*]   -- 0: no marks, 1 B
//! text     = lp(the chunk's chars)               -- length-prefixed, not the document's tail
//! ```
//!
//! A segment spells only the elements its run does not share with the run before it; a run's
//! incarnation is the chunk's and is not spelled. A place is `uv(0) uv(inc)` for an escape or
//! `uv(position + 1) uv(writer << 1 | deployment)`. Its offset is the gap from the segment before
//! when the run is the same. A span (an insert's place, a delete's or a mark's target) is spelled
//! by the same element codec, its incarnation included and its offset whole, so spans stand in
//! any offset order (spikes-review F12).

use std::rc::Rc;

use rustc_hash::FxHashMap;
use value::{Reader, Refusal, Writer as Bytes};

use crate::id::{Writer, WRITER};

use super::key::{Author, El, Inc, Minter, Run};
use super::marks::Marks;
use super::text::{Seg, Span, Text};

/// The writers one message names, each once, which its runs spell by index.
#[derive(Clone, Debug, Default)]
pub struct Spelling {
    writers: Vec<Writer>,
    index: FxHashMap<Writer, u32>,
}

impl Spelling {
    fn slot(&mut self, writer: Writer) -> u32 {
        if let Some(slot) = self.index.get(&writer) {
            return *slot;
        }
        let slot = u32::try_from(self.writers.len()).unwrap_or(u32::MAX);
        self.writers.push(writer);
        self.index.insert(writer, slot);
        slot
    }

    pub fn writers(&self, out: &mut Bytes) {
        out.count(self.writers.len());
        for writer in &self.writers {
            out.raw(&writer.0);
        }
    }

    pub fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        let n = reader.count()?;
        let mut writers = Vec::with_capacity(n);
        for _ in 0..n {
            let mut bytes = [0u8; WRITER];
            bytes.copy_from_slice(reader.take(WRITER)?);
            writers.push(Writer(bytes));
        }
        Ok(Self {
            writers,
            index: FxHashMap::default(),
        })
    }

    fn element(&mut self, out: &mut Bytes, element: &El) {
        match element {
            El::Inc(inc) => out.u32(*inc),
            El::Off(off) => out.i64(*off),
            El::Escape(inc) => {
                out.u32(0);
                out.u32(*inc);
            }
            El::At(position, author) => {
                out.u32(position.saturating_add(1));
                let slot = self.slot(author.writer);
                let deployed = u32::from(author.minter == Minter::Deployment);
                out.u32(slot << 1 | deployed);
            }
        }
    }

    fn read_element(&self, reader: &mut Reader<'_>, index: usize) -> Result<El, Refusal> {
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
                let writer = usize::try_from(slot >> 1)
                    .ok()
                    .and_then(|slot| self.writers.get(slot))
                    .ok_or_else(|| reader.refusal_at(at, "a writer the message names"))?;
                let minter = if slot & 1 == 1 {
                    Minter::Deployment
                } else {
                    Minter::Device
                };
                Ok(El::At(
                    place - 1,
                    Author {
                        writer: *writer,
                        minter,
                    },
                ))
            }
        }
    }

    /// A run against the one before it, from element `from`.
    fn run(&mut self, out: &mut Bytes, run: &[El], prev: Option<&[El]>, from: usize) -> bool {
        let tail = run.get(from..).unwrap_or_default();
        let before = prev.and_then(|prev| prev.get(from..)).unwrap_or_default();
        let shared = tail.iter().zip(before).take_while(|(a, b)| a == b).count();
        out.count(shared);
        out.count(tail.len() - shared);
        for element in tail.iter().skip(shared) {
            self.element(out, element);
        }
        prev.is_some() && shared == before.len() && shared == tail.len()
    }

    fn read_run(
        &self,
        reader: &mut Reader<'_>,
        prev: Option<&Run>,
        head: &[El],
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
            let element = self.read_element(reader, run.len())?;
            run.push(element);
        }
        Ok((Rc::from(run), false))
    }

    /// A chunk's or a map's segments, its incarnation not spelled.
    pub fn segments(&mut self, segs: &[Seg]) -> Vec<u8> {
        let mut out = Bytes::new();
        out.count(segs.len());
        let mut prev: Option<&Seg> = None;
        for seg in segs {
            let same = self.run(&mut out, &seg.run, prev.map(|prev| &*prev.run), 1);
            match prev.filter(|_| same) {
                Some(prev) => out.i64(seg.off - prev.end()),
                None => out.i64(seg.off),
            }
            out.count(seg.len);
            prev = Some(seg);
        }
        out.finish()
    }

    /// Segments [`Self::segments`] wrote, their text empty.
    pub fn read_segments(
        &mut self,
        reader: &mut Reader<'_>,
        inc: Inc,
    ) -> Result<Vec<Seg>, Refusal> {
        let n = reader.count()?;
        let head = [El::Inc(inc)];
        let mut segs: Vec<Seg> = Vec::with_capacity(n);
        for _ in 0..n {
            let prev = segs.last();
            let (run, same) = self.read_run(reader, prev.map(|prev| &prev.run), &head)?;
            let raw = reader.i64()?;
            let off = match prev.filter(|_| same) {
                Some(prev) => prev.end() + raw,
                None => raw,
            };
            let len = reader.count()?;
            segs.push(Seg {
                run,
                off,
                len,
                text: String::new(),
            });
        }
        Ok(segs)
    }

    pub fn spans(&mut self, out: &mut Bytes, spans: &[Span]) {
        out.count(spans.len());
        let mut prev: Option<&Span> = None;
        for span in spans {
            self.run(out, &span.run, prev.map(|prev| &*prev.run), 0);
            out.i64(span.off);
            out.count(span.len);
            prev = Some(span);
        }
    }

    pub fn read_spans(&self, reader: &mut Reader<'_>) -> Result<Vec<Span>, Refusal> {
        let n = reader.count()?;
        let mut spans: Vec<Span> = Vec::with_capacity(n);
        for _ in 0..n {
            let (run, _) = self.read_run(reader, spans.last().map(|prev| &prev.run), &[])?;
            spans.push(Span {
                run,
                off: reader.i64()?,
                len: reader.count()?,
            });
        }
        Ok(spans)
    }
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

    /// Its bytes; a mark section that names a char it does not hold is refused.
    pub fn write(&self, out: &mut Bytes) -> Result<(), crate::Error> {
        let mut spelling = Spelling::default();
        let body = spelling.segments(&self.text.segs);
        spelling.writers(out);
        out.raw(&body);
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
        let mut spelling = Spelling::read(reader)?;
        let mut segs = spelling.read_segments(reader, inc)?;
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
