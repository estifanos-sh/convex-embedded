use std::collections::BTreeSet;
use std::sync::atomic::Ordering;

use serde::Deserialize;
use serde_json::{json, Value};

pub use super::clock_tree::ClockTree;
pub use super::context::{ContextClock, Work as ClosureWork};
pub use super::text::TextState;
pub use super::tree::{CycleWork, TreeState};
pub use super::{Closure, GroupRecord, OpRef};
use super::{Engine, KindState, MaterializedPositionAnchor, Operation, SlotName};
use crate::token::{PositionAffinity, PositionKind};

impl Engine {
    /// The causal-context work this engine has spent resolving witnesses.
    #[must_use]
    pub fn closure_work(&self) -> ClosureWork {
        self.context.work()
    }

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

/// One slot a conflict listing names: a cell's own, a map key or an element's or node's
/// placements, or one text scalar's marks on a key; each with its container.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum ListedSlot {
    Cell(String),
    Key(String, String),
    Mark(String, String, String),
}

impl ListedSlot {
    #[must_use]
    pub fn container(&self) -> &str {
        match self {
            Self::Cell(container) | Self::Key(container, _) | Self::Mark(container, _, _) => {
                container
            }
        }
    }

    #[must_use]
    pub fn name(&self) -> SlotName<'_> {
        match self {
            Self::Cell(_) => SlotName::Cell,
            Self::Key(_, key) => SlotName::Key(key),
            Self::Mark(_, scalar, key) => SlotName::Mark { scalar, key },
        }
    }

    /// The scalar a mark slot is read on.
    #[must_use]
    pub fn scalar(&self) -> Option<&str> {
        match self {
            Self::Mark(_, scalar, _) => Some(scalar),
            _ => None,
        }
    }
}

impl Engine {
    /// Every slot an applied operation names, and every rendered scalar of a text on every mark
    /// key the field names, in order.
    #[must_use]
    pub fn listed_slots(&self) -> Vec<ListedSlot> {
        let mut named = BTreeSet::new();
        let mut marks = BTreeSet::new();
        for operation in self.reachable.values().flat_map(|group| &group.operations) {
            match operation {
                Operation::CellAssign { container_id, .. } => {
                    named.insert(ListedSlot::Cell(container_id.clone()));
                }
                Operation::MapAssign {
                    container_id, key, ..
                }
                | Operation::SequenceInsert {
                    container_id,
                    element_id: key,
                    ..
                }
                | Operation::SequenceMove {
                    container_id,
                    element_id: key,
                    ..
                }
                | Operation::TreeInsert {
                    container_id,
                    node_id: key,
                    ..
                }
                | Operation::TreeMove {
                    container_id,
                    node_id: key,
                    ..
                } => {
                    named.insert(ListedSlot::Key(container_id.clone(), key.clone()));
                }
                Operation::TextMarkAssign { key, .. } | Operation::TextMarkRetract { key, .. } => {
                    marks.insert(key.clone());
                }
                _ => {}
            }
        }
        let texts = self
            .slots
            .iter()
            .filter(|(_, slot)| matches!(slot.out, KindState::Text(_)))
            .map(|(id, _)| id.clone());
        for text in texts {
            let scalars = self.materialized().text(&text);
            for scalar in scalars.iter().flat_map(|scalars| scalars.iter()) {
                for key in &marks {
                    named.insert(ListedSlot::Mark(
                        text.clone(),
                        scalar.scalar_id.clone(),
                        key.clone(),
                    ));
                }
            }
        }
        named.into_iter().collect()
    }

    /// Every listed slot of an active container with its contributions, by descending priority,
    /// each as its identity and disposition, and its conflict by identity.
    #[must_use]
    pub fn listings(&self) -> Value {
        let materialized = self.materialized();
        let listed = self.listed_slots().into_iter().filter_map(|slot| {
            let (_, all) =
                materialized.contributions(slot.container(), slot.name(), false, 0, usize::MAX)?;
            let (_, maximal) =
                materialized.contributions(slot.container(), slot.name(), true, 0, usize::MAX)?;
            let (key, scalar) = match &slot {
                ListedSlot::Cell(_) => (None, None),
                ListedSlot::Key(_, key) => (Some(key), None),
                ListedSlot::Mark(_, scalar, key) => (Some(key), Some(scalar)),
            };
            Some(json!({
                "container": slot.container(),
                "key": key,
                "scalar": scalar,
                "entries": all
                    .iter()
                    .map(|entry| json!({
                        "operationId": entry.operation_id,
                        "disposition": entry.disposition.name(),
                    }))
                    .collect::<Vec<_>>(),
                "maximal": maximal
                    .iter()
                    .map(|entry| entry.operation_id.clone())
                    .collect::<Vec<_>>(),
            }))
        });
        Value::Array(listed.collect())
    }
}

/// One sequence or text container's rank reads, as the cross-engine parity asks them: pages of
/// `(offset, count)` and the index of each held anchor (a placement, or a scalar `op/offset`).
#[derive(Deserialize)]
pub struct RankQuery {
    pub container: String,
    pub text: bool,
    pub pages: Vec<(usize, usize)>,
    pub anchors: Vec<String>,
}

impl Engine {
    /// Each query answered as this engine reads it: the rendered length, each page (element ids
    /// for a sequence, `{ text, scalars }` for a text), and each anchor's index with right and
    /// left affinity, `null` for an anchor the order does not hold; `null` for a container that
    /// is not an active one of the asked kind.
    #[must_use]
    pub fn ranks(&self, queries: &[RankQuery]) -> Value {
        let materialized = self.materialized();
        let answer = |query: &RankQuery| -> Option<Value> {
            let container = query.container.as_str();
            let (length, pages) = if query.text {
                let length = materialized.text_length(container)?;
                let pages = query
                    .pages
                    .iter()
                    .map(|&(offset, count)| {
                        let scalars = materialized
                            .text_scalars(container, offset)
                            .into_iter()
                            .flatten()
                            .take(count)
                            .collect::<Vec<_>>();
                        json!({
                            "text": scalars.iter().map(|scalar| scalar.value).collect::<String>(),
                            "scalars": scalars
                                .iter()
                                .map(|scalar| scalar.scalar_id.as_str())
                                .collect::<Vec<_>>(),
                        })
                    })
                    .collect::<Vec<_>>();
                (length, pages)
            } else {
                let (length, _) = materialized.sequence_page(container, 0, 0)?;
                let pages = query
                    .pages
                    .iter()
                    .map(|&(offset, count)| {
                        let (_, page) = materialized
                            .sequence_page(container, offset, count)
                            .unwrap_or_default();
                        json!(page
                            .iter()
                            .map(|entry| entry.element_id.as_str())
                            .collect::<Vec<_>>())
                    })
                    .collect::<Vec<_>>();
                (length, pages)
            };
            let kind = if query.text {
                PositionKind::Text
            } else {
                PositionKind::Sequence
            };
            let anchor = |held| {
                if query.text {
                    MaterializedPositionAnchor::Scalar(held)
                } else {
                    MaterializedPositionAnchor::Position(held)
                }
            };
            let positions = query
                .anchors
                .iter()
                .map(|held| {
                    let index = |affinity| {
                        materialized
                            .position_index(container, None, kind, affinity, anchor(held))
                            .ok()
                            .flatten()
                    };
                    match (
                        index(PositionAffinity::Right),
                        index(PositionAffinity::Left),
                    ) {
                        (Some(right), Some(left)) => json!([right, left]),
                        _ => Value::Null,
                    }
                })
                .collect::<Vec<_>>();
            Some(json!({ "length": length, "pages": pages, "positions": positions }))
        };
        Value::Array(
            queries
                .iter()
                .map(|query| answer(query).unwrap_or(Value::Null))
                .collect(),
        )
    }
}
