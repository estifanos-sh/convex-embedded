use std::sync::Arc;

use super::{
    text_keys::VisibleKeys,
    text_marks::{MarkPlan, MarkSweep},
    MaterializedTextScalar,
};

/// The visible scalars from one rank onward with their marks, each mark window opened as the
/// read reaches it: a page of k scalars costs k scalars and the marks that cover them.
pub struct MarkedScalars<'a> {
    pub(super) keys: VisibleKeys<'a>,
    pub(super) plan: Arc<MarkPlan>,
    pub(super) sweep: MarkSweep,
    pub(super) rank: usize,
}

impl Iterator for MarkedScalars<'_> {
    type Item = MaterializedTextScalar;

    fn next(&mut self) -> Option<MaterializedTextScalar> {
        let key = self.keys.next()?;
        let covering = self.sweep.at(&self.plan, self.rank);
        self.rank += 1;
        Some(self.keys.state.materialized_marked(&key, &covering))
    }
}
