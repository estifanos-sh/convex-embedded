//! A text's live chars as segments in key order: a segment is a run, the offset of its first char
//! and the chars at consecutive offsets after it. There are no tombstones: an insert of a key
//! already held and a delete of a key not held are no work (hybrid.md).

use std::cmp::Ordering;
use std::ops::Deref;
use std::rc::Rc;

use crate::error::Error;

use super::key::{El, Key, Part, Run, within};
use super::pages::Pages;
use super::router::Router;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Seg {
    pub run: Run,
    pub off: i64,
    /// Its chars, as scalars.
    pub len: usize,
    pub text: Chars,
}

/// A segment's chars: a byte range of a text the segments of one read share, or of its own once
/// it changes, so a page copy copies a pointer a segment, never its chars, and a cut copies
/// neither side. None is held for no chars.
#[derive(Clone, Debug, Default)]
pub struct Chars {
    #[expect(
        clippy::rc_buffer,
        reason = "a segment's own chars grow in place, which a shared str cannot"
    )]
    text: Option<Rc<String>>,
    from: usize,
    to: usize,
}

impl Deref for Chars {
    type Target = str;

    fn deref(&self) -> &str {
        self.text
            .as_deref()
            .and_then(|text| text.get(self.from..self.to))
            .unwrap_or_default()
    }
}

impl PartialEq for Chars {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl Eq for Chars {}

impl From<String> for Chars {
    fn from(text: String) -> Self {
        if text.is_empty() {
            return Self::default();
        }
        Self {
            to: text.len(),
            text: Some(Rc::new(text)),
            from: 0,
        }
    }
}

impl From<&str> for Chars {
    fn from(text: &str) -> Self {
        Self::from(text.to_owned())
    }
}

impl std::fmt::Display for Chars {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(self)
    }
}

impl Chars {
    /// Bytes `from..to` of `text`, shared with it.
    #[must_use]
    pub fn shared(text: &Rc<String>, from: usize, to: usize) -> Self {
        if from >= to {
            return Self::default();
        }
        Self {
            text: Some(Rc::clone(text)),
            from,
            to,
        }
    }

    /// Bytes `from..to` of it, sharing its text.
    pub(crate) fn slice(&self, from: usize, to: usize) -> Self {
        match &self.text {
            Some(text) => Self::shared(text, self.from + from, self.from + to.min(self.len())),
            None => Self::default(),
        }
    }

    /// Its own chars, with room for `more` bytes: copied once where it is a range of a text
    /// another holds.
    fn own(&mut self, more: usize) -> &mut String {
        let whole = self.from == 0
            && self
                .text
                .as_mut()
                .is_some_and(|text| text.len() == self.to && Rc::get_mut(text).is_some());
        if !whole {
            let mut copy = String::with_capacity(self.len() + more);
            copy.push_str(self);
            self.from = 0;
            self.to = copy.len();
            self.text = Some(Rc::new(copy));
        }
        Rc::make_mut(self.text.get_or_insert_default())
    }

    pub fn push_str(&mut self, text: &str) {
        let own = self.own(text.len());
        own.push_str(text);
        let len = own.len();
        self.to = len;
    }

    pub fn insert_str(&mut self, at: usize, text: &str) {
        let own = self.own(text.len());
        own.insert_str(at, text);
        let len = own.len();
        self.to = len;
    }
}

/// `len` chars of a run from `off`, named and not held: a delete's or a mark's target, an
/// insert's place.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Span {
    pub run: Run,
    pub off: i64,
    pub len: usize,
}

/// Held chars of a span: `len` chars from scalar `from` of segment `index`, which stand at char
/// `at` of the text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Piece {
    pub index: usize,
    pub from: usize,
    pub len: usize,
    pub at: usize,
}

/// The chars a span names that a text holds, in order, and the segments the walk read.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Held {
    pub pieces: Pieces,
    pub walked: usize,
}

/// A held span's pieces: one, as a span inside one segment has, held in place, so the span an
/// op names takes no allocation to look up; more in a vector of their own.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Pieces {
    Few(Option<Piece>),
    Many(Vec<Piece>),
}

impl Default for Pieces {
    fn default() -> Self {
        Self::Few(None)
    }
}

impl Pieces {
    pub fn push(&mut self, piece: Piece) {
        match self {
            Self::Few(few @ None) => *few = Some(piece),
            Self::Few(Some(first)) => {
                let mut many = Vec::with_capacity(4);
                many.extend([*first, piece]);
                *self = Self::Many(many);
            }
            Self::Many(many) => many.push(piece),
        }
    }
}

impl std::ops::Deref for Pieces {
    type Target = [Piece];

    fn deref(&self) -> &[Piece] {
        match self {
            Self::Few(few) => few.as_slice(),
            Self::Many(many) => many,
        }
    }
}

impl Seg {
    #[must_use]
    pub fn new(run: Run, off: i64, text: String) -> Self {
        Self {
            len: text.chars().count(),
            run,
            off,
            text: Chars::from(text),
        }
    }

    #[must_use]
    pub fn key(&self) -> Key<'_> {
        Key::char(&self.run, self.off)
    }

    #[must_use]
    pub fn end(&self) -> i64 {
        self.off + count(self.len)
    }

    /// Its chars from scalar `from` to `to`, as their own segment.
    #[must_use]
    pub fn part(&self, from: usize, to: usize) -> Self {
        let (a, b) = (byte(&self.text, from), byte(&self.text, to));
        Self {
            run: Run::clone(&self.run),
            off: self.off + count(from),
            len: to - from,
            text: self.text.slice(a, b),
        }
    }

    /// How many of its chars sort before `key`.
    pub fn below(&self, router: &Router, key: &Key<'_>) -> Result<usize, Error> {
        if !within(key, &self.run) {
            let before = router.cmp(&self.key(), key)? == Ordering::Less;
            return Ok(if before { self.len } else { 0 });
        }
        let Some(Part::Off(x)) = key.at(self.run.len()).as_ref().map(El::part) else {
            return Ok(0);
        };
        let most = if key.len() > self.run.len() + 1 {
            x
        } else {
            x - 1
        };
        Ok(usize::try_from((most - self.off + 1).clamp(0, count(self.len))).unwrap_or(0))
    }
}

#[must_use]
pub fn count(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// The byte at which scalar `at` of `text` starts.
#[must_use]
pub fn byte(text: &str, at: usize) -> usize {
    text.char_indices()
        .nth(at)
        .map_or(text.len(), |(index, _)| index)
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Text {
    pub segs: Pages<Seg>,
}

impl Text {
    #[must_use]
    pub fn new(segs: Vec<Seg>) -> Self {
        Self {
            segs: Pages::from(segs),
        }
    }

    #[must_use]
    pub fn chars(&self) -> usize {
        self.segs.chars()
    }

    #[must_use]
    pub fn render(&self) -> String {
        let mut out = String::new();
        for seg in &self.segs {
            out.push_str(&seg.text);
        }
        out
    }

    /// The first segment that starts after `key`.
    pub fn upper(&self, router: &Router, key: &Key<'_>) -> Result<usize, Error> {
        let (mut lo, mut hi) = (0, self.segs.len());
        while lo < hi {
            let mid = usize::midpoint(lo, hi);
            let Some(seg) = self.segs.get(mid) else {
                break;
            };
            if router.cmp(&seg.key(), key)? == Ordering::Greater {
                hi = mid;
            } else {
                lo = mid + 1;
            }
        }
        Ok(lo)
    }

    /// How many of an insert's chars sort before the first segment held that sorts inside it, all
    /// of them when none does. A row hanging under one of its chars may fold before it, as a
    /// session's return allows (docs/spec/sync/peers.yaml, Ahead), and the insert placed whole in
    /// front of that row would leave the segments out of key order; it is placed in the parts
    /// this cuts.
    pub fn cut(&self, router: &Router, ins: &Seg) -> Result<usize, Error> {
        if ins.len < 2 {
            return Ok(ins.len);
        }
        let at = self.upper(router, &ins.key())?;
        let Some(next) = self.segs.get(at) else {
            return Ok(ins.len);
        };
        let cut = ins.below(router, &next.key())?;
        Ok(if cut == 0 { ins.len } else { cut })
    }

    /// Places an insert at its key, joining a segment of its run it continues; a key held already
    /// is left as it is. Answers the char at which its chars now stand, or none when it held them.
    pub fn place(&mut self, router: &Router, ins: Seg) -> Result<Option<usize>, Error> {
        let n = ins.len;
        let at = self.upper(router, &ins.key())?;
        let before = self.before(at);
        if let Some(prev) = at.checked_sub(1).and_then(|index| self.segs.get(index)) {
            let same = prev.run == ins.run;
            let start = before - prev.len;
            if same && ins.off >= prev.off && ins.off < prev.end() {
                return Ok(None);
            }
            if same && prev.end() == ins.off {
                self.segs.update(at - 1, |prev| {
                    prev.text.push_str(&ins.text);
                    prev.len += n;
                });
                return Ok(Some(before));
            }
            let cut = prev.below(router, &ins.key())?;
            if cut < prev.len {
                let rest = prev.part(cut, prev.len);
                let kept = prev.part(0, cut);
                self.segs.splice(at - 1..at, [kept, ins, rest]);
                return Ok(Some(start + cut));
            }
        }
        if let Some(next) = self.segs.get(at)
            && next.run == ins.run
            && ins.off + count(n) == next.off
        {
            self.segs.update(at, |next| {
                next.off = ins.off;
                next.text.insert_str(0, &ins.text);
                next.len += n;
            });
            return Ok(Some(before));
        }
        self.segs.insert(at, ins);
        Ok(Some(before))
    }

    /// The chars of the segments before segment `index`.
    fn before(&self, index: usize) -> usize {
        self.segs.chars_before(index)
    }

    /// Drops the chars of a span it holds; a key it does not hold is no work. Answers what it
    /// dropped, where the chars stood before it dropped them.
    pub fn strike(&mut self, router: &Router, span: &Span) -> Result<Held, Error> {
        let held = self.held(router, span)?;
        self.remove(&held);
        Ok(held)
    }

    /// Drops the chars [`Self::held`] found: each piece's segment replaced by what stands of it
    /// either side, the last piece first, so the segments before it keep their indexes.
    pub fn remove(&mut self, held: &Held) {
        for piece in held.pieces.iter().rev() {
            let Some(seg) = self.segs.get(piece.index) else {
                continue;
            };
            let end = piece.from + piece.len;
            let before = (piece.from > 0).then(|| seg.part(0, piece.from));
            let after = (end < seg.len).then(|| seg.part(end, seg.len));
            self.segs.splice(
                piece.index..piece.index + 1,
                before.into_iter().chain(after),
            );
        }
    }

    /// The offsets of `span` that no piece of `held`, its chars this text holds, names.
    #[must_use]
    pub fn gaps(&self, span: &Span, held: &Held) -> Vec<(i64, i64)> {
        let end = span.off.saturating_add(count(span.len));
        let mut gaps = Vec::new();
        let mut from = span.off;
        for piece in held.pieces.iter() {
            let Some(seg) = self.segs.get(piece.index) else {
                continue;
            };
            let at = seg.off + count(piece.from);
            if from < at {
                gaps.push((from, at));
            }
            from = at + count(piece.len);
        }
        if from < end {
            gaps.push((from, end));
        }
        gaps
    }

    /// The chars of a span it holds. It walks the segments from the span's first key to its end,
    /// so its cost is the chars held between them, never the span's length.
    pub fn held(&self, router: &Router, span: &Span) -> Result<Held, Error> {
        let end = span.off.saturating_add(count(span.len));
        let stop = Key::char(&span.run, end);
        let mut index = self.upper(router, &Key::char(&span.run, span.off))?;
        if let Some(prev) = index.checked_sub(1).and_then(|at| self.segs.get(at))
            && prev.run == span.run
            && span.off < prev.end()
        {
            index -= 1;
        }
        let mut at = self.before(index);
        let mut held = Held::default();
        while let Some(seg) = self.segs.get(index) {
            if router.cmp(&seg.key(), &stop)? != Ordering::Less {
                break;
            }
            held.walked += 1;
            if seg.run == span.run {
                let (lo, hi) = (seg.off.max(span.off), seg.end().min(end));
                if lo < hi {
                    let from = usize::try_from(lo - seg.off).unwrap_or(0);
                    held.pieces.push(Piece {
                        index,
                        from,
                        len: usize::try_from(hi - lo).unwrap_or(0),
                        at: at + from,
                    });
                }
            }
            at += seg.len;
            index += 1;
        }
        Ok(held)
    }

    /// The char at visible position `index`, as a span of one.
    #[must_use]
    pub fn at(&self, index: usize) -> Option<Span> {
        let mut rest = index;
        for seg in &self.segs {
            if rest < seg.len {
                return Some(Span {
                    run: Run::clone(&seg.run),
                    off: seg.off + count(rest),
                    len: 1,
                });
            }
            rest -= seg.len;
        }
        None
    }

    /// The chars at visible positions `from` to `to`, a span for each segment they cross.
    #[must_use]
    pub fn spans(&self, from: usize, to: usize) -> Vec<Span> {
        let mut out = Vec::new();
        let mut start = 0;
        for seg in &self.segs {
            let end = start + seg.len;
            let (lo, hi) = (from.max(start), to.min(end));
            if lo < hi {
                out.push(Span {
                    run: Run::clone(&seg.run),
                    off: seg.off + count(lo - start),
                    len: hi - lo,
                });
            }
            if end >= to {
                break;
            }
            start = end;
        }
        out
    }

    /// How many chars sort before `key`.
    pub fn position(&self, router: &Router, key: &Key<'_>) -> Result<usize, Error> {
        let mut n = 0;
        for seg in &self.segs {
            n += seg.below(router, key)?;
        }
        Ok(n)
    }
}
