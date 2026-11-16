//! A text's live chars as segments in key order: a segment is a run, the offset of its first char
//! and the chars at consecutive offsets after it. There are no tombstones: an insert of a key
//! already held and a delete of a key not held are no work (hybrid.md).

use std::cmp::Ordering;

use crate::error::Error;

use super::key::{within, El, Key, Run};
use super::router::Router;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Seg {
    pub run: Run,
    pub off: i64,
    /// Its chars, as scalars.
    pub len: usize,
    pub text: String,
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
    pub pieces: Vec<Piece>,
    pub walked: usize,
}

impl Seg {
    #[must_use]
    pub fn new(run: Run, off: i64, text: String) -> Self {
        Self {
            len: text.chars().count(),
            run,
            off,
            text,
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
            text: self.text.get(a..b).unwrap_or_default().to_owned(),
        }
    }

    /// How many of its chars sort before `key`.
    pub fn below(&self, router: &Router, key: &Key<'_>) -> Result<usize, Error> {
        if !within(key, &self.run) {
            let before = router.cmp(&self.key(), key)? == Ordering::Less;
            return Ok(if before { self.len } else { 0 });
        }
        let Some(El::Off(x)) = key.at(self.run.len()) else {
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
    pub segs: Vec<Seg>,
}

impl Text {
    #[must_use]
    pub const fn new(segs: Vec<Seg>) -> Self {
        Self { segs }
    }

    #[must_use]
    pub fn chars(&self) -> usize {
        self.segs.iter().map(|seg| seg.len).sum()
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

    /// Places an insert at its key, joining a segment of its run it continues; a key held already
    /// is left as it is. Answers the char at which its chars now stand, or none when it held them.
    pub fn place(&mut self, router: &Router, ins: Seg) -> Result<Option<usize>, Error> {
        let n = ins.len;
        let at = self.upper(router, &ins.key())?;
        let before = self.before(at);
        if let Some(prev) = at.checked_sub(1).and_then(|index| self.segs.get_mut(index)) {
            let same = prev.run == ins.run;
            let start = before - prev.len;
            if same && ins.off >= prev.off && ins.off < prev.end() {
                return Ok(None);
            }
            if same && prev.end() == ins.off {
                prev.text.push_str(&ins.text);
                prev.len += n;
                return Ok(Some(before));
            }
            let cut = prev.below(router, &ins.key())?;
            if cut < prev.len {
                let rest = prev.part(cut, prev.len);
                *prev = prev.part(0, cut);
                self.segs.splice(at..at, [ins, rest]);
                return Ok(Some(start + cut));
            }
        }
        if let Some(next) = self.segs.get_mut(at) {
            if next.run == ins.run && ins.off + count(n) == next.off {
                next.off = ins.off;
                next.text.insert_str(0, &ins.text);
                next.len += n;
                return Ok(Some(before));
            }
        }
        self.segs.insert(at, ins);
        Ok(Some(before))
    }

    /// The chars of the segments before segment `index`.
    fn before(&self, index: usize) -> usize {
        self.segs
            .get(..index)
            .unwrap_or_default()
            .iter()
            .map(|seg| seg.len)
            .sum()
    }

    /// Drops the chars of a span it holds; a key it does not hold is no work. Answers what it
    /// dropped, where the chars stood before it dropped them.
    pub fn strike(&mut self, router: &Router, span: &Span) -> Result<Held, Error> {
        let mut held = Held::default();
        let mut pos = span.off;
        let end = span.off + count(span.len);
        while pos < end {
            held.walked += 1;
            let at = self
                .upper(router, &Key::char(&span.run, pos))?
                .checked_sub(1);
            let found = at.and_then(|index| self.segs.get(index).map(|seg| (index, seg)));
            let Some((index, seg)) =
                found.filter(|(_, seg)| seg.run == span.run && pos >= seg.off && pos < seg.end())
            else {
                pos += 1;
                continue;
            };
            let from = usize::try_from(pos - seg.off).unwrap_or(0);
            let n = (seg.len - from).min(usize::try_from(end - pos).unwrap_or(0));
            let struck: usize = held.pieces.iter().map(|piece| piece.len).sum();
            held.pieces.push(Piece {
                index,
                from,
                len: n,
                at: self.before(index) + from + struck,
            });
            let mut parts = Vec::with_capacity(2);
            if from > 0 {
                parts.push(seg.part(0, from));
            }
            if from + n < seg.len {
                parts.push(seg.part(from + n, seg.len));
            }
            self.segs.splice(index..=index, parts);
            pos += count(n);
        }
        Ok(held)
    }

    /// The chars of a span it holds. It walks the segments from the span's first key to its end,
    /// so its cost is the chars held between them, never the span's length.
    pub fn held(&self, router: &Router, span: &Span) -> Result<Held, Error> {
        let end = span.off.saturating_add(count(span.len));
        let stop = Key::char(&span.run, end);
        let mut index = self.upper(router, &Key::char(&span.run, span.off))?;
        if let Some(prev) = index.checked_sub(1).and_then(|at| self.segs.get(at)) {
            if prev.run == span.run && span.off < prev.end() {
                index -= 1;
            }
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
