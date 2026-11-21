use std::cell::Cell;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use rustc_hash::FxHashMap;
use value::{Object, Reader, Refusal, Value, Writer as Bytes};

use crate::codec::Writers;
use crate::error::Error;
use crate::id::{Id, SAFE, Writer};
use crate::marks::Rendered;
use crate::values::Values;

use super::Work;
use super::covers::{Cover, Covers};
use super::mark::{Kept, Mark, Over};
use super::positions::{Positions, ROOT, Shifts};
use super::row::{Form, Frontier, Side};
use super::rows::{Dot, FLOOR, NONE, Rows, Scope, Seen};
use super::runs::Runs;
use super::touched::Touched;

pub(super) type Holds<'a> = dyn Fn(u32, u32) -> Option<(&'a Frontier, &'a Form)> + 'a;

type Span = (u32, u32, bool);

/// A mark made since a purge last met it: its row's writer and counter, then its dot, so a purge
/// reads each writer's covered marks as a prefix.
type Fresh = (u32, u64, u32, u32);

/// One key's kept covered marks: each run one of them holds, by its end, with its start.
type Envelope = BTreeMap<u32, (u32, Cover)>;

/// docs/spec/fields/merge.yaml, Replaced
#[derive(Default)]
struct Range {
    nodes: BTreeSet<u32>,
    covered: Runs,
}

const SAME: u64 = 0;
const RISE: u64 = 1;
const FALL: u64 = 2;

#[cfg(feature = "bench")]
#[derive(Clone, Copy, Default)]
pub struct Sown {
    pub runs: usize,
    pub stretches: usize,
    pub marks: usize,
}

/// docs/spec/fields/merge.yaml, Seed
struct Sowing {
    writer: u32,
    first: u64,
    len: u64,
    step: Option<u64>,
}

impl Sowing {
    const fn new((writer, first): Dot) -> Self {
        Self {
            writer,
            first,
            len: 1,
            step: None,
        }
    }

    fn takes(&mut self, (writer, counter): Dot, gap: u64) -> bool {
        let offset = self.len + gap;
        let at = |step: u64| match step {
            SAME => Some(self.first),
            RISE => self.first.checked_add(offset),
            _ => self.first.checked_sub(offset),
        };
        let step = match self.step {
            Some(step) => Some(step).filter(|step| at(*step) == Some(counter)),
            None => [SAME, RISE, FALL]
                .into_iter()
                .find(|step| at(*step) == Some(counter)),
        };
        match step.filter(|_| writer == self.writer) {
            Some(step) => {
                (self.len, self.step) = (offset + 1, Some(step));
                true
            }
            None => false,
        }
    }
}

/// docs/spec/fields/merge.yaml, Seed
#[derive(Default)]
struct Marked<'a> {
    entries: Vec<(Cover, Option<&'a Value>)>,
    found: FxHashMap<Cover, u32>,
    stretches: Vec<(u64, u64, u32)>,
}

impl<'a> Marked<'a> {
    fn stretch(&mut self, (dot, value): (Cover, Option<&'a Value>), start: u64, len: u64) {
        let next = u32::try_from(self.entries.len()).unwrap_or(NONE);
        let held = *self.found.entry(dot).or_insert(next);
        if held == next {
            self.entries.push((dot, value));
        }
        self.stretches.push((start, len, held));
    }

    fn encode(self, rows: &Rows, out: &mut Bytes, ids: &mut Writers) -> Result<(), Error> {
        let mut order: Vec<u32> = (0..u32::try_from(self.entries.len()).unwrap_or(NONE)).collect();
        let dot = |at: &u32| self.entries[*at as usize].0;
        order.sort_unstable_by(|a, b| rows.order(dot(a), dot(b)));
        let mut rank = vec![0; order.len()];
        for (at, held) in (0u32..).zip(&order) {
            rank[*held as usize] = at;
        }
        out.count(order.len());
        let mut stamp = 0;
        for held in order {
            let ((row, index), value) = self.entries[held as usize];
            let (at, writer, counter, index) = rows.key(row, index);
            if at > SAFE || counter > SAFE {
                return Err(Error::limit("a seed's mark past a safe integer"));
            }
            out.u64(at - stamp);
            stamp = at;
            ids.writer(out, &writer);
            out.u64(counter);
            out.u32(index);
            out.option(value, &mut |out, value| value.write(out));
        }
        out.count(self.stretches.len());
        let mut end = 0;
        for (start, len, held) in self.stretches {
            out.u64(start - end);
            out.u64(len);
            out.u32(rank[held as usize]);
            end = start + len;
        }
        Ok(())
    }
}

/// docs/spec/fields/conflicts.yaml, Marks
pub(super) struct Text {
    pub(super) pos: Positions,
    scalars: Vec<char>,
    deleters: FxHashMap<u32, Vec<u32>>,
    marks: FxHashMap<Cover, Mark>,
    fresh: BTreeSet<Fresh>,
    sown: Vec<(Dot, u32, u32, u32)>,
    trimmed: FxHashMap<Arc<str>, Envelope>,
    touched: Touched,
    covers: Covers,
    ranges: FxHashMap<Cover, Range>,
    shifts: Vec<Shifts>,
}

fn shifted(shifts: &mut Vec<Shifts>, lens: usize) -> &mut Shifts {
    while shifts.len() <= lens {
        shifts.push(Shifts::new());
    }
    &mut shifts[lens]
}

impl Text {
    pub(super) fn new() -> Self {
        Self {
            pos: Positions::new(),
            scalars: vec!['\0'],
            deleters: FxHashMap::default(),
            marks: FxHashMap::default(),
            fresh: BTreeSet::new(),
            sown: Vec::new(),
            trimmed: FxHashMap::default(),
            touched: Touched::default(),
            covers: Covers::default(),
            ranges: FxHashMap::default(),
            shifts: Vec::new(),
        }
    }

    /// docs/spec/fields/merge.yaml, Seed
    fn spelled<'s, 'h: 's>(
        &'s self,
        rows: &'s Rows,
        holds: &Holds<'h>,
    ) -> (String, Vec<Sowing>, BTreeMap<&'s str, Marked<'s>>) {
        let mut live = String::new();
        let mut sown: Vec<Sowing> = Vec::new();
        let mut marks: BTreeMap<&str, Marked<'_>> = BTreeMap::new();
        let mut open: BTreeMap<&str, (u64, Cover, Option<&Value>)> = BTreeMap::new();
        let mut changed = Vec::new();
        let (mut ordinal, mut gap) = (0, 0);
        let spans: Vec<Span> = self.pos.spans().collect();
        Over::walk(rows, &self.marks, &spans, &mut |over, node, shown| {
            if !shown {
                gap += 1;
                return true;
            }
            live.push(self.scalars[node as usize]);
            let minted = self.minted(rows, node);
            if !sown.last_mut().is_some_and(|run| run.takes(minted, gap)) {
                sown.push(Sowing::new(minted));
            }
            gap = 0;
            changed.clear();
            over.changed(&mut changed);
            for key in changed.iter().copied() {
                let top = over.top(key);
                if let (Some((_, held, _)), Some((dot, _))) = (open.get(key), top)
                    && *held == dot
                {
                    continue;
                }
                if let Some((start, dot, value)) = open.remove(key) {
                    marks
                        .entry(key)
                        .or_default()
                        .stretch((dot, value), start, ordinal - start);
                }
                if let Some((dot, mark)) = top {
                    open.insert(key, (ordinal, dot, mark.value(dot, holds)));
                }
            }
            ordinal += 1;
            true
        });
        for (key, (start, dot, value)) in open {
            marks
                .entry(key)
                .or_default()
                .stretch((dot, value), start, ordinal - start);
        }
        (live, sown, marks)
    }

    /// docs/spec/fields/merge.yaml, Seed
    pub(super) fn encode(
        &self,
        rows: &Rows,
        holds: &Holds<'_>,
        out: &mut Bytes,
        ids: &mut Writers,
    ) -> Result<(), Error> {
        self.pos.encode(out, ids);
        let (live, sown, marks) = self.spelled(rows, holds);
        out.str(&live);
        out.count(sown.len());
        for run in sown {
            if run.first > SAFE >> 2 {
                return Err(Error::limit("a seed's counter past its packing"));
            }
            ids.writer(out, rows.named(run.writer));
            out.u64(run.first << 2 | run.step.unwrap_or(SAME));
            out.u64(run.len);
        }
        out.count(marks.len());
        for (key, marked) in marks {
            out.str(key);
            marked.encode(rows, out, ids)?;
        }
        Ok(())
    }

    #[cfg(feature = "bench")]
    pub(super) fn tally(&self, rows: &Rows, holds: &Holds<'_>) -> Sown {
        let (_, sown, marks) = self.spelled(rows, holds);
        Sown {
            runs: sown.len(),
            stretches: marks.values().map(|marked| marked.stretches.len()).sum(),
            marks: marks.values().map(|marked| marked.entries.len()).sum(),
        }
    }

    #[cfg(feature = "bench")]
    pub(super) fn encode_plain(
        &self,
        rows: &Rows,
        holds: &Holds<'_>,
        out: &mut Bytes,
        ids: &mut Writers,
    ) {
        self.pos.encode(out, ids);
        let mut live = String::new();
        let mut marks: BTreeMap<&str, Vec<(u64, u64, &Value)>> = BTreeMap::new();
        let mut open: BTreeMap<&str, (u64, &Value)> = BTreeMap::new();
        let mut changed = Vec::new();
        let mut ordinal = 0;
        let spans: Vec<Span> = self.pos.spans().collect();
        Over::walk(rows, &self.marks, &spans, &mut |over, node, shown| {
            if !shown {
                return true;
            }
            live.push(self.scalars[node as usize]);
            changed.clear();
            over.changed(&mut changed);
            for key in changed.iter().copied() {
                let won = over.top(key).and_then(|(dot, mark)| mark.value(dot, holds));
                if let (Some((_, held)), Some(value)) = (open.get(key), won)
                    && Values::same(held, value)
                {
                    continue;
                }
                if let Some((start, held)) = open.remove(key) {
                    marks
                        .entry(key)
                        .or_default()
                        .push((start, ordinal - start, held));
                }
                if let Some(value) = won {
                    open.insert(key, (ordinal, value));
                }
            }
            ordinal += 1;
            true
        });
        for (key, (start, held)) in open {
            marks
                .entry(key)
                .or_default()
                .push((start, ordinal - start, held));
        }
        out.str(&live);
        out.count(marks.len());
        for (key, runs) in marks {
            out.str(key);
            out.count(runs.len());
            for (start, len, value) in runs {
                out.u64(start);
                out.u64(len);
                value.write(out);
            }
        }
    }

    fn read(reader: &mut Reader<'_>, ids: &mut Writers) -> Result<(Self, usize), Refusal> {
        let mut out = Self::new();
        out.pos = Positions::decode(reader, ids)?;
        out.scalars.resize(out.pos.handles(), '\0');
        let text = reader.text()?;
        let mut scalars = text.chars();
        let shown = usize::try_from(out.pos.shown()).unwrap_or(0);
        out.deleters
            .reserve(out.pos.handles().saturating_sub(shown + 1));
        for (node, shown) in out.pos.ahead() {
            if !shown {
                out.deleters.insert(node, vec![FLOOR]);
            } else if let Some(scalar) = scalars.next() {
                out.scalars[node as usize] = scalar;
            }
        }
        Ok((out, shown))
    }

    /// The live nodes as runs of handles, each with its first's ordinal among them.
    fn lives(&self) -> Vec<(u64, u32, u32)> {
        let mut out: Vec<(u64, u32, u32)> = Vec::new();
        let mut ordinal = 0;
        for (first, len, shown) in self.pos.spans() {
            if !shown {
                continue;
            }
            match out.last_mut() {
                Some((_, at, held)) if *at + *held == first => *held += len,
                _ => out.push((ordinal, first, len)),
            }
            ordinal += u64::from(len);
        }
        out
    }

    /// The live nodes at ordinals `start..stop` added to `nodes`, or false past the last.
    fn ordinals(
        lives: &[(u64, u32, u32)],
        (mut start, stop): (u64, u64),
        nodes: &mut Runs,
    ) -> bool {
        let mut at = lives
            .partition_point(|(ordinal, ..)| *ordinal <= start)
            .saturating_sub(1);
        while start < stop {
            let Some((ordinal, first, len)) = lives.get(at).copied() else {
                return false;
            };
            let offset = start.checked_sub(ordinal).unwrap_or(u64::MAX);
            if offset >= u64::from(len) {
                return false;
            }
            let take = (u64::from(len) - offset).min(stop - start);
            nodes.add(
                first + u32::try_from(offset).unwrap_or(NONE),
                u32::try_from(take).unwrap_or(NONE),
            );
            start += take;
            at += 1;
        }
        true
    }

    #[cfg(feature = "bench")]
    pub(super) fn decode_plain(
        _: &mut Rows,
        reader: &mut Reader<'_>,
        ids: &mut Writers,
    ) -> Result<Self, Error> {
        let (mut out, _) = Self::read(reader, ids)?;
        let lives = out.lives();
        out.marks_plain(reader, &lives)?;
        Ok(out)
    }

    pub(super) fn decode(
        rows: &mut Rows,
        reader: &mut Reader<'_>,
        ids: &mut Writers,
    ) -> Result<Self, Error> {
        let (mut out, _) = Self::read(reader, ids)?;
        out.sow(rows, reader, ids)?;
        let mut index = None;
        for _ in 0..reader.count()? {
            let lives: &Vec<(u64, u32, u32)> = index.get_or_insert_with(|| out.lives());
            let key: Arc<str> = Arc::from(reader.text()?);
            let count = reader.count()?;
            rows.reserve(count);
            let mut entries = Vec::with_capacity(count);
            let mut last: Option<(u64, Writer, u64, u32)> = None;
            for _ in 0..count {
                let stamp = last
                    .map_or_default(|(stamp, ..)| stamp)
                    .checked_add(reader.u64()?)
                    .ok_or_else(|| reader.refusal_at(reader.at(), "a mark's stamp"))?;
                let writer = ids.read_writer(reader)?;
                let counter = reader.u64()?;
                if stamp > SAFE || counter > SAFE {
                    return Err(Error::limit("a seed's mark past a safe integer"));
                }
                let index = reader.u32()?;
                let value = reader.option(&mut |reader| Value::read(reader))?;
                let row = match last {
                    Some((held, by, at, row)) if (held, by, at) == (stamp, writer, counter) => row,
                    _ => rows.seed(&writer, counter, stamp),
                };
                last = Some((stamp, writer, counter, row));
                let mark = Mark {
                    key: Arc::clone(&key),
                    value: Kept::Own(value),
                    nodes: Runs::default(),
                };
                if out.marks.insert((row, index), mark).is_some() {
                    return Err(reader.refusal_at(reader.at(), "a mark's stamp").into());
                }
                entries.push((row, index));
            }
            let mut end = 0u64;
            for _ in 0..reader.count()? {
                let start = end.checked_add(reader.u64()?);
                let stretch = start
                    .zip(reader.u64().ok())
                    .and_then(|(start, len)| Some((start, start.checked_add(len)?)));
                let held = reader.u32()?;
                let marked = stretch
                    .zip(entries.get(held as usize))
                    .and_then(|(stretch, dot)| Some((stretch, out.marks.get_mut(dot)?)));
                let Some(((start, stop), mark)) = marked else {
                    return Err(reader
                        .refusal_at(reader.at(), "a mark over live text")
                        .into());
                };
                if !Self::ordinals(lives, (start, stop), &mut mark.nodes) {
                    return Err(reader
                        .refusal_at(reader.at(), "a mark over live text")
                        .into());
                }
                end = stop;
            }
            for dot in &entries {
                if out.marks.get(dot).is_some_and(|mark| mark.nodes.is_empty()) {
                    out.marks.remove(dot);
                } else {
                    out.freshen(rows, *dot);
                }
            }
        }
        Ok(out)
    }

    /// docs/spec/fields/merge.yaml, Seed
    fn sow(
        &mut self,
        rows: &mut Rows,
        reader: &mut Reader<'_>,
        ids: &mut Writers,
    ) -> Result<(), Error> {
        let mut runs = reader.count()?;
        rows.reserve_sown(runs);
        let mut run: Option<(u32, u64, u64, u64, u32)> = None;
        let mut sown: Vec<(u32, u32, u32)> = Vec::new();
        self.pos.sow(&mut |node| {
            if run.is_none_or(|(_, past, ..)| u64::from(node) >= past) {
                if runs == 0 {
                    return Err(reader
                        .refusal_at(reader.at(), "a counter per live scalar")
                        .into());
                }
                runs -= 1;
                let writer = ids.read_writer(reader)?;
                let (packed, len) = (reader.u64()?, reader.u64()?);
                let (first, step) = (packed >> 2, packed & 3);
                if len == 0 || step > FALL {
                    return Err(reader
                        .refusal_at(reader.at(), "a counter per live scalar")
                        .into());
                }
                if first > SAFE >> 2 || first.checked_add(len).is_none_or(|end| end > SAFE) {
                    return Err(Error::limit("a seed's counter past its packing"));
                }
                let row = match step {
                    SAME => rows.seed(&writer, first, 0),
                    _ => rows.sow(&writer, first, (node, step == RISE)),
                };
                run = Some((node, u64::from(node).saturating_add(len), first, step, row));
            }
            match run {
                Some((start, _, first, step, row))
                    if step != FALL || first >= u64::from(node - start) =>
                {
                    match sown.last_mut() {
                        Some((held, at, len)) if *held == row && *at + *len == node => *len += 1,
                        _ => sown.push((row, node, 1)),
                    }
                    Ok(row)
                }
                _ => Err(reader
                    .refusal_at(reader.at(), "a counter per live scalar")
                    .into()),
            }
        })?;
        if runs > 0 {
            return Err(reader
                .refusal_at(reader.at(), "a counter per live scalar")
                .into());
        }
        self.sown = sown
            .into_iter()
            .map(|(row, first, len)| {
                let (low, high) = (rows.minted(row, first), rows.minted(row, first + len - 1));
                (low.max(high), row, first, len)
            })
            .collect();
        self.sown.sort_unstable();
        Ok(())
    }

    #[cfg(feature = "bench")]
    fn marks_plain(
        &mut self,
        reader: &mut Reader<'_>,
        lives: &[(u64, u32, u32)],
    ) -> Result<(), Refusal> {
        let mut index = 0;
        for _ in 0..reader.count()? {
            let key: Arc<str> = Arc::from(reader.text()?);
            for _ in 0..reader.count()? {
                let (start, len) = (reader.u64()?, reader.u64()?);
                let value = Value::read(reader)?;
                let mut nodes = Runs::default();
                let stop = start.checked_add(len);
                if !stop.is_some_and(|stop| Self::ordinals(lives, (start, stop), &mut nodes)) {
                    return Err(reader.refusal_at(reader.at(), "a mark over live text"));
                }
                let mark = Mark {
                    key: Arc::clone(&key),
                    value: Kept::Own(Some(value)),
                    nodes,
                };
                self.marks.insert((FLOOR, index), mark);
                self.fresh.insert((0, 0, FLOOR, index));
                index += 1;
            }
        }
        Ok(())
    }

    fn deleted(&self, rows: &Rows, seen: &Seen, node: u32) -> bool {
        self.deleters
            .get(&node)
            .is_some_and(|rows_by| rows_by.iter().any(|row| seen.knows(rows.dot(*row))))
    }

    /// docs/spec/fields/merge.yaml, Seed
    fn minted(&self, rows: &Rows, node: u32) -> Dot {
        rows.minted(self.pos.row(node), node)
    }

    fn visible(&self, rows: &Rows, seen: &Seen, node: u32) -> bool {
        seen.knows(self.minted(rows, node)) && !self.deleted(rows, seen, node)
    }

    pub(super) fn reached(&self, rows: &Rows, seen: &Seen, work: &mut Work) -> bool {
        self.pos
            .reached(&|node| seen.knows(self.minted(rows, node)), work)
    }

    pub(super) fn holds(&self, id: &Id) -> bool {
        self.pos.find(id).is_some()
    }

    fn freshen(&mut self, rows: &Rows, (row, index): Cover) {
        let (writer, counter) = rows.dot(row);
        self.fresh.insert((writer, counter, row, index));
    }

    fn touch(&mut self, row: u32, node: u32, len: u32) {
        self.touched.touch(row, node, len);
    }

    fn open(&mut self, dot: Cover) {
        if let Some(range) = self.ranges.insert(dot, Range::default()) {
            self.uncover(dot, &range);
        }
    }

    /// docs/spec/fields/merge.yaml, Pending
    fn close(&mut self, dot: Cover) -> Option<Range> {
        let range = self.ranges.remove(&dot)?;
        self.uncover(dot, &range);
        Some(range)
    }

    fn uncover(&mut self, dot: Cover, range: &Range) {
        for run in range.covered.iter() {
            self.covers.remove(run, dot);
        }
    }

    fn enlist(&mut self, (first, len): (u32, u32), covers: &[Cover]) -> Result<(), Error> {
        for cover in covers {
            self.ranges
                .get_mut(cover)
                .ok_or_else(|| Error::mismatch("a cover over a dot with no range"))?
                .covered
                .add(first, len);
        }
        Ok(())
    }

    fn own(&mut self, node: u32, dot: (u32, u32)) {
        if let Some(range) = self.ranges.get_mut(&dot) {
            range.nodes.insert(node);
        }
    }

    fn disown(&mut self, node: u32, dot: (u32, u32)) {
        if let Some(range) = self.ranges.get_mut(&dot) {
            range.nodes.remove(&node);
        }
    }

    fn cover(&mut self, spans: &[Span], cover: Cover) -> Result<(), Error> {
        for (first, len, _) in spans {
            self.covers.add((*first, *len), cover);
            self.enlist((*first, *len), &[cover])?;
        }
        Ok(())
    }

    fn covering(&self, node: u32) -> Vec<Cover> {
        self.covers.get(node).to_vec()
    }

    fn shared(&self, before: u32, after: u32) -> Vec<Cover> {
        let right = self.covers.get(after);
        self.covers
            .get(before)
            .iter()
            .filter(|cover| right.binary_search(cover).is_ok())
            .copied()
            .collect()
    }

    fn spread(&mut self, (start, len): (u32, u32), work: &mut Work) -> Result<(), Error> {
        if self.covers.is_empty() {
            return Ok(());
        }
        let (before, after) = self.pos.neighbours((start, len), work);
        let shared = self.shared(before, after);
        if shared.is_empty() {
            return Ok(());
        }
        self.enlist((start, len), &shared)?;
        self.covers.set((start, len), shared);
        Ok(())
    }

    fn refreshed(&mut self, rows: &Rows, at: usize, seen: &Seen, node: u32, work: &mut Work) {
        let flagged = !self.deleters.contains_key(&node);
        let visible = self.visible(rows, seen, node);
        let Self { pos, shifts, .. } = self;
        shifted(shifts, at).set(
            pos,
            (node, 1),
            (visible != flagged).then_some(visible),
            work,
        );
    }

    fn refresh(&mut self, node: u32, scope: &mut Scope<'_>) {
        for (at, lens) in scope.lenses.iter().enumerate() {
            self.refreshed(scope.rows, at, &lens.seen, node, scope.work);
        }
    }

    pub(super) fn absorb(
        &mut self,
        rows: &Rows,
        at: usize,
        seen: &Seen,
        row: u32,
        work: &mut Work,
    ) {
        let Some((first, more)) = self.touched.spans(row) else {
            return;
        };
        for (first, len) in std::iter::once(first).chain(more) {
            for node in first..first + len {
                if self.pos.live(node) {
                    self.refreshed(rows, at, seen, node, work);
                }
            }
        }
    }

    pub(super) fn forget(&mut self, row: u32) {
        self.touched.remove(row);
    }

    pub(super) fn blur(&mut self) {
        self.shifts.clear();
    }

    pub(super) fn insert(
        &mut self,
        (left, right, side): (Option<&Id>, Option<&Id>, Side),
        first: &Id,
        text: &str,
        (row, index): (u32, u32),
        holds: &Holds<'_>,
        scope: &mut Scope<'_>,
    ) -> Result<(), Error> {
        let len = u32::try_from(text.chars().count()).unwrap_or(NONE);
        let left = left.and_then(|id| self.pos.find(id)).unwrap_or(ROOT);
        let right = right.and_then(|id| self.pos.find(id)).unwrap_or(NONE);
        let start = self
            .pos
            .insert((left, right, side), (first, len), (row, true), scope.work);
        self.scalars.resize(self.pos.handles(), '\0');
        for (offset, scalar) in (0u32..).zip(text.chars()) {
            self.scalars[(start + offset) as usize] = scalar;
        }
        self.touch(row, start, len);
        self.spread((start, len), scope.work)?;
        for (at, lens) in scope.lenses.iter().enumerate() {
            if !lens.seen.knows(scope.rows.dot(row)) {
                let Self { pos, shifts, .. } = self;
                shifted(shifts, at).set(pos, (start, len), Some(false), scope.work);
            }
        }
        let dots = self.covering(start);
        if !dots.is_empty() {
            for node in start..start + len {
                self.spanned(node, &dots, (row, index), holds, scope);
            }
        }
        Ok(())
    }

    /// docs/spec/fields/merge.yaml, Dependents
    fn spanned(
        &mut self,
        node: u32,
        covers: &[Cover],
        minter: (u32, u32),
        holds: &Holds<'_>,
        scope: &mut Scope<'_>,
    ) {
        for (row, index) in covers {
            if let Some((frontier, Form::Delete { .. })) = holds(*row, *index) {
                let struck = self
                    .deleters
                    .get(&node)
                    .is_some_and(|held| held.contains(row));
                if !struck && Self::stands(frontier, (*row, *index), minter, scope.rows) {
                    self.strike(node, (*row, *index), scope);
                }
            }
        }
        for (row, index) in covers {
            self.remark(node, (*row, *index), minter, holds, scope.rows);
        }
    }

    fn stands(
        frontier: &Frontier,
        (by, index): (u32, u32),
        (row, at): (u32, u32),
        rows: &Rows,
    ) -> bool {
        if by == row {
            index > at
        } else {
            rows.names(frontier, rows.dot(by), rows.dot(row))
        }
    }

    pub(super) fn unseat(&mut self, first: &Id, len: u32, work: &mut Work) -> bool {
        for offset in (0..len).rev() {
            let Some(node) = self.pos.find(&first.add(offset)) else {
                return false;
            };
            if !self.pos.leaf(node) {
                return false;
            }
            for shifts in &mut self.shifts {
                shifts.drop(node);
            }
            self.pos.unseat(node, work);
        }
        true
    }

    /// docs/spec/fields/merge.yaml, Rigid
    pub(super) fn reseat(
        &mut self,
        (left, right, side): (Option<&Id>, Option<&Id>, Side),
        (first, len): (&Id, u32),
        (minter, carried): ((u32, u32), &[Cover]),
        holds: &Holds<'_>,
        scope: &mut Scope<'_>,
    ) -> Result<(), Error> {
        let left = left.and_then(|id| self.pos.find(id)).unwrap_or(ROOT);
        let right = right.and_then(|id| self.pos.find(id)).unwrap_or(NONE);
        self.pos
            .reseat((left, right, side), first, len, true, scope.work);
        let Some(start) = self.pos.find(first) else {
            return Ok(());
        };
        let (before, after) = self.pos.neighbours((start, len), scope.work);
        let shared = self.shared(before, after);
        for node in start..start + len {
            let was = self.covers.take(node);
            let mut covers = shared.clone();
            for cover in &was {
                if carried.binary_search(cover).is_ok() {
                    if let Err(at) = covers.binary_search(cover) {
                        covers.insert(at, *cover);
                    }
                } else if shared.binary_search(cover).is_err() {
                    self.left(node, *cover, holds);
                }
            }
            let fresh: Vec<Cover> = shared
                .iter()
                .filter(|cover| was.binary_search(cover).is_err())
                .copied()
                .collect();
            self.enlist((node, 1), &fresh)?;
            self.covers.set((node, 1), covers);
            self.spanned(node, &shared, minter, holds, scope);
            if self.deleters.contains_key(&node) {
                self.pos.show(node, false, scope.work);
            }
            self.refresh(node, scope);
        }
        Ok(())
    }

    fn left(&mut self, node: u32, (by, index): (u32, u32), holds: &Holds<'_>) {
        self.disown(node, (by, index));
        match holds(by, index) {
            Some((_, Form::Delete { .. })) => {
                if let Some(held) = self.deleters.get_mut(&node) {
                    held.retain(|row| *row != by);
                    if held.is_empty() {
                        self.deleters.remove(&node);
                    }
                }
            }
            Some((_, Form::Mark { .. })) => self.unmarked(node, (by, index)),
            _ => {}
        }
    }

    fn unmarked(&mut self, node: u32, dot: Cover) {
        if let Some(mark) = self.marks.get_mut(&dot) {
            mark.nodes.remove(node);
            if mark.nodes.is_empty() {
                self.marks.remove(&dot);
            }
        }
    }

    fn strike(&mut self, node: u32, (row, index): (u32, u32), scope: &mut Scope<'_>) {
        self.own(node, (row, index));
        let deleters = self.deleters.entry(node).or_default();
        deleters.push(row);
        if deleters.len() == 1 {
            self.pos.show(node, false, scope.work);
        }
        self.touch(row, node, 1);
        self.refresh(node, scope);
    }

    fn remark(
        &mut self,
        node: u32,
        (by, index): (u32, u32),
        changer: (u32, u32),
        holds: &Holds<'_>,
        rows: &Rows,
    ) {
        let Some((frontier, Form::Mark { key, .. })) = holds(by, index) else {
            return;
        };
        if !Self::stands(frontier, (by, index), changer, rows) {
            return;
        }
        let own = rows.dot(by);
        let visible = rows.names(frontier, own, self.minted(rows, node))
            && !self.deleters.get(&node).is_some_and(|held| {
                held.iter()
                    .any(|row| *row != by && rows.names(frontier, own, rows.dot(*row)))
            })
            && !self.covers.get(node).iter().any(|(own, earlier)| {
                *own == by
                    && *earlier < index
                    && matches!(holds(*own, *earlier), Some((_, Form::Delete { .. })))
            });
        let marked = self
            .marks
            .get(&(by, index))
            .is_some_and(|mark| mark.nodes.contains(node));
        if visible && !marked {
            self.marks
                .entry((by, index))
                .or_insert_with(|| Mark {
                    key: Arc::from(key.as_str()),
                    value: Kept::Row,
                    nodes: Runs::default(),
                })
                .nodes
                .add(node, 1);
            self.freshen(rows, (by, index));
        } else if !visible && marked {
            self.unmarked(node, (by, index));
        }
    }

    fn remarks(&mut self, node: u32, changer: (u32, u32), holds: &Holds<'_>, rows: &Rows) {
        for cover in self.covering(node) {
            self.remark(node, cover, changer, holds, rows);
        }
    }

    pub(super) fn minter(&self, rows: &Rows, id: &Id) -> Option<Dot> {
        self.pos.find(id).map(|node| self.minted(rows, node))
    }

    /// Whether `uninsert` takes the run whole: every child of its nodes is `row`'s, taken first.
    pub(super) fn bare(&self, first: &Id, len: u32, row: u32) -> bool {
        (0..len).all(|offset| {
            self.pos
                .find(&first.add(offset))
                .is_none_or(|node| self.pos.bare(node, row))
        })
    }

    pub(super) fn uninsert(&mut self, first: &Id, len: u32, work: &mut Work) -> bool {
        for offset in (0..len).rev() {
            let Some(node) = self.pos.find(&first.add(offset)) else {
                continue;
            };
            if !self.pos.leaf(node) {
                return false;
            }
            for shifts in &mut self.shifts {
                shifts.drop(node);
            }
            self.pos.unlink(node, work);
            self.deleters.remove(&node);
            for cover in self.covers.take(node) {
                self.unmarked(node, cover);
                self.disown(node, cover);
            }
        }
        true
    }

    fn range(&self, first: &Id, last: &Id, work: &mut Work) -> Vec<Span> {
        let (Some(from), Some(to)) = (self.pos.find(first), self.pos.find(last)) else {
            return Vec::new();
        };
        let mut spans = Vec::new();
        self.pos.range(from, to, work, &mut |first, len, shown| {
            spans.push((first, len, shown));
        });
        spans
    }

    /// The nodes of `spans` visible at `seen`: a shown node unless a row `seen` does not name
    /// minted it, a hidden one read node by node. A seeded run's nodes stay linked and its own, and
    /// its counters lie at or below the seed's floor, below any row folded since, so its unseen
    /// nodes are found by arithmetic on its counters.
    ///
    /// docs/spec/fields/conflicts.yaml, Marks
    fn seen_by(&self, rows: &Rows, seen: &Seen, spans: &[Span], work: &mut Work) -> Runs {
        let mut hidden = Runs::default();
        if let Some(through) = seen.through() {
            let mut at = 0;
            while let Some(((writer, _), ..)) = self.sown.get(at).copied() {
                let end = at + self.sown[at..].partition_point(|((held, _), ..)| *held <= writer);
                let known = through.get(writer as usize).copied();
                if let Some(known) = known {
                    at +=
                        self.sown[at..end].partition_point(|((_, counter), ..)| *counter <= known);
                }
                for (_, row, first, len) in self.sown[at..end].iter().copied() {
                    work.walked += 1;
                    let (from, to) = Self::unseen(rows, row, (first, len), known);
                    hidden.add(from, to - from);
                }
                at = end;
            }
        }
        for row in rows.unknown(seen) {
            for (first, len) in self.touched.runs(row) {
                for node in first..first + len {
                    if self.pos.live(node) && self.pos.row(node) == row {
                        hidden.add(node, 1);
                    }
                }
            }
        }
        let mut out = Runs::default();
        for (first, len, shown) in spans.iter().copied() {
            let end = first + len;
            if !shown {
                for node in first..end {
                    if self.visible(rows, seen, node) {
                        out.add(node, 1);
                    }
                }
                continue;
            }
            let mut at = first;
            for (from, held) in hidden.after(first) {
                if from >= end {
                    break;
                }
                if from > at {
                    out.add(at, from - at);
                }
                at = at.max(from + held);
            }
            if end > at {
                out.add(at, end - at);
            }
        }
        out
    }

    /// The nodes of a seeded run `first..first + len` whose counters pass `known`, its writer's
    /// counter in a frontier (`None`: unnamed): a run's counters are one, or rise or fall by one a
    /// node.
    fn unseen(rows: &Rows, row: u32, (first, len): (u32, u32), known: Option<u64>) -> (u32, u32) {
        let end = first + len;
        let Some(known) = known else {
            return (first, end);
        };
        let ((_, low), (_, high)) = (rows.minted(row, first), rows.minted(row, end - 1));
        let past = |counter: u64| {
            u32::try_from(counter.saturating_sub(known)).map_or(len, |past| past.min(len))
        };
        match low.cmp(&high) {
            Ordering::Equal => (first, end),
            Ordering::Less => (end - past(high), end),
            Ordering::Greater => (first, first + past(low)),
        }
    }

    pub(super) fn delete(
        &mut self,
        seen: &Seen,
        (first, last): (&Id, &Id),
        (row, index, pending): (u32, u32, bool),
        holds: &Holds<'_>,
        scope: &mut Scope<'_>,
    ) -> Result<(), Error> {
        self.open((row, index));
        let spans = self.range(first, last, scope.work);
        if pending {
            self.cover(&spans, (row, index))?;
        }
        for node in spans.iter().flat_map(|(first, len, _)| *first..first + len) {
            if seen.knows(self.minted(scope.rows, node)) {
                self.strike(node, (row, index), scope);
                self.remarks(node, (row, index), holds, scope.rows);
            }
        }
        Ok(())
    }

    pub(super) fn undelete(
        &mut self,
        (row, index): (u32, u32),
        holds: &Holds<'_>,
        scope: &mut Scope<'_>,
    ) {
        let Some(range) = self.close((row, index)) else {
            return;
        };
        for node in range.nodes {
            scope.work.walked += 1;
            let Some(held) = self.deleters.get_mut(&node) else {
                continue;
            };
            let Some(at) = held.iter().position(|by| *by == row) else {
                continue;
            };
            held.remove(at);
            if held.is_empty() {
                self.deleters.remove(&node);
                self.pos.show(node, true, scope.work);
            }
            self.refresh(node, scope);
            self.remarks(node, (row, index), holds, scope.rows);
        }
    }

    pub(super) fn mark(
        &mut self,
        seen: &Seen,
        (first, last): (&Id, &Id),
        (key, value): (&str, Option<&Value>),
        (row, index, pending): (u32, u32, bool),
        scope: &mut Scope<'_>,
    ) -> Result<(), Error> {
        self.open((row, index));
        let spans = self.range(first, last, scope.work);
        if pending {
            self.cover(&spans, (row, index))?;
        }
        let nodes = self.seen_by(scope.rows, seen, &spans, scope.work);
        if nodes.is_empty() {
            return Ok(());
        }
        if let Some(mark) = self.marks.get_mut(&(row, index)) {
            for (first, len) in nodes.iter() {
                mark.nodes.add(first, len);
            }
        } else {
            let mark = Mark {
                key: Arc::from(key),
                value: if pending {
                    Kept::Row
                } else {
                    Kept::Own(value.cloned())
                },
                nodes,
            };
            self.marks.insert((row, index), mark);
            self.freshen(scope.rows, (row, index));
        }
        Ok(())
    }

    pub(super) fn unmark(&mut self, (row, index): (u32, u32), work: &mut Work) {
        if self.close((row, index)).is_none() {
            return;
        }
        if let Some(mark) = self.marks.remove(&(row, index)) {
            work.walked += u64::try_from(mark.nodes.iter().count()).unwrap_or(u64::MAX);
        }
    }

    pub(super) fn keep(&mut self, dot: Cover, value: Option<Value>) {
        if let Some(mark) = self.marks.get_mut(&dot) {
            mark.value = Kept::Own(value);
        }
    }

    /// docs/spec/fields/merge.yaml, Pending
    pub(super) fn settled(&mut self, dot: Cover) {
        self.close(dot);
    }

    /// docs/spec/fields/merge.yaml, Filter
    pub(super) fn at(&self, lens: Option<usize>, rank: u64, work: &mut Work) -> Option<u32> {
        match lens.and_then(|at| self.shifts.get(at)) {
            Some(shifts) => shifts.seek(&self.pos, rank, work),
            None => self.pos.seek(rank, work),
        }
    }

    /// docs/spec/fields/conflicts.yaml, Origins
    pub(super) fn origin(
        &self,
        rows: &Rows,
        (seen, lens): (&Seen, Option<usize>),
        rank: u64,
        work: &mut Work,
    ) -> Option<(Option<Id>, Option<Id>, Side)> {
        let left = match rank {
            0 => ROOT,
            _ => self.at(lens, rank - 1, work)?,
        };
        let known = |node: u32| seen.knows(self.minted(rows, node));
        let (left, right, side) = self.pos.origin(left, &known, work);
        let id = |node: u32| (node != ROOT && node != NONE).then(|| self.pos.id(node));
        Some((id(left), id(right), side))
    }

    pub(super) fn id(&self, node: u32) -> Id {
        self.pos.id(node)
    }

    pub(super) fn ahead<'s>(
        &'s self,
        rows: &'s Rows,
        seen: &'s Seen,
        read: &'s Cell<u64>,
    ) -> impl Iterator<Item = char> + 's {
        self.pos
            .ahead()
            .filter_map(move |(node, shown)| self.scalar(rows, seen, read, node, shown))
    }

    pub(super) fn behind<'s>(
        &'s self,
        rows: &'s Rows,
        seen: &'s Seen,
        read: &'s Cell<u64>,
    ) -> impl Iterator<Item = char> + 's {
        self.pos
            .behind()
            .filter_map(move |(node, shown)| self.scalar(rows, seen, read, node, shown))
    }

    fn scalar(
        &self,
        rows: &Rows,
        seen: &Seen,
        read: &Cell<u64>,
        node: u32,
        shown: bool,
    ) -> Option<char> {
        read.set(read.get() + 1);
        let visible = if seen.whole() {
            shown
        } else {
            self.visible(rows, seen, node)
        };
        visible.then(|| self.scalars[node as usize])
    }

    pub(super) fn visibles(&self, rows: &Rows, seen: &Seen, read: &Cell<u64>) -> usize {
        if seen.whole() {
            usize::try_from(self.pos.shown()).unwrap_or(usize::MAX)
        } else {
            self.ahead(rows, seen, read).count()
        }
    }

    pub(super) fn rendered(
        &self,
        (rows, holds): (&Rows, &Holds<'_>),
        seen: &Seen,
        rich: bool,
        work: &mut Work,
        each: &mut dyn FnMut(char),
    ) -> Vec<Rendered> {
        let mut stretches: Vec<Rendered> = Vec::new();
        let mut open: BTreeMap<&str, (u64, &Value)> = BTreeMap::new();
        let mut changed = Vec::new();
        let mut rank = 0u64;
        let whole = seen.whole();
        let plain = FxHashMap::default();
        let marks = if rich { &self.marks } else { &plain };
        let spans: Vec<Span> = self.pos.spans().collect();
        Over::walk(rows, marks, &spans, &mut |over, at, shown| {
            work.rendered += 1;
            let visible = if whole {
                shown
            } else {
                self.visible(rows, seen, at)
            };
            if !visible {
                return true;
            }
            each(self.scalars[at as usize]);
            changed.clear();
            over.changed(&mut changed);
            for key in changed.iter().copied() {
                let won = over
                    .best(key, seen, work)
                    .and_then(|(dot, mark)| mark.value(dot, holds));
                if let (Some((_, held)), Some(value)) = (open.get(key), won)
                    && Values::same(held, value)
                {
                    continue;
                }
                if let Some((from, held)) = open.remove(key) {
                    stretches.push((from, rank, key.to_owned(), held.clone()));
                }
                if let Some(value) = won {
                    open.insert(key, (rank, value));
                }
            }
            rank += 1;
            true
        });
        for (key, (from, held)) in open {
            stretches.push((from, rank, key.to_owned(), held.clone()));
        }
        stretches.sort_by(|a, b| (a.0, &a.2).cmp(&(b.0, &b.2)));
        stretches
    }

    pub(super) fn value(
        &self,
        (rows, holds): (&Rows, &Holds<'_>),
        seen: &Seen,
        rich: bool,
        work: &mut Work,
    ) -> Value {
        let mut text = String::with_capacity(self.pos.len());
        let stretches = self.rendered((rows, holds), seen, rich, work, &mut |scalar| {
            text.push(scalar);
        });
        if !rich {
            return Value::String(text);
        }
        #[expect(
            clippy::cast_precision_loss,
            reason = "a text's ranks stay far below 2^52"
        )]
        let marks = stretches
            .into_iter()
            .map(|(from, to, key, value)| {
                let mut mark = Object::with_capacity(4);
                mark.insert("from", Value::Float64(from as f64));
                mark.insert("key", Value::String(key));
                mark.insert("to", Value::Float64(to as f64));
                mark.insert("value", value);
                Value::Object(mark)
            })
            .collect();
        let mut out = Object::with_capacity(2);
        out.insert("marks", Value::Array(marks));
        out.insert("text", Value::String(text));
        Value::Object(out)
    }

    /// docs/spec/fields/merge.yaml, Purged
    ///
    /// Only what a row covered since the last purge wrote can change: the nodes its touched set
    /// holds, and the keys of the marks made since.
    pub(super) fn purge(&mut self, rows: &Rows, covered: &dyn Fn(u32) -> bool, work: &mut Work) {
        for (first, len) in self.touched.take(covered) {
            for node in first..first + len {
                work.walked += 1;
                if let Some(deleters) = self.deleters.get_mut(&node)
                    && let Some(kept) = deleters.iter().copied().find(|row| covered(*row))
                {
                    deleters.retain(|row| *row == kept || !covered(*row));
                }
            }
        }
        self.trim(rows, covered, work);
    }

    /// Each covered mark keeps only the nodes where no later covered mark of its key lies over
    /// it: a newly covered mark is laid into its key's envelope, meeting only the kept runs it
    /// overlaps. Each writer's covered marks are a prefix of its marks in `fresh`, so a purge reads
    /// the marks it covers and one more a writer.
    ///
    /// docs/spec/fields/merge.yaml, Purged
    fn trim(&mut self, rows: &Rows, covered: &dyn Fn(u32) -> bool, work: &mut Work) {
        let mut taken: Vec<Fresh> = Vec::new();
        let mut next = self.fresh.first().map(|entry| entry.0);
        while let Some(writer) = next {
            next = None;
            for entry in self.fresh.range((writer, 0, 0, 0)..) {
                let (slot, counter, row, index) = *entry;
                if slot != writer {
                    next = Some(slot);
                    break;
                }
                work.walked += 1;
                let held =
                    rows.dot(row) == (slot, counter) && self.marks.contains_key(&(row, index));
                if held && !covered(row) {
                    next = self
                        .fresh
                        .range((writer + 1, 0, 0, 0)..)
                        .next()
                        .map(|entry| entry.0);
                    break;
                }
                taken.push(*entry);
            }
        }
        for entry in taken {
            self.fresh.remove(&entry);
            let (.., row, index) = entry;
            if rows.dot(row) == (entry.0, entry.1) {
                self.lay(rows, (row, index), work);
            }
        }
    }

    /// A newly covered mark laid into its key's envelope: over each kept run it overlaps, the later
    /// of the two keeps the nodes they share.
    fn lay(&mut self, rows: &Rows, dot: Cover, work: &mut Work) {
        let Self { marks, trimmed, .. } = self;
        let Some(mark) = marks.get(&dot) else {
            return;
        };
        let envelope = trimmed.entry(Arc::clone(&mark.key)).or_default();
        let runs: Vec<(u32, u32)> = mark.nodes.iter().collect();
        let mut kept = Runs::default();
        for (first, len) in runs {
            let end = first + len;
            let met: Vec<(u32, u32, Cover)> = envelope
                .range(first + 1..)
                .take_while(|(_, (start, _))| *start < end)
                .map(|(stop, (start, owner))| (*start, *stop, *owner))
                .collect();
            let mut at = first;
            for (start, stop, owner) in met {
                work.walked += 1;
                let (from, to) = (start.max(first), stop.min(end));
                let Some(held) = marks.get_mut(&owner) else {
                    envelope.remove(&stop);
                    continue;
                };
                if rows.order(owner, dot) == Ordering::Greater {
                    if from > at {
                        kept.add(at, from - at);
                    }
                    at = to;
                    continue;
                }
                envelope.remove(&stop);
                if start < from {
                    envelope.insert(from, (start, owner));
                }
                if to < stop {
                    envelope.insert(stop, (to, owner));
                }
                held.nodes.cut(from, to - from);
                if held.nodes.is_empty() {
                    marks.remove(&owner);
                }
            }
            if end > at {
                kept.add(at, end - at);
            }
        }
        if kept.is_empty() {
            marks.remove(&dot);
            return;
        }
        for (first, len) in kept.iter() {
            envelope.insert(first + len, (first, dot));
        }
        if let Some(mark) = marks.get_mut(&dot) {
            mark.nodes = kept;
        }
    }
}

#[cfg(feature = "bench")]
impl Text {
    pub(super) fn marks(&self) -> usize {
        self.marks.len()
    }

    pub(super) fn shed(&mut self, each: &mut dyn FnMut(&'static str)) {
        drop(std::mem::take(&mut self.scalars));
        each("scalars");
        drop(std::mem::take(&mut self.deleters));
        each("deleters");
        drop(std::mem::take(&mut self.marks));
        drop(std::mem::take(&mut self.fresh));
        drop(std::mem::take(&mut self.sown));
        drop(std::mem::take(&mut self.trimmed));
        each("marks");
        drop(std::mem::take(&mut self.touched));
        each("touched");
        drop(std::mem::take(&mut self.covers));
        drop(std::mem::take(&mut self.ranges));
        drop(std::mem::take(&mut self.shifts));
        each("covers");
        self.pos.shed(each);
    }

    pub(super) fn shape(&self, rows: &Rows, holds: &Holds<'_>, out: &mut value::Writer) {
        let mut over: FxHashMap<u32, Vec<(Cover, &Mark)>> = FxHashMap::default();
        let spans: Vec<Span> = self.pos.spans().collect();
        Over::walk(rows, &self.marks, &spans, &mut |marks, node, _| {
            let held: Vec<_> = marks.all().collect();
            if !held.is_empty() {
                over.insert(node, held);
            }
            true
        });
        for at in self.pos.ordered() {
            let (parent, side) = self.pos.parent(at);
            out.raw(&self.pos.id(at).bytes());
            out.raw(&self.pos.id(parent).bytes());
            out.bool(side == Side::Left);
            let (writer, counter) = rows.name(self.minted(rows, at));
            out.raw(&writer.0);
            out.u64(counter);
            let mut deleters: Vec<_> = self.deleters.get(&at).map_or_else(Vec::new, |by| {
                by.iter().map(|row| rows.name(rows.dot(*row))).collect()
            });
            deleters.sort_unstable();
            out.count(deleters.len());
            for (writer, counter) in deleters {
                out.raw(&writer.0);
                out.u64(counter);
            }
            let mut marks: Vec<_> = over
                .get(&at)
                .into_iter()
                .flatten()
                .map(|((row, index), mark)| {
                    (
                        rows.name(rows.dot(*row)),
                        *index,
                        &*mark.key,
                        mark.value((*row, *index), holds),
                    )
                })
                .collect();
            marks.sort_by_key(|mark| (mark.0, mark.1));
            out.count(marks.len());
            for ((writer, counter), index, key, value) in marks {
                out.raw(&writer.0);
                out.u64(counter);
                out.u32(index);
                out.str(key);
                out.option(value, &mut |out, value| value.write(out));
            }
        }
    }
}
