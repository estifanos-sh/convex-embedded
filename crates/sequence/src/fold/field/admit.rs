//! Admitting a record into the field's fold, and its enrolment and leaving.

use super::super::list::List;
use super::super::row::{Form, Frontier, Op, Row};
use super::super::rows::Dot;
use crate::error::Error;
use crate::id::Writer;
use std::collections::BTreeSet;
use std::sync::Arc;

use super::{Admit, Container, Fold, Held, ordinal};

impl Fold {
    pub(super) fn admit(&mut self, row: &Row, admit: Admit<'_>) -> Result<(), Error> {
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
    pub(super) fn fold(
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
    pub(super) fn keep(&mut self, at: u32, ops: &mut Arc<[Op]>) -> Result<(), Error> {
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

    pub(super) fn settled(&mut self, at: u32, ops: &[Op]) {
        for (index, op) in ops.iter().enumerate() {
            if let (Form::Delete { .. } | Form::Mark { .. }, Some(Container::Text(text))) =
                (&op.form, self.containers.get_mut(&op.path))
            {
                text.settled((at, ordinal(index)));
            }
        }
    }

    pub(super) fn forget(&mut self, at: u32) {
        for path in self.reach.take(at) {
            match self.containers.get_mut(&path) {
                Some(Container::Text(text)) => text.forget(at),
                Some(Container::List(list)) => list.forget(at),
                _ => {}
            }
        }
        self.rows.forget(at);
    }

    pub(super) fn enroll(&mut self, (slot, counter): Dot, ops: &[Op]) {
        for (index, op) in (0u32..).zip(ops) {
            op.names(&mut |id, seated| {
                self.named.insert((id, slot, counter, index, seated));
            });
        }
    }

    pub(super) fn disenroll(&mut self, (slot, counter): Dot, ops: &[Op]) {
        for (index, op) in (0u32..).zip(ops) {
            op.names(&mut |id, seated| {
                self.named.remove(&(id, slot, counter, index, seated));
            });
        }
    }

    pub(super) fn enter(&mut self, dot: Dot, held: Held) {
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

    pub(super) fn leave(&mut self, dot: Dot) -> Option<Held> {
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
}
