use sequence::v2::{EditForm, MarkEdit, TextEdit};
use sequence::{v2, Change, Edit, Fix, Id, Step, Writer};

/// The ids a `Clock` answer or a reclaim moves (§2.1): each record of the retried suffix mints from
/// a new first clock, and every id it minted moves with it, from writer `from` to `to` (the same
/// writer for a `Clock` answer; the fresh replica's for a reclaim). The old ranges are disjoint,
/// so each id is renamed by one lookup.
pub(crate) struct Renames {
    from: Writer,
    to: Writer,
    /// Each moved range as its old first clock, its length and its new first clock, ascending.
    moved: Vec<(u64, u64, u64)>,
}

impl Renames {
    pub(crate) const fn new(from: Writer, to: Writer) -> Self {
        Self {
            from,
            to,
            moved: Vec::new(),
        }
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

    /// A mark's runs of consecutive ids, each split where its clocks moved apart and joined where
    /// they now follow each other, as the write law spells them.
    fn runs(&self, covers: &mut Vec<(Id, u32)>) {
        let mut out: Vec<(Id, u32)> = Vec::with_capacity(covers.len());
        for (first, count) in covers.drain(..) {
            let mut clock = first.clock;
            let mut left = u64::from(count);
            while left > 0 {
                let (id, span) = if first.writer == self.from {
                    self.at(clock).map_or_else(
                        || {
                            let next = self.moved.partition_point(|(old, _, _)| *old <= clock);
                            let span = self.moved.get(next).map_or(left, |(old, _, _)| old - clock);
                            (
                                Id {
                                    writer: self.from,
                                    clock,
                                },
                                span,
                            )
                        },
                        |(to, span)| {
                            (
                                Id {
                                    writer: self.to,
                                    clock: to,
                                },
                                span,
                            )
                        },
                    )
                } else {
                    (
                        Id {
                            writer: first.writer,
                            clock,
                        },
                        left,
                    )
                };
                let span = span.min(left);
                let span32 = u32::try_from(span).unwrap_or(u32::MAX);
                match out.last_mut() {
                    Some((last, held))
                        if last.writer == id.writer
                            && last.clock + u64::from(*held) == id.clock =>
                    {
                        *held += span32;
                    }
                    _ => out.push((id, span32)),
                }
                clock += span;
                left -= span;
            }
        }
        *covers = out;
    }

    pub(crate) fn edits(&self, edits: &mut [Edit]) {
        for edit in edits {
            self.path(&mut edit.path);
            match &mut edit.change {
                Change::Mark { covers, .. } => self.runs(covers),
                Change::Place { parent, .. } => self.parent(parent),
                Change::Retract { parent, id, .. } => {
                    self.parent(parent);
                    self.id(id);
                }
                Change::Move { from, to, id, .. } => {
                    self.parent(from);
                    self.parent(to);
                    self.id(id);
                }
                Change::Insert { .. }
                | Change::Delete { .. }
                | Change::Assign { .. }
                | Change::Unset { .. }
                | Change::Add { .. }
                | Change::Remove { .. }
                | Change::Count { .. }
                | Change::Cell { .. }
                | Change::Clear => {}
            }
        }
    }

    /// The writer a reclaim moves from and the fresh one it moves to; none for a `Clock` answer.
    pub(crate) fn writers(&self) -> Option<(Writer, Writer)> {
        (self.from != self.to).then_some((self.from, self.to))
    }

    /// A text's v2 edits: every id they mint or name. A range's ends are renamed alone, since a
    /// range is the run between them in the branch, whatever ids it holds.
    pub(crate) fn resolved(&self, edits: &mut [v2::Edit]) {
        for edit in edits {
            match &mut edit.form {
                EditForm::Text(TextEdit::Insert {
                    left, right, first, ..
                }) => {
                    self.parent(left);
                    self.parent(right);
                    self.id(first);
                }
                EditForm::Text(TextEdit::Delete(range))
                | EditForm::Mark(MarkEdit { range, .. }) => {
                    self.id(&mut range.first);
                    self.id(&mut range.last);
                }
                _ => {}
            }
        }
    }

    pub(crate) fn fixes(&self, fixes: &mut [Fix]) {
        for fix in fixes {
            self.path(&mut fix.path);
            self.parent(&mut fix.parent);
        }
    }
}
