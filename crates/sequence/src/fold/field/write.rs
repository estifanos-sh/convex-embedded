//! A record's write, settlement and replacement in the fold.

use super::super::row::{Frontier, Op, Row};
use super::super::rows::{Dot, NONE, PENDING, Seen};
use super::super::view::View;
use crate::diff::Diff;
use crate::error::Error;
use crate::id::{Id, Writer};
use crate::mint::Mint;
use std::collections::BTreeSet;
use std::sync::Arc;
use value::Value;

use super::{Fold, Held, Standing, holding};

impl Fold {
    /// docs/spec/fields/kinds.yaml, Diff
    pub fn write(
        &mut self,
        frontier: Option<&Frontier>,
        dot: (&Writer, u64),
        mint: (&Writer, u64),
        written: &Value,
    ) -> Result<Vec<Op>, Error> {
        self.diffed((frontier, None), dot, (mint, 0), written)
    }

    /// docs/spec/fields/log.yaml, Unrendered: `write` at `frontier`, of a field whose document
    /// shows `shown` there, the base its keyed values and unchanged containers are read off.
    pub fn write_shown(
        &mut self,
        (frontier, shown): (&Frontier, &Value),
        dot: (&Writer, u64),
        mint: (&Writer, u64),
        written: &Value,
    ) -> Result<Vec<Op>, Error> {
        self.diffed((Some(frontier), Some(shown)), dot, (mint, 0), written)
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
        self.diffed((frontier, None), dot, (mint, minted), written)
    }

    /// docs/spec/fields/merge.yaml, Positioned: the diff reads the view through the writer's lens,
    /// moved to `frontier` first, so a write costs what its frontier moved by and never the rows
    /// the frontier excludes.
    fn diffed(
        &mut self,
        (frontier, shown): (Option<&Frontier>, Option<&Value>),
        dot: (&Writer, u64),
        (mint, minted): ((&Writer, u64), u64),
        written: &Value,
    ) -> Result<Vec<Op>, Error> {
        if frontier.is_some_and(|frontier| self.rows.below(frontier, Some(dot.0))) {
            return Err(Self::beneath_floor());
        }
        let lens = self.focus(frontier, dot.0);
        let whole = Seen::all();
        let Self {
            kind,
            rows,
            held,
            containers,
            lenses,
            work,
            ..
        } = self;
        let (seen, shown) = match lens {
            Some(lens) => (&lenses[lens].seen, shown),
            None => (&whole, None),
        };
        let mut edits = Diff::named(
            &View::new(
                kind,
                (rows, &holding(rows, held)),
                containers,
                (seen, lens, shown),
                work,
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

    pub(super) fn standing(&self, dot: Dot) -> Option<Standing> {
        self.held.get(&dot).map(|held| (held.order, dot.0, dot.1))
    }

    /// docs/spec/fields/merge.yaml, Dependents
    pub(super) fn dependents(&self, (slot, counter): Dot, each: &mut dyn FnMut(Standing)) {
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

    pub(super) fn folded(&self, key: Standing) -> bool {
        self.held
            .get(&(key.1, key.2))
            .is_some_and(|held| held.at.is_some())
    }

    pub(super) fn naming(
        &self,
        op: &Op,
    ) -> impl Iterator<Item = &(Id, u32, u64, u32, bool)> + use<'_> {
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

    pub(super) fn swap(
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
    pub(super) fn closure(&mut self, first: Standing) -> BTreeSet<Standing> {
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
    pub(super) fn raise(&mut self, closure: &BTreeSet<Standing>) {
        for key in closure {
            self.order += 1;
            if let Some(held) = self.held.get_mut(&(key.1, key.2)) {
                held.order = self.order;
            }
        }
    }
}
