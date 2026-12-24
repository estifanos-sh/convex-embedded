use super::super::Work;
use super::super::delta::{Change, Delta, Second};
use super::super::positions::{Positions, ROOT, Stays};
use super::super::row::{Form, Op, Row, Side};
use super::super::rows::{Dot, NONE, Seen};
use crate::error::Error;
use crate::id::{Id, Writer};
use crate::op::Step;
use std::collections::BTreeSet;
use std::sync::Arc;

use super::{Container, Fold, Held};

impl Second {
    /// docs/spec/fields/log.yaml, Second
    fn loose(&self, ops: &[Op]) -> bool {
        match self {
            Self::Same => false,
            Self::Either(delta) => delta.changes.iter().any(|(at, change)| {
                *change == Change::Left && ops.get(*at).is_some_and(|op| op.minted() > 0)
            }),
            Self::Sole => true,
        }
    }

    fn lacks(&self, ops: &[Op], id: &Id) -> bool {
        match self {
            Self::Same => false,
            Self::Either(delta) => delta.changes.iter().any(|(at, change)| {
                *change == Change::Left
                    && ops
                        .get(*at)
                        .and_then(Op::run)
                        .is_some_and(|(key, _)| key == *id)
            }),
            Self::Sole => true,
        }
    }
}

enum Without {
    Same,
    Change(Change),
    Sole,
}

/// docs/spec/fields/log.yaml, Second
struct Undecided<'a> {
    fold: &'a Fold,
    seen: &'a Seen,
    dot: Dot,
    minted: Option<Id>,
}

impl Undecided<'_> {
    fn goes(&self, dot: Dot, id: &Id) -> bool {
        dot != self.dot
            && self
                .fold
                .held
                .get(&dot)
                .is_some_and(|held| dot.0 != self.dot.0 || held.second.lacks(&held.ops, id))
    }

    fn gone(&self, op: &Op, id: &Id, seated: bool) -> bool {
        self.fold
            .minter(op, id, seated)
            .is_some_and(|dot| self.goes(dot, id))
    }

    fn stays(&self, dot: Dot, id: &Id) -> Stays {
        let after = dot == self.dot && self.minted.is_some_and(|minted| id.clock >= minted.clock);
        if after || !self.seen.knows(dot) {
            Stays::Rest
        } else if !self.goes(dot, id) {
            Stays::Yes
        } else if dot.0 != self.dot.0 {
            Stays::Rest
        } else if self
            .fold
            .held
            .get(&dot)
            .is_some_and(|held| held.second == Second::Sole)
        {
            Stays::Row(dot.1)
        } else {
            Stays::Alone
        }
    }

    fn placed(
        &self,
        op: &Op,
        left: Option<Id>,
        work: &mut Work,
    ) -> Option<(Option<Id>, Option<Id>, Side)> {
        let (sequence, dots): (&Positions, &dyn Fn(u32) -> Dot) =
            match self.fold.containers.get(&op.path)? {
                Container::Text(text) => {
                    (text.sequence(), &|node| text.minted(&self.fold.rows, node))
                }
                Container::List(list) => {
                    let sequence = list.sequence(op.parent())?;
                    let dots = |node| self.fold.rows.dot(sequence.row(node));
                    return self.among(sequence, left, &dots, work);
                }
                _ => return None,
            };
        self.among(sequence, left, dots, work)
    }

    fn among(
        &self,
        sequence: &Positions,
        left: Option<Id>,
        dots: &dyn Fn(u32) -> Dot,
        work: &mut Work,
    ) -> Option<(Option<Id>, Option<Id>, Side)> {
        let left = match left {
            Some(id) => sequence.find(&id)?,
            None => ROOT,
        };
        let (left, right, side) = sequence.beside(
            left,
            &|node| self.stays(dots(node), &sequence.id(node)),
            &|node| {
                let dot = dots(node);
                dot.0 == self.dot.0 && self.fold.held.contains_key(&dot)
            },
            work,
        );
        let id = |node: u32| (node != ROOT && node != NONE).then(|| sequence.id(node));
        Some((id(left), id(right), side))
    }

    fn within(&self, op: &Op) -> bool {
        op.path.iter().any(|step| match step {
            Step::Item(id) => self.gone(op, id, false),
            Step::Key(_) => false,
        })
    }

    fn place(
        &self,
        op: &Op,
        left: Option<Id>,
        right: Option<Id>,
        work: &mut Work,
    ) -> Result<Without, Error> {
        if ![left, right]
            .iter()
            .flatten()
            .any(|id| self.gone(op, id, true))
        {
            return Ok(Without::Same);
        }
        let (left, right, side) = self
            .placed(op, left, work)
            .ok_or_else(|| Error::mismatch("a row held at no place"))?;
        Ok(Without::Change(Change::Place { left, right, side }))
    }

    fn range(&self, op: &Op, first: Id, last: Id, work: &mut Work) -> Option<Change> {
        let Some(Container::Text(text)) = self.fold.containers.get(&op.path) else {
            return None;
        };
        let sequence = text.sequence();
        let (from, to) = (sequence.find(&first)?, sequence.find(&last)?);
        let (from, to) = sequence.within(
            from,
            to,
            &|node| self.stays(text.minted(&self.fold.rows, node), &sequence.id(node)),
            work,
        )?;
        Some(Change::Range {
            first: sequence.id(from),
            last: sequence.id(to),
        })
    }

    fn without(&self, op: &Op, work: &mut Work) -> Result<Without, Error> {
        let within = self.within(op);
        let parent = op.parent().is_some_and(|id| self.gone(op, id, false));
        Ok(match &op.form {
            Form::Delete { first, last } | Form::Mark { first, last, .. } => {
                let marks = matches!(op.form, Form::Mark { .. });
                if !within && !self.gone(op, first, true) && !self.gone(op, last, true) {
                    return Ok(Without::Same);
                }
                let kept = if within {
                    None
                } else {
                    self.range(op, *first, *last, work)
                };
                match kept {
                    Some(change) => Without::Change(change),
                    None if marks => Without::Sole,
                    None => Without::Change(Change::Left),
                }
            }
            Form::Retract { items } => {
                let out: Vec<usize> = items
                    .iter()
                    .enumerate()
                    .filter(|(_, item)| within || self.gone(op, item, false))
                    .map(|(at, _)| at)
                    .collect();
                if out.is_empty() {
                    Without::Same
                } else if out.len() == items.len() {
                    Without::Change(Change::Left)
                } else {
                    Without::Change(Change::Items(out))
                }
            }
            Form::Move { item, .. } if within || self.gone(op, item, false) => {
                Without::Change(Change::Left)
            }
            Form::Unset { .. } | Form::Remove { .. } | Form::Clear if within => {
                Without::Change(Change::Left)
            }
            _ if within || parent => Without::Sole,
            Form::Insert { left, right, .. }
            | Form::Place { left, right, .. }
            | Form::Move { left, right, .. } => self.place(op, *left, *right, work)?,
            _ => Without::Same,
        })
    }
}

impl Fold {
    /// docs/spec/fields/log.yaml, Second
    pub fn second(
        &mut self,
        writer: &Writer,
        counter: u64,
        below: &mut dyn FnMut(&Writer, u64) -> u64,
    ) -> Result<Second, Error> {
        let Some(slot) = self.rows.known(writer) else {
            return Ok(Second::Same);
        };
        let dot = (slot, counter);
        let Some(held) = self.held.get(&dot) else {
            return Ok(Second::Same);
        };
        let lowered: Vec<(usize, u64)> = held
            .frontier
            .entries()
            .iter()
            .enumerate()
            .filter_map(|(at, (named, through))| {
                let other = self.rows.known(named).filter(|other| *other != slot)?;
                let (_, first) = self.held.range((other, 0)..=(other, *through)).next()?;
                Some((at, below(named, first.frontier.get(named))))
            })
            .collect();
        if lowered.is_empty() && self.loose.is_empty() {
            return Ok(Second::Same);
        }
        let mut work = self.work;
        let second = self.standing_without(dot, held, lowered, &mut work)?;
        self.work = work;
        self.seconded(dot, second.clone());
        Ok(second)
    }

    fn standing_without(
        &self,
        dot: Dot,
        held: &Held,
        lowered: Vec<(usize, u64)>,
        work: &mut Work,
    ) -> Result<Second, Error> {
        let Some(at) = held.at else {
            return Ok(Second::Same);
        };
        let seen = self.rows.knows(&held.frontier, at);
        let mut delta = Delta {
            lowered,
            changes: Vec::new(),
        };
        for (at, op) in held.ops.iter().enumerate() {
            let undecided = Undecided {
                fold: self,
                seen: &seen,
                dot,
                minted: op.run().map(|(first, _)| first),
            };
            match undecided.without(op, work)? {
                Without::Same => {}
                Without::Change(change) => delta.changes.push((at, change)),
                Without::Sole => return Ok(Second::Sole),
            }
        }
        Ok(if delta.empty() {
            Second::Same
        } else {
            Second::Either(delta)
        })
    }

    pub(super) fn seconded(&mut self, dot: Dot, second: Second) {
        let Some(held) = self.held.get_mut(&dot) else {
            return;
        };
        held.second = second;
        if held.second.loose(&held.ops) {
            self.loose.insert(dot);
        } else {
            self.loose.remove(&dot);
        }
    }

    /// docs/spec/fields/log.yaml, Second; docs/spec/fields/merge.yaml, Replaced
    pub fn restore_either(
        &mut self,
        row: &Row,
        second: &Second,
        reader: &Writer,
    ) -> Result<(), Error> {
        self.restore(row, reader)?;
        if let Some(slot) = self.rows.known(&row.writer) {
            let dot = (slot, row.counter);
            self.seconded(dot, second.clone());
            if self.held.get(&dot).is_some_and(|held| held.at.is_none()) {
                let mut jobs = BTreeSet::new();
                self.rehold(dot, &mut jobs)?;
                self.rejoin(&mut jobs)?;
            }
        }
        Ok(())
    }

    /// docs/spec/fields/merge.yaml, Replaced
    pub(super) fn turned(&mut self, dot: Dot) -> bool {
        let Some(mut held) = self.leave(dot) else {
            return false;
        };
        let other = match (held.first.take(), &held.second) {
            (Some(first), _) => Some(first),
            (None, Second::Either(delta)) => {
                let row = delta.derive(&Row {
                    writer: *self.rows.named(dot.0),
                    counter: dot.1,
                    stamp: held.stamp,
                    frontier: held.frontier.clone(),
                    ops: held.ops.to_vec(),
                });
                held.first = Some((held.frontier.clone(), Arc::clone(&held.ops)));
                Some((row.frontier, Arc::from(row.ops)))
            }
            (None, Second::Same | Second::Sole) => None,
        };
        let turned = other.is_some();
        if let Some((frontier, ops)) = other {
            held.frontier = frontier;
            held.ops = ops;
        }
        let second = held.second.clone();
        let shown = held.first.is_some();
        self.enter(dot, held);
        if shown {
            self.turned.insert(dot);
        }
        self.seconded(dot, second);
        turned
    }

    /// docs/spec/fields/merge.yaml, Replaced
    pub(super) fn upright(&mut self) -> Result<(), Error> {
        let back: Vec<(Dot, Row, Second)> = self
            .turned
            .iter()
            .filter_map(|dot| {
                let held = self.held.get(dot)?;
                let (frontier, ops) = held.first.as_ref()?;
                (self.returns(*dot, held.authored, frontier) && !self.gone(ops)).then(|| {
                    let row = Row {
                        writer: *self.rows.named(dot.0),
                        counter: dot.1,
                        stamp: held.stamp,
                        frontier: frontier.clone(),
                        ops: ops.to_vec(),
                    };
                    (*dot, row, held.second.clone())
                })
            })
            .collect();
        for (dot, row, second) in back {
            self.replace(&row.writer, row.counter, Some(&row))?;
            if let Some(held) = self.held.get_mut(&dot) {
                held.first = None;
            }
            self.turned.remove(&dot);
            self.seconded(dot, second);
        }
        Ok(())
    }
}
