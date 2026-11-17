use sequence::fold::{Form, Frontier, Row};
use sequence::{Id, Step, Writer};

/// The ids a `Clock` answer or a reclaim moves: each record of the retried suffix mints from
/// a new first clock, and every id it minted moves with it, from writer `from` to `to` (the same
/// writer for a `Clock` answer; the fresh replica's for a reclaim). The old ranges are disjoint,
/// so each id is renamed by one lookup.
pub(crate) struct Renames {
    from: Writer,
    to: Writer,
    /// Each moved range as its old first clock, its length and its new first clock, ascending.
    moved: Vec<(u64, u64, u64)>,
    /// Each moved record's old counter and its new one, ascending.
    counters: Vec<(u64, u64)>,
}

impl Renames {
    pub(crate) const fn new(from: Writer, to: Writer) -> Self {
        Self {
            from,
            to,
            moved: Vec::new(),
            counters: Vec::new(),
        }
    }

    pub(crate) fn count(&mut self, old: u64, new: u64) {
        self.counters.push((old, new));
    }

    pub(crate) fn counted(&self) -> u64 {
        self.counters.last().map_or_default(|(_, new)| *new)
    }

    /// The clocks `old..old + len` mint from `new` instead. Ranges are added in ascending order.
    pub(crate) fn add(&mut self, old: u64, len: u64, new: u64) {
        if len > 0 {
            self.moved.push((old, len, new));
        }
    }

    /// The clock `clock` of this writer's moves to, and how many clocks after it move with it.
    fn at(&self, clock: u64) -> Option<(u64, u64)> {
        let at = self.moved.partition_point(|(old, _, _)| *old <= clock);
        let (old, len, new) = *self.moved.get(at.checked_sub(1)?)?;
        (clock < old + len).then(|| (new + (clock - old), old + len - clock))
    }

    pub(crate) fn id(&self, id: &mut Id) {
        if id.writer != self.from {
            return;
        }
        if let Some((clock, _)) = self.at(id.clock) {
            *id = Id {
                writer: self.to,
                clock,
            };
        }
    }

    fn parent(&self, parent: &mut Option<Id>) {
        if let Some(id) = parent {
            self.id(id);
        }
    }

    fn path(&self, path: &mut [Step]) {
        for step in path {
            if let Step::Item(id) = step {
                self.id(id);
            }
        }
    }

    /// docs/spec/sync/reclaim.yaml, Rotate
    pub(crate) fn settled(&self, held: u64) -> u64 {
        self.counters
            .first()
            .map_or(held, |(old, _)| held.min(old.saturating_sub(1)))
    }

    /// A row's frontier and ops: every id they mint or name, and every item their paths name.
    pub(crate) fn row(&self, row: &mut Row, settled: u64) {
        if self.from != self.to {
            let held = row.frontier.get(&self.from);
            if held > 0 {
                row.frontier = self.frontier(&row.frontier, held, settled);
            }
            if row.writer == self.from {
                row.writer = self.to;
            }
        }
        for op in &mut row.ops {
            self.path(&mut op.path);
            self.form(&mut op.form);
        }
    }

    /// docs/spec/sync/reclaim.yaml, Rotate
    fn frontier(&self, frontier: &Frontier, held: u64, settled: u64) -> Frontier {
        let mut known: Vec<(Writer, u64)> = frontier
            .entries()
            .iter()
            .filter(|(writer, _)| *writer != self.from)
            .copied()
            .collect();
        let settled = held.min(settled);
        if settled > 0 {
            known.push((self.from, settled));
        }
        let at = self.counters.partition_point(|(old, _)| *old <= held);
        if let Some((_, new)) = at.checked_sub(1).and_then(|at| self.counters.get(at)) {
            known.push((self.to, *new));
        }
        Frontier::new(known)
    }

    fn form(&self, form: &mut Form) {
        match form {
            Form::Insert {
                left, right, first, ..
            } => {
                self.parent(left);
                self.parent(right);
                self.id(first);
            }
            Form::Delete { first, last } | Form::Mark { first, last, .. } => {
                self.id(first);
                self.id(last);
            }
            Form::Place {
                parent,
                left,
                right,
                first,
                ..
            } => {
                self.parent(parent);
                self.parent(left);
                self.parent(right);
                self.id(first);
            }
            Form::Move {
                item,
                key,
                parent,
                left,
                right,
                ..
            } => {
                self.id(item);
                self.id(key);
                self.parent(parent);
                self.parent(left);
                self.parent(right);
            }
            Form::Retract { items } => {
                for item in items {
                    self.id(item);
                }
            }
            Form::Assign { .. }
            | Form::Unset { .. }
            | Form::Add { .. }
            | Form::Remove { .. }
            | Form::Count { .. }
            | Form::Cell { .. }
            | Form::Clear => {}
        }
    }
}
