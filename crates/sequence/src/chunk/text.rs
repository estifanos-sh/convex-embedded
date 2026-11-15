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
    /// is left as it is. Answers the chars placed.
    pub fn place(&mut self, router: &Router, ins: Seg) -> Result<usize, Error> {
        let n = ins.len;
        let at = self.upper(router, &ins.key())?;
        if let Some(prev) = at.checked_sub(1).and_then(|index| self.segs.get_mut(index)) {
            let same = prev.run == ins.run;
            if same && ins.off >= prev.off && ins.off < prev.end() {
                return Ok(0);
            }
            if same && prev.end() == ins.off {
                prev.text.push_str(&ins.text);
                prev.len += n;
                return Ok(n);
            }
            let cut = prev.below(router, &ins.key())?;
            if cut < prev.len {
                let rest = prev.part(cut, prev.len);
                *prev = prev.part(0, cut);
                self.segs.splice(at..at, [ins, rest]);
                return Ok(n);
            }
        }
        if let Some(next) = self.segs.get_mut(at) {
            if next.run == ins.run && ins.off + count(n) == next.off {
                next.off = ins.off;
                next.text.insert_str(0, &ins.text);
                next.len += n;
                return Ok(n);
            }
        }
        self.segs.insert(at, ins);
        Ok(n)
    }

    /// Drops the chars of a span it holds; a key it does not hold is no work. Answers the chars
    /// dropped. A step is a held piece of the span or one offset it does not hold, so the walk
    /// costs what the span names.
    pub fn strike(&mut self, router: &Router, span: &Span) -> Result<usize, Error> {
        let mut struck = 0;
        let mut pos = span.off;
        let end = span.off + count(span.len);
        while pos < end {
            let at = self
                .upper(router, &Key::char(&span.run, pos))?
                .checked_sub(1);
            let held = at.and_then(|index| self.segs.get(index).map(|seg| (index, seg)));
            let Some((index, seg)) =
                held.filter(|(_, seg)| seg.run == span.run && pos >= seg.off && pos < seg.end())
            else {
                pos += 1;
                continue;
            };
            let from = usize::try_from(pos - seg.off).unwrap_or(0);
            let n = (seg.len - from).min(usize::try_from(end - pos).unwrap_or(0));
            let mut parts = Vec::with_capacity(2);
            if from > 0 {
                parts.push(seg.part(0, from));
            }
            if from + n < seg.len {
                parts.push(seg.part(from + n, seg.len));
            }
            self.segs.splice(index..=index, parts);
            struck += n;
            pos += count(n);
        }
        Ok(struck)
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
