use super::{
    text_keys::VisibleKeys,
    text_mark_index::{MarkIndex, Winners},
    text_marks::MarkSweep,
    MaterializedTextMark, MaterializedTextScalar,
};

/// The visible scalars from one rank onward with their marks, each mark window opened as the
/// read reaches it. The causal winners are derived once per source insertion, and again only on
/// the keys a window opens or closes on, so a page of k scalars costs k scalars, the windows over
/// it times a logarithm, and the covering keys once per source run it crosses.
pub struct MarkedScalars<'a> {
    pub(super) keys: VisibleKeys<'a>,
    pub(super) sweep: MarkSweep<'a>,
    pub(super) rank: usize,
    pub(super) winners: Option<Held<'a>>,
}

/// The winners last derived, and the source they hold for.
pub(super) struct Held<'a> {
    insert: crate::OperationId,
    winners: Winners<'a>,
    marks: Vec<MaterializedTextMark>,
}

impl Iterator for MarkedScalars<'_> {
    type Item = MaterializedTextScalar;

    fn next(&mut self) -> Option<MaterializedTextScalar> {
        let key = self.keys.next()?;
        let state = self.keys.state;
        self.sweep.advance(state, self.rank);
        self.rank += 1;
        let source = state.source(&key);
        match self.winners.as_mut() {
            Some(held) if held.insert == key.insert => {
                if self.sweep.update(&mut held.winners, source) {
                    held.marks = MarkIndex::render(&held.winners);
                }
            }
            _ => {
                let winners = self.sweep.winners(source);
                self.winners = Some(Held {
                    insert: key.insert,
                    marks: MarkIndex::render(&winners),
                    winners,
                });
            }
        }
        let held = self.winners.as_ref()?;
        let marks = state
            .named(&key, &held.winners)
            .unwrap_or_else(|| held.marks.clone());
        Some(state.materialized_marked(&key, marks))
    }
}
