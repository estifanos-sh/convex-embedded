use imbl::OrdMap as PersistentOrdMap;

use crate::{
    protocol::{ContainerKind, Group, Operation as ProtocolOperation},
    AuthorSource,
};

/// Every container ever created and, for the ordered kinds, every placement ever authored in
/// them — retracted ones included, since a later group may still anchor on them. An
/// element or node is named by the placement that last placed it, which is what a reader hands
/// out as its position.
#[derive(Clone)]
pub struct AuthorHistory {
    kinds: PersistentOrdMap<String, ContainerKind>,
    sequences: PersistentOrdMap<String, crate::AuthorSequence>,
    scalars: PersistentOrdMap<String, crate::AuthorText>,
    trees: PersistentOrdMap<String, crate::AuthorTree>,
}

impl AuthorHistory {
    pub fn from_groups<'a>(groups: impl IntoIterator<Item = &'a Group>) -> Self {
        let mut history = Self {
            kinds: PersistentOrdMap::new(),
            sequences: PersistentOrdMap::new(),
            scalars: PersistentOrdMap::new(),
            trees: PersistentOrdMap::new(),
        };
        for group in groups {
            for operation in &group.operations {
                history.record(operation);
            }
        }
        history
    }

    pub fn record(&mut self, operation: &ProtocolOperation) {
        let position = |id: &Option<String>| id.as_deref().and_then(crate::raw_position);
        match operation {
            ProtocolOperation::ContainerCreate { id, kind, .. } => {
                self.kinds.insert(id.clone(), *kind);
            }
            ProtocolOperation::SequenceInsert {
                id,
                container_id,
                element_id,
                after_position_id,
                ..
            }
            | ProtocolOperation::SequenceMove {
                id,
                container_id,
                element_id,
                after_position_id,
                ..
            } => {
                let (Some(placement), Some(element)) =
                    (crate::raw_position(id), crate::raw_position(element_id))
                else {
                    return;
                };
                self.sequences
                    .entry(container_id.clone())
                    .or_default()
                    .place(position(after_position_id).as_ref(), placement, element);
            }
            ProtocolOperation::TextInsert {
                id,
                container_id,
                after_scalar_id,
                text,
            } => {
                let Some(operation) = crate::raw_position(id) else {
                    return;
                };
                let inserted = text
                    .chars()
                    .enumerate()
                    .filter_map(|(offset, _)| crate::author::raw_scalar_at(&operation, offset));
                self.scalars
                    .entry(container_id.clone())
                    .or_default()
                    .insert(
                        after_scalar_id
                            .as_deref()
                            .and_then(crate::author::raw_scalar)
                            .as_ref(),
                        inserted,
                    );
            }
            ProtocolOperation::TextRetract {
                container_id,
                scalar_ids,
                ..
            } => {
                self.scalars
                    .entry(container_id.clone())
                    .or_default()
                    .retract(
                        scalar_ids
                            .iter()
                            .filter_map(|scalar| crate::author::raw_scalar(scalar)),
                    );
            }
            ProtocolOperation::TreeInsert {
                id,
                container_id,
                node_id,
                parent_node_id,
                after_position_id,
                ..
            }
            | ProtocolOperation::TreeMove {
                id,
                container_id,
                node_id,
                parent_node_id,
                after_position_id,
                ..
            } => {
                let (Some(placement), Some(node)) =
                    (crate::raw_position(id), crate::raw_position(node_id))
                else {
                    return;
                };
                self.trees.entry(container_id.clone()).or_default().place(
                    position(parent_node_id),
                    position(after_position_id).as_ref(),
                    placement,
                    node,
                );
            }
            _ => {}
        }
    }
}

impl AuthorSource for AuthorHistory {
    fn container_kind(&self, container: &str) -> Option<ContainerKind> {
        self.kinds.get(container).copied()
    }

    fn scalars(&self, container: &str) -> Option<crate::AuthorText> {
        self.scalars.get(container).cloned()
    }

    fn sequence(&self, container: &str) -> Option<crate::AuthorSequence> {
        self.sequences.get(container).cloned()
    }

    fn tree(&self, container: &str) -> Option<crate::AuthorTree> {
        self.trees.get(container).cloned()
    }
}
