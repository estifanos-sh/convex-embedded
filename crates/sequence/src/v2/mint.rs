//! The one mint walk (architecture v2 D11, §7): a record mints from its clock in one walk, its
//! fields in record order, each field's edits in order, and in each edit its inserted scalars,
//! placed items and move placements in order. The `k`-th minted id is `writer ‖ (clock + k)`.

use crate::id::{Id, Writer};

#[derive(Clone, Copy, Debug)]
pub struct Mint {
    pub writer: Writer,
    pub clock: u64,
}

impl Mint {
    #[must_use]
    pub const fn new(writer: Writer, clock: u64) -> Self {
        Self { writer, clock }
    }

    /// The first of `count` ids, the walk moved past them.
    pub fn take(&mut self, count: u32) -> Id {
        let first = Id {
            writer: self.writer,
            clock: self.clock,
        };
        self.clock += u64::from(count);
        first
    }
}

impl Mint {
    /// The write law's changes (`Diff`) name the items their own places mint in a walk that
    /// skips moves; a record mints in this one walk, a key for every move too. Each id the
    /// changes mint is renumbered to it, wherever they name it.
    pub fn renumber(changes: &mut [crate::op::Edit], writer: Writer, clock: u64) {
        use crate::op::{Change, Step};
        let mut ids: std::collections::HashMap<Id, Id> = std::collections::HashMap::new();
        let (mut old, mut new) = (clock, clock);
        for edit in changes.iter() {
            let count = match &edit.change {
                Change::Insert { text, .. } => text.chars().count() as u64,
                Change::Place { values, .. } => values.len() as u64,
                Change::Move { .. } => {
                    new += 1;
                    continue;
                }
                _ => continue,
            };
            if old != new {
                for offset in 0..count {
                    ids.insert(
                        Id {
                            writer,
                            clock: old + offset,
                        },
                        Id {
                            writer,
                            clock: new + offset,
                        },
                    );
                }
            }
            old += count;
            new += count;
        }
        if ids.is_empty() {
            return;
        }
        let rename = |id: &mut Id| {
            if let Some(to) = ids.get(id) {
                *id = *to;
            }
        };
        for edit in changes {
            for step in &mut edit.path {
                if let Step::Item(id) = step {
                    rename(id);
                }
            }
            match &mut edit.change {
                Change::Place { parent, .. } => parent.iter_mut().for_each(rename),
                Change::Retract { parent, id, .. } => {
                    parent.iter_mut().for_each(rename);
                    rename(id);
                }
                Change::Move { from, to, id, .. } => {
                    from.iter_mut().for_each(rename);
                    to.iter_mut().for_each(rename);
                    rename(id);
                }
                _ => {}
            }
        }
    }
}
