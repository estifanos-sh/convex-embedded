use std::sync::Arc;

use super::{text::ScalarKey, text_order::TextOrderPosition, TextSegment, TextState};

/// The visible scalars from one visible rank onward, read off the order's chunks: every weighted
/// segment is wholly shown, so a page walks only the scalars it renders and hidden segments are
/// skipped by their weights.
pub(super) struct VisibleKeys<'a> {
    pub(super) state: &'a TextState,
    pub(super) position: TextOrderPosition<'a>,
    pub(super) current: Option<(&'a TextSegment, u16)>,
}

impl Iterator for VisibleKeys<'_> {
    type Item = ScalarKey;

    fn next(&mut self) -> Option<ScalarKey> {
        let (segment, offset) = if let Some(current) = self.current.take() {
            current
        } else {
            let segment = self.state.order_next(&mut self.position)?;
            let skip = u16::try_from(std::mem::take(&mut self.position.skip)).ok()?;
            (segment, segment.first + skip)
        };
        if offset < segment.last {
            self.current = Some((segment, offset + 1));
        }
        #[cfg(any(test, feature = "testkit"))]
        self.state.work().visit(1);
        Some(ScalarKey {
            insert: Arc::clone(&segment.insert),
            offset,
        })
    }
}
