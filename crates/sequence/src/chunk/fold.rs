//! The fold, view and diff of a container of any kind, over its chunks (build2.md §6, build3.md
//! §8). A fold step reads chunks through a [`Chunks`] reader, so a kind whose op reaches past its
//! own chunk (a mark across chunks, a list move, a tree's ancestor walk) reads them the same way,
//! each read counted against the slice. Text and rich text (`Content::Marks`, text with its
//! marks) are built here; every other kind refuses, so nothing passes as folded that was not.

use rustc_hash::{FxHashMap, FxHashSet};

use crate::error::Error;

use super::codec::Chunk;
use super::key::{resolve, El, Inc, Key};
use super::map::{Map, Maps, Moved};
use super::marks::{Marks, Stretch};
use super::mint::{mint, Minted};
use super::op::Op;
use super::router::{Entry, Router};
use super::text::{count, Seg, Span, Text};

/// The kinds a container holds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Content {
    Text,
    Marks,
    List,
    Tree,
    Keyed,
}

#[cold]
#[inline(never)]
fn unbuilt(content: Content) -> Error {
    Error::invalid(format!("the chunk fold does not fold {content:?} yet"))
}

#[cold]
#[inline(never)]
fn unmarked() -> Error {
    Error::invalid("a mark on a container that holds no marks")
}

/// What a fold reads a container's chunks through.
pub trait Chunks {
    fn read(&mut self, inc: Inc) -> Result<Chunk, Error>;
}

/// Where a fold writes a chunk again as new incarnations: past `bytes` or `chars` in two, past
/// `runs` runs or levels in one (docs/spec/fields/log.yaml, Paged; k4fix.md, fix 2).
#[derive(Clone, Copy, Debug)]
pub struct Bound {
    pub bytes: usize,
    pub chars: usize,
    pub runs: usize,
}

impl Bound {
    /// docs/spec/fields/log.yaml, Paged
    pub const RUNS: usize = 256;
}

/// What a fold wrote: the chunks it touched as they now stand, the maps its re-keys made, and the
/// router after them.
#[derive(Debug)]
pub struct Folded {
    pub router: Router,
    pub chunks: Vec<Chunk>,
    pub maps: Vec<Map>,
    /// The chunks it read and the maps its translations went through.
    pub reads: usize,
    pub translated: usize,
    /// Re-keys whose chunk passed the bound by its deepest key's levels alone.
    pub by_levels: usize,
    /// The segments its deletes and marks walked.
    pub walked: usize,
}

pub struct Fold<'a> {
    content: Content,
    router: Router,
    maps: &'a Maps,
    reader: &'a mut dyn Chunks,
    held: FxHashMap<Inc, Chunk>,
    touched: Vec<Inc>,
    translated: FxHashSet<Inc>,
    reads: usize,
    walked: usize,
}

impl<'a> Fold<'a> {
    pub fn new(
        content: Content,
        router: Router,
        maps: &'a Maps,
        reader: &'a mut dyn Chunks,
    ) -> Self {
        Self {
            content,
            router,
            maps,
            reader,
            held: FxHashMap::default(),
            touched: Vec::new(),
            translated: FxHashSet::default(),
            reads: 0,
            walked: 0,
        }
    }

    #[must_use]
    pub const fn router(&self) -> &Router {
        &self.router
    }

    /// A chunk of the container, read once a fold.
    pub fn chunk(&mut self, inc: Inc) -> Result<&mut Chunk, Error> {
        self.load(inc)?;
        self.held
            .get_mut(&inc)
            .ok_or_else(|| Error::mismatch("a chunk the fold read"))
    }

    fn load(&mut self, inc: Inc) -> Result<(), Error> {
        if !self.held.contains_key(&inc) {
            self.router.rank(inc)?;
            let chunk = self.reader.read(inc)?;
            self.reads += 1;
            self.held.insert(inc, chunk);
            self.touched.push(inc);
        }
        Ok(())
    }

    fn held(&mut self, run: &[El]) -> Result<&mut Chunk, Error> {
        let inc = inc_of(run)?;
        self.load(inc)?;
        self.held
            .get_mut(&inc)
            .ok_or_else(|| Error::mismatch("a chunk the fold read"))
    }

    /// A span of a record by the writer of index `own`, in the keys of the standing
    /// incarnations.
    pub fn current(&mut self, span: &Span, own: u32) -> Result<Vec<Span>, Error> {
        let span = Span {
            run: resolve(&span.run, own),
            off: span.off,
            len: span.len,
        };
        self.maps.current(&span, u32::MAX, &mut self.translated)
    }

    /// One op of a record by the writer of index `own`, in commit order.
    pub fn step(&mut self, op: &Op, own: u32) -> Result<(), Error> {
        if !matches!(self.content, Content::Text | Content::Marks) {
            return Err(unbuilt(self.content));
        }
        match op {
            Op::Insert { spans, text } => {
                let mut rest = text.as_str();
                for span in spans {
                    let cut = super::text::byte(rest, span.len);
                    let (head, tail) = rest.split_at(cut);
                    rest = tail;
                    let mut from = head;
                    for piece in self.current(span, own)? {
                        let cut = super::text::byte(from, piece.len);
                        let (part, after) = from.split_at(cut);
                        from = after;
                        self.held(&piece.run)?;
                        let chunk = self.held.get_mut(&inc_of(&piece.run)?);
                        let seg = Seg::new(piece.run, piece.off, part.to_owned());
                        if let Some(chunk) = chunk {
                            chunk.place(&self.router, seg)?;
                        }
                    }
                }
                Ok(())
            }
            Op::Delete { spans } => {
                for span in spans {
                    for piece in self.current(span, own)? {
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
                for span in spans {
                    for piece in self.current(span, own)? {
                        self.held(&piece.run)?;
                        if let Some(chunk) = self.held.get_mut(&inc_of(&piece.run)?) {
                            self.walked +=
                                chunk.paint(&self.router, &piece, key, value.as_ref())?;
                        }
                    }
                }
                Ok(())
            }
        }
    }

    /// Writes every chunk the fold touched, re-keying one past `bound`; new incarnations count
    /// from `next`, and the maps are made at `version`.
    pub fn finish(mut self, bound: &Bound, next: &mut Inc, version: u32) -> Result<Folded, Error> {
        let mut queue = std::mem::take(&mut self.touched);
        let mut chunks = Vec::new();
        let mut maps = Vec::new();
        let mut by_levels = 0;
        while let Some(inc) = queue.pop() {
            let Some(chunk) = self.held.remove(&inc) else {
                continue;
            };
            let bytes = chunk.encode()?.len();
            let chars = chunk.text.chars();
            let (runs, deep) = chunk.runs();
            let over = bytes > bound.bytes || chars > bound.chars;
            let flat = chunk.text.segs.len() <= 1
                && chunk
                    .text
                    .segs
                    .first()
                    .is_none_or(|seg| seg.run.len() == 1 && seg.off == 0);
            let parts = if over && chars >= 2 {
                2
            } else {
                usize::from((over || runs > bound.runs || deep > bound.runs) && !flat)
            };
            if parts == 0 {
                let entry = self.router.entry(inc)?;
                entry.version = version;
                entry.chars = u32::try_from(chars).unwrap_or(u32::MAX);
                chunks.push(chunk);
                continue;
            }
            if !over && runs <= bound.runs {
                by_levels += 1;
            }
            let (made, map) = rekey(&chunk, parts, next, version)?;
            let entries: Vec<Entry> = made
                .iter()
                .map(|made| Entry {
                    inc: made.inc,
                    version,
                    chars: u32::try_from(made.text.chars()).unwrap_or(u32::MAX),
                })
                .collect();
            self.router.seat(inc, &entries)?;
            maps.push(map);
            for made in made {
                queue.push(made.inc);
                self.held.insert(made.inc, made);
            }
        }
        Ok(Folded {
            router: self.router,
            chunks,
            maps,
            reads: self.reads,
            translated: self.translated.len(),
            by_levels,
            walked: self.walked,
        })
    }
}

fn inc_of(run: &[El]) -> Result<Inc, Error> {
    match run.first() {
        Some(El::Inc(inc)) => Ok(*inc),
        _ => Err(Error::invalid("a key with no incarnation")),
    }
}

/// A chunk written again as `parts` runs of new incarnations, offsets 0 to n - 1 each, and the map
/// of its old keys. Its marks are positional, so a one-part re-key keeps them as they are and a
/// two-part one cuts them where the text is cut.
fn rekey(
    chunk: &Chunk,
    parts: usize,
    next: &mut Inc,
    version: u32,
) -> Result<(Vec<Chunk>, Map), Error> {
    let total = chunk.text.chars();
    let cut = if parts == 2 { total / 2 } else { total };
    let mut incs = Vec::with_capacity(parts);
    for _ in 0..parts {
        *next += 1;
        incs.push(*next);
    }
    let mut texts = vec![String::new(); parts];
    let mut entries = Vec::new();
    let mut done = 0usize;
    for seg in &chunk.text.segs {
        let mut from = 0;
        while from < seg.len {
            let part = usize::from(done >= cut);
            let n = if part == 0 {
                (seg.len - from).min(cut - done)
            } else {
                seg.len - from
            };
            let inc = *incs
                .get(part)
                .ok_or_else(|| Error::mismatch("a re-key's part"))?;
            entries.push(Moved {
                run: super::key::Run::clone(&seg.run),
                off: seg.off + count(from),
                len: n,
                inc,
                to: count(if part == 0 { done } else { done - cut }),
            });
            let piece = seg.part(from, from + n);
            if let Some(text) = texts.get_mut(part) {
                text.push_str(&piece.text);
            }
            from += n;
            done += n;
        }
    }
    let mut made = Vec::with_capacity(parts);
    for (index, (inc, text)) in incs.iter().zip(texts).enumerate() {
        let run: super::key::Run = std::rc::Rc::from([El::Inc(*inc)].as_slice());
        let segs = if text.is_empty() {
            Vec::new()
        } else {
            vec![Seg::new(run, 0, text)]
        };
        let lo = if index == 0 { 0 } else { cut };
        let hi = if index == 0 { cut } else { total };
        made.push(Chunk {
            inc: *inc,
            text: Text::new(segs),
            marks: slice(&chunk.marks, lo, hi),
        });
    }
    Ok((
        made,
        Map {
            inc: chunk.inc,
            at: version,
            entries,
        },
    ))
}

fn slice(marks: &Marks, lo: usize, hi: usize) -> Marks {
    let (lo, hi) = (
        u32::try_from(lo).unwrap_or(u32::MAX),
        u32::try_from(hi).unwrap_or(u32::MAX),
    );
    let mut out = Vec::new();
    for stretch in &marks.stretches {
        let start = stretch.start.max(lo);
        let end = stretch.start.saturating_add(stretch.len).min(hi);
        if start < end {
            out.push(Stretch {
                start: start - lo,
                len: end - start,
                key: stretch.key.clone(),
                value: stretch.value.clone(),
            });
        }
    }
    Marks::new(out)
}

/// A container's value, from its chunks in router order.
pub fn render(content: Content, chunks: &[&Chunk]) -> Result<String, Error> {
    if content != Content::Text {
        return Err(unbuilt(content));
    }
    let mut out = String::new();
    for chunk in chunks {
        out.push_str(&chunk.text.render());
    }
    Ok(out)
}

/// The ops that take `view` to `written`, minted under `author`'s `counter`: the chars between
/// their common prefix and suffix deleted, and `written`'s middle inserted between the two.
pub fn diff(
    content: Content,
    view: &Text,
    written: &str,
    author: super::key::Author,
    counter: &mut i64,
    router: &Router,
) -> Result<Vec<Op>, Error> {
    if content != Content::Text {
        return Err(unbuilt(content));
    }
    let old: Vec<char> = view.render().chars().collect();
    let new: Vec<char> = written.chars().collect();
    let prefix = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let suffix = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take(old.len().min(new.len()) - prefix)
        .take_while(|(a, b)| a == b)
        .count();
    let mut ops = Vec::new();
    let spans = view.spans(prefix, old.len() - suffix);
    if !spans.is_empty() {
        ops.push(Op::Delete { spans });
    }
    let middle: String = new
        .get(prefix..new.len() - suffix)
        .unwrap_or_default()
        .iter()
        .collect();
    if !middle.is_empty() {
        let left = prefix.checked_sub(1).and_then(|index| view.at(index));
        let right = view.at(old.len() - suffix);
        let left_key = left.as_ref().map(|span| Key::char(&span.run, span.off));
        let right_key = right.as_ref().map(|span| Key::char(&span.run, span.off));
        let len = middle.chars().count();
        let Minted { run, off } = mint(
            left_key.as_ref(),
            right_key.as_ref(),
            len,
            author,
            counter,
            router,
        )?;
        ops.push(Op::Insert {
            spans: vec![Span { run, off, len }],
            text: middle,
        });
    }
    Ok(ops)
}
