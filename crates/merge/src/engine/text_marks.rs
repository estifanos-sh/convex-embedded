use super::Priority;

/// One mark's frozen window resolved to the visible ranks `[start, end)` it covers now.
#[derive(Clone)]
pub(super) struct MarkSpan {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) priority: Priority,
}

/// Every mark's window as visible ranks, ordered by start, so a read from one rank opens exactly
/// the marks that cover it and meets the rest as it reaches their starts.
#[derive(Default)]
pub(super) struct MarkPlan {
    pub(super) spans: Vec<MarkSpan>,
}

/// The marks covering the rank a read has reached, advanced one rank at a time.
pub(super) struct MarkSweep {
    next: usize,
    active: Vec<usize>,
}

impl MarkSweep {
    /// The sweep standing at `rank`: every span that opened at or before it and has not closed.
    pub(super) fn new(plan: &MarkPlan, rank: usize) -> Self {
        let next = plan.spans.partition_point(|span| span.start <= rank);
        let active = (0..next)
            .filter(|index| plan.spans[*index].end > rank)
            .collect();
        Self { next, active }
    }

    /// The spans covering `rank`, which must not be below the rank the sweep last stood at.
    pub(super) fn at<'a>(&mut self, plan: &'a MarkPlan, rank: usize) -> Vec<&'a MarkSpan> {
        while let Some(span) = plan.spans.get(self.next) {
            if span.start > rank {
                break;
            }
            if span.end > rank {
                self.active.push(self.next);
            }
            self.next += 1;
        }
        self.active.retain(|index| plan.spans[*index].end > rank);
        self.active
            .iter()
            .map(|index| &plan.spans[*index])
            .collect()
    }
}
