use super::super::row::{Form, Frontier, Op, Row, Side};
use super::super::rows::{Dot, Scope};
use crate::error::Error;
use crate::id::{Id, Writer};
use crate::op::{Path, Step};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use super::{Carry, Container, Fold, Seat, Stood, holding, ordinal};

impl Fold {
    /// docs/spec/fields/merge.yaml, Replaced
    pub(super) fn seats(
        &mut self,
        replaced: Dot,
        first: Stood,
        row: &Row,
    ) -> Option<(BTreeSet<Seat>, Option<BTreeSet<Stood>>)> {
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
    pub(super) fn above(&self, op: &Op, order: u64, replaced: Dot, into: &mut Vec<Dot>) {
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

    pub(super) fn minter(&self, op: &Op, id: &Id, seated: bool) -> Option<Dot> {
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

    pub(super) fn carries<'a>(
        &'a self,
        replaced: Dot,
        row: &Row,
        seats: &BTreeSet<Seat>,
    ) -> Vec<Carry<'a>> {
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
    pub(super) fn carried(
        &self,
        replaced: Dot,
        row: &Row,
        seats: &BTreeSet<Seat>,
    ) -> BTreeSet<Seat> {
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

    pub(super) fn reseat(
        &mut self,
        replaced: Dot,
        row: &Row,
        seats: &BTreeSet<Seat>,
    ) -> Result<(), Error> {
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

    pub(super) fn bare(&self, op: &Op, row: u32) -> bool {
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

    pub(super) fn unseat(&mut self, op: &Op) -> bool {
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

    pub(super) fn settle_seat(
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

    pub(super) fn take(&mut self, dot: Dot) -> Result<(), Error> {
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

    pub(super) fn rehold(&mut self, dot: Dot, jobs: &mut BTreeSet<Stood>) -> Result<(), Error> {
        let Some(held) = self.held.get(&dot) else {
            return Ok(());
        };
        if held.at.is_some() {
            return Ok(());
        }
        if held.first.is_some() {
            self.turned(dot);
        }
        let stands = self.stands(dot) || (self.turned(dot) && self.stands(dot));
        if !stands {
            return Ok(());
        }
        let Some(held) = self.held.get(&dot) else {
            return Ok(());
        };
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

    fn stands(&self, dot: Dot) -> bool {
        self.held.get(&dot).is_some_and(|held| {
            self.returns(dot, held.authored, &held.frontier) && !self.gone(&held.ops)
        })
    }

    /// docs/spec/fields/merge.yaml, Withheld
    pub(super) fn returns(&self, dot: Dot, authored: bool, frontier: &Frontier) -> bool {
        self.names(Some(self.rows.named(dot.0)), frontier)
            && (authored || !self.blocked(dot, frontier))
    }

    /// docs/spec/fields/merge.yaml, Replaced
    pub(super) fn gone(&self, ops: &[Op]) -> bool {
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

    pub(super) fn present(&self, op: &Op, id: &Id) -> bool {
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
}
