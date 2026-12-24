use sequence::fold::{Change, Form, Frontier, Row, Second};
use sequence::{Id, Step, Writer};

pub(crate) struct Renames {
    from: Writer,
    to: Writer,
    moved: Vec<(u64, u64, u64)>,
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

    pub(crate) fn add(&mut self, old: u64, len: u64, new: u64) {
        if len > 0 {
            self.moved.push((old, len, new));
        }
    }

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

    fn row(&self, row: &mut Row, settled: u64) {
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

    /// docs/spec/sync/reclaim.yaml, Rotate; docs/spec/fields/log.yaml, Second
    pub(crate) fn queued(
        &self,
        wrote: &mut crate::push::FieldRow,
        mut row: Row,
        (settled, counter): (u64, u64),
    ) -> Result<(Row, Second), value::Refusal> {
        let was = row.frontier.clone();
        let mut second = Second::decode(wrote.delta.as_deref(), &row)?;
        self.row(&mut row, settled);
        row.counter = counter;
        self.second(&mut second, &was, &row);
        wrote.row = row.encode();
        wrote.delta = second.encode(&row);
        Ok((row, second))
    }

    /// docs/spec/fields/log.yaml, Second
    fn second(&self, second: &mut Second, was: &Frontier, row: &Row) {
        let Second::Either(delta) = second else {
            return;
        };
        delta.lowered = std::mem::take(&mut delta.lowered)
            .into_iter()
            .filter_map(|(at, counter)| {
                let (writer, _) = was.entries().get(at)?;
                let at = row
                    .frontier
                    .entries()
                    .iter()
                    .position(|(by, _)| by == writer)?;
                Some((at, counter))
            })
            .collect();
        delta.lowered.sort_unstable();
        for (_, change) in &mut delta.changes {
            match change {
                Change::Place { left, right, .. } => {
                    self.parent(left);
                    self.parent(right);
                }
                Change::Range { first, last } => {
                    self.id(first);
                    self.id(last);
                }
                Change::Items(_) | Change::Left => {}
            }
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
