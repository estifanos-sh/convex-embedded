use super::{
    text_keys::VisibleKeys,
    text_mark_index::{MarkIndex, Winners},
    text_marks::MarkSweep,
    MaterializedTextMark, MaterializedTextScalar,
};

/// The visible scalars from one rank onward with their marks, each mark window opened as the
/// read reaches it. The winners are derived once, and again only on the keys a window opens or
/// closes on, so a page of k scalars costs k scalars and the windows over it times a logarithm.
pub struct MarkedScalars<'a> {
    pub(super) keys: VisibleKeys<'a>,
    pub(super) sweep: MarkSweep<'a>,
    pub(super) rank: usize,
    pub(super) winners: Option<Held<'a>>,
}

/// The winners last derived, and their rendering.
pub(super) struct Held<'a> {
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
        if let Some(held) = self.winners.as_mut() {
            if self.sweep.update(&mut held.winners) {
                held.marks = MarkIndex::render(&held.winners);
            }
        } else {
            let winners = self.sweep.winners();
            self.winners = Some(Held {
                marks: MarkIndex::render(&winners),
                winners,
            });
        }
        let held = self.winners.as_ref()?;
        let marks = state
            .named(&key, &held.winners)
            .unwrap_or_else(|| held.marks.clone());
        Some(state.materialized_marked(&key, marks))
    }
}
