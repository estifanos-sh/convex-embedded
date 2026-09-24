use std::sync::Arc;

use super::{
    text_order::TextOrderPosition, text_scalars::MarkedScalars, MaterializedTextScalar,
    MaterializedTextSpan, TextSegment, TextState,
};

pub struct TextCursor<'a> {
    pub(super) state: &'a TextState,
    pub(super) source: TextCursorSource<'a>,
}

pub(super) enum TextCursorSource<'a> {
    Runs {
        position: TextOrderPosition<'a>,
        pending: Option<&'a TextSegment>,
    },
    Marked {
        scalars: Box<MarkedScalars<'a>>,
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
            TextCursorSource::Runs { position, pending } => {
                let segment = match pending.take() {
                    Some(segment) => segment,
                    None => self.state.order_next(position)?,
                };
                let first =
                    segment.first + u16::try_from(std::mem::take(&mut position.skip)).ok()?;
                let mut last = segment.last;
                while let Some(next) = self.state.order_next(position) {
                    if next.insert != segment.insert || u32::from(last) + 1 != u32::from(next.first)
                    {
                        *pending = Some(next);
                        break;
                    }
                    last = next.last;
                }
                Some(self.state.materialized_span(&segment.insert, first, last))
            }
        }
    }
}
