use std::sync::Arc;

use super::{
    text_keys::VisibleKeys,
    text_mark_index::{MarkIndex, Winners},
    text_marks::{MarkPlan, MarkSweep},
    MaterializedTextMark, MaterializedTextScalar,
};

/// The visible scalars from one rank onward with their marks, each mark window opened as the
/// read reaches it. The causal winners are derived once per source insertion and covering set, so
/// a page of k scalars costs k scalars, the events inside it, and the covering marks once per
/// source run it crosses.
pub struct MarkedScalars<'a> {
    pub(super) keys: VisibleKeys<'a>,
    pub(super) plan: Arc<MarkPlan>,
    pub(super) sweep: MarkSweep,
    pub(super) rank: usize,
    pub(super) winners: Option<Held<'a>>,
}

/// The winners last derived, and the source and covering generation they hold for.
pub(super) struct Held<'a> {
    insert: Arc<str>,
    generation: usize,
    winners: Winners<'a>,
    marks: Vec<MaterializedTextMark>,
}

impl Iterator for MarkedScalars<'_> {
    type Item = MaterializedTextScalar;

    fn next(&mut self) -> Option<MaterializedTextScalar> {
        let key = self.keys.next()?;
        let state = self.keys.state;
        self.sweep.advance(&self.plan, self.rank);
        self.rank += 1;
        #[cfg(any(test, feature = "testkit"))]
        state
            .work()
            .schedule(std::mem::take(&mut self.sweep.examined));
        let derive = self.winners.as_ref().is_none_or(|held| {
            held.insert != key.insert || held.generation != self.sweep.generation
        });
        if derive {
            let winners = state.covering(&key, self.sweep.covering(&self.plan));
            self.winners = Some(Held {
                insert: Arc::clone(&key.insert),
                generation: self.sweep.generation,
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
