use std::cell::Cell;
use std::cmp::Ordering;
use std::rc::Rc;

use crate::error::Error;

use super::key::{Author, El, Key, Run, Tie, author};
use super::router::Router;

pub const MIN: i64 = -(1 << 40);
const BOUNDARY: i64 = 16;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Minted {
    pub run: Run,
    pub off: i64,
}

const fn max(level: usize) -> i64 {
    let bits = if level >= 3 { 28 } else { 7 * (level + 1) };
    1 << bits
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "the tie's two 32-bit halves"
)]
const fn seed(tie: Tie) -> u32 {
    (tie >> 32) as u32 ^ tie as u32
}

/// What a mint's keys name.
#[derive(Clone, Copy, Debug)]
pub enum Hand<'a> {
    Writer(Tie),
    /// docs/spec/fields/merge.yaml, Born: an item container's first state names no writer, its keys
    /// the container's incarnation and the offsets from here
    Born(&'a Cell<i64>),
}

impl Hand<'_> {
    pub(super) fn mint(
        self,
        left: Option<&Key<'_>>,
        right: Option<&Key<'_>>,
        len: usize,
        author: Author,
        counter: &mut i64,
        router: &Router,
    ) -> Result<Minted, Error> {
        match self {
            Self::Writer(tie) => mint(left, right, len, (author, tie), counter, router),
            Self::Born(next) => {
                let off = next.get();
                next.set(off + i64::try_from(len).unwrap_or(i64::MAX));
                let inc = router.first().ok_or_else(unrouted)?;
                Ok(Minted {
                    run: Run::from([El::inc(inc)]),
                    off,
                })
            }
        }
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unrouted() -> Error {
    Error::mismatch("a mint into a router with no incarnation")
}

fn dense(lo: i64, hi: i64, level: usize, tie: Tie) -> i64 {
    let level32 = u32::try_from(level).unwrap_or(u32::MAX);
    let mixed = seed(tie)
        .wrapping_mul(0x9e37_79b1)
        .wrapping_add(level32.wrapping_add(1).wrapping_mul(0x85eb_ca6b));
    let jitter = i64::from(mixed) % BOUNDARY.min(hi - lo - 1);
    if level.is_multiple_of(2) {
        lo + 1 + jitter
    } else {
        hi - 1 - jitter
    }
}

fn between(
    router: &Router,
    left: &Key<'_>,
    right: Option<&Key<'_>>,
    (author, tie): (Author, Tie),
) -> Result<Run, Error> {
    let mut prefix: Vec<El> = (0..2).filter_map(|index| left.at(index)).collect();
    let mut bounded = right.is_some();
    if let Some(right) = right {
        let head: Vec<El> = (0..2).filter_map(|index| right.at(index)).collect();
        let ahead = Key {
            run: &head,
            off: None,
        };
        let here = Key {
            run: &prefix,
            off: None,
        };
        if router.cmp(&ahead, &here)? == Ordering::Greater {
            bounded = false;
        }
    }
    for level in 0.. {
        let at = 2 + 2 * level;
        let l = left.at(at);
        let r = right.filter(|_| bounded).and_then(|right| right.at(at));
        let lo = l.as_ref().and_then(El::position).unwrap_or(-1);
        let hi = r
            .as_ref()
            .and_then(El::position)
            .unwrap_or_else(|| max(level));
        if hi - lo >= 2 {
            let position = u32::try_from(dense(lo, hi, level, tie)).unwrap_or(u32::MAX);
            prefix.push(El::at(position, author, tie));
            return Ok(Rc::from(prefix));
        }
        let down: Vec<El> = if l.is_none() {
            vec![El::escape(0), El::off(0)]
        } else {
            (at..at + 2).filter_map(|index| left.at(index)).collect()
        };
        if let Some(right) = right.filter(|_| bounded) {
            let theirs: Vec<El> = (at..at + 2).filter_map(|index| right.at(index)).collect();
            if r.is_some() && raw(&down, &theirs) == Ordering::Less {
                bounded = false;
            }
        }
        prefix.extend(down);
    }
    Err(Error::invalid("a mint found no level"))
}

fn raw(a: &[El], b: &[El]) -> Ordering {
    super::key::raw(a.iter(), b.iter(), a.len().cmp(&b.len()))
}

pub fn mint(
    left: Option<&Key<'_>>,
    right: Option<&Key<'_>>,
    len: usize,
    (author, tie): (Author, Tie),
    counter: &mut i64,
    router: &Router,
) -> Result<Minted, Error> {
    let n = *counter;
    let len = i64::try_from(len).unwrap_or(i64::MAX);
    *counter += len;
    if let Some(left) = left {
        let fits = match right {
            None => true,
            Some(right) => router.cmp(&Key::char(left.run, n), right)? == Ordering::Less,
        };
        if fits && self::author(left.run) == Some(author) && super::key::tie(left.run) == Some(tie)
        {
            return Ok(Minted {
                run: Run::from(left.run),
                off: n,
            });
        }
    }
    let first = -(n + len - 1);
    if let Some(right) = right {
        let fits = match left {
            None => true,
            Some(left) => router.cmp(left, &Key::char(right.run, first))? == Ordering::Less,
        };
        if fits
            && self::author(right.run) == Some(author)
            && super::key::tie(right.run) == Some(tie)
        {
            return Ok(Minted {
                run: Run::from(right.run),
                off: first,
            });
        }
    }
    let start;
    let left = if let Some(left) = left {
        *left
    } else {
        let inc = right
            .and_then(Key::inc)
            .or_else(|| router.first())
            .ok_or_else(unrouted)?;
        start = [El::inc(inc)];
        Key::char(&start, MIN)
    };
    Ok(Minted {
        run: between(router, &left, right, (author, tie))?,
        off: n,
    })
}
