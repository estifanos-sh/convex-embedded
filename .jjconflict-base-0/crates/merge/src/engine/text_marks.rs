use super::Priority;

/// One mark's frozen window resolved to the visible ranks `[start, end)` it covers now.
#[derive(Clone)]
pub(super) struct MarkSpan {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) priority: Priority,
}

/// Every mark's window as visible ranks, as page events: spans ordered by start, and the same
/// spans ordered by end, so a read from one rank opens exactly the marks that cover it and meets
/// the rest as it reaches their starts and ends.
#[derive(Default)]
pub(super) struct MarkPlan {
    spans: Vec<MarkSpan>,
    ends: Vec<usize>,
}

impl MarkPlan {
    pub(super) fn new(mut spans: Vec<MarkSpan>) -> Self {
        spans.sort_by_key(|span| span.start);
        let mut ends = (0..spans.len()).collect::<Vec<_>>();
        ends.sort_by_key(|index| spans[*index].end);
        Self { spans, ends }
    }
}

/// The marks covering the rank a read has reached, advanced one rank at a time. Its generation
/// changes exactly when the covering set does, so a winner derived under one generation holds for
/// every scalar of the same source until the next.
pub(super) struct MarkSweep {
    opened: usize,
    closed: usize,
    active: Vec<usize>,
    pub(super) generation: usize,
    /// Plan entries opened, closed or searched since the last read of this counter.
    #[cfg(any(test, feature = "testkit"))]
    pub(super) examined: usize,
}

impl MarkSweep {
    /// The sweep standing at `rank`: every span that opened at or before it and has not closed.
    pub(super) fn new(plan: &MarkPlan, rank: usize) -> Self {
        let opened = plan.spans.partition_point(|span| span.start <= rank);
        let closed = plan
            .ends
            .partition_point(|index| plan.spans[*index].end <= rank);
        let active = (0..opened)
            .filter(|index| plan.spans[*index].end > rank)
            .collect();
        Self {
            opened,
            closed,
            active,
            generation: 0,
            #[cfg(any(test, feature = "testkit"))]
            examined: opened,
        }
    }

    /// Stand at `rank`, which must not be below the rank the sweep last stood at.
    pub(super) fn advance(&mut self, plan: &MarkPlan, rank: usize) {
        while let Some(span) = plan.spans.get(self.opened) {
            if span.start > rank {
                break;
            }
            if span.end > rank {
                self.active.push(self.opened);
                self.generation += 1;
            }
            self.opened += 1;
            #[cfg(any(test, feature = "testkit"))]
            {
                self.examined += 1;
            }
        }
        while let Some(index) = plan.ends.get(self.closed) {
            if plan.spans[*index].end > rank {
                break;
            }
            if let Some(at) = self.active.iter().position(|active| active == index) {
                self.active.swap_remove(at);
                self.generation += 1;
            }
            self.closed += 1;
            #[cfg(any(test, feature = "testkit"))]
            {
                self.examined += 1;
            }
        }
    }

    pub(super) fn covering<'a>(&'a self, plan: &'a MarkPlan) -> impl Iterator<Item = &'a MarkSpan> {
        self.active.iter().map(|index| &plan.spans[*index])
    }
}
