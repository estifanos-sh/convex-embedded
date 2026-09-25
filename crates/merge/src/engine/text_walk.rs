use std::sync::Arc;

use super::{
    order::Chunk,
    text_order::{OrderEntry, TextOrder},
    TextSegment,
};

/// Segments walked from one scalar's toward the text's end or start, a chunk at a time.
pub(super) struct TextWalk<'a> {
    order: &'a TextOrder,
    chunk: Option<&'a Arc<Chunk<OrderEntry>>>,
    at: usize,
    forward: bool,
}

impl<'a> Iterator for TextWalk<'a> {
    type Item = &'a TextSegment;

    fn next(&mut self) -> Option<&'a TextSegment> {
        let chunk = self.chunk?;
        let segment = &chunk.entries.get(self.at)?.segment;
        #[cfg(any(test, feature = "testkit"))]
        self.order.work.visit(1);
        if self.forward && self.at + 1 < chunk.entries.len() {
            self.at += 1;
        } else if !self.forward && self.at > 0 {
            self.at -= 1;
        } else {
            let next = if self.forward {
                self.order.order.after(chunk.label)
            } else {
                self.order.order.before(chunk.label)
            };
            self.chunk = next;
            self.at = match next {
                Some(next) if !self.forward => next.entries.len().saturating_sub(1),
                _ => 0,
            };
        }
        Some(segment)
    }
}

impl<'a> TextWalk<'a> {
    pub(super) fn new(
        order: &'a TextOrder,
        chunk: Option<&'a Arc<Chunk<OrderEntry>>>,
        at: usize,
        forward: bool,
    ) -> Self {
        Self {
            order,
            chunk,
            at,
            forward,
        }
    }
}
