//! K4's re-key maps (keys.md, k4fix.md): when a fold writes a chunk again as one or two runs of
//! new incarnations, its old segments are kept as a map, for good, and a key of the replaced
//! incarnation is translated through it. A char the map holds becomes its new offset; any other
//! key becomes `new key of the last mapped char before it ‖ escape ‖ the old key`, so stale keys
//! keep their order under the char they followed, and a stale delete of dead text names nothing.
//! A key two re-keys old is translated twice.

use std::cmp::Ordering;
use std::rc::Rc;

use rustc_hash::{FxHashMap, FxHashSet};
use value::{Reader, Refusal, Writer as Bytes};

use crate::error::Error;

use super::codec::Spelling;
use super::key::{El, Inc, Key, Run};
use super::text::{count, Seg, Span};

/// One span of the old incarnation's chars, and where its first char went.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Moved {
    pub run: Run,
    pub off: i64,
    pub len: usize,
    pub inc: Inc,
    pub to: i64,
}

impl Moved {
    fn key(&self) -> Key<'_> {
        Key::char(&self.run, self.off)
    }

    /// How many of its chars sort before `key`, both of the old incarnation.
    fn below(&self, key: &Key<'_>) -> usize {
        let seg = Seg {
            run: Run::clone(&self.run),
            off: self.off,
            len: self.len,
            text: String::new(),
        };
        below(&seg, key)
    }
}

/// A count of a span's chars that sort before `key`, the two of one incarnation.
fn below(seg: &Seg, key: &Key<'_>) -> usize {
    if !super::key::within(key, &seg.run) {
        return if seg.key().raw(key) == Ordering::Less {
            seg.len
        } else {
            0
        };
    }
    let Some(El::Off(x)) = key.at(seg.run.len()) else {
        return 0;
    };
    let most = if key.len() > seg.run.len() + 1 {
        x
    } else {
        x - 1
    };
    usize::try_from((most - seg.off + 1).clamp(0, count(seg.len))).unwrap_or(0)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Map {
    /// The incarnation it replaced.
    pub inc: Inc,
    /// The version it was made at: a key a view holds at a version past it is already new.
    pub at: u32,
    pub entries: Vec<Moved>,
}

impl Map {
    /// One span of the old incarnation in the keys of the incarnations that replaced it. An
    /// unmapped stretch ends at the next entry of any run (k4fix.md, fix 1).
    pub fn moved(&self, span: &Span) -> Result<Vec<Span>, Error> {
        let mut out = Vec::new();
        let mut o = span.off;
        let end = span.off + count(span.len);
        let first = self.entries.first().ok_or_else(empty)?;
        while o < end {
            let key = Key::char(&span.run, o);
            let (mut lo, mut hi) = (0, self.entries.len());
            while lo < hi {
                let mid = usize::midpoint(lo, hi);
                let Some(entry) = self.entries.get(mid) else {
                    break;
                };
                if entry.key().raw(&key) == Ordering::Greater {
                    hi = mid;
                } else {
                    lo = mid + 1;
                }
            }
            let at = lo.checked_sub(1).and_then(|index| self.entries.get(index));
            if let Some(at) = at.filter(|at| at.run == span.run && o < at.off + count(at.len)) {
                let n = (end.min(at.off + count(at.len))) - o;
                out.push(Span {
                    run: Rc::from([El::Inc(at.inc)].as_slice()),
                    off: at.to + o - at.off,
                    len: usize::try_from(n).unwrap_or(0),
                });
                o += n;
                continue;
            }
            let rest = Seg {
                run: Run::clone(&span.run),
                off: o,
                len: usize::try_from(end - o).unwrap_or(0),
                text: String::new(),
            };
            let n = match self.entries.get(lo) {
                None => end - o,
                Some(next) => count(below(&rest, &next.key()).max(1)),
            };
            let (inc, under) = match at {
                None => (first.inc, -1),
                Some(at) => (at.inc, at.to + count(at.below(&key)) - 1),
            };
            let mut run = vec![El::Inc(inc), El::Off(under), El::Escape(self.inc)];
            run.extend(span.run.iter().skip(1).cloned());
            out.push(Span {
                run: Rc::from(run),
                off: o,
                len: usize::try_from(n).unwrap_or(0),
            });
            o += n;
        }
        Ok(out)
    }

    /// The map's bytes: the incarnation replaced, its version, then each entry as a chunk spells
    /// a segment, with the incarnation it went to and its first new offset.
    pub fn write(&self, out: &mut Bytes) {
        out.u32(self.inc);
        out.u32(self.at);
        let mut spelling = Spelling::default();
        let segs: Vec<Seg> = self
            .entries
            .iter()
            .map(|entry| Seg {
                run: Run::clone(&entry.run),
                off: entry.off,
                len: entry.len,
                text: String::new(),
            })
            .collect();
        let body = spelling.segments(&segs);
        spelling.writers(out);
        out.raw(&body);
        for entry in &self.entries {
            out.u32(entry.inc);
            out.i64(entry.to);
        }
    }

    pub fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        let inc = reader.u32()?;
        let at = reader.u32()?;
        let mut spelling = Spelling::read(reader)?;
        let segs = spelling.read_segments(reader, inc)?;
        let mut entries = Vec::with_capacity(segs.len());
        for seg in segs {
            entries.push(Moved {
                run: seg.run,
                off: seg.off,
                len: seg.len,
                inc: reader.u32()?,
                to: reader.i64()?,
            });
        }
        Ok(Self { inc, at, entries })
    }
}

/// The maps a translation reads, each by the incarnation it replaced.
#[derive(Clone, Debug, Default)]
pub struct Maps {
    maps: FxHashMap<Inc, Map>,
}

impl Maps {
    pub fn insert(&mut self, map: Map) {
        self.maps.insert(map.inc, map);
    }

    #[must_use]
    pub fn get(&self, inc: Inc) -> Option<&Map> {
        self.maps.get(&inc)
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.maps.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.maps.is_empty()
    }

    /// Every span of `span` in the keys of the incarnations that stand at version `upto`, naming
    /// in `read` each map it went through.
    pub fn current(
        &self,
        span: &Span,
        upto: u32,
        read: &mut FxHashSet<Inc>,
    ) -> Result<Vec<Span>, Error> {
        let inc = match span.run.first() {
            Some(El::Inc(inc)) => *inc,
            _ => return Ok(vec![span.clone()]),
        };
        let Some(map) = self.maps.get(&inc).filter(|map| map.at < upto) else {
            return Ok(vec![span.clone()]);
        };
        read.insert(inc);
        let mut out = Vec::new();
        for each in map.moved(span)? {
            out.extend(self.current(&each, upto, read)?);
        }
        Ok(out)
    }
}

#[cold]
#[inline(never)]
fn empty() -> Error {
    Error::mismatch("a re-key map with no entry")
}
