use std::sync::Arc;

use super::{
    text::ScalarKey, text_order::TextOrderPosition, text_scalars::MarkedScalars,
    MaterializedTextScalar, MaterializedTextSpan, TextSegment, TextState,
};

pub struct TextCursor<'a> {
    pub(super) state: &'a TextState,
    pub(super) source: TextCursorSource<'a>,
}

pub(super) enum TextCursorSource<'a> {
    Runs {
        position: TextOrderPosition<'a>,
        current: Option<TextSegment>,
        offset: u16,
    },
    Marked {
        scalars: MarkedScalars<'a>,
        pending: Option<MaterializedTextScalar>,
    },
}

impl Iterator for TextCursor<'_> {
    type Item = MaterializedTextSpan;

    fn next(&mut self) -> Option<Self::Item> {
        match &mut self.source {
            TextCursorSource::Marked { scalars, pending } => {
                let first = match pending.take() {
                    Some(first) => first,
                    None => scalars.next()?,
                };
                let mut text = String::new();
                text.push(first.value);
                for (length, scalar) in (1_u32..).zip(scalars.by_ref()) {
                    let contiguous = first.production_scalar_id.as_ref().is_some_and(|first_id| {
                        scalar.production_scalar_id.as_ref().is_some_and(|next_id| {
                            first_id.operation_id == next_id.operation_id
                                && u32::from(first_id.scalar_offset) + length
                                    == u32::from(next_id.scalar_offset)
                        })
                    });
                    if !contiguous || first.marks != scalar.marks {
                        *pending = Some(scalar);
                        break;
                    }
                    text.push(scalar.value);
                }
                Some(MaterializedTextSpan {
                    scalar_id: Arc::from(first.scalar_id.as_str()),
                    production_scalar_id: first.production_scalar_id,
                    text,
                    marks: first.marks,
                })
            }
            TextCursorSource::Runs {
                position,
                current,
                offset,
            } => loop {
                let Some(segment) = current else {
                    let segment = self.state.order_next(position)?.clone();
                    *offset = segment.first;
                    *current = Some(segment);
                    continue;
                };
                if *offset > segment.last {
                    *current = None;
                    continue;
                }
                if !self.state.insert_visible(&segment.insert) {
                    *current = None;
                    continue;
                }
                if self.state.retractions_empty() {
                    let count = usize::from(segment.last - *offset) + 1;
                    if position.skip >= count {
                        position.skip -= count;
                        *current = None;
                        continue;
                    }
                    let first =
                        *offset + u16::try_from(position.skip).expect("skip fits scalar offset");
                    let insert = Arc::clone(&segment.insert);
                    let last = segment.last;
                    position.skip = 0;
                    *current = None;
                    return Some(self.state.materialized_span(&insert, first, last));
                }
                while *offset <= segment.last {
                    let key = ScalarKey {
                        insert: Arc::clone(&segment.insert),
                        offset: *offset,
                    };
                    *offset += 1;
                    if !self.state.shown(&key) {
                        continue;
                    }
                    if position.skip > 0 {
                        position.skip -= 1;
                        continue;
                    }
                    let first = key.offset;
                    let mut last = first;
                    while *offset <= segment.last {
                        let next = ScalarKey {
                            insert: Arc::clone(&segment.insert),
                            offset: *offset,
                        };
                        if !self.state.shown(&next) {
                            break;
                        }
                        last = *offset;
                        *offset += 1;
                    }
                    return Some(self.state.materialized_span(&segment.insert, first, last));
                }
                *current = None;
            },
        }
    }
}
