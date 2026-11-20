use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use rustc_hash::FxHashMap;
use value::{Object, Reader, Refusal, Value, Writer as Bytes};

use crate::error::Error;
use crate::id::{Id, SAFE, Writer};
use crate::v2::Rendered;
use crate::v2::codec::Writers;
use crate::values::Values;

use super::Work;
use super::keyed::{Entry, Register};
use super::keys::Keys;
use super::positions::{Positions, ROOT, Shifts};
use super::row::{Form, Frontier, Side};
use super::rows::{Dot, FLOOR, NONE, Rows, Scope, Seen};
use super::touched::Touched;

pub(super) type Lifted = Vec<(u32, Arc<str>, Vec<Entry>)>;

pub(super) type Holds<'a> = dyn Fn(u32, u32) -> Option<(&'a Frontier, &'a Form)> + 'a;

type Cover = (u32, u32);

/// docs/spec/fields/merge.yaml, Replaced
#[derive(Default)]
struct Range {
    nodes: BTreeSet<u32>,
    covered: Vec<u32>,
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
    entries: Vec<&'a Entry>,
    found: FxHashMap<(u32, u32), u32>,
    stretches: Vec<(u64, u64, u32)>,
}

impl<'a> Marked<'a> {
    fn mark(&mut self, entry: &'a Entry, ordinal: u64) {
        let next = u32::try_from(self.entries.len()).unwrap_or(NONE);
        let held = *self.found.entry((entry.row, entry.index)).or_insert(next);
        if held == next {
            self.entries.push(entry);
        }
        match self.stretches.last_mut() {
            Some((start, len, last)) if *start + *len == ordinal && *last == held => *len += 1,
            _ => self.stretches.push((ordinal, 1, held)),
        }
    }

    fn encode(self, rows: &Rows, out: &mut Bytes, ids: &mut Writers) -> Result<(), Error> {
        let mut order: Vec<u32> = (0..u32::try_from(self.entries.len()).unwrap_or(NONE)).collect();
        let dot = |at: &u32| {
            let entry = self.entries[*at as usize];
            (entry.row, entry.index)
        };
        order.sort_unstable_by(|a, b| rows.order(dot(a), dot(b)));
        let mut rank = vec![0; order.len()];
        for (at, held) in (0u32..).zip(&order) {
            rank[*held as usize] = at;
        }
        out.count(order.len());
        let mut stamp = 0;
        for held in order {
            let entry = self.entries[held as usize];
            let (at, writer, counter, index) = rows.key(entry.row, entry.index);
            if at > SAFE || counter > SAFE {
                return Err(Error::limit("a seed's mark past a safe integer"));
            }
            out.u64(at - stamp);
            stamp = at;
            ids.writer(out, &writer);
            out.u64(counter);
            out.u32(index);
            out.option(entry.value.as_ref(), &mut |out, value| value.write(out));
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
    marks: FxHashMap<u32, Keys>,
    touched: Touched,
    covers: FxHashMap<u32, Vec<Cover>>,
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
            touched: Touched::default(),
            covers: FxHashMap::default(),
            ranges: FxHashMap::default(),
            shifts: Vec::new(),
        }
    }

    /// docs/spec/fields/merge.yaml, Seed
    fn spelled(&self, rows: &Rows) -> (String, Vec<Sowing>, BTreeMap<&str, Marked<'_>>) {
        let mut live = String::new();
        let mut sown: Vec<Sowing> = Vec::new();
        let mut marks: BTreeMap<&str, Marked<'_>> = BTreeMap::new();
        let (mut ordinal, mut gap) = (0, 0);
        for (node, shown) in self.pos.ahead() {
            if !shown {
                gap += 1;
                continue;
            }
            live.push(self.scalars[node as usize]);
            let minted = self.minted(rows, node);
            if !sown.last_mut().is_some_and(|run| run.takes(minted, gap)) {
                sown.push(Sowing::new(minted));
            }
            gap = 0;
            for (key, register) in self.marks.get(&node).into_iter().flat_map(Keys::iter) {
                if let Some(entry) = register.top() {
                    marks.entry(key).or_default().mark(entry, ordinal);
                }
            }
            ordinal += 1;
        }
        (live, sown, marks)
    }

    /// docs/spec/fields/merge.yaml, Seed
    pub(super) fn encode(
        &self,
        rows: &Rows,
        out: &mut Bytes,
        ids: &mut Writers,
    ) -> Result<(), Error> {
        self.pos.encode(out, ids);
        let (live, sown, marks) = self.spelled(rows);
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
    pub(super) fn tally(&self, rows: &Rows) -> Sown {
        let (_, sown, marks) = self.spelled(rows);
        Sown {
            runs: sown.len(),
            stretches: marks.values().map(|marked| marked.stretches.len()).sum(),
            marks: marks.values().map(|marked| marked.entries.len()).sum(),
        }
    }

    #[cfg(feature = "bench")]
    pub(super) fn encode_plain(&self, out: &mut Bytes, ids: &mut Writers) {
        self.pos.encode(out, ids);
        let mut live = String::new();
        let mut marks: BTreeMap<&str, Vec<(u64, u64, &Value)>> = BTreeMap::new();
        let mut ordinal = 0;
        for (node, shown) in self.pos.ahead() {
            if !shown {
                continue;
            }
            live.push(self.scalars[node as usize]);
            for (key, register) in self.marks.get(&node).into_iter().flat_map(Keys::iter) {
                let Some(value) = register.winner() else {
                    continue;
                };
                let held = marks.entry(key).or_default();
                match held.last_mut() {
                    Some((start, len, last))
                        if *start + *len == ordinal && Values::same(last, value) =>
                    {
                        *len += 1;
                    }
                    _ => held.push((ordinal, 1, value)),
                }
            }
            ordinal += 1;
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

    fn live(&self, shown: usize) -> Vec<u32> {
        let mut live = Vec::with_capacity(shown);
        live.extend(
            self.pos
                .ahead()
                .filter_map(|(node, shown)| shown.then_some(node)),
        );
        live
    }

    #[cfg(feature = "bench")]
    pub(super) fn decode_plain(
        _: &mut Rows,
        reader: &mut Reader<'_>,
        ids: &mut Writers,
    ) -> Result<Self, Error> {
        let (mut out, shown) = Self::read(reader, ids)?;
        let live = out.live(shown);
        out.marks_plain(reader, &live)?;
        Ok(out)
    }

    pub(super) fn decode(
        rows: &mut Rows,
        reader: &mut Reader<'_>,
        ids: &mut Writers,
    ) -> Result<Self, Error> {
        let (mut out, shown) = Self::read(reader, ids)?;
        out.sow(rows, reader, ids)?;
        let mut index = None;
        for _ in 0..reader.count()? {
            let live: &Vec<u32> = index.get_or_insert_with(|| out.live(shown));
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
                entries.push((row, index, value));
            }
            let mut end = 0u64;
            for _ in 0..reader.count()? {
                let start = end.checked_add(reader.u64()?);
                let stretch = start
                    .zip(reader.u64().ok())
                    .and_then(|(start, len)| Some((start, start.checked_add(len)?)));
                let held = reader.u32()?;
                let (Some((start, stop)), Some((row, index, value))) =
                    (stretch, entries.get(held as usize))
                else {
                    return Err(reader
                        .refusal_at(reader.at(), "a mark over live text")
                        .into());
                };
                for ordinal in start..stop {
                    let node = usize::try_from(ordinal)
                        .ok()
                        .and_then(|ordinal| live.get(ordinal))
                        .ok_or_else(|| reader.refusal_at(reader.at(), "a mark over live text"))?;
                    out.marks
                        .entry(*node)
                        .or_default()
                        .insert(Arc::clone(&key), Register::at(*row, *index, value.clone()));
                }
                end = stop;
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
        Ok(())
    }

    #[cfg(feature = "bench")]
    fn marks_plain(&mut self, reader: &mut Reader<'_>, live: &[u32]) -> Result<(), Refusal> {
        for _ in 0..reader.count()? {
            let key: Arc<str> = Arc::from(reader.text()?);
            for _ in 0..reader.count()? {
                let (start, len) = (reader.u64()?, reader.u64()?);
                let value = Value::read(reader)?;
                for ordinal in start..start + len {
                    let node = usize::try_from(ordinal)
                        .ok()
                        .and_then(|ordinal| live.get(ordinal))
                        .ok_or_else(|| reader.refusal_at(reader.at(), "a mark over live text"))?;
                    self.marks
                        .entry(*node)
                        .or_default()
                        .insert(Arc::clone(&key), Register::seeded(Some(value.clone())));
                }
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
        for node in &range.covered {
            if let Some(covers) = self.covers.get_mut(node)
                && let Ok(at) = covers.binary_search(&dot)
            {
                covers.remove(at);
                if covers.is_empty() {
                    self.covers.remove(node);
                }
            }
        }
    }

    fn enlist(&mut self, node: u32, covers: &[Cover]) -> Result<(), Error> {
        for cover in covers {
            self.ranges
                .get_mut(cover)
                .ok_or_else(|| Error::mismatch("a cover over a dot with no range"))?
                .covered
                .push(node);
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

    fn cover(&mut self, node: u32, cover: Cover) -> Result<(), Error> {
        let covers = self.covers.entry(node).or_default();
        if let Err(at) = covers.binary_search(&cover) {
            covers.insert(at, cover);
            self.enlist(node, &[cover])?;
        }
        Ok(())
    }

    fn covering(&self, node: u32) -> Vec<Cover> {
        self.covers.get(&node).cloned().unwrap_or_default()
    }

    fn shared(&self, before: u32, after: u32) -> Vec<Cover> {
        let (Some(left), Some(right)) = (self.covers.get(&before), self.covers.get(&after)) else {
            return Vec::new();
        };
        left.iter()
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
        for node in start..start + len {
            self.covers.insert(node, shared.clone());
            self.enlist(node, &shared)?;
        }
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
            let was = self.covers.remove(&node).unwrap_or_default();
            let mut covers = shared.clone();
            for cover in &was {
                if carried.binary_search(cover).is_ok() {
                    if let Err(at) = covers.binary_search(cover) {
                        covers.insert(at, *cover);
                    }
                } else if shared.binary_search(cover).is_err() {
                    self.left(node, *cover, holds, scope.rows);
                }
            }
            let fresh: Vec<Cover> = shared
                .iter()
                .filter(|cover| was.binary_search(cover).is_err())
                .copied()
                .collect();
            self.enlist(node, &fresh)?;
            if !covers.is_empty() {
                self.covers.insert(node, covers);
            }
            self.spanned(node, &shared, minter, holds, scope);
            if self.deleters.contains_key(&node) {
                self.pos.show(node, false, scope.work);
            }
            self.refresh(node, scope);
        }
        Ok(())
    }

    fn left(&mut self, node: u32, (by, index): (u32, u32), holds: &Holds<'_>, rows: &Rows) {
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
            Some((_, Form::Mark { key, .. })) => self.unmarked(node, key, (by, index), rows),
            _ => {}
        }
    }

    fn unmarked(&mut self, node: u32, key: &str, (by, index): (u32, u32), rows: &Rows) {
        if let Some(marks) = self.marks.get_mut(&node) {
            if let Some(register) = marks.get_mut(key) {
                register.drop(rows, by, index);
                if register.is_empty() {
                    marks.remove(key);
                }
            }
            if marks.is_empty() {
                self.marks.remove(&node);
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
        let Some((frontier, Form::Mark { key, value, .. })) = holds(by, index) else {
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
            && !self.covers.get(&node).is_some_and(|covers| {
                covers.iter().any(|(own, earlier)| {
                    *own == by
                        && *earlier < index
                        && matches!(holds(*own, *earlier), Some((_, Form::Delete { .. })))
                })
            });
        let marked = self
            .marks
            .get(&node)
            .and_then(|marks| marks.get(key.as_str()))
            .is_some_and(|register| register.holds(rows, by, index));
        if visible && !marked {
            self.own(node, (by, index));
            self.marks
                .entry(node)
                .or_default()
                .slot(Arc::from(key.as_str()))
                .push(rows, by, index, value.clone());
        } else if !visible && marked {
            self.disown(node, (by, index));
            self.unmarked(node, key, (by, index), rows);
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
            self.marks.remove(&node);
            for cover in self.covers.remove(&node).unwrap_or_default() {
                self.disown(node, cover);
            }
        }
        true
    }

    pub(super) fn range(&self, first: &Id, last: &Id, work: &mut Work) -> Vec<u32> {
        let (Some(from), Some(to)) = (self.pos.find(first), self.pos.find(last)) else {
            return Vec::new();
        };
        let mut nodes = Vec::new();
        self.pos.range(from, to, work, &mut |node| nodes.push(node));
        nodes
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
        for node in self.range(first, last, scope.work) {
            if pending {
                self.cover(node, (row, index))?;
            }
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
        let key: Arc<str> = Arc::from(key);
        self.open((row, index));
        for node in self.range(first, last, scope.work) {
            if pending {
                self.cover(node, (row, index))?;
            }
            if self.visible(scope.rows, seen, node) {
                self.own(node, (row, index));
                self.marks
                    .entry(node)
                    .or_default()
                    .slot(Arc::clone(&key))
                    .push(scope.rows, row, index, value.cloned());
            }
        }
        Ok(())
    }

    pub(super) fn unmark(&mut self, rows: &Rows, (row, index): (u32, u32), work: &mut Work) {
        let Some(range) = self.close((row, index)) else {
            return;
        };
        for node in range.nodes {
            work.walked += 1;
            if let Some(held) = self.marks.get_mut(&node) {
                held.retain(&mut |register| {
                    register.drop(rows, row, index);
                    !register.is_empty()
                });
                if held.is_empty() {
                    self.marks.remove(&node);
                }
            }
        }
    }

    /// docs/spec/fields/merge.yaml, Pending
    pub(super) fn settled(&mut self, dot: Cover) {
        self.close(dot);
    }

    pub(super) fn lift(
        &mut self,
        rows: &Rows,
        row: u32,
        (first, last): (&Id, &Id),
        work: &mut Work,
    ) -> Lifted {
        let mut lifted = Vec::new();
        for node in self.range(first, last, work) {
            for (key, register) in self
                .marks
                .get_mut(&node)
                .into_iter()
                .flat_map(Keys::iter_mut)
            {
                let taken = register.take(rows, row);
                if !taken.is_empty() {
                    lifted.push((node, Arc::clone(key), taken));
                }
            }
        }
        lifted
    }

    pub(super) fn land(&mut self, rows: &Rows, lifted: Lifted) {
        for (node, key, entries) in lifted {
            self.marks
                .entry(node)
                .or_default()
                .slot(key)
                .put(rows, entries);
        }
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
        rows: &Rows,
        seen: &Seen,
        rich: bool,
        work: &mut Work,
        each: &mut dyn FnMut(char),
    ) -> Vec<Rendered> {
        let mut stretches: Vec<Rendered> = Vec::new();
        let mut open: BTreeMap<Arc<str>, (u64, Value)> = BTreeMap::new();
        let mut winners: Vec<(&Arc<str>, &Value)> = Vec::new();
        let mut rank = 0u64;
        let whole = seen.whole();
        self.pos.each(work, &mut |at, shown, work| {
            let visible = if whole {
                shown
            } else {
                self.visible(rows, seen, at)
            };
            if !visible {
                return true;
            }
            each(self.scalars[at as usize]);
            let marked = rich.then(|| self.marks.get(&at)).flatten();
            if marked.is_some() || !open.is_empty() {
                winners.clear();
                for (key, register) in marked.into_iter().flat_map(Keys::iter) {
                    if let Some(value) = register.value(rows, seen, work) {
                        winners.push((key, value));
                    }
                }
                open.retain(|key, (from, held)| {
                    let same = winners
                        .iter()
                        .any(|(won, value)| *won == key && Values::same(value, held));
                    if !same {
                        stretches.push((*from, rank, key.to_string(), held.clone()));
                    }
                    same
                });
                for (key, value) in &winners {
                    if !open.contains_key(*key) {
                        open.insert(Arc::clone(key), (rank, (*value).clone()));
                    }
                }
            }
            rank += 1;
            true
        });
        for (key, (from, held)) in open {
            stretches.push((from, rank, key.to_string(), held));
        }
        stretches.sort_by(|a, b| (a.0, &a.2).cmp(&(b.0, &b.2)));
        stretches
    }

    pub(super) fn value(&self, rows: &Rows, seen: &Seen, rich: bool, work: &mut Work) -> Value {
        let mut text = String::with_capacity(self.pos.len());
        let stretches = self.rendered(rows, seen, rich, work, &mut |scalar| text.push(scalar));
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
    pub(super) fn purge(&mut self, covered: &dyn Fn(u32) -> bool) {
        self.touched.retain(&|row| !covered(row));
        for deleters in self.deleters.values_mut() {
            if let Some(kept) = deleters.iter().copied().find(|row| covered(*row)) {
                deleters.retain(|row| *row == kept || !covered(*row));
            }
        }
        for marks in self.marks.values_mut() {
            for register in marks.values_mut() {
                register.purge(covered);
            }
        }
    }
}

#[cfg(feature = "bench")]
impl Text {
    pub(super) fn shed(&mut self, each: &mut dyn FnMut(&'static str)) {
        drop(std::mem::take(&mut self.scalars));
        each("scalars");
        drop(std::mem::take(&mut self.deleters));
        each("deleters");
        drop(std::mem::take(&mut self.marks));
        each("marks");
        drop(std::mem::take(&mut self.touched));
        each("touched");
        drop(std::mem::take(&mut self.covers));
        drop(std::mem::take(&mut self.ranges));
        drop(std::mem::take(&mut self.shifts));
        each("covers");
        self.pos.shed(each);
    }

    pub(super) fn shape(&self, rows: &Rows, out: &mut value::Writer) {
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
            let mut marks: Vec<_> = self
                .marks
                .get(&at)
                .into_iter()
                .flat_map(Keys::iter)
                .flat_map(|(key, register)| {
                    register.entries().iter().map(move |entry| {
                        (
                            rows.name(rows.dot(entry.row)),
                            entry.index,
                            key,
                            entry.value.as_ref(),
                        )
                    })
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
