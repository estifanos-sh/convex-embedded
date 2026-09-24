use std::sync::Arc;

use super::{text::ScalarKey, text_order::TextOrderPosition, TextSegment, TextState};

/// The visible scalars from one visible rank onward, read off the order's chunks: a page walks
/// the segments it renders and the hidden segments between them are skipped by their weights.
pub(super) struct VisibleKeys<'a> {
    pub(super) state: &'a TextState,
    pub(super) position: TextOrderPosition<'a>,
    pub(super) current: Option<TextSegment>,
    pub(super) offset: u16,
    pub(super) start: usize,
    /// Scalars the walk examined, which a page must keep independent of the text around it.
    #[cfg(test)]
    pub(super) stepped: usize,
}

impl Iterator for VisibleKeys<'_> {
    type Item = ScalarKey;

    fn next(&mut self) -> Option<ScalarKey> {
        loop {
            let Some(segment) = &self.current else {
                let segment = self.state.order_next(&mut self.position)?.clone();
                self.offset = segment.first;
                self.current = Some(segment);
                continue;
            };
            if self.offset > segment.last || !self.state.insert_visible(&segment.insert) {
                self.current = None;
                continue;
            }
            // The first segment is entered part-way: seek the starting scalar by rank rather than
            // stepping over every scalar before it.
            if self.position.skip > 0 {
                let first = self.state.scalar_key(self.start)?;
                self.offset = first.offset + 1;
                self.position.skip = 0;
                return Some(first);
            }
            let key = ScalarKey {
                insert: Arc::clone(&segment.insert),
                offset: self.offset,
            };
            self.offset += 1;
            #[cfg(test)]
            {
                self.stepped += 1;
            }
            if !self.state.shown(&key) {
                continue;
            }
            if self.position.skip > 0 {
                self.position.skip -= 1;
                continue;
            }
            return Some(key);
        }
    }
}
