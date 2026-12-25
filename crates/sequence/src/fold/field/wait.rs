use super::super::row::{Frontier, Op, Row};
use super::super::rows::{Dot, NOBODY, NONE, PENDING, Seen};
use crate::error::Error;
use crate::id::{SAFE, Writer};
use crate::op::{Edit, Path};
use rustc_hash::FxHashMap;
use std::borrow::Borrow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use super::{Container, Fold, Held, Stood, ordinal};

impl Fold {
    /// docs/spec/fields/merge.yaml, Withheld
    pub(super) fn blocked(&self, (slot, counter): Dot, frontier: &Frontier) -> bool {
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
    pub(super) fn waiters(&mut self, dot: Dot, into: &mut BTreeSet<Stood>) {
        let answered = self.rows.answered(self.rows.named(dot.0));
        self.work.waited += self.waiting(dot, answered, into);
    }

    /// docs/spec/fields/merge.yaml, Withheld
    pub(super) fn waiting(
        &self,
        (slot, counter): Dot,
        answered: u64,
        into: &mut BTreeSet<Stood>,
    ) -> u64 {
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
    pub(super) fn held_out_by(
        &mut self,
        (slot, counter): Dot,
        below: u64,
        into: &mut BTreeSet<Stood>,
    ) {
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
    pub(super) fn wake(&mut self, dot: Dot) -> Result<(), Error> {
        let mut jobs = BTreeSet::new();
        self.waiters(dot, &mut jobs);
        self.rejoin(&mut jobs)
    }

    /// docs/spec/fields/merge.yaml, Withheld
    pub(super) fn answer(&mut self, frontier: &Frontier, jobs: &mut BTreeSet<Stood>) {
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

    pub(super) fn rejoin(&mut self, jobs: &mut BTreeSet<Stood>) -> Result<(), Error> {
        self.rejoin_refusing(jobs, false)
    }

    /// docs/spec/fields/merge.yaml, Unheld
    pub(super) fn rejoin_refusing(
        &mut self,
        jobs: &mut BTreeSet<Stood>,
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
    pub(super) fn hold_out(&mut self, dot: Dot) -> Result<(), Error> {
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

    /// docs/spec/sync/reclaim.yaml, Rotate
    #[must_use]
    pub fn lacks(&self, row: &Row, bound: &Frontier) -> Option<(Writer, u64)> {
        self.unnamed(None, bound)
            .or_else(|| self.unnamed(Some(&row.writer), &row.frontier))
    }

    /// docs/spec/fields/merge.yaml, Withheld
    pub(super) fn names(&self, of: Option<&Writer>, frontier: &Frontier) -> bool {
        self.unnamed(of, frontier).is_none()
    }

    pub(super) fn unnamed(
        &self,
        of: Option<&Writer>,
        frontier: &Frontier,
    ) -> Option<(Writer, u64)> {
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
    pub(super) fn waits(&self, row: &Row) -> bool {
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
    pub(super) fn behind() -> Error {
        Error::mismatch("a counter at or below its writer's last")
    }

    /// docs/spec/fields/merge.yaml, Resolved
    pub fn author(
        &mut self,
        frontier: Option<&Frontier>,
        dot: (&Writer, u64),
        mint: (&Writer, u64),
        edits: &[Edit],
    ) -> Result<Vec<Op>, Error> {
        Ok(self.authored(frontier, dot, mint, edits)?.to_vec())
    }

    /// docs/spec/fields/merge.yaml, Resolved; docs/spec/principles.yaml, Cost
    pub(super) fn authored<E: Borrow<Edit>>(
        &mut self,
        frontier: Option<&Frontier>,
        (writer, counter): (&Writer, u64),
        (minter, mut clock): (&Writer, u64),
        edits: impl IntoIterator<Item = E, IntoIter: ExactSizeIterator>,
    ) -> Result<Arc<[Op]>, Error> {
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
        let edits = edits.into_iter();
        let mut ops: Vec<Op> = Vec::with_capacity(edits.len());
        let mut refused = None;
        for edit in edits {
            if let Some(lens) = lens {
                self.caught(lens);
            }
            let resolved = self
                .resolve(edit.borrow(), (&seen, lens), minter, &mut clock)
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
        if let Some(error) = refused {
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
        let ops: Arc<[Op]> = ops.into();
        self.enter(
            dot,
            Held {
                authored: true,
                stamp: PENDING,
                order: self.order,
                frontier: named,
                ops: Arc::clone(&ops),
                second: super::super::delta::Second::Same,
                first: None,
                at: Some(at),
            },
        );
        Ok(ops)
    }

    /// docs/spec/fields/merge.yaml, Positioned
    pub(super) fn position(
        &mut self,
        frontier: Option<&Frontier>,
        at: u32,
    ) -> (Seen, Option<usize>) {
        let Some(frontier) = frontier else {
            return (Seen::all(), None);
        };
        let slot = self.rows.metas[at as usize].writer;
        if self.rows.names_all(frontier, at) {
            self.unlens(slot);
            return (Seen::all(), None);
        }
        let lens = self.moved(frontier, slot);
        self.lenses[lens].seen.own = self.rows.dot(at);
        (self.rows.knows(frontier, at), Some(lens))
    }

    /// docs/spec/fields/merge.yaml, Positioned
    pub(super) fn focus(&mut self, frontier: Option<&Frontier>, writer: &Writer) -> Option<usize> {
        let frontier = frontier?;
        if self.rows.names_all(frontier, NONE) {
            if let Some(slot) = self.rows.known(writer) {
                self.unlens(slot);
            }
            return None;
        }
        let slot = self.rows.slot(writer);
        Some(self.moved(frontier, slot))
    }

    /// docs/spec/fields/merge.yaml, Positioned
    pub(super) fn caught(&mut self, lens: usize) {
        let Self {
            rows,
            containers,
            lenses,
            work,
            ..
        } = self;
        let seen = &lenses[lens].seen;
        for container in containers.values_mut() {
            if let Container::Text(text) = container {
                text.catch(rows, lens, seen, work);
            }
        }
    }

    /// docs/spec/principles.yaml, Explicit
    fn unlens(&mut self, slot: u32) {
        let Some(lens) = self.lenses.iter().position(|lens| lens.slot == slot) else {
            return;
        };
        self.lenses.remove(lens);
        for container in self.containers.values_mut() {
            match container {
                Container::Text(text) => text.unlens(lens),
                Container::List(list) => list.unlens(lens),
                _ => {}
            }
        }
    }

    fn moved(&mut self, frontier: &Frontier, slot: u32) -> usize {
        let lens = self
            .lenses
            .iter()
            .position(|lens| lens.slot == slot)
            .unwrap_or_else(|| {
                self.lenses.push(self.rows.lens(slot));
                self.lenses.len() - 1
            });
        self.caught(lens);
        let through = self.rows.through(frontier);
        let old = self.lenses[lens].seen.position(through).unwrap_or_default();
        let (mut entering, mut leaving) = (Vec::new(), Vec::new());
        self.rows.moved(
            (&old, self.lenses[lens].seen.holds()),
            &mut entering,
            &mut leaving,
        );
        self.absorb(lens, &entering, &leaving);
        lens
    }

    pub(super) fn unposition(&mut self, lens: Option<usize>, at: u32) {
        let Some(lens) = lens else {
            return;
        };
        self.lenses[lens].seen.own = NOBODY;
        if !self.lenses[lens].seen.knows(self.rows.dot(at)) {
            self.absorb(lens, &[], &[at]);
        }
    }

    pub(super) fn absorb(&mut self, lens: usize, entering: &[u32], leaving: &[u32]) {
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
}
