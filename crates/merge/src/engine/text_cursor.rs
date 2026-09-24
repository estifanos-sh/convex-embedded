use std::sync::Arc;

use super::{
    text::ScalarKey, text_order::TextOrderPosition, MaterializedTextScalar, MaterializedTextSpan,
    TextSegment, TextState,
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
    Rendered {
        scalars: Arc<Vec<MaterializedTextScalar>>,
        offset: usize,
    },
}

impl Iterator for TextCursor<'_> {
    type Item = MaterializedTextSpan;

    fn next(&mut self) -> Option<Self::Item> {
        match &mut self.source {
            TextCursorSource::Rendered { scalars, offset } => {
                let first = scalars.get(*offset)?;
                let mut text = String::new();
                text.push(first.value);
                let mut end = *offset + 1;
                while let Some(next) = scalars.get(end) {
                    let contiguous = first.production_scalar_id.as_ref().is_some_and(|first_id| {
                        next.production_scalar_id.as_ref().is_some_and(|next_id| {
                            first_id.operation_id == next_id.operation_id
                                && u32::from(first_id.scalar_offset)
                                    + u32::try_from(end - *offset).expect("span length fits")
                                    == u32::from(next_id.scalar_offset)
                        })
                    });
                    if !contiguous || first.marks != next.marks {
                        break;
                    }
                    text.push(next.value);
                    end += 1;
                }
                *offset = end;
                Some(MaterializedTextSpan {
                    scalar_id: Arc::from(first.scalar_id.as_str()),
                    production_scalar_id: first.production_scalar_id,
                    text,
                    marks: first.marks.clone(),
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
