#![allow(
    dead_code,
    reason = "shared by a test binary and the bench binary, each using a subset"
)]

use merge::engine::Work as Spent;
use merge::protocol::Address;
use merge::protocol::{CanonicalValue, ContainerKind, Group, MarkBoundaryAffinity};
use merge::testkit::TextState;
use merge::ScalarId;

use crate::replica::{affinity, insert, Replica};

/// A root text one author writes group by group.
pub(crate) struct Doc {
    pub(crate) writer: Replica,
    pub(crate) groups: Vec<Group>,
}

impl Doc {
    pub(crate) fn new() -> Self {
        Self {
            writer: Replica::new(0xaa, ContainerKind::Text),
            groups: Vec::new(),
        }
    }

    /// Insert `text` after `after`, or at the start, in a group of its own: its scalars.
    pub(crate) fn insert(&mut self, after: Option<&ScalarId>, text: &str) -> Vec<ScalarId> {
        let (group, inserted) = self
            .writer
            .write(|author| insert(author, None, after, text));
        self.groups.push(group);
        inserted.scalars
    }

    pub(crate) fn mark(&mut self, scalars: &[ScalarId], key: &str, end: MarkBoundaryAffinity) {
        let value = CanonicalValue::Integer {
            value: self.groups.len().to_string(),
        };
        let (group, ()) = self.writer.write(|author| {
            author
                .text_mark_assign(None, scalars, key, value, affinity(end))
                .expect("a mark");
        });
        self.groups.push(group);
    }

    /// Retract one run of scalars no visible scalar interrupts.
    pub(crate) fn retract(&mut self, scalars: &[ScalarId]) {
        let (group, ()) = self.writer.write(|author| {
            author.text_retract(None, scalars).expect("a retraction");
        });
        self.groups.push(group);
    }

    pub(crate) fn state(&self) -> &TextState {
        let Some(state) = self.writer.engine.text_state(Address::Root) else {
            panic!("text state");
        };
        state
    }
}

/// `A`, `B`, then `size` scalars between them in insertions of `run` scalars; `marks` marks over
/// `A` and `B` written before the interior, so every interior scalar is covered by each of them,
/// on four keys so each key's winner is contested. Returns the document and its interior scalars.
pub(crate) fn covered(size: usize, run: usize, marks: usize) -> (Doc, Vec<ScalarId>) {
    let mut doc = Doc::new();
    let ends = doc.insert(None, "AB");
    for mark in 0..marks {
        doc.mark(
            &ends,
            &format!("k{}", mark % 4),
            MarkBoundaryAffinity::Fixed,
        );
    }
    let mut after = ends[0];
    let mut interior = Vec::with_capacity(size);
    let mut left = size;
    while left > 0 {
        let length = left.min(run);
        let inserted = doc.insert(Some(&after), &"x".repeat(length));
        after = inserted[length - 1];
        interior.extend(inserted);
        left -= length;
    }
    (doc, interior)
}

/// The work one page of `take` marked scalars from `start` spends, with the page.
pub(crate) fn page(
    state: &TextState,
    start: usize,
    take: usize,
) -> (Spent, Vec<merge::engine::MaterializedTextScalar>) {
    state.work().take();
    let scalars = state.marked(start).take(take).collect::<Vec<_>>();
    (state.work().take(), scalars)
}
