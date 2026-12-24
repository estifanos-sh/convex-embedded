use std::cmp::Ordering;
use std::rc::Rc;

use super::{Chosen, ChosenSet};
use value::{Reader, Refusal, Writer as Bytes};

use crate::error::Error;

use super::key::{El, Inc, Key, Part, Run};
use super::router::Router;
use super::text::{Chars, Seg, Span, count};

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

    fn below(&self, key: &Key<'_>) -> usize {
        let seg = Seg {
            run: Run::clone(&self.run),
            off: self.off,
            len: self.len,
            text: Chars::default(),
        };
        below(&seg, key)
    }
}

fn below(seg: &Seg, key: &Key<'_>) -> usize {
    if !super::key::within(key, &seg.run) {
        return if seg.key().raw(key) == Ordering::Less {
            seg.len
        } else {
            0
        };
    }
    let Some(Part::Off(x)) = key.at(seg.run.len()).as_ref().map(El::part) else {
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
    pub inc: Inc,
    pub at: u32,
    pub entries: Vec<Moved>,
}

impl Map {
    fn part(&self, key: &Key<'_>) -> Result<Inc, Error> {
        let below = self
            .entries
            .partition_point(|entry| entry.key().raw(key) != Ordering::Greater);
        below
            .checked_sub(1)
            .and_then(|at| self.entries.get(at))
            .or_else(|| self.entries.first())
            .map(|entry| entry.inc)
            .ok_or_else(empty)
    }

    fn step(&self, run: &mut Vec<El>, off: i64) -> Option<i64> {
        let first = self.entries.first()?;
        let key = Key::char(run, off);
        let below = self
            .entries
            .partition_point(|entry| entry.key().raw(&key) != Ordering::Greater);
        let at = below.checked_sub(1).and_then(|at| self.entries.get(at));
        if let Some(at) = at.filter(|at| *at.run == *run && off < at.off + count(at.len)) {
            run.clear();
            run.push(El::inc(at.inc));
            return Some(at.to + off - at.off);
        }
        let (inc, under) = match at {
            None => (first.inc, -1),
            Some(at) => (at.inc, at.to + count(at.below(&key)) - 1),
        };
        run.splice(
            ..1.min(run.len()),
            [El::inc(inc), El::off(under), El::escape(self.inc)],
        );
        Some(off)
    }

    pub fn moved(&self, span: &Span) -> Result<Vec<Span>, Error> {
        let mut out = Vec::new();
        self.moved_into(span, &mut out)?;
        Ok(out)
    }

    fn moved_into(&self, span: &Span, out: &mut Vec<Span>) -> Result<(), Error> {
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
                    run: Rc::from([El::inc(at.inc)].as_slice()),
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
                text: Chars::default(),
            };
            let n = match self.entries.get(lo) {
                None => end - o,
                Some(next) => count(below(&rest, &next.key()).max(1)),
            };
            let (inc, under) = match at {
                None => (first.inc, -1),
                Some(at) => (at.inc, at.to + count(at.below(&key)) - 1),
            };
            let run: Run = [El::inc(inc), El::off(under), El::escape(self.inc)]
                .into_iter()
                .chain(span.run.iter().skip(1).cloned())
                .collect();
            out.push(Span {
                run,
                off: o,
                len: usize::try_from(n).unwrap_or(0),
            });
            o += n;
        }
        Ok(())
    }

    pub fn write(&self, out: &mut Bytes) -> Result<(), Error> {
        out.u32(self.inc);
        out.u32(self.at);
        let segs: Vec<Seg> = self
            .entries
            .iter()
            .map(|entry| Seg {
                run: Run::clone(&entry.run),
                off: entry.off,
                len: entry.len,
                text: Chars::default(),
            })
            .collect();
        super::codec::segments(out, &segs)?;
        for entry in &self.entries {
            out.u32(entry.inc);
            out.i64(entry.to);
        }
        Ok(())
    }

    /// docs/spec/storage/end.md, Corrupt; docs/spec/sync/link.yaml, Failed
    pub fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        let inc = reader.u32()?;
        let at = reader.u32()?;
        let start = reader.at();
        let segs = super::codec::read_segments(reader, inc)?;
        if segs.is_empty() {
            return Err(reader.refusal_at(start, "a re-key map with an entry"));
        }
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

#[derive(Clone, Debug, Default)]
pub struct Maps {
    maps: Rc<Chosen<Inc, Rc<Map>>>,
}

impl Maps {
    pub fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        let mut maps = Self::default();
        for _ in 0..reader.count()? {
            maps.insert(Reader::whole(reader.slice()?, Map::read)?);
        }
        Ok(maps)
    }

    pub fn insert(&mut self, map: Map) {
        Rc::make_mut(&mut self.maps).insert(map.inc, Rc::new(map));
    }

    pub fn ends(&self, retired: Inc, span: &Span) -> Result<Option<(Inc, Inc)>, Error> {
        let (Some(inc), Some(map)) = (
            span.run.first().and_then(El::incarnation),
            self.maps.get(&retired),
        ) else {
            return Ok(None);
        };
        if inc != retired || span.len == 0 {
            return Ok(None);
        }
        let first = map.part(&Key::char(&span.run, span.off))?;
        let last = map.part(&Key::char(&span.run, span.off + count(span.len) - 1))?;
        if self.maps.contains_key(&first) || self.maps.contains_key(&last) {
            return Ok(None);
        }
        Ok(Some((first, last)))
    }

    #[must_use]
    pub fn holds(&self, inc: Inc) -> bool {
        self.maps.contains_key(&inc)
    }

    /// docs/spec/fields/merge.yaml, Floor
    #[must_use]
    pub fn below(&self, floor: Inc) -> Vec<Inc> {
        self.maps
            .keys()
            .copied()
            .filter(|inc| *inc < floor)
            .collect()
    }

    /// docs/spec/fields/merge.yaml, Floor
    pub fn remove(&mut self, inc: Inc) {
        if self.maps.contains_key(&inc) {
            Rc::make_mut(&mut self.maps).remove(&inc);
        }
    }

    #[must_use]
    pub fn before(&self, router: &Router) -> Self {
        if !self.maps.keys().any(|inc| router.holds(*inc)) {
            return self.clone();
        }
        let maps: Chosen<Inc, Rc<Map>> = self
            .maps
            .iter()
            .filter(|(inc, _)| !router.holds(**inc))
            .map(|(inc, map)| (*inc, Rc::clone(map)))
            .collect();
        Self {
            maps: Rc::new(maps),
        }
    }

    #[must_use]
    pub fn targets(&self, inc: Inc) -> Vec<Inc> {
        let Some(map) = self.maps.get(&inc) else {
            return vec![inc];
        };
        let mut out = Vec::new();
        let mut last = None;
        for entry in &map.entries {
            if last == Some(entry.inc) {
                continue;
            }
            last = Some(entry.inc);
            for each in self.targets(entry.inc) {
                if !out.contains(&each) {
                    out.push(each);
                }
            }
        }
        out
    }

    pub fn current(
        &self,
        span: &Span,
        upto: u32,
        read: &mut ChosenSet<Inc>,
    ) -> Result<Vec<Span>, Error> {
        if self.retiring(span, upto).is_none() {
            return Ok(vec![span.clone()]);
        }
        let mut out = Vec::new();
        self.current_into(span, upto, read, &mut out)?;
        Ok(out)
    }

    pub fn current_into(
        &self,
        span: &Span,
        upto: u32,
        read: &mut ChosenSet<Inc>,
        out: &mut Vec<Span>,
    ) -> Result<(), Error> {
        let Some(map) = self.retiring(span, upto) else {
            out.push(span.clone());
            return Ok(());
        };
        read.insert(map.inc);
        let from = out.len();
        map.moved_into(span, out)?;
        if out
            .get(from..)
            .unwrap_or_default()
            .iter()
            .all(|each| self.retiring(each, upto).is_none())
        {
            return Ok(());
        }
        let moved: Vec<Span> = out.drain(from..).collect();
        for each in &moved {
            self.current_into(each, upto, read, out)?;
        }
        Ok(())
    }

    pub fn standing(&self, run: &mut Vec<El>, mut off: i64) -> Option<i64> {
        while let Some(map) = run
            .first()
            .and_then(El::incarnation)
            .and_then(|inc| self.maps.get(&inc))
        {
            off = map.step(run, off)?;
        }
        Some(off)
    }

    fn retiring(&self, span: &Span, upto: u32) -> Option<&Map> {
        let inc = span.run.first().and_then(El::incarnation)?;
        self.maps
            .get(&inc)
            .map(Rc::as_ref)
            .filter(|map| map.at < upto)
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn empty() -> Error {
    Error::mismatch("a re-key map with no entry")
}
