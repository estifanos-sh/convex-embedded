use imbl::OrdMap as PersistentOrdMap;

use crate::{
    identity::EncodedScalarId,
    protocol::{Address, ContainerKind, Group, Operation as ProtocolOperation},
    AuthorSource, OperationId, ScalarId,
};

/// Every container ever created and, for the ordered kinds, every placement ever authored in
/// them — retracted ones included, since a later group may still anchor on them. An
/// element or node is named by the placement that last placed it, which is what a reader hands
/// out as its position.
#[derive(Clone)]
pub struct AuthorHistory {
    kinds: PersistentOrdMap<OperationId, ContainerKind>,
    sequences: PersistentOrdMap<Address, crate::AuthorSequence>,
    scalars: PersistentOrdMap<Address, crate::AuthorText>,
    trees: PersistentOrdMap<Address, crate::AuthorTree>,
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
        let raw = |id: &OperationId| *id.as_bytes();
        let scalar = |id: &ScalarId| *EncodedScalarId::from_scalar_id(id).as_bytes();
        match operation {
            ProtocolOperation::ContainerCreate { id, kind, .. } => {
                self.kinds.insert(*id, *kind);
            }
            ProtocolOperation::SequenceInsert {
                id,
                container_id,
                after_position_id,
                ..
            }
            | ProtocolOperation::SequenceMove {
                id,
                container_id,
                after_position_id,
                ..
            } => {
                let Some(element) = operation.element() else {
                    return;
                };
                self.sequences.entry(*container_id).or_default().place(
                    after_position_id.as_ref().map(raw).as_ref(),
                    raw(id),
                    raw(&element),
                );
            }
            ProtocolOperation::TextInsert {
                id,
                container_id,
                after_scalar_id,
                text,
            } => {
                let inserted = (0..text.chars().count()).filter_map(|offset| {
                    Some(scalar(&ScalarId {
                        operation_id: *id,
                        scalar_offset: u16::try_from(offset).ok()?,
                    }))
                });
                self.scalars
                    .entry(*container_id)
                    .or_default()
                    .insert(after_scalar_id.as_ref().map(scalar).as_ref(), inserted);
            }
            ProtocolOperation::TextRetract {
                container_id,
                scalars,
                ..
            } => {
                self.scalars.entry(*container_id).or_default().retract(
                    scalars
                        .iter()
                        .flat_map(|run| run.scalars())
                        .map(|id| scalar(&id)),
                );
            }
            ProtocolOperation::TreeInsert {
                id,
                container_id,
                parent_node_id,
                after_position_id,
                ..
            }
            | ProtocolOperation::TreeMove {
                id,
                container_id,
                parent_node_id,
                after_position_id,
                ..
            } => {
                let Some(node) = operation.element() else {
                    return;
                };
                self.trees.entry(*container_id).or_default().place(
                    parent_node_id.as_ref().map(raw),
                    after_position_id.as_ref().map(raw).as_ref(),
                    raw(id),
                    raw(&node),
                );
            }
            _ => {}
        }
    }
}

impl AuthorSource for AuthorHistory {
    fn container_kind(&self, container: OperationId) -> Option<ContainerKind> {
        self.kinds.get(&container).copied()
    }

    fn scalars(&self, container: Address) -> Option<crate::AuthorText> {
        self.scalars.get(&container).cloned()
    }

    fn sequence(&self, container: Address) -> Option<crate::AuthorSequence> {
        self.sequences.get(&container).cloned()
    }

    fn tree(&self, container: Address) -> Option<crate::AuthorTree> {
        self.trees.get(&container).cloned()
    }
}
