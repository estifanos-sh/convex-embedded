use std::collections::HashMap;

/// The groups an update carries after the one being delivered: a context naming one of them is a
/// cycle. Held as each group id's last position in the update beside the delivered group's own,
/// so judging every frame of an update reads one index rather than building a set per frame.
#[derive(Clone, Copy, Default)]
pub struct Later<'a> {
    positions: Option<&'a HashMap<String, usize>>,
    at: usize,
}

impl<'a> Later<'a> {
    /// The groups after position `at` of an update whose group ids sit at `positions`.
    #[must_use]
    pub fn new(positions: &'a HashMap<String, usize>, at: usize) -> Self {
        Self {
            positions: Some(positions),
            at,
        }
    }

    pub(crate) fn contains(&self, id: &str) -> bool {
        self.positions
            .and_then(|positions| positions.get(id))
            .is_some_and(|position| *position > self.at)
    }
}
