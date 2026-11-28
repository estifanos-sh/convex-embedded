//! K2's mint (keys.md): a run is a path and its author, and a char's offset is its author's own
//! counter, negated to go before. Text typed directly after a char of the author's own run joins
//! that run, text typed directly before one joins it at a negative offset, and anything else takes
//! a dense position between its neighbours or a level under the left one. Each rule is taken only
//! if the key sorts between the two neighbours the minter sees. `source:` `LogootSplit` (André
//! et al., 2013) for the run and offset; LSEQ (Nédelec et al., 2013) for the base that grows with
//! depth, the boundary and the alternating ends.

use std::cmp::Ordering;
use std::rc::Rc;

use crate::error::Error;

use super::key::{Author, El, Key, Run, Tie, author};
use super::router::Router;

/// The offset a mint with no left neighbour hangs its run under, before every char of its
/// incarnation.
pub const MIN: i64 = -(1 << 40);
const BOUNDARY: i64 = 16;

/// A minted insert: its run, and the offset of its first char there.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Minted {
    pub run: Run,
    pub off: i64,
}

/// The positions a level holds: 7 more bits a level, to 28.
const fn max(level: usize) -> i64 {
    let bits = if level >= 3 { 28 } else { 7 * (level + 1) };
    1 << bits
}

/// The jitter a dense position takes from its writer's tie: its two halves mixed, so two writers
/// pick one position only as often as their ties' halves agree.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the tie's two 32-bit halves"
)]
const fn seed(tie: Tie) -> u32 {
    (tie >> 32) as u32 ^ tie as u32
}

/// A position strictly between `lo` and `hi`, near alternating ends, jittered by its writer's tie.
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

/// A run strictly between two char keys: the shallowest level with room, else under the left key.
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

/// Mints `len` chars between the chars `left` and `right` its minter sees, with neither in the
/// router's first incarnation, under `author`'s `counter`, which advances by `len`, its places
/// carrying the author's writer's `tie`.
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
            .ok_or_else(|| Error::mismatch("a mint into a router with no incarnation"))?;
        start = [El::inc(inc)];
        Key::char(&start, MIN)
    };
    Ok(Minted {
        run: between(router, &left, right, (author, tie))?,
        off: n,
    })
}
