use std::cmp::Ordering;
use std::ops::Range;
use std::rc::Rc;

use super::{Chosen, ChosenSet};
use value::{Reader, Refusal, Writer as Bytes};

use crate::error::Error;

use super::codec::{Names, next_run};
use super::key::{El, Inc, Key, Part, Run};
use super::router::Router;
use super::text::{Chars, Seg, Span, count};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Moved {
    run: Range<usize>,
    pub off: i64,
    pub len: usize,
    pub inc: Inc,
    pub to: i64,
}

impl Moved {}

fn below((run, off, len): (&[El], i64, usize), key: &Key<'_>) -> usize {
    if !super::key::within(key, run) {
        return if Key::char(run, off).raw(key) == Ordering::Less {
            len
        } else {
            0
        };
    }
    let Some(Part::Off(x)) = key.at(run.len()).as_ref().map(El::part) else {
        return 0;
    };
    let most = if key.len() > run.len() + 1 { x } else { x - 1 };
    usize::try_from((most - off + 1).clamp(0, count(len))).unwrap_or(0)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Map {
    pub inc: Inc,
    pub at: u32,
    pub entries: Vec<Moved>,
    /// docs/spec/principles.yaml, Cost
    runs: Vec<El>,
}

impl Map {
    #[must_use]
    pub fn new(inc: Inc, at: u32) -> Self {
        Self {
            inc,
            at,
            entries: Vec::new(),
            runs: Vec::new(),
        }
    }

    pub fn push(&mut self, run: &[El], off: i64, len: usize, inc: Inc, to: i64) {
        let shared = self.entries.last().map(|last| last.run.clone());
        let run = shared
            .filter(|held| self.runs.get(held.clone()) == Some(run))
            .unwrap_or_else(|| {
                let from = self.runs.len();
                self.runs.extend_from_slice(run);
                from..self.runs.len()
            });
        self.entries.push(Moved {
            run,
            off,
            len,
            inc,
            to,
        });
    }

    fn run(&self, entry: &Moved) -> &[El] {
        self.runs.get(entry.run.clone()).unwrap_or_default()
    }

    fn from(&self, entry: &Moved) -> Key<'_> {
        Key::char(self.run(entry), entry.off)
    }

    fn under(&self, entry: &Moved, key: &Key<'_>) -> usize {
        below((self.run(entry), entry.off, entry.len), key)
    }

    fn part(&self, key: &Key<'_>) -> Result<Inc, Error> {
        let below = self
            .entries
            .partition_point(|entry| self.from(entry).raw(key) != Ordering::Greater);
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
            .partition_point(|entry| self.from(entry).raw(&key) != Ordering::Greater);
        let at = below.checked_sub(1).and_then(|at| self.entries.get(at));
        if let Some(at) = at.filter(|at| self.run(at) == run && off < at.off + count(at.len)) {
            run.clear();
            run.push(El::inc(at.inc));
            return Some(at.to + off - at.off);
        }
        let (inc, under) = match at {
            None => (first.inc, -1),
            Some(at) => (at.inc, at.to + count(self.under(at, &key)) - 1),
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
                if self.from(entry).raw(&key) == Ordering::Greater {
                    hi = mid;
                } else {
                    lo = mid + 1;
                }
            }
            let at = lo.checked_sub(1).and_then(|index| self.entries.get(index));
            if let Some(at) =
                at.filter(|at| self.run(at) == &*span.run && o < at.off + count(at.len))
            {
                let n = (end.min(at.off + count(at.len))) - o;
                out.push(Span {
                    run: Rc::from([El::inc(at.inc)].as_slice()),
                    off: at.to + o - at.off,
                    len: usize::try_from(n).unwrap_or(0),
                });
                o += n;
                continue;
            }
            let rest = (&*span.run, o, usize::try_from(end - o).unwrap_or(0));
            let n = match self.entries.get(lo) {
                None => end - o,
                Some(next) => count(below(rest, &self.from(next)).max(1)),
            };
            let (inc, under) = match at {
                None => (first.inc, -1),
                Some(at) => (at.inc, at.to + count(self.under(at, &key)) - 1),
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
                run: Run::from(self.run(entry)),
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
        let entries = reader.count()?;
        if entries == 0 {
            return Err(reader.refusal_at(start, "a re-key map with an entry"));
        }
        let mut map = Self {
            inc,
            at,
            entries: Vec::with_capacity(entries),
            runs: Vec::with_capacity(entries),
        };
        let mut names = Names::indexed();
        let mut run = vec![El::inc(inc)];
        for _ in 0..entries {
            let same = next_run(reader, !map.entries.is_empty(), 1, &mut names, &mut run)?;
            let raw = reader.i64()?;
            let off = match map.entries.last().filter(|_| same) {
                Some(prev) => prev.off + count(prev.len) + raw,
                None => raw,
            };
            let len = usize::try_from(reader.u32()?).unwrap_or(usize::MAX);
            map.push(&run, off, len, 0, 0);
        }
        for entry in &mut map.entries {
            entry.inc = reader.u32()?;
            entry.to = reader.i64()?;
        }
        Ok(map)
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

    #[must_use]
    pub fn get(&self, inc: Inc) -> Option<&Map> {
        self.maps.get(&inc).map(|map| &**map)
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
