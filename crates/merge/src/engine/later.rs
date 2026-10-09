use crate::hash::HashMap;

/// The groups an update carries after the one being delivered: a context naming one of them is a
/// cycle. Held as each group id's last position in the update beside the delivered group's own,
/// so judging every frame of an update reads one index rather than building a set per frame.
#[derive(Clone, Copy, Default)]
pub struct Later<'a> {
    positions: Option<&'a HashMap<crate::GroupId, usize>>,
    at: usize,
}

impl<'a> Later<'a> {
    /// The groups after position `at` of an update whose group ids sit at `positions`.
    #[must_use]
    pub fn new(positions: &'a HashMap<crate::GroupId, usize>, at: usize) -> Self {
        Self {
            positions: Some(positions),
            at,
        }
    }

    pub(crate) fn contains(&self, actor: &[u8; 16], counter: u64) -> bool {
        self.positions
            .zip(crate::GroupId::of(*actor, counter))
            .and_then(|(positions, id)| positions.get(&id))
            .is_some_and(|position| *position > self.at)
    }
}
