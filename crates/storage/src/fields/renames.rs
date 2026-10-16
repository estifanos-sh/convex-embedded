use sequence::v2::{EditForm, ListEdit, TextEdit};
use sequence::{v2, Id, Step, Writer};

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

    /// The writer a reclaim moves from and the fresh one it moves to; none for a `Clock` answer.
    pub(crate) fn writers(&self) -> Option<(Writer, Writer)> {
        (self.from != self.to).then_some((self.from, self.to))
    }

    /// A field's v2 edits: every id they mint or name, and every item their containers' paths
    /// name. A range's ends are renamed alone, since a range is the run between them in the
    /// branch, whatever ids it holds.
    pub(crate) fn resolved(&self, edits: &mut [v2::Edit]) {
        for edit in edits {
            self.path(&mut edit.path);
            match &mut edit.form {
                EditForm::Text(TextEdit::Insert {
                    left, right, first, ..
                }) => {
                    self.parent(left);
                    self.parent(right);
                    self.id(first);
                }
                EditForm::Text(TextEdit::Delete(range))
                | EditForm::Mark(v2::MarkEdit { range, .. })
                | EditForm::List(ListEdit::Retract(range)) => {
                    self.id(&mut range.first);
                    self.id(&mut range.last);
                }
                EditForm::List(ListEdit::Place {
                    parent,
                    left,
                    right,
                    ..
                }) => {
                    self.parent(parent);
                    self.parent(left);
                    self.parent(right);
                }
                EditForm::List(ListEdit::Move {
                    item,
                    leaves,
                    parent,
                    left,
                    right,
                }) => {
                    self.id(item);
                    self.id(leaves);
                    self.parent(parent);
                    self.parent(left);
                    self.parent(right);
                }
                EditForm::Keyed(_) => {}
            }
        }
    }
}
