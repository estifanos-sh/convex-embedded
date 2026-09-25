use super::{
    text_mark_tree::{After, Point},
    Priority, TextState,
};

/// The marks covering the rank a read has reached, advanced one rank at a time: the windows
/// covering its first scalar found once in the mark tree, then each later window met as the read
/// reaches its start, so a page touches the windows over it and none elsewhere. Its generation
/// changes exactly when the covering set does, so a winner derived under one generation holds for
/// every scalar of the same source until the next.
pub(super) struct MarkSweep<'a> {
    upcoming: After<'a>,
    /// The next window to open: the rank it starts at, its mark and its end.
    next: Option<(usize, &'a Priority, &'a Point)>,
    /// The open windows, each with the rank it closes at.
    active: Vec<(usize, &'a Priority)>,
    /// The least rank an open window closes at.
    closes: usize,
    pub(super) generation: usize,
    /// Tree nodes and windows visited since the last read of this counter.
    #[cfg(any(test, feature = "testkit"))]
    pub(super) examined: usize,
}

impl<'a> MarkSweep<'a> {
    /// The sweep standing at `rank`: every window covering the scalar there.
    pub(super) fn new(state: &'a TextState, rank: usize) -> Self {
        let at = state
            .scalar_key(rank)
            .map_or(Point::Last, |key| Point::At(key, 0));
        let (covering, visited) = state.mark_tree().covering(&at, state.order());
        let active = covering
            .into_iter()
            .filter_map(|(mark, end)| {
                let closes = state.through(end)?;
                (closes > rank).then_some((closes, mark))
            })
            .collect::<Vec<_>>();
        let mut sweep = Self {
            upcoming: state.mark_tree().after(&at, state.order()),
            next: None,
            closes: active
                .iter()
                .map(|(closes, _)| *closes)
                .min()
                .unwrap_or(usize::MAX),
            active,
            generation: 0,
            #[cfg(any(test, feature = "testkit"))]
            examined: visited,
        };
        #[cfg(not(any(test, feature = "testkit")))]
        let _ = visited;
        sweep.next = sweep.upcoming(state);
        sweep
    }

    fn upcoming(&mut self, state: &TextState) -> Option<(usize, &'a Priority, &'a Point)> {
        for (mark, start, end) in self.upcoming.by_ref() {
            #[cfg(any(test, feature = "testkit"))]
            {
                self.examined += 1;
            }
            if let Some(opens) = state.below(start) {
                return Some((opens, mark, end));
            }
        }
        None
    }

    /// Stand at `rank`, which must not be below the rank the sweep last stood at.
    pub(super) fn advance(&mut self, state: &TextState, rank: usize) {
        while let Some((opens, mark, end)) = self.next {
            if opens > rank {
                break;
            }
            if let Some(closes) = state.through(end).filter(|closes| *closes > rank) {
                self.active.push((closes, mark));
                self.closes = self.closes.min(closes);
                self.generation += 1;
            }
            self.next = self.upcoming(state);
        }
        if self.closes <= rank {
            let open = self.active.len();
            self.active.retain(|(closes, _)| *closes > rank);
            #[cfg(any(test, feature = "testkit"))]
            {
                self.examined += open;
            }
            if self.active.len() != open {
                self.generation += 1;
            }
            self.closes = self
                .active
                .iter()
                .map(|(closes, _)| *closes)
                .min()
                .unwrap_or(usize::MAX);
        }
    }

    pub(super) fn covering(&self) -> impl Iterator<Item = &'a Priority> + '_ {
        self.active.iter().map(|(_, mark)| *mark)
    }
}
