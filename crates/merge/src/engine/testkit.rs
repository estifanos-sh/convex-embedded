use std::sync::atomic::Ordering;

pub use super::clock_tree::ClockTree;
pub use super::context::{ContextClock, Work as ClosureWork};
pub use super::text::TextState;
pub use super::tree::{CycleWork, TreeState};
pub use super::{Closure, GroupRecord, OpRef};
use super::{Engine, KindState};

impl Engine {
    /// Children container activation has examined: the work the activation gate bounds.
    #[must_use]
    pub fn activations(&self) -> usize {
        self.activation_visits.load(Ordering::Relaxed)
    }

    /// The rendered state of text container `id`.
    #[must_use]
    pub fn text_state(&self, id: &str) -> Option<&TextState> {
        match &self.slots.get(id)?.out {
            KindState::Text(state) => Some(state),
            _ => None,
        }
    }

    /// The rendered state of every tree container.
    pub fn tree_states(&self) -> impl Iterator<Item = &TreeState> {
        self.slots.values().filter_map(|slot| match &slot.out {
            KindState::Tree(state) => Some(&**state),
            _ => None,
        })
    }
}
