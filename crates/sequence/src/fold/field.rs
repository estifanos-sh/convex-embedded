use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use rustc_hash::FxHashMap;
use value::{Limits, Object, Reader, Value, Writer as Bytes};

use crate::codec::Writers;
use crate::diff::Diff;
use crate::error::Error;
use crate::id::{Id, SAFE, Writer};
use crate::key::Key;
use crate::mint::Mint;
use crate::op::{Change, Edit, Path, Step};
use crate::schema::Kind;
use crate::values::Values;

use super::Work;
use super::keyed::{Count, Entry, Map, Register, Set};
use super::list::{List, Move, Overlay};
use super::reach::Reach;
use super::row::{Form, Frontier, Op, Row, Side};
use super::rows::{Dot, Lens, NOBODY, NONE, PENDING, Rows, Scope, Seen};
#[cfg(feature = "bench")]
use super::text::Sown;
use super::text::{Holds, Text};
use super::view::View;

pub(super) enum Container {
    Text(Box<Text>),
    List(List),
    Map(Map),
    Set(Set),
    Count(Count),
    Cell(Register),
}

impl Container {
    /// docs/spec/fields/kinds.yaml, Unwritten
    pub(super) fn reached(&self, rows: &Rows, seen: &Seen, work: &mut Work) -> bool {
        if seen.whole() {
            return true;
        }
        match self {
            Self::Text(text) => text.reached(rows, seen, work),
            Self::List(list) => list.reached(rows, seen, work),
            Self::Map(map) => map.reached(rows, seen, work),
            Self::Set(set) => set.reached(rows, seen, work),
            Self::Count(count) => count.reached(rows, seen, work),
            Self::Cell(register) => register.best(rows, seen, work).is_some(),
        }
    }

    /// docs/spec/fields/kinds.yaml, Unwritten
    pub(super) fn renders(
        containers: &BTreeMap<Path, Self>,
        (rows, seen): (&Rows, &Seen),
        path: &[Step],
        kind: Option<&Kind>,
        work: &mut Work,
    ) -> bool {
        if containers
            .get(path)
            .is_some_and(|held| held.reached(rows, seen, work))
        {
            return true;
        }
        let Some(Kind::Map(fields)) = kind else {
            return false;
        };
        fields.iter().any(|(key, nested)| {
            Self::renders(
                containers,
                (rows, seen),
                &Step::child(path, Step::Key(key.clone())),
                Some(nested),
                work,
            )
        })
    }
}

enum Slot {
    Key(String),
    Member(Vec<u8>),
    Cell,
}

enum Lifted {
    Entries(Path, Slot, Vec<Entry>),
    Counts(Path, Vec<(u32, u32, i64)>),
    Moves(Path, Vec<Move>, Vec<Id>),
}

#[derive(Clone, Copy)]
enum Admit<'a> {
    Apply,
    Hold,
    Restore(&'a Writer),
}

type Standing = (u64, u32, u64);

type Seat = (u64, u32, u64, u32);

type Spelled = fn(&Text, (&Rows, &Holds<'_>), &mut Bytes, &mut Writers) -> Result<(), Error>;

struct Carry<'a> {
    path: &'a Path,
    first: Id,
    last: u64,
    was: Option<Id>,
    moved: bool,
    now: Option<Id>,
    impure: bool,
}

struct Held {
    authored: bool,
    stamp: u64,
    order: u64,
    frontier: Frontier,
    ops: Arc<[Op]>,
    at: Option<u32>,
}

/// docs/spec/fields/merge.yaml, Fold
pub struct Fold {
    kind: Kind,
    level: usize,
    rows: Rows,
    containers: BTreeMap<Path, Container>,
    held: BTreeMap<Dot, Held>,
    named: BTreeSet<(Id, u32, u64, u32, bool)>,
    knowers: BTreeSet<(u32, u64, u32, u64)>,
    out: BTreeSet<Dot>,
    /// The rows in the fold a row out of it can hold out: never an authored one.
    liable: BTreeSet<Dot>,
    reach: Reach,
    lenses: Vec<Lens>,
    order: u64,
    pub work: Work,
}

struct Render<'a> {
    rows: &'a Rows,
    holds: &'a Holds<'a>,
    containers: &'a BTreeMap<Path, Container>,
    seen: &'a Seen,
    work: &'a mut Work,
    bound: usize,
}

/// What a held row's op at an index holds, beside the frontier the row was written against.
fn holding<'a: 'r, 'r>(
    rows: &'a Rows,
    held: &'a BTreeMap<Dot, Held>,
) -> impl Fn(u32, u32) -> Option<(&'r Frontier, &'r Form)> + 'a {
    move |row, index| {
        let meta = rows.metas.get(row as usize)?;
        let by = held.get(&(meta.writer, meta.counter))?;
        Some((&by.frontier, &by.ops.get(index as usize)?.form))
    }
}

fn ordinal(at: usize) -> u32 {
    u32::try_from(at).unwrap_or(NONE)
}

impl Fold {
    /// docs/spec/runtime/limits/fields.yaml, Depth: the level of a value at a document's top key,
    /// under its object at level 1.
    pub const TOP: usize = 2;

    #[must_use]
    pub fn new(kind: Kind, level: usize) -> Self {
        Self {
            kind,
            level,
            rows: Rows::default(),
            containers: BTreeMap::new(),
            held: BTreeMap::new(),
            named: BTreeSet::new(),
            knowers: BTreeSet::new(),
            out: BTreeSet::new(),
            liable: BTreeSet::new(),
            reach: Reach::default(),
            lenses: Vec::new(),
            order: 0,
            work: Work::default(),
        }
    }

    /// docs/spec/fields/merge.yaml, Seed
    pub fn encode(&self) -> Result<Vec<u8>, Error> {
        self.spell(|text, (rows, holds), out, ids| text.encode(rows, holds, out, ids))
    }

    /// Round 3's seed (live text and value marks alone), the merge race's control arm.
    #[cfg(feature = "bench")]
    pub fn encode_plain(&self) -> Result<Vec<u8>, Error> {
        self.spell(|text, (rows, holds), out, ids| {
            text.encode_plain(rows, holds, out, ids);
            Ok(())
        })
    }

    #[cfg(feature = "bench")]
    pub fn decode_plain(kind: Kind, level: usize, bytes: &[u8]) -> Result<Self, Error> {
        Self::load(kind, level, bytes, Text::decode_plain)
    }

    fn spell(&self, spelled: Spelled) -> Result<Vec<u8>, Error> {
        if !self.held.is_empty() {
            return Err(Error::mismatch("a snapshot of a pending row"));
        }
        let mut out = Bytes::new();
        let mut ids = Writers::default();
        let holds = holding(&self.rows, &self.held);
        self.rows.encode(&mut out, &mut ids, !self.viewed());
        let kept: Vec<_> = self
            .containers
            .iter()
            .filter(|(path, _)| !self.under(path, List::retired))
            .collect();
        out.count(kept.len());
        for (path, container) in kept {
            Step::write(path, &mut out, &mut ids);
            match container {
                Container::Text(text) => spelled(text, (&self.rows, &holds), &mut out, &mut ids)?,
                Container::List(list) => list.encode(&mut out, &mut ids),
                Container::Map(map) => {
                    let kind = Kind::at(&self.kind, path);
                    map.encode(&mut out, &|key| {
                        kind.and_then(|kind| kind.field(key)).is_some()
                    });
                }
                Container::Set(set) => set.encode(&mut out),
                Container::Count(count) => count.encode(&mut out),
                Container::Cell(register) => register.encode(&mut out),
            }
        }
        Ok(out.finish())
    }

    pub fn decode(kind: Kind, level: usize, bytes: &[u8]) -> Result<Self, Error> {
        Self::load(kind, level, bytes, Text::decode)
    }

    fn load(
        kind: Kind,
        level: usize,
        bytes: &[u8],
        loaded: fn(&mut Rows, &mut Reader<'_>, &mut Writers) -> Result<Text, Error>,
    ) -> Result<Self, Error> {
        let mut reader = Reader::new(bytes);
        let mut ids = Writers::default();
        let mut rows = Rows::decode(
            &mut reader,
            &mut ids,
            !matches!(kind, Kind::Text | Kind::Rich),
        )?;
        let mut containers = BTreeMap::new();
        for _ in 0..reader.count()? {
            let path = Step::read(&mut reader, &mut ids)?;
            let container = match Kind::at(&kind, &path) {
                Some(Kind::Text | Kind::Rich) => {
                    Container::Text(Box::new(loaded(&mut rows, &mut reader, &mut ids)?))
                }
                Some(Kind::List(_)) => Container::List(List::decode(&mut reader, &mut ids, false)?),
                Some(Kind::Tree(_)) => Container::List(List::decode(&mut reader, &mut ids, true)?),
                Some(Kind::Set) => Container::Set(Set::decode(&mut reader)?),
                Some(Kind::Count) => Container::Count(Count::decode(&mut reader)?),
                Some(Kind::Cell) => Container::Cell(Register::decode(&mut reader)?),
                Some(_) => Container::Map(Map::decode(&mut reader)?),
                None => return Err(Error::mismatch("a path the schema does not declare")),
            };
            containers.insert(path, container);
        }
        reader.finish()?;
        Ok(Self {
            rows,
            containers,
            ..Self::new(kind, level)
        })
    }

    /// docs/spec/fields/merge.yaml, Seed
    const fn viewed(&self) -> bool {
        matches!(self.kind, Kind::Text | Kind::Rich)
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn beneath_floor() -> Error {
        Error::mismatch("a frontier or stamp below its snapshot's floor")
    }

    #[must_use]
    pub fn holds(&self, writer: &Writer, counter: u64) -> bool {
        self.rows.find(writer, counter).is_some() || self.rows.floored(writer, counter)
    }

    #[must_use]
    pub fn items(&self) -> usize {
        self.containers
            .values()
            .map(|container| match container {
                Container::Text(text) => text.pos.len(),
                Container::List(list) => list.len(),
                _ => 0,
            })
            .sum()
    }

    /// docs/spec/fields/ids.yaml, Mismatch
    pub fn apply(&mut self, row: &Row) -> Result<(), Error> {
        self.admit(row, Admit::Apply)
    }

    pub fn hold(&mut self, row: &Row) -> Result<(), Error> {
        self.admit(row, Admit::Hold)
    }

    /// docs/spec/fields/merge.yaml, Replaced: holds `row` as `reader` held it before it reopened,
    /// out of the fold while what it names is gone, until that returns or its answer arrives.
    pub fn restore(&mut self, row: &Row, reader: &Writer) -> Result<(), Error> {
        self.admit(row, Admit::Restore(reader))
    }

    /// docs/spec/fields/merge.yaml, Replaced: folds each row `restore` held out, in the order it
    /// was held, once every row it stands on is restored.
    pub fn refold(&mut self) -> Result<(), Error> {
        let mut out: Vec<(u64, Dot)> = self
            .held
            .iter()
            .filter(|(_, held)| held.at.is_none())
            .map(|(dot, held)| (held.order, *dot))
            .collect();
        out.sort_unstable();
        let mut jobs = BTreeSet::new();
        let mut failed = None;
        for (_, dot) in out {
            if self.held.get(&dot).is_some_and(|held| held.at.is_none())
                && let Err(error) = self.rehold(dot, &mut jobs)
            {
                failed.get_or_insert(error);
            }
        }
        while let Some(key) = jobs.pop_first() {
            let dot = (key.1, key.2);
            if self.held.get(&dot).is_some_and(|held| held.at.is_none())
                && let Err(error) = self.rehold(dot, &mut jobs)
            {
                failed.get_or_insert(error);
            }
        }
        failed.map_or(Ok(()), Err)
    }

    fn admit(&mut self, row: &Row, admit: Admit<'_>) -> Result<(), Error> {
        if self.rows.floored(&row.writer, row.counter) {
            return Ok(());
        }
        if !self.viewed()
            && (self.rows.below(&row.frontier, Some(&row.writer)) || self.rows.sunk(row.stamp))
        {
            return Err(Self::beneath_floor());
        }
        if let Some(at) = self.rows.find(&row.writer, row.counter) {
            return if self.rows.metas[at as usize].sum == Op::sum(&row.ops) {
                Ok(())
            } else {
                Err(Error::mismatch("a row held under other ops"))
            };
        }
        if !self.ready(row) || (matches!(admit, Admit::Apply) && self.waits(row)) {
            return Err(Error::missing("a row before a row its frontier names"));
        }
        let restored = match admit {
            Admit::Restore(reader) => Some(*reader == row.writer),
            Admit::Apply | Admit::Hold => None,
        };
        let behind = row.counter <= self.rows.highest(&row.writer);
        if behind && restored.is_none() {
            return Err(Self::behind());
        }
        let authored = restored == Some(true);
        let slot = self.rows.slot(&row.writer);
        let at = if behind
            || (!authored
                && !matches!(admit, Admit::Apply)
                && self.blocked((slot, row.counter), &row.frontier))
        {
            None
        } else {
            let folded = self.fold(
                row.writer,
                row.counter,
                row.stamp,
                &row.frontier,
                &row.ops,
                !matches!(admit, Admit::Apply),
            );
            match folded? {
                Ok(at) => Some(at),
                Err(_) if restored.is_some() && self.gone(&row.ops) => None,
                Err(refused) => return Err(Self::of(refused, row)),
            }
        };
        let mut jobs = BTreeSet::new();
        if matches!(admit, Admit::Apply) {
            self.answer(&row.frontier, &mut jobs);
        } else {
            self.order += 1;
            self.enter(
                (slot, row.counter),
                Held {
                    authored,
                    stamp: row.stamp,
                    order: self.order,
                    frontier: row.frontier.clone(),
                    ops: Arc::from(row.ops.as_slice()),
                    at,
                },
            );
        }
        if at.is_some() {
            self.waiters((slot, row.counter), &mut jobs);
        }
        self.rejoin(&mut jobs)
    }

    /// An inner refusal is an op the field does not hold, the row undone; an outer, a broken fold.
    fn fold(
        &mut self,
        writer: Writer,
        counter: u64,
        stamp: u64,
        frontier: &Frontier,
        ops: &[Op],
        pending: bool,
    ) -> Result<Result<u32, Error>, Error> {
        let at = self.rows.add(&writer, counter, stamp);
        self.rows.metas[at as usize].sum = Op::sum(ops);
        self.rows.metas[at as usize].pending = pending;
        let seen = self.rows.knows(frontier, at);
        for (op_at, op) in ops.iter().enumerate() {
            if self.under(&op.path, List::stripped) {
                continue;
            }
            if let Err(error) = self.check(op) {
                for (undo, op) in ops[..op_at].iter().enumerate().rev() {
                    self.unput(op, at, ordinal(undo));
                }
                self.forget(at);
                return Ok(Err(error));
            }
            self.put(op, &seen, at, ordinal(op_at), pending)?;
        }
        self.reach.seal();
        if !pending {
            self.settled(at, ops);
        }
        Ok(Ok(at))
    }

    /// A settling row's marks take their values out of its ops as the ops leave the held rows,
    /// the row's alone by then: a mark a record authors never copies its value.
    fn keep(&mut self, at: u32, ops: &mut Arc<[Op]>) -> Result<(), Error> {
        let ops =
            Arc::get_mut(ops).ok_or_else(|| Error::mismatch("a settled row's ops held twice"))?;
        for (index, op) in (0u32..).zip(ops.iter_mut()) {
            if let (Form::Mark { value, .. }, Some(Container::Text(text))) =
                (&mut op.form, self.containers.get_mut(&op.path))
            {
                text.keep((at, index), value.take());
            }
        }
        Ok(())
    }

    fn settled(&mut self, at: u32, ops: &[Op]) {
        for (index, op) in ops.iter().enumerate() {
            if let (Form::Delete { .. } | Form::Mark { .. }, Some(Container::Text(text))) =
                (&op.form, self.containers.get_mut(&op.path))
            {
                text.settled((at, ordinal(index)));
            }
        }
    }

    fn forget(&mut self, at: u32) {
        for path in self.reach.take(at) {
            match self.containers.get_mut(&path) {
                Some(Container::Text(text)) => text.forget(at),
                Some(Container::List(list)) => list.forget(at),
                _ => {}
            }
        }
        self.rows.forget(at);
    }

    fn enroll(&mut self, (slot, counter): Dot, ops: &[Op]) {
        for (index, op) in (0u32..).zip(ops) {
            op.names(&mut |id, seated| {
                self.named.insert((id, slot, counter, index, seated));
            });
        }
    }

    fn disenroll(&mut self, (slot, counter): Dot, ops: &[Op]) {
        for (index, op) in (0u32..).zip(ops) {
            op.names(&mut |id, seated| {
                self.named.remove(&(id, slot, counter, index, seated));
            });
        }
    }

    fn enter(&mut self, dot: Dot, held: Held) {
        self.enroll(dot, &held.ops);
        for (writer, counter) in held.frontier.entries() {
            let slot = self.rows.slot(writer);
            if slot != dot.0 && !held.authored {
                self.knowers.insert((slot, *counter, dot.0, dot.1));
            }
        }
        if held.at.is_none() {
            self.out.insert(dot);
        } else if !held.authored {
            self.liable.insert(dot);
        }
        self.held.insert(dot, held);
    }

    fn leave(&mut self, dot: Dot) -> Option<Held> {
        let held = self.held.remove(&dot)?;
        self.disenroll(dot, &held.ops);
        if !held.authored {
            for (writer, counter) in held.frontier.entries() {
                if let Some(slot) = self.rows.known(writer) {
                    self.knowers.remove(&(slot, *counter, dot.0, dot.1));
                }
            }
        }
        self.out.remove(&dot);
        self.liable.remove(&dot);
        Some(held)
    }

    /// docs/spec/fields/merge.yaml, Withheld
    fn blocked(&self, (slot, counter): Dot, frontier: &Frontier) -> bool {
        let out = |slot: u32, writer: &Writer, through: u64| {
            let answered = self.rows.answered(writer);
            answered < through
                && self
                    .out
                    .range((slot, answered + 1)..=(slot, through))
                    .next()
                    .is_some()
        };
        let own = self.rows.named(slot);
        out(slot, own, counter.saturating_sub(1))
            || frontier.entries().iter().any(|(writer, through)| {
                self.rows
                    .known(writer)
                    .is_some_and(|other| other != slot && out(other, writer, *through))
            })
    }

    /// docs/spec/fields/merge.yaml, Withheld
    fn waiters(&mut self, dot: Dot, into: &mut BTreeSet<Standing>) {
        let answered = self.rows.answered(self.rows.named(dot.0));
        self.work.waited += self.waiting(dot, answered, into);
    }

    /// docs/spec/fields/merge.yaml, Withheld: a knower naming a row still out stays held out.
    fn waiting(&self, (slot, counter): Dot, answered: u64, into: &mut BTreeSet<Standing>) -> u64 {
        let mut steps = 0;
        let mut add = |by: Dot| {
            steps += 1;
            if let Some(held) = self.held.get(&by)
                && held.at.is_none()
                && !held.authored
            {
                into.insert((held.order, by.0, by.1));
            }
        };
        let past = counter.max(self.rows.answered(self.rows.named(slot)));
        let next = self.out.range((slot, past + 1)..=(slot, u64::MAX)).next();
        if let Some(by) = next {
            add(*by);
        }
        let first = self
            .out
            .range((slot, answered + 1)..=(slot, u64::MAX))
            .next();
        if first.is_none_or(|first| first.1 >= counter) {
            let end = next.map_or(u64::MAX, |by| by.1);
            for (.., by, on) in self.knowers.range((slot, counter, 0, 0)..(slot, end, 0, 0)) {
                add((*by, *on));
            }
        }
        steps
    }

    /// docs/spec/fields/merge.yaml, Withheld
    fn held_out_by(&mut self, (slot, counter): Dot, below: u64, into: &mut BTreeSet<Standing>) {
        let mut steps = 0;
        let mut add = |by: Dot| {
            steps += 1;
            if let Some(held) = self.held.get(&by)
                && held.at.is_some()
                && !held.authored
            {
                into.insert((held.order, by.0, by.1));
            }
        };
        for by in self.liable.range((slot, counter + 1)..=(slot, below)) {
            add(*by);
        }
        for (.., by, on) in self
            .knowers
            .range((slot, counter, 0, 0)..(slot, below, 0, 0))
        {
            add((*by, *on));
        }
        self.work.waited += steps;
    }

    /// docs/spec/fields/merge.yaml, Withheld
    fn wake(&mut self, dot: Dot) -> Result<(), Error> {
        let mut jobs = BTreeSet::new();
        self.waiters(dot, &mut jobs);
        self.rejoin(&mut jobs)
    }

    /// docs/spec/fields/merge.yaml, Withheld
    fn answer(&mut self, frontier: &Frontier, jobs: &mut BTreeSet<Standing>) {
        for (writer, through) in frontier.entries() {
            let Some(slot) = self.rows.known(writer) else {
                continue;
            };
            let answered = self.rows.answered(writer);
            if answered < *through {
                let mut steps = 0;
                for out in self.out.range((slot, answered + 1)..=(slot, *through)) {
                    steps += self.waiting(*out, *through, jobs);
                }
                self.work.waited += steps;
            }
        }
        self.rows.answer(frontier);
    }

    fn rejoin(&mut self, jobs: &mut BTreeSet<Standing>) -> Result<(), Error> {
        self.rejoin_refusing(jobs, false)
    }

    /// docs/spec/fields/merge.yaml, Unheld: `refusing`, a row left out naming what is gone is spent
    /// rather than holding out what stands behind it.
    fn rejoin_refusing(
        &mut self,
        jobs: &mut BTreeSet<Standing>,
        refusing: bool,
    ) -> Result<(), Error> {
        let mut failed = None;
        while let Some(key) = jobs.pop_first() {
            let dot = (key.1, key.2);
            if let Err(error) = self.rehold(dot, jobs) {
                failed.get_or_insert(error);
            }
            let writer = *self.rows.named(dot.0);
            if !self.out.contains(&dot) || dot.1 <= self.rows.answered(&writer) {
                continue;
            }
            let gone = refusing
                && self
                    .held
                    .get(&dot)
                    .is_some_and(|held| !self.blocked(dot, &held.frontier));
            if gone {
                self.rows.spend(&writer, dot.1);
                self.waiters(dot, jobs);
            } else if let Err(error) = self.hold_out(dot) {
                failed.get_or_insert(error);
            }
        }
        failed.map_or(Ok(()), Err)
    }

    /// docs/spec/fields/merge.yaml, Withheld
    fn hold_out(&mut self, dot: Dot) -> Result<(), Error> {
        let mut taken = BTreeSet::new();
        let mut queue = Vec::new();
        let mut walked = Some(dot);
        let mut reached = FxHashMap::default();
        while let Some(dot) = walked {
            let mut next = BTreeSet::new();
            let below = reached.get(&dot.0).copied().unwrap_or(u64::MAX);
            if dot.1 < below {
                self.held_out_by(dot, below, &mut next);
                if !next.is_empty() {
                    reached.insert(dot.0, dot.1);
                }
            }
            self.dependents(dot, &mut |key| {
                if self.folded(key) {
                    next.insert(key);
                }
            });
            for key in next {
                if taken.insert(key) {
                    queue.push((key.1, key.2));
                }
            }
            walked = queue.pop();
        }
        let mut failed = None;
        for key in taken.iter().rev() {
            if let Err(error) = self.take((key.1, key.2)) {
                failed.get_or_insert(error);
            }
        }
        failed.map_or(Ok(()), Err)
    }

    /// docs/spec/fields/merge.yaml, Ready
    #[must_use]
    pub fn ready(&self, row: &Row) -> bool {
        self.names(Some(&row.writer), &row.frontier)
    }

    /// docs/spec/sync/reclaim.yaml, Rotate: the first counter of `bound`, or of another writer in
    /// `row`'s frontier, neither folded nor spent.
    #[must_use]
    pub fn lacks(&self, row: &Row, bound: &Frontier) -> Option<(Writer, u64)> {
        self.unnamed(None, bound)
            .or_else(|| self.unnamed(Some(&row.writer), &row.frontier))
    }

    /// docs/spec/fields/merge.yaml, Withheld
    fn names(&self, of: Option<&Writer>, frontier: &Frontier) -> bool {
        self.unnamed(of, frontier).is_none()
    }

    fn unnamed(&self, of: Option<&Writer>, frontier: &Frontier) -> Option<(Writer, u64)> {
        frontier
            .entries()
            .iter()
            .find(|(writer, counter)| {
                of != Some(writer)
                    && self.rows.highest(writer) < *counter
                    && self.rows.known(writer).is_none_or(|slot| {
                        self.out
                            .range((slot, *counter)..=(slot, u64::MAX))
                            .next()
                            .is_none()
                    })
            })
            .copied()
    }

    /// docs/spec/fields/merge.yaml, Ready
    fn waits(&self, row: &Row) -> bool {
        let below = |writer: &Writer, counter: u64| {
            self.rows.known(writer).is_some_and(|slot| {
                self.held
                    .range((slot, 0)..=(slot, counter))
                    .next()
                    .is_some()
            })
        };
        below(&row.writer, row.counter.saturating_sub(1))
            || row
                .frontier
                .entries()
                .iter()
                .any(|(writer, counter)| *writer != row.writer && below(writer, *counter))
    }

    /// docs/spec/fields/merge.yaml, Ready
    pub fn spend(&mut self, writer: &Writer, counter: u64) -> Result<(), Error> {
        self.rows.spend(writer, counter);
        match self.rows.known(writer) {
            Some(slot) => self.wake((slot, counter)),
            None => Ok(()),
        }
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn behind() -> Error {
        Error::mismatch("a counter at or below its writer's last")
    }

    /// docs/spec/fields/merge.yaml, Resolved
    pub fn author(
        &mut self,
        frontier: Option<&Frontier>,
        (writer, counter): (&Writer, u64),
        (minter, mut clock): (&Writer, u64),
        edits: &[Edit],
    ) -> Result<Vec<Op>, Error> {
        if frontier.is_some_and(|frontier| self.rows.below(frontier, Some(writer))) {
            return Err(Self::beneath_floor());
        }
        if self.holds(writer, counter) {
            return Err(Error::mismatch("a record authored twice"));
        }
        if counter <= self.rows.highest(writer) {
            return Err(Self::behind());
        }
        let named = frontier.cloned().unwrap_or_else(|| self.rows.frontier());
        let at = self.rows.add(writer, counter, PENDING);
        self.rows.metas[at as usize].pending = true;
        let (seen, lens) = self.position(frontier, at);
        let mut ops: Vec<Op> = Vec::with_capacity(edits.len());
        let mut refused = None;
        for edit in edits {
            let resolved = self
                .resolve(edit, (&seen, lens), minter, &mut clock)
                .and_then(|op| {
                    if clock > SAFE + 1 {
                        return Err(Self::exhausted());
                    }
                    self.check(&op).map(|()| op)
                });
            match resolved {
                Ok(op) => {
                    self.put(&op, &seen, at, ordinal(ops.len()), true)?;
                    ops.push(op);
                }
                Err(error) => {
                    refused = Some(error);
                    break;
                }
            }
        }
        self.reach.seal();
        if let Some(error) = refused.or_else(|| self.nests(&ops, (at, &named)).err()) {
            for (undo, op) in ops.iter().enumerate().rev() {
                self.unput(op, at, ordinal(undo));
            }
            self.unposition(lens, at);
            self.forget(at);
            return Err(error);
        }
        self.unposition(lens, at);
        self.rows.metas[at as usize].sum = Op::sum(&ops);
        let dot = (self.rows.metas[at as usize].writer, counter);
        self.order += 1;
        self.enter(
            dot,
            Held {
                authored: true,
                stamp: PENDING,
                order: self.order,
                frontier: named,
                ops: Arc::from(ops.as_slice()),
                at: Some(at),
            },
        );
        Ok(ops)
    }

    /// docs/spec/fields/merge.yaml, Positioned
    fn position(&mut self, frontier: Option<&Frontier>, at: u32) -> (Seen, Option<usize>) {
        let Some(frontier) = frontier else {
            return (Seen::all(), None);
        };
        if self.rows.names_all(frontier, at) {
            return (Seen::all(), None);
        }
        let slot = self.rows.metas[at as usize].writer;
        let lens = self
            .lenses
            .iter()
            .position(|lens| lens.slot == slot)
            .unwrap_or_else(|| {
                self.lenses.push(self.rows.lens(slot));
                self.lenses.len() - 1
            });
        let through = self.rows.through(frontier);
        let old = self.lenses[lens].seen.position(through).unwrap_or_default();
        let (mut entering, mut leaving) = (Vec::new(), Vec::new());
        self.rows.moved(
            (&old, self.lenses[lens].seen.holds()),
            &mut entering,
            &mut leaving,
        );
        self.absorb(lens, &entering, &leaving);
        self.lenses[lens].seen.own = self.rows.dot(at);
        (self.rows.knows(frontier, at), Some(lens))
    }

    fn unposition(&mut self, lens: Option<usize>, at: u32) {
        let Some(lens) = lens else {
            return;
        };
        self.lenses[lens].seen.own = NOBODY;
        if !self.lenses[lens].seen.knows(self.rows.dot(at)) {
            self.absorb(lens, &[], &[at]);
        }
    }

    fn absorb(&mut self, lens: usize, entering: &[u32], leaving: &[u32]) {
        self.work.excluded += (entering.len() + leaving.len()) as u64;
        let mut lists: BTreeMap<&Path, (Vec<u32>, Vec<u32>)> = BTreeMap::new();
        let Self {
            rows,
            containers,
            lenses,
            reach,
            work,
            ..
        } = self;
        let held = &lenses[lens];
        for (rows_at, joining) in [(entering, true), (leaving, false)] {
            for row in rows_at {
                for path in reach.get(*row) {
                    let (into, out) = lists.entry(path).or_default();
                    if joining {
                        into.push(*row);
                    } else {
                        out.push(*row);
                    }
                }
            }
        }
        for (path, (into, out)) in lists {
            match containers.get_mut(path) {
                Some(Container::Text(text)) => {
                    for row in into.iter().chain(&out) {
                        text.absorb(rows, lens, &held.seen, *row, work);
                    }
                }
                Some(Container::List(list)) => {
                    list.absorb(rows, (lens, held), (&into, &out), work);
                }
                _ => {}
            }
        }
    }

    /// docs/spec/fields/kinds.yaml, Diff
    pub fn write(
        &mut self,
        frontier: Option<&Frontier>,
        dot: (&Writer, u64),
        mint: (&Writer, u64),
        written: &Value,
    ) -> Result<Vec<Op>, Error> {
        self.rewrite(frontier, dot, mint, 0, written)
    }

    /// docs/spec/fields/log.yaml, Unlanded: `write` of a value its row rendered on the local fold,
    /// whose `minted` ids from `mint` are the ones this row mints.
    pub fn rewrite(
        &mut self,
        frontier: Option<&Frontier>,
        dot: (&Writer, u64),
        mint: (&Writer, u64),
        minted: u64,
        written: &Value,
    ) -> Result<Vec<Op>, Error> {
        if frontier.is_some_and(|frontier| self.rows.below(frontier, Some(dot.0))) {
            return Err(Self::beneath_floor());
        }
        let seen = self.rows.seen(frontier, NONE);
        let mut edits = Diff::named(
            &View::new(
                &self.kind,
                (&self.rows, &holding(&self.rows, &self.held)),
                &self.containers,
                &seen,
                &mut self.work,
            ),
            written,
            *mint.0,
            mint.1,
            mint.1..mint.1 + minted,
        )?;
        Mint::renumber(&mut edits, *mint.0, mint.1);
        self.author(frontier, dot, mint, &edits)
    }

    /// docs/spec/fields/merge.yaml, Pending
    pub fn settle(&mut self, writer: &Writer, counter: u64, stamp: u64) -> Result<(), Error> {
        if !self.viewed() && self.rows.sunk(stamp) {
            return Err(Self::beneath_floor());
        }
        if let Some(slot) = self.rows.known(writer)
            && self
                .held
                .get(&(slot, counter))
                .is_some_and(|held| held.at.is_none())
        {
            let mut jobs = BTreeSet::new();
            self.rehold((slot, counter), &mut jobs)?;
            self.rejoin(&mut jobs)?;
        }
        let Some(at) = self.rows.find(writer, counter) else {
            return Err(Error::mismatch("a row settled that is not held"));
        };
        let dot = (self.rows.metas[at as usize].writer, counter);
        let Some(mut held) = self.leave(dot) else {
            return Err(Error::mismatch("a row settled that is not pending"));
        };
        self.keep(at, &mut held.ops)?;
        let mut jobs = BTreeSet::new();
        self.answer(&held.frontier, &mut jobs);
        self.settled(at, &held.ops);
        self.rows.metas[at as usize].pending = false;
        if self.rows.metas[at as usize].stamp != stamp {
            let mut lifted = Vec::new();
            for op in held.ops.iter() {
                self.lift(op, at, stamp, &mut lifted);
            }
            self.rows.metas[at as usize].stamp = stamp;
            self.land(at, lifted);
        }
        self.rejoin(&mut jobs)
    }

    /// docs/spec/fields/merge.yaml, Pending
    #[must_use]
    pub fn pending(&self, writer: &Writer, counter: u64) -> bool {
        self.rows
            .known(writer)
            .is_some_and(|slot| self.held.contains_key(&(slot, counter)))
    }

    fn standing(&self, dot: Dot) -> Option<Standing> {
        self.held.get(&dot).map(|held| (held.order, dot.0, dot.1))
    }

    /// docs/spec/fields/merge.yaml, Dependents
    fn dependents(&self, (slot, counter): Dot, each: &mut dyn FnMut(Standing)) {
        let Some(held) = self.held.get(&(slot, counter)) else {
            return;
        };
        for op in held.ops.iter() {
            for (_, by, on, ..) in self.naming(op) {
                if (*by, *on) != (slot, counter)
                    && let Some(standing) = self.standing((*by, *on))
                {
                    each(standing);
                }
            }
        }
    }

    fn folded(&self, key: Standing) -> bool {
        self.held
            .get(&(key.1, key.2))
            .is_some_and(|held| held.at.is_some())
    }

    fn naming(&self, op: &Op) -> impl Iterator<Item = &(Id, u32, u64, u32, bool)> + use<'_> {
        op.run().into_iter().flat_map(|(first, last)| {
            self.named
                .range((first, 0, 0, 0, false)..=(last, u32::MAX, u64::MAX, u32::MAX, true))
        })
    }

    /// docs/spec/fields/merge.yaml, Replaced
    pub fn replace(
        &mut self,
        writer: &Writer,
        counter: u64,
        row: Option<&Row>,
    ) -> Result<(), Error> {
        self.swap(writer, counter, row, false)
    }

    /// docs/spec/fields/merge.yaml, Unheld: the deployment refuses its held row, and with it each
    /// row the refusal leaves out naming what is gone.
    pub fn refuse(&mut self, writer: &Writer, counter: u64) -> Result<(), Error> {
        if !self.pending(writer, counter) {
            return Err(Error::mismatch("a row replaced that is not pending"));
        }
        self.rows.spend(writer, counter);
        self.swap(writer, counter, None, true)
    }

    fn swap(
        &mut self,
        writer: &Writer,
        counter: u64,
        row: Option<&Row>,
        refusing: bool,
    ) -> Result<(), Error> {
        let slot = self.rows.known(writer).unwrap_or(NONE);
        let replaced: Dot = (slot, counter);
        let Some(first) = self.standing(replaced) else {
            return Err(Error::mismatch("a row replaced that is not pending"));
        };
        if let Some(row) = row
            && let Some((seats, above)) = self.seats(replaced, first, row)
        {
            self.reseat(replaced, row, &seats)?;
            if let Some(above) = above {
                self.raise(&above);
            }
            return Ok(());
        }
        let folded = self
            .held
            .get(&replaced)
            .is_some_and(|held| held.at.is_some());
        let mut jobs = if folded {
            self.closure(first)
        } else {
            BTreeSet::from([first])
        };
        let mut failed = None;
        for key in jobs.iter().rev() {
            if let Err(error) = self.take((key.1, key.2)) {
                failed.get_or_insert(error);
            }
        }
        if self
            .held
            .get(&replaced)
            .is_some_and(|held| held.at.is_some())
        {
            if let Err(error) = self.rejoin_refusing(&mut jobs, refusing) {
                failed.get_or_insert(error);
            }
            return failed.map_or(Ok(()), Err);
        }
        let dropped = self.leave(replaced);
        let stamp = dropped.as_ref().map_or(PENDING, |held| held.stamp);
        let authored = dropped.as_ref().is_some_and(|held| held.authored);
        match row {
            Some(row) => self.enter(
                replaced,
                Held {
                    authored,
                    stamp,
                    order: first.0,
                    frontier: row.frontier.clone(),
                    ops: Arc::from(row.ops.as_slice()),
                    at: None,
                },
            ),
            None => self.waiters(replaced, &mut jobs),
        }
        if let Err(error) = self.rejoin_refusing(&mut jobs, refusing) {
            failed.get_or_insert(error);
        }
        failed.map_or(Ok(()), Err)
    }

    /// docs/spec/fields/merge.yaml, Dependents
    fn closure(&mut self, first: Standing) -> BTreeSet<Standing> {
        let mut jobs = BTreeSet::from([first]);
        let mut walked = first;
        loop {
            self.work.walked += self.held.get(&(walked.1, walked.2)).map_or_default(|held| {
                1 + held.ops.iter().filter(|op| op.run().is_some()).count() as u64
            });
            self.dependents((walked.1, walked.2), &mut |key| {
                if self.folded(key) {
                    jobs.insert(key);
                }
            });
            let Some(next) = jobs
                .range((
                    std::ops::Bound::Excluded(walked),
                    std::ops::Bound::Unbounded,
                ))
                .next()
            else {
                break;
            };
            walked = *next;
        }
        jobs
    }

    /// docs/spec/fields/merge.yaml, Replaced
    fn raise(&mut self, closure: &BTreeSet<Standing>) {
        for key in closure {
            self.order += 1;
            if let Some(held) = self.held.get_mut(&(key.1, key.2)) {
                held.order = self.order;
            }
        }
    }

    /// docs/spec/fields/merge.yaml, Replaced
    fn seats(
        &mut self,
        replaced: Dot,
        first: Standing,
        row: &Row,
    ) -> Option<(BTreeSet<Seat>, Option<BTreeSet<Standing>>)> {
        let held = self.held.get(&replaced)?;
        if held.at.is_none() || !self.returns(replaced, held.authored, &row.frontier) {
            return None;
        }
        let moved = held.frontier != row.frontier;
        let mut seats = BTreeSet::new();
        let mut above = Vec::new();
        for index in 0..ordinal(held.ops.len().max(row.ops.len())) {
            let seat = (first.0, first.1, first.2, index);
            let (was, now) = (held.ops.get(index as usize), row.ops.get(index as usize));
            if let (Some(was), Some(now)) = (was, now)
                && was == now
            {
                if moved && was.ranged() {
                    seats.insert(seat);
                }
                continue;
            }
            let minting = was.is_some_and(|was| was.minted() > 0);
            let admitted = match now {
                Some(now) if minting || now.minted() > 0 => {
                    if !was.is_some_and(|was| was.same_mint(now)) {
                        return None;
                    }
                    self.reseatable(now)
                }
                Some(now) => self.check(now),
                None if minting => return None,
                None => Ok(()),
            };
            if admitted.is_err() {
                return None;
            }
            if let Some(now) = now {
                self.above(now, first.0, replaced, &mut above);
            }
            seats.insert(seat);
        }
        let closure = if above.is_empty() {
            None
        } else {
            let closure = self.closure(first);
            let cycles = above.iter().any(|dot| {
                self.standing(*dot)
                    .is_some_and(|standing| closure.contains(&standing))
            });
            if cycles {
                return None;
            }
            Some(closure)
        };
        let mut walked = None;
        while let Some(seat) = match walked {
            Some(walked) => seats
                .range((
                    std::ops::Bound::Excluded(walked),
                    std::ops::Bound::Unbounded,
                ))
                .next()
                .copied(),
            None => seats.iter().next().copied(),
        } {
            walked = Some(seat);
            let Some(op) = self
                .held
                .get(&(seat.1, seat.2))
                .and_then(|held| held.ops.get(seat.3 as usize))
            else {
                continue;
            };
            for (_, by, on, index, seated) in self.naming(op) {
                if !*seated {
                    continue;
                }
                if let Some(standing) = self.standing((*by, *on))
                    && self
                        .held
                        .get(&(*by, *on))
                        .is_some_and(|held| held.at.is_some())
                {
                    seats.insert((standing.0, standing.1, standing.2, *index));
                }
            }
        }
        Some((seats, closure))
    }

    /// docs/spec/fields/merge.yaml, Replaced
    fn above(&self, op: &Op, order: u64, replaced: Dot, into: &mut Vec<Dot>) {
        op.names(&mut |id, seated| {
            let Some(dot) = self.minter(op, &id, seated) else {
                return;
            };
            if dot != replaced
                && self
                    .held
                    .get(&dot)
                    .is_some_and(|minter| minter.order >= order)
            {
                into.push(dot);
            }
        });
    }

    fn minter(&self, op: &Op, id: &Id, seated: bool) -> Option<Dot> {
        if seated {
            return match self.containers.get(&op.path) {
                Some(Container::Text(held)) => held.minter(&self.rows, id),
                Some(Container::List(held)) => {
                    held.minter(op.parent(), id).map(|row| self.rows.dot(row))
                }
                _ => None,
            };
        }
        if let Some(list) = self
            .list(&op.path)
            .filter(|list| list.items.contains_key(id))
        {
            return list.placer(id).map(|row| self.rows.dot(row));
        }
        let at = op
            .path
            .iter()
            .position(|step| matches!(step, Step::Item(item) if item == id))?;
        self.list(&op.path[..at])?
            .placer(id)
            .map(|row| self.rows.dot(row))
    }

    fn carries<'a>(&'a self, replaced: Dot, row: &Row, seats: &BTreeSet<Seat>) -> Vec<Carry<'a>> {
        let anchor = |op: &Op| match &op.form {
            Form::Insert {
                left, right, side, ..
            } => Some(match side {
                Side::Left => *right,
                Side::Right => *left,
            }),
            _ => None,
        };
        let Some((order, own)) = self.held.get(&replaced).map(|held| (held.order, &held.ops))
        else {
            return Vec::new();
        };
        let unchanged = (0..ordinal(own.len()))
            .map(|index| (order, replaced.0, replaced.1, index))
            .filter(|seat| !seats.contains(seat));
        let mut runs = Vec::new();
        for (seat, kept) in seats
            .iter()
            .map(|seat| (*seat, false))
            .chain(unchanged.map(|seat| (seat, true)))
        {
            let Some(op) = self
                .held
                .get(&(seat.1, seat.2))
                .and_then(|held| held.ops.get(seat.3 as usize))
            else {
                continue;
            };
            let (Some(was), Some((first, last))) = (anchor(op), op.run()) else {
                continue;
            };
            if self.text(&op.path).is_none() {
                continue;
            }
            let moved = ((seat.1, seat.2) == replaced && !kept)
                .then(|| row.ops.get(seat.3 as usize))
                .flatten()
                .filter(|now| *now != op)
                .map(|now| anchor(now).flatten());
            let impure = kept
                && self.naming(op).any(|(_, by, on, index, seated)| {
                    *seated
                        && (*by, *on) != replaced
                        && self.held.get(&(*by, *on)).is_some_and(|held| {
                            held.at.is_some() && !seats.contains(&(held.order, *by, *on, *index))
                        })
                });
            runs.push(Carry {
                path: &op.path,
                first,
                last: last.clock,
                was,
                moved: moved.is_some(),
                now: moved.flatten(),
                impure,
            });
        }
        runs
    }

    /// docs/spec/fields/merge.yaml, Rigid
    fn carried(&self, replaced: Dot, row: &Row, seats: &BTreeSet<Seat>) -> BTreeSet<Seat> {
        let runs = self.carries(replaced, row, seats);
        let starts: BTreeMap<(&Path, Writer, u64), (u64, usize)> = runs
            .iter()
            .enumerate()
            .map(|(at, run)| {
                (
                    (run.path, run.first.writer, run.first.clock),
                    (run.last, at),
                )
            })
            .collect();
        let run = |path: &Path, id: &Id| {
            starts
                .range(..=(path, id.writer, id.clock))
                .next_back()
                .filter(|((at, writer, _), (last, _))| {
                    *at == path && *writer == id.writer && id.clock <= *last
                })
                .map(|(_, (_, at))| *at)
        };
        let mut labels: Vec<Option<usize>> = vec![None; runs.len()];
        for start in 0..runs.len() {
            let mut climbed = Vec::new();
            let mut at = start;
            let label = loop {
                if let Some(label) = labels[at] {
                    break label;
                }
                let up = match runs[at].was {
                    Some(id) if !runs[at].moved => run(runs[at].path, &id),
                    _ => None,
                };
                match up {
                    Some(up) if climbed.len() < runs.len() => {
                        climbed.push(at);
                        at = up;
                    }
                    _ => break at,
                }
            };
            labels[at] = Some(label);
            for at in climbed {
                labels[at] = Some(label);
            }
        }
        let label = |path: &Path, id: &Id| run(path, id).and_then(|at| labels[at]);
        let mut spoiled = BTreeSet::new();
        for (at, held) in runs.iter().enumerate() {
            if held.impure {
                spoiled.extend(labels[at]);
            }
            if held.moved {
                for id in [held.was, held.now].into_iter().flatten() {
                    spoiled.extend(label(held.path, &id));
                }
            }
        }
        seats
            .iter()
            .filter(|seat| (seat.1, seat.2) != replaced)
            .filter(|seat| {
                let op = self
                    .held
                    .get(&(seat.1, seat.2))
                    .and_then(|held| held.ops.get(seat.3 as usize));
                match op.map(|op| (&op.form, &op.path)) {
                    Some((Form::Delete { first, last } | Form::Mark { first, last, .. }, path)) => {
                        label(path, first).is_some_and(|under| {
                            label(path, last) == Some(under) && !spoiled.contains(&under)
                        })
                    }
                    _ => false,
                }
            })
            .copied()
            .collect()
    }

    fn reseat(&mut self, replaced: Dot, row: &Row, seats: &BTreeSet<Seat>) -> Result<(), Error> {
        let carried = self.carried(replaced, row, seats);
        let mut covers: BTreeMap<Path, Vec<(u32, u32)>> = BTreeMap::new();
        for seat in &carried {
            if let Some(held) = self.held.get(&(seat.1, seat.2))
                && let (Some(at), Some(op)) = (held.at, held.ops.get(seat.3 as usize))
            {
                covers
                    .entry(op.path.clone())
                    .or_default()
                    .push((at, seat.3));
            }
        }
        for held in covers.values_mut() {
            held.sort_unstable();
        }
        for seat in seats.iter().rev() {
            if carried.contains(seat) {
                continue;
            }
            let Some(held) = self.held.get(&(seat.1, seat.2)) else {
                continue;
            };
            let (Some(at), Some(op)) = (held.at, held.ops.get(seat.3 as usize).cloned()) else {
                continue;
            };
            if op.minted() == 0 {
                self.unput(&op, at, seat.3);
            } else if !self.unseat(&op) {
                return Err(Error::mismatch("a row moved under a row still held"));
            }
        }
        let Some(mut held) = self.leave(replaced) else {
            return Ok(());
        };
        held.frontier.clone_from(&row.frontier);
        held.ops = Arc::from(row.ops.as_slice());
        let at = held.at;
        self.enter(replaced, held);
        if let Some(at) = at {
            self.rows.metas[at as usize].sum = Op::sum(&row.ops);
        }
        for seat in seats {
            if carried.contains(seat) {
                continue;
            }
            let Some(held) = self.held.get(&(seat.1, seat.2)) else {
                continue;
            };
            let (Some(at), Some(op)) = (held.at, held.ops.get(seat.3 as usize).cloned()) else {
                continue;
            };
            let frontier = held.frontier.clone();
            self.work.reseated += 1;
            if op.minted() == 0 {
                let seen = self.rows.knows(&frontier, at);
                self.put(&op, &seen, at, seat.3, true)?;
            } else {
                let carried = covers.get(&op.path).map_or(&[][..], Vec::as_slice);
                self.settle_seat(&op, (at, seat.3), carried)?;
            }
        }
        self.reach.seal();
        Ok(())
    }

    fn bare(&self, op: &Op, row: u32) -> bool {
        match (&op.form, self.containers.get(&op.path)) {
            (Form::Insert { first, text, .. }, Some(Container::Text(held))) => {
                held.bare(first, ordinal(text.chars().count()), row)
            }
            (Form::Place { first, values, .. }, Some(Container::List(held))) => {
                (0..ordinal(values.len())).all(|offset| held.bare(&first.add(offset), row))
            }
            (Form::Move { key, .. }, Some(Container::List(held))) => held.bare(key, row),
            _ => true,
        }
    }

    fn unseat(&mut self, op: &Op) -> bool {
        let Self {
            containers, work, ..
        } = self;
        match (&op.form, containers.get_mut(&op.path)) {
            (Form::Insert { first, text, .. }, Some(Container::Text(held))) => {
                held.unseat(first, ordinal(text.chars().count()), work)
            }
            (
                Form::Place {
                    parent,
                    first,
                    values,
                    ..
                },
                Some(Container::List(held)),
            ) => held.unseat(parent.as_ref(), first, ordinal(values.len()), work),
            (Form::Move { key, parent, .. }, Some(Container::List(held))) => {
                held.unseat(parent.as_ref(), key, 1, work)
            }
            _ => false,
        }
    }

    fn settle_seat(
        &mut self,
        op: &Op,
        (row, index): (u32, u32),
        carried: &[(u32, u32)],
    ) -> Result<(), Error> {
        let Self {
            rows,
            containers,
            work,
            lenses,
            held: holder,
            ..
        } = self;
        let holds = holding(rows, holder);
        let mut scope = Scope { rows, lenses, work };
        match (&op.form, containers.get_mut(&op.path)) {
            (
                Form::Insert {
                    left,
                    right,
                    side,
                    first,
                    text,
                },
                Some(Container::Text(held)),
            ) => {
                return held.reseat(
                    (left.as_ref(), right.as_ref(), *side),
                    (first, ordinal(text.chars().count())),
                    ((row, index), carried),
                    &holds,
                    &mut scope,
                );
            }
            (
                Form::Place {
                    parent,
                    left,
                    right,
                    side,
                    first,
                    values,
                },
                Some(Container::List(held)),
            ) => held.reseat(
                (parent.as_ref(), left.as_ref(), right.as_ref(), *side),
                first,
                ordinal(values.len()),
                &mut scope,
            ),
            (
                Form::Move {
                    key,
                    parent,
                    left,
                    right,
                    side,
                    ..
                },
                Some(Container::List(held)),
            ) => held.reseat(
                (parent.as_ref(), left.as_ref(), right.as_ref(), *side),
                key,
                1,
                &mut scope,
            ),
            _ => {}
        }
        Ok(())
    }

    fn take(&mut self, dot: Dot) -> Result<(), Error> {
        let Some(held) = self.held.get(&dot) else {
            return Ok(());
        };
        let Some(at) = held.at else {
            return Ok(());
        };
        if !held.ops.iter().all(|op| self.bare(op, at)) {
            return Err(Error::mismatch("a row removed under a row still held"));
        }
        let ops = Arc::clone(&held.ops);
        for (undo, op) in ops.iter().enumerate().rev() {
            if !self.unput(op, at, ordinal(undo)) {
                return Err(Error::mismatch("a row removed under a row still held"));
            }
        }
        self.forget(at);
        if let Some(held) = self.held.get_mut(&dot) {
            held.at = None;
            self.out.insert(dot);
            self.liable.remove(&dot);
        }
        Ok(())
    }

    fn rehold(&mut self, dot: Dot, jobs: &mut BTreeSet<Standing>) -> Result<(), Error> {
        let Some(held) = self.held.get(&dot) else {
            return Ok(());
        };
        if held.at.is_some() {
            return Ok(());
        }
        if !self.returns(dot, held.authored, &held.frontier) || self.gone(&held.ops) {
            return Ok(());
        }
        let (stamp, frontier, ops) = (held.stamp, held.frontier.clone(), Arc::clone(&held.ops));
        let writer = *self.rows.named(dot.0);
        let Ok(at) = self.fold(writer, dot.1, stamp, &frontier, &ops, true)? else {
            return Ok(());
        };
        self.work.reheld += 1;
        self.order += 1;
        if let Some(held) = self.held.get_mut(&dot) {
            held.at = Some(at);
            held.order = self.order;
            self.out.remove(&dot);
            if !held.authored {
                self.liable.insert(dot);
            }
        }
        self.waiters(dot, jobs);
        let mut found = Vec::new();
        self.dependents(dot, &mut |key| found.push(key));
        let mut failed = None;
        for key in found {
            if jobs.insert(key)
                && let Err(error) = self.take((key.1, key.2))
            {
                failed.get_or_insert(error);
            }
        }
        failed.map_or(Ok(()), Err)
    }

    /// docs/spec/fields/merge.yaml, Withheld
    fn returns(&self, dot: Dot, authored: bool, frontier: &Frontier) -> bool {
        self.names(Some(self.rows.named(dot.0)), frontier)
            && (authored || !self.blocked(dot, frontier))
    }

    /// docs/spec/fields/merge.yaml, Replaced
    fn gone(&self, ops: &[Op]) -> bool {
        let minted = |id: &Id| {
            ops.iter().any(|op| {
                op.run().is_some_and(|(first, last)| {
                    id.writer == first.writer && (first.clock..=last.clock).contains(&id.clock)
                })
            })
        };
        ops.iter().any(|op| {
            let mut gone = false;
            op.names(&mut |id, _| gone |= !self.present(op, &id) && !minted(&id));
            gone
        })
    }

    fn present(&self, op: &Op, id: &Id) -> bool {
        op.path.iter().enumerate().any(|(at, step)| {
            matches!(step, Step::Item(item) if item == id)
                && self
                    .list(&op.path[..at])
                    .is_some_and(|list| list.items.contains_key(id))
        }) || self.text(&op.path).is_some_and(|text| text.holds(id))
            || self
                .list(&op.path)
                .is_some_and(|list| list.items.contains_key(id) || list.holds_key(op.parent(), id))
    }

    fn lift(&mut self, op: &Op, row: u32, stamp: u64, lifted: &mut Vec<Lifted>) {
        let Self {
            rows,
            containers,
            work,
            lenses,
            ..
        } = self;
        if let Form::Place { first, values, .. } = &op.form {
            for (offset, value) in (0u32..).zip(values) {
                let Value::Object(fields) = value else {
                    continue;
                };
                let path = Step::child(&op.path, Step::Item(first.add(offset)));
                if let Some(Container::Map(map)) = containers.get_mut(&path) {
                    for (key, _) in fields.iter() {
                        if let Some(register) = map.0.get_mut(key) {
                            let taken = register.take(rows, row);
                            lifted.push(Lifted::Entries(
                                path.clone(),
                                Slot::Key(key.to_owned()),
                                taken,
                            ));
                        }
                    }
                }
            }
        }
        let path = &op.path;
        let Some(container) = containers.get_mut(path) else {
            return;
        };
        match (&op.form, container) {
            (Form::Assign { key, .. } | Form::Unset { key }, Container::Map(map)) => {
                if let Some(register) = map.0.get_mut(key) {
                    let taken = register.take(rows, row);
                    lifted.push(Lifted::Entries(path.clone(), Slot::Key(key.clone()), taken));
                }
            }
            (Form::Add { value } | Form::Remove { value }, Container::Set(set)) => {
                let key = Key::of(value);
                if let Some(register) = set.0.get_mut(&key) {
                    let taken = register.take(rows, row);
                    lifted.push(Lifted::Entries(path.clone(), Slot::Member(key), taken));
                }
            }
            (Form::Cell { .. } | Form::Clear, Container::Cell(register)) => {
                let taken = register.take(rows, row);
                lifted.push(Lifted::Entries(path.clone(), Slot::Cell, taken));
            }
            (Form::Count { .. }, Container::Count(count)) => {
                lifted.push(Lifted::Counts(path.clone(), count.take(rows, row)));
            }
            (Form::Place { .. } | Form::Move { .. }, Container::List(list)) => {
                let spanned = lifted
                    .iter()
                    .any(|held| matches!(held, Lifted::Moves(at, ..) if at == path));
                if !spanned {
                    let mut scope = Scope { rows, lenses, work };
                    let (block, dirty) = list.unlog(row, stamp, &mut scope);
                    lifted.push(Lifted::Moves(path.clone(), block, dirty));
                }
            }
            _ => {}
        }
    }

    fn land(&mut self, row: u32, lifted: Vec<Lifted>) {
        let Self {
            rows,
            containers,
            work,
            lenses,
            ..
        } = self;
        for held in lifted {
            match held {
                Lifted::Entries(path, slot, entries) => match (slot, containers.get_mut(&path)) {
                    (Slot::Key(key), Some(Container::Map(map))) => {
                        map.0.entry(key).or_default().put(rows, entries);
                    }
                    (Slot::Member(key), Some(Container::Set(set))) => {
                        set.0.entry(key).or_default().put(rows, entries);
                    }
                    (Slot::Cell, Some(Container::Cell(register))) => register.put(rows, entries),
                    _ => {}
                },
                Lifted::Counts(path, entries) => {
                    if let Some(Container::Count(count)) = containers.get_mut(&path) {
                        count.put(rows, entries);
                    }
                }
                Lifted::Moves(path, block, dirty) => {
                    if let Some(Container::List(list)) = containers.get_mut(&path) {
                        let mut scope = Scope { rows, lenses, work };
                        list.restamp(row, (block, dirty), &mut scope);
                    }
                }
            }
        }
    }

    /// docs/spec/fields/merge.yaml, Frontier
    #[must_use]
    pub fn frontier(&self) -> Frontier {
        self.rows.frontier()
    }

    /// Drops each structure in turn, `each` naming it once it is gone, so a caller reading its
    /// allocator between calls sees what each one held.
    #[cfg(feature = "bench")]
    pub fn shed(&mut self, each: &mut dyn FnMut(&'static str)) {
        drop(std::mem::take(&mut self.held));
        drop(std::mem::take(&mut self.named));
        drop(std::mem::take(&mut self.knowers));
        drop(std::mem::take(&mut self.out));
        drop(std::mem::take(&mut self.liable));
        each("held");
        drop(std::mem::take(&mut self.reach));
        each("reach");
        drop(std::mem::take(&mut self.lenses));
        each("lenses");
        self.rows.shed(each);
        for container in self.containers.values_mut() {
            if let Container::Text(text) = container {
                text.shed(each);
            }
        }
        drop(std::mem::take(&mut self.containers));
        each("containers");
    }

    /// docs/spec/fields/merge.yaml, Purged
    pub fn purge(&mut self, floor: &Frontier) {
        self.lenses.clear();
        let Self {
            rows,
            containers,
            work,
            reach,
            ..
        } = self;
        let rows = &*rows;
        let covered = |row: u32| rows.covered(row, floor);
        reach.retain(&|row| !covered(row));
        for container in containers.values_mut() {
            match container {
                Container::Text(text) => {
                    text.blur();
                    text.purge(rows, &covered, work);
                }
                Container::List(list) => {
                    list.blur();
                    list.purge(rows, &covered, work);
                }
                Container::Map(map) => {
                    for register in map.0.values_mut() {
                        register.purge(&covered);
                    }
                }
                Container::Set(set) => {
                    for register in set.0.values_mut() {
                        register.purge(&covered);
                    }
                }
                Container::Count(count) => count.purge(&covered),
                Container::Cell(register) => register.purge(&covered),
            }
        }
    }

    /// docs/spec/fields/merge.yaml, Pending
    #[cfg(feature = "bench")]
    pub fn remove(&mut self, writer: &Writer, counter: u64) -> Result<(), Error> {
        let Some(slot) = self.rows.known(writer) else {
            return Ok(());
        };
        let dot = (slot, counter);
        let Some(at) = self.rows.find(writer, counter) else {
            self.leave(dot);
            return Ok(());
        };
        let Some(held) = self.leave(dot) else {
            return Err(Error::mismatch("a row removed that was applied for good"));
        };
        for (undo, op) in held.ops.iter().enumerate().rev() {
            if !self.unput(op, at, ordinal(undo)) {
                return Err(Error::mismatch("a row removed under a row still held"));
            }
        }
        self.forget(at);
        Ok(())
    }

    /// docs/spec/fields/merge.yaml, Filter
    pub fn value(&mut self, frontier: Option<&Frontier>) -> Result<Value, Error> {
        let value = self.render(frontier, Limits::DOCUMENT_NESTING)?;
        if self.level.saturating_sub(1) + value.nesting() > Limits::DOCUMENT_NESTING {
            return Err(Self::deep());
        }
        Ok(value)
    }

    /// docs/spec/runtime/limits/fields.yaml, Depth, unbounded, for a harness to measure.
    #[cfg(feature = "bench")]
    pub fn rendered(&mut self, frontier: Option<&Frontier>) -> Result<Value, Error> {
        self.render(frontier, usize::MAX)
    }

    fn render(&mut self, frontier: Option<&Frontier>, bound: usize) -> Result<Value, Error> {
        if frontier.is_some_and(|frontier| self.rows.below(frontier, None)) {
            return Err(Self::beneath_floor());
        }
        let seen = match frontier {
            Some(frontier) => self.rows.seen(Some(frontier), NONE),
            None => Seen::all(),
        };
        let holds = holding(&self.rows, &self.held);
        let mut render = Render {
            rows: &self.rows,
            holds: &holds,
            containers: &self.containers,
            seen: &seen,
            work: &mut self.work,
            bound,
        };
        Ok(render
            .container(&self.kind, &mut Vec::new(), self.level.saturating_sub(1))?
            .0
            .unwrap_or(Value::Null))
    }

    /// docs/spec/runtime/limits/fields.yaml, Depth: the authoring row `own`, not yet held, is read
    /// from `ops`, so its own marks render with their values.
    fn nests(&mut self, ops: &[Op], (own, frontier): (u32, &Frontier)) -> Result<(), Error> {
        for op in ops {
            let items: Vec<Id> = match &op.form {
                Form::Place { first, values, .. } => {
                    (0u32..).zip(values).map(|(at, _)| first.add(at)).collect()
                }
                Form::Move { item, .. } => vec![*item],
                _ => continue,
            };
            if !matches!(Kind::at(&self.kind, &op.path), Some(Kind::Tree(_)))
                || !matches!(self.containers.get(&op.path), Some(Container::List(_)))
            {
                continue;
            }
            let base = self.nesting(&op.path);
            let Self {
                kind,
                rows,
                containers,
                work,
                held,
                ..
            } = self;
            let held = holding(rows, held);
            let holds = |row: u32, index: u32| {
                if row == own {
                    Some((frontier, &ops.get(index as usize)?.form))
                } else {
                    held(row, index)
                }
            };
            let Some(Kind::Tree(each)) = Kind::at(kind, &op.path) else {
                continue;
            };
            let Some(Container::List(list)) = containers.get(&op.path) else {
                continue;
            };
            let mut render = Render {
                rows,
                holds: &holds,
                containers,
                seen: &Seen::all(),
                work,
                bound: Limits::DOCUMENT_NESTING,
            };
            for item in items {
                let level = base + 2 * list.level(&item, render.work);
                let mut path = op.path.clone();
                let value = render.item(list, each, &mut path, item, level.saturating_sub(1))?;
                if level + value.nesting() > Limits::DOCUMENT_NESTING {
                    return Err(Self::deep());
                }
            }
        }
        Ok(())
    }

    /// docs/spec/runtime/limits/fields.yaml, Depth
    fn nesting(&mut self, path: &[Step]) -> usize {
        let mut nesting = self.level;
        for (at, step) in path.iter().enumerate() {
            nesting += 1;
            if let (Step::Item(id), Some(Container::List(list))) =
                (step, self.containers.get(&path[..at]))
                && list.tree
            {
                nesting += 2 * list.level(id, &mut self.work);
            }
        }
        nesting
    }

    /// docs/spec/runtime/limits/fields.yaml, Counter
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn exhausted() -> Error {
        Error::limit("a record whose counter or clock passes 2^53 - 1")
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn deep() -> Error {
        Error::limit(format!(
            "a collaborative value nested past {} levels of its document",
            Limits::DOCUMENT_NESTING
        ))
    }

    fn under(&self, path: &[Step], test: fn(&List, &Id) -> bool) -> bool {
        path.iter().enumerate().any(|(at, step)| {
            matches!(step, Step::Item(item)
                if self.list(&path[..at]).is_some_and(|list| test(list, item)))
        })
    }

    fn list(&self, path: &[Step]) -> Option<&List> {
        match self.containers.get(path) {
            Some(Container::List(list)) => Some(list),
            _ => None,
        }
    }

    fn text(&self, path: &[Step]) -> Option<&Text> {
        match self.containers.get(path) {
            Some(Container::Text(text)) => Some(text),
            _ => None,
        }
    }

    fn check(&self, op: &Op) -> Result<(), Error> {
        self.admits(op, false)
    }

    fn reseatable(&self, op: &Op) -> Result<(), Error> {
        self.admits(op, true)
    }

    #[expect(clippy::too_many_lines, reason = "one admission rule per op form")]
    fn admits(&self, op: &Op, held: bool) -> Result<(), Error> {
        let kind = Kind::at(&self.kind, &op.path)
            .ok_or_else(|| Error::mismatch("a path the schema does not declare"))?;
        for (at, step) in op.path.iter().enumerate() {
            if let Step::Item(item) = step
                && !self
                    .list(&op.path[..at])
                    .is_some_and(|list| list.items.contains_key(item))
            {
                return Err(Error::mismatch("an item its list does not hold"));
            }
        }
        let holds = |id: &Id| self.text(&op.path).is_some_and(|text| text.holds(id));
        let list = self.list(&op.path);
        let fresh = |first: &Id, len: u64| {
            held || first.clock + len.max(1) - 1 <= SAFE
                && (0..len).all(|offset| {
                    let id = Id {
                        writer: first.writer,
                        clock: first.clock + offset,
                    };
                    !holds(&id) && list.is_none_or(|list| list.fresh(&id))
                })
        };
        let item = |id: &Id| list.is_some_and(|list| list.items.contains_key(id));
        let key = |parent: Option<&Id>, origin: Option<&Id>| {
            origin.is_none_or(|origin| list.is_some_and(|list| list.holds_key(parent, origin)))
        };
        let placed =
            |parent: Option<&Id>, (left, right): (Option<&Id>, Option<&Id>), side: Side| {
                parent.is_none_or(|parent| matches!(kind, Kind::Tree(_)) && item(parent))
                    && (side == Side::Right || right.is_some())
                    && key(parent, left)
                    && key(parent, right)
            };
        let fits = match (&op.form, kind) {
            (
                Form::Insert {
                    left,
                    right,
                    side,
                    first,
                    text,
                },
                Kind::Text | Kind::Rich,
            ) => {
                !text.is_empty()
                    && fresh(first, text.chars().count() as u64)
                    && (*side == Side::Right || right.is_some())
                    && left.as_ref().is_none_or(holds)
                    && right.as_ref().is_none_or(holds)
            }
            (Form::Delete { first, last }, Kind::Text | Kind::Rich)
            | (Form::Mark { first, last, .. }, Kind::Rich) => holds(first) && holds(last),
            (
                Form::Place {
                    parent,
                    left,
                    right,
                    side,
                    first,
                    values,
                },
                Kind::List(each) | Kind::Tree(each),
            ) => {
                !values.is_empty()
                    && fresh(first, values.len() as u64)
                    && placed(parent.as_ref(), (left.as_ref(), right.as_ref()), *side)
                    && (matches!(**each, Kind::Value)
                        || values.iter().all(|value| matches!(value, Value::Object(_))))
            }
            (
                Form::Move {
                    item: moved,
                    key: placed_key,
                    parent,
                    left,
                    right,
                    side,
                },
                Kind::List(_) | Kind::Tree(_),
            ) => {
                item(moved)
                    && fresh(placed_key, 1)
                    && placed(parent.as_ref(), (left.as_ref(), right.as_ref()), *side)
            }
            (Form::Retract { items }, Kind::List(_) | Kind::Tree(_)) => {
                !items.is_empty() && items.iter().all(item)
            }
            (Form::Assign { key, value }, Kind::Map(_)) => kind.field(key).is_none_or(|field| {
                field
                    .empty()
                    .is_some_and(|empty| Values::same(&empty, value))
            }),
            (Form::Unset { .. }, Kind::Map(_))
            | (Form::Add { .. } | Form::Remove { .. }, Kind::Set)
            | (Form::Cell { .. } | Form::Clear, Kind::Cell) => true,
            (Form::Count { diff }, Kind::Count) => diff.unsigned_abs() <= SAFE,
            _ => false,
        };
        if fits {
            Ok(())
        } else {
            Err(Error::mismatch(
                "an op whose ids or kind the field does not hold",
            ))
        }
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn shown(writer: &Writer, clock: u64) -> String {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut out = String::new();
        for byte in &writer.0[..3] {
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 0xf)]));
        }
        out.push(':');
        out.push_str(&clock.to_string());
        out
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn of(error: Error, row: &Row) -> Error {
        match error {
            Error::Mismatch(mut what) => {
                what.push_str(", in row ");
                what.push_str(&Self::shown(&row.writer, row.counter));
                Error::Mismatch(what)
            }
            other => other,
        }
    }

    fn made<'a>(
        containers: &'a mut BTreeMap<Path, Container>,
        kind: &Kind,
        path: &Path,
    ) -> &'a mut Container {
        let kind = Kind::at(kind, path);
        containers
            .entry(path.clone())
            .or_insert_with(|| match kind {
                Some(Kind::Text | Kind::Rich) => Container::Text(Box::new(Text::new())),
                Some(Kind::List(_)) => Container::List(List::new(false)),
                Some(Kind::Tree(_)) => Container::List(List::new(true)),
                Some(Kind::Set) => Container::Set(Set::default()),
                Some(Kind::Count) => Container::Count(Count::default()),
                Some(Kind::Cell) => Container::Cell(Register::default()),
                _ => Container::Map(Map::default()),
            })
    }

    #[expect(clippy::too_many_lines, reason = "one application per op form")]
    fn put(
        &mut self,
        op: &Op,
        seen: &Seen,
        row: u32,
        index: u32,
        pending: bool,
    ) -> Result<(), Error> {
        let plain = Kind::at(&self.kind, &op.path)
            .and_then(Kind::item)
            .is_some_and(|item| matches!(item, Kind::Value));
        if let Form::Place { first, values, .. } = &op.form
            && !plain
        {
            for (offset, value) in (0u32..).zip(values) {
                let Value::Object(fields) = value else {
                    continue;
                };
                let path = Step::child(&op.path, Step::Item(first.add(offset)));
                if let Container::Map(map) = Self::made(&mut self.containers, &self.kind, &path) {
                    for (key, value) in fields.iter() {
                        map.0.entry(key.to_owned()).or_default().push(
                            &self.rows,
                            row,
                            index,
                            Some(value.clone()),
                        );
                    }
                }
            }
        }
        Self::made(&mut self.containers, &self.kind, &op.path);
        let Self {
            rows,
            containers,
            work,
            lenses,
            reach,
            held,
            ..
        } = self;
        let Some(container) = containers.get_mut(&op.path) else {
            return Ok(());
        };
        let holds = holding(rows, held);
        if matches!(container, Container::Text(_) | Container::List(_)) {
            reach.add(row, &op.path);
        }
        let mut scope = Scope { rows, lenses, work };
        match (&op.form, container) {
            (
                Form::Insert {
                    left,
                    right,
                    side,
                    first,
                    text,
                },
                Container::Text(held),
            ) => {
                return held.insert(
                    (left.as_ref(), right.as_ref(), *side),
                    first,
                    text,
                    (row, index),
                    &holds,
                    &mut scope,
                );
            }
            (Form::Delete { first, last }, Container::Text(held)) => {
                return held.delete(
                    seen,
                    (first, last),
                    (row, index, pending),
                    &holds,
                    &mut scope,
                );
            }
            (
                Form::Mark {
                    first,
                    last,
                    key,
                    value,
                },
                Container::Text(held),
            ) => {
                return held.mark(
                    seen,
                    (first, last),
                    (key, value.as_ref()),
                    (row, index, pending),
                    &mut scope,
                );
            }
            (
                Form::Place {
                    parent,
                    left,
                    right,
                    side,
                    first,
                    values,
                },
                Container::List(held),
            ) => {
                let placing = (0u32..)
                    .zip(values)
                    .map(|(offset, value)| (first.add(offset), true, plain.then(|| value.clone())))
                    .collect();
                held.place(
                    (parent.as_ref(), left.as_ref(), right.as_ref(), *side),
                    first,
                    placing,
                    (row, index),
                    &mut scope,
                );
            }
            (
                Form::Move {
                    item,
                    key,
                    parent,
                    left,
                    right,
                    side,
                },
                Container::List(held),
            ) => held.place(
                (parent.as_ref(), left.as_ref(), right.as_ref(), *side),
                key,
                vec![(*item, false, None)],
                (row, index),
                &mut scope,
            ),
            (Form::Retract { items }, Container::List(held)) => {
                held.retract(items, row, &mut scope);
            }
            (Form::Assign { key, value }, Container::Map(held)) => held
                .0
                .entry(key.clone())
                .or_default()
                .push(rows, row, index, Some(value.clone())),
            (Form::Unset { key }, Container::Map(held)) => {
                held.0
                    .entry(key.clone())
                    .or_default()
                    .push(rows, row, index, None);
            }
            (Form::Add { value }, Container::Set(held)) => {
                held.member(value)
                    .push(rows, row, index, Some(value.clone()));
            }
            (Form::Remove { value }, Container::Set(held)) => {
                held.member(value).push(rows, row, index, None);
            }
            (Form::Count { diff }, Container::Count(held)) => held.push(rows, row, index, *diff),
            (Form::Cell { value }, Container::Cell(held)) => {
                held.push(rows, row, index, Some(value.clone()));
            }
            (Form::Clear, Container::Cell(held)) => held.push(rows, row, index, None),
            _ => {}
        }
        Ok(())
    }

    fn unput(&mut self, op: &Op, row: u32, index: u32) -> bool {
        let Self {
            rows,
            containers,
            work,
            lenses,
            held: holder,
            ..
        } = self;
        let holds = holding(rows, holder);
        let mut scope = Scope { rows, lenses, work };
        if let Form::Place { first, values, .. } = &op.form {
            for offset in 0..ordinal(values.len()) {
                let path = Step::child(&op.path, Step::Item(first.add(offset)));
                if let Some(Container::Map(map)) = containers.get_mut(&path) {
                    map.0.retain(|_, register| {
                        register.drop(rows, row, index);
                        !register.is_empty()
                    });
                }
                Self::vacate(containers, &path);
            }
        }
        let Some(container) = containers.get_mut(&op.path) else {
            return true;
        };
        let undone = match (&op.form, container) {
            (Form::Insert { first, text, .. }, Container::Text(held)) => {
                held.uninsert(first, ordinal(text.chars().count()), scope.work)
            }
            (Form::Delete { .. }, Container::Text(held)) => {
                held.undelete((row, index), &holds, &mut scope);
                true
            }
            (Form::Mark { .. }, Container::Text(held)) => {
                held.unmark((row, index), scope.work);
                true
            }
            (Form::Place { first, values, .. }, Container::List(held)) => {
                (0..ordinal(values.len()))
                    .rev()
                    .all(|offset| held.unplace(&first.add(offset), (row, index), true, &mut scope))
            }
            (Form::Move { key, .. }, Container::List(held)) => {
                held.unplace(key, (row, index), false, &mut scope)
            }
            (Form::Retract { items }, Container::List(held)) => {
                held.unretract(items, row, &mut scope);
                true
            }
            (Form::Assign { key, .. } | Form::Unset { key }, Container::Map(held)) => {
                held.drop(rows, key, row, index);
                true
            }
            (Form::Add { value } | Form::Remove { value }, Container::Set(held)) => {
                held.drop(rows, value, row, index);
                true
            }
            (Form::Count { .. }, Container::Count(held)) => {
                held.drop(rows, row, index);
                true
            }
            (Form::Cell { .. } | Form::Clear, Container::Cell(held)) => {
                held.drop(rows, row, index);
                true
            }
            _ => true,
        };
        Self::vacate(containers, &op.path);
        undone
    }

    fn vacate(containers: &mut BTreeMap<Path, Container>, path: &Path) {
        let empty = match containers.get(path) {
            Some(Container::Text(text)) => text.pos.len() == 0,
            Some(Container::List(list)) => list.len() == 0 && list.items.is_empty(),
            Some(Container::Map(map)) => map.0.is_empty() && !map.1,
            Some(Container::Set(set)) => set.0.is_empty() && !set.1,
            Some(Container::Count(count)) => count.is_empty(),
            Some(Container::Cell(register)) => register.is_empty(),
            None => false,
        };
        if empty {
            containers.remove(path);
        }
    }

    #[expect(clippy::too_many_lines, reason = "one resolution per change")]
    fn resolve(
        &mut self,
        edit: &Edit,
        (seen, lens): (&Seen, Option<usize>),
        minter: &Writer,
        clock: &mut u64,
    ) -> Result<Op, Error> {
        let Self {
            rows,
            containers,
            work,
            ..
        } = self;
        let text = match containers.get(&edit.path) {
            Some(Container::Text(text)) => Some(text),
            _ => None,
        };
        let list = match containers.get(&edit.path) {
            Some(Container::List(list)) => Some(list),
            _ => None,
        };
        let missing = || Error::mismatch("an edit past what its view holds");
        let scalar = |rank: u64, work: &mut Work| {
            text.and_then(|text| text.at(lens, rank, work).map(|node| text.id(node)))
                .ok_or_else(missing)
        };
        let mut mint = |len: u64| {
            let first = Id {
                writer: *minter,
                clock: *clock,
            };
            *clock += len;
            first
        };
        let form = match &edit.change {
            Change::Insert { rank, text: typed } => {
                let (left, right, side) = match text {
                    Some(text) => text
                        .origin(rows, (seen, lens), u64::from(*rank), work)
                        .ok_or_else(missing)?,
                    None if *rank == 0 => (None, None, Side::Right),
                    None => return Err(missing()),
                };
                Form::Insert {
                    left,
                    right,
                    side,
                    first: mint(typed.chars().count() as u64),
                    text: typed.clone(),
                }
            }
            Change::Delete { rank, len } => Form::Delete {
                first: scalar(u64::from(*rank), work)?,
                last: scalar(
                    (u64::from(*rank) + u64::from(*len))
                        .checked_sub(1)
                        .ok_or_else(missing)?,
                    work,
                )?,
            },
            Change::Mark {
                from,
                to,
                key,
                value,
                ..
            } => Form::Mark {
                first: scalar(u64::from(*from), work)?,
                last: scalar(u64::from(*to).checked_sub(1).ok_or_else(missing)?, work)?,
                key: key.clone(),
                value: value.clone(),
            },
            Change::Place {
                parent,
                rank,
                values,
            } => {
                let (left, right, side) = match list {
                    Some(list) => list
                        .origin(
                            rows,
                            (seen, lens),
                            (parent.as_ref(), u64::from(*rank), None),
                            work,
                        )
                        .ok_or_else(missing)?,
                    None if *rank == 0 => (None, None, Side::Right),
                    None => return Err(missing()),
                };
                Form::Place {
                    parent: *parent,
                    left,
                    right,
                    side,
                    first: mint(values.len() as u64),
                    values: values.clone(),
                }
            }
            Change::Retract { id, .. } => Form::Retract { items: vec![*id] },
            Change::Move { to, rank, id, .. } => {
                let (left, right, side) = list
                    .and_then(|list| {
                        list.origin(
                            rows,
                            (seen, lens),
                            (to.as_ref(), u64::from(*rank), Some(id)),
                            work,
                        )
                    })
                    .ok_or_else(missing)?;
                Form::Move {
                    item: *id,
                    key: mint(1),
                    parent: *to,
                    left,
                    right,
                    side,
                }
            }
            Change::Assign { key, value } => Form::Assign {
                key: key.clone(),
                value: value.clone(),
            },
            Change::Unset { key } => Form::Unset { key: key.clone() },
            Change::Add { value } => Form::Add {
                value: value.clone(),
            },
            Change::Remove { value } => Form::Remove {
                value: value.clone(),
            },
            Change::Count { delta } => Form::Count { diff: *delta },
            Change::Cell { value } => Form::Cell {
                value: value.clone(),
            },
            Change::Clear => Form::Clear,
        };
        Ok(Op {
            path: edit.path.clone(),
            form,
        })
    }

    /// docs/spec/fields/merge.yaml, Withheld
    #[cfg(feature = "bench")]
    #[must_use]
    pub fn withheld(&self, writer: &Writer, counter: u64) -> bool {
        self.rows.known(writer).is_some_and(|slot| {
            self.held.get(&(slot, counter)).is_some_and(|held| {
                held.at.is_none() && self.blocked((slot, counter), &held.frontier)
            })
        })
    }

    #[cfg(feature = "bench")]
    #[must_use]
    pub fn shape(&mut self) -> Vec<u8> {
        let mut out = value::Writer::new();
        let Self {
            rows,
            containers,
            held,
            ..
        } = self;
        let holds = holding(rows, held);
        let dot = |out: &mut value::Writer, row: u32| {
            let (writer, counter) = rows.name(rows.dot(row));
            out.raw(&writer.0);
            out.u64(counter);
        };
        for (path, container) in containers.iter() {
            Step::write(path, &mut out, &mut crate::codec::Writers::default());
            let piece = Self::piece((rows, &holds), container, &dot);
            out.bytes(&piece);
        }
        out.finish()
    }

    /// The marks the fold's texts hold.
    #[cfg(feature = "bench")]
    #[must_use]
    pub fn marks(&self) -> usize {
        self.containers
            .values()
            .map(|container| match container {
                Container::Text(text) => text.marks(),
                _ => 0,
            })
            .sum()
    }

    #[cfg(feature = "bench")]
    #[must_use]
    pub fn audit(&self) -> bool {
        self.containers.values().all(|container| match container {
            Container::List(list) => list.audit(),
            _ => true,
        })
    }

    #[cfg(feature = "bench")]
    #[must_use]
    pub fn sown(&self) -> Sown {
        let mut out = Sown::default();
        for container in self.containers.values() {
            if let Container::Text(text) = container {
                let tally = text.tally(&self.rows, &holding(&self.rows, &self.held));
                out.runs += tally.runs;
                out.stretches += tally.stretches;
                out.marks += tally.marks;
            }
        }
        out
    }

    #[cfg(feature = "bench")]
    #[must_use]
    pub fn slots(&self) -> [usize; 4] {
        let (rows, live) = self.rows.slots();
        let (mut nodes, mut held) = (0, 0);
        for container in self.containers.values() {
            let (all, used) = match container {
                Container::Text(text) => text.pos.slots(),
                Container::List(list) => list.slots(),
                _ => (0, 0),
            };
            nodes += all;
            held += used;
        }
        [nodes, held, rows, live]
    }

    #[cfg(feature = "bench")]
    #[must_use]
    pub fn walk(&self, path: &[Step], parent: Option<&Id>) -> Vec<super::Placed> {
        match self.containers.get(path) {
            Some(Container::Text(text)) => text.pos.placed(),
            Some(Container::List(list)) => list.placed(parent),
            _ => Vec::new(),
        }
    }

    #[cfg(feature = "bench")]
    fn piece(
        (rows, holds): (&Rows, &Holds<'_>),
        container: &Container,
        dot: &dyn Fn(&mut value::Writer, u32),
    ) -> Vec<u8> {
        let mut out = value::Writer::new();
        match container {
            Container::Text(text) => text.shape(rows, holds, &mut out),
            Container::List(list) => list.shape(rows, &mut out, dot),
            Container::Map(map) => {
                for (key, register) in &map.0 {
                    out.str(key);
                    Self::entries(rows, register, &mut out);
                }
            }
            Container::Set(set) => {
                for (key, register) in &set.0 {
                    out.bytes(key);
                    Self::entries(rows, register, &mut out);
                }
            }
            Container::Cell(register) => Self::entries(rows, register, &mut out),
            Container::Count(count) => {
                let mut entries: Vec<_> = count
                    .entries()
                    .iter()
                    .map(|(row, at, diff)| (rows.name(rows.dot(*row)), *at, *diff))
                    .collect();
                entries.sort_unstable();
                for ((writer, counter), at, diff) in entries {
                    out.raw(&writer.0);
                    out.u64(counter);
                    out.u32(at);
                    out.i64(diff);
                }
            }
        }
        out.finish()
    }

    #[cfg(feature = "bench")]
    fn entries(rows: &Rows, register: &Register, out: &mut value::Writer) {
        let mut entries: Vec<_> = register
            .entries()
            .iter()
            .map(|entry| {
                (
                    rows.name(rows.dot(entry.row)),
                    entry.index,
                    entry.value.as_ref(),
                )
            })
            .collect();
        entries.sort_by_key(|entry| (entry.0, entry.1));
        for ((writer, counter), at, value) in entries {
            out.raw(&writer.0);
            out.u64(counter);
            out.u32(at);
            out.option(value, &mut |out, value| value.write(out));
        }
    }
}

impl Render<'_> {
    /// docs/spec/fields/kinds.yaml, Unwritten
    fn container(
        &mut self,
        kind: &Kind,
        path: &mut Path,
        depth: usize,
    ) -> Result<(Option<Value>, bool), Error> {
        if depth > self.bound {
            return Err(Fold::deep());
        }
        let containers = self.containers;
        let held = containers.get(path.as_slice());
        let field = matches!(path.last(), Some(Step::Key(_)));
        let (rows, seen) = (self.rows, self.seen);
        let reached = |work: &mut Work| held.is_some_and(|held| held.reached(rows, seen, work));
        if field && !matches!(kind, Kind::Map(_)) && !reached(self.work) {
            return Ok((None, false));
        }
        let value = match kind {
            Kind::Text | Kind::Rich => {
                let rich = matches!(kind, Kind::Rich);
                match held {
                    Some(Container::Text(text)) => {
                        text.value((self.rows, self.holds), self.seen, rich, self.work)
                    }
                    _ => Text::new().value((self.rows, self.holds), self.seen, rich, self.work),
                }
            }
            Kind::Count => Value::Float64(match held {
                Some(Container::Count(count)) => count.value(self.rows, self.seen, self.work),
                _ => 0.0,
            }),
            Kind::Cell => {
                let value = match held {
                    Some(Container::Cell(register)) => {
                        register.value(self.rows, self.seen, self.work)
                    }
                    _ => None,
                };
                match value {
                    Some(value) => value.clone(),
                    None if path.is_empty() => Value::Null,
                    None => return Ok((None, true)),
                }
            }
            Kind::Set => Value::Array(match held {
                Some(Container::Set(set)) => set.members(self.rows, self.seen, self.work),
                _ => Vec::new(),
            }),
            Kind::Map(fields) => {
                let mut out = Object::new();
                if let Some(Container::Map(map)) = held {
                    map.plain(self.rows, self.seen, self.work, &mut out);
                }
                let mut nested_reached = false;
                for (name, nested) in fields {
                    path.push(Step::Key(name.clone()));
                    let rendered = self.container(nested, path, depth + 1);
                    path.pop();
                    let (value, reached) = rendered?;
                    nested_reached |= reached;
                    if let Some(value) = value {
                        out.insert(name.as_str(), value);
                    }
                }
                if field && out.is_empty() && !nested_reached && !reached(self.work) {
                    return Ok((None, false));
                }
                Value::Object(out)
            }
            Kind::List(each) | Kind::Tree(each) => match held {
                Some(Container::List(list)) => {
                    let overlay = list.overlay(self.rows, self.seen, self.work);
                    let mut memo = FxHashMap::default();
                    let mut out = Vec::new();
                    self.items(
                        list,
                        each,
                        (&overlay, &mut memo),
                        path,
                        (None, depth + 1),
                        &mut out,
                    )?;
                    Value::Array(out)
                }
                _ => Value::Array(Vec::new()),
            },
            Kind::Value => Value::Null,
        };
        Ok(((!self.omitted(kind, path, &value)).then_some(value), true))
    }

    /// docs/spec/fields/kinds.yaml, Omitted; docs/spec/fields/log.yaml, Removed
    fn omitted(&mut self, kind: &Kind, path: &[Step], value: &Value) -> bool {
        let register = match path.split_last() {
            None => match self.containers.get(Step::presence().as_slice()) {
                Some(Container::Cell(presence)) => Some(presence),
                _ => None,
            },
            Some((Step::Key(key), parent)) => match self.containers.get(parent) {
                Some(Container::Map(map)) => map.0.get(key),
                _ => None,
            },
            Some(_) => None,
        };
        register
            .and_then(|held| held.best(self.rows, self.seen, self.work))
            .is_some_and(|entry| entry.value.is_none())
            && kind
                .empty()
                .is_some_and(|empty| Values::same(value, &empty))
    }

    /// A sibling list's items at a view into `out`, a tree's each followed by its subtree, each
    /// node but a root naming its `parent`.
    fn items(
        &mut self,
        list: &List,
        each: &Kind,
        (overlay, memo): (&Overlay, &mut FxHashMap<Id, bool>),
        path: &mut Path,
        (parent, depth): (Option<&Id>, usize),
        out: &mut Vec<Value>,
    ) -> Result<(), Error> {
        if depth > self.bound {
            return Err(Fold::deep());
        }
        let mut ids = Vec::new();
        list.rendered(
            self.rows,
            self.seen,
            overlay,
            parent,
            memo,
            self.work,
            &mut |item| {
                ids.push(*item);
                true
            },
        );
        out.reserve(ids.len());
        for id in ids {
            let mut value = self.item(list, each, path, id, depth)?;
            if let (Some(parent), Value::Object(fields)) = (parent, &mut value) {
                fields.insert("parent", Value::String(parent.text()));
            }
            out.push(value);
            if list.tree {
                self.items(list, each, (overlay, memo), path, (Some(&id), depth), out)?;
            }
        }
        Ok(())
    }

    fn item(
        &mut self,
        list: &List,
        each: &Kind,
        path: &mut Path,
        id: Id,
        depth: usize,
    ) -> Result<Value, Error> {
        if matches!(each, Kind::Value) {
            return Ok(list
                .items
                .get(&id)
                .and_then(|item| item.value.clone())
                .unwrap_or(Value::Null));
        }
        path.push(Step::Item(id));
        let value = self.container(each, path, depth + 1);
        path.pop();
        let mut value = value?.0.unwrap_or(Value::Null);
        if let Value::Object(fields) = &mut value {
            fields.insert("_id", Value::String(id.text()));
        }
        Ok(value)
    }
}
