//! The fixture spelling of a production identity, looked up in the applied history.

use super::{Engine, Operation};
use crate::{ContainerId, NodeId};

/// `engine.names().node(&id)`: the text name the applied groups spell a production identity as.
#[derive(Clone, Copy)]
pub struct Names<'a> {
    pub(super) engine: &'a Engine,
}

impl<'a> Names<'a> {
    #[must_use]
    pub fn container(self, container_id: &ContainerId) -> Option<&'a str> {
        self.engine.creates.iter().find_map(|(name, record)| {
            (record.identity.as_ref() == Some(container_id)).then_some(name.as_str())
        })
    }

    #[must_use]
    pub fn node(self, node_id: &NodeId) -> Option<&'a str> {
        self.engine.order.iter().find_map(|group| {
            group
                .operations
                .iter()
                .enumerate()
                .find_map(|(ordinal, operation)| {
                    let Operation::TreeInsert { node_id: name, .. } = operation else {
                        return None;
                    };
                    group
                        .operation_id(ordinal)
                        .map(NodeId::from_operation)
                        .filter(|candidate| candidate == node_id)
                        .map(|_| name.as_str())
                })
        })
    }

    #[must_use]
    pub fn operation(self, bytes: &[u8; 25]) -> Option<&'a str> {
        if !self.engine.symbolic_names {
            let counter = u64::from_be_bytes(bytes[16..24].try_into().ok()?);
            let group_id = format!("{}:{counter}", crate::bytes::hex(&bytes[..16]));
            let group = self.engine.reachable.get(&group_id)?;
            let ordinal = usize::from(bytes[24]);
            if group
                .operation_id(ordinal)
                .as_ref()
                .map(crate::OperationId::as_bytes)
                == Some(bytes)
            {
                return group.operations.get(ordinal).map(Operation::id);
            }
            return None;
        }
        self.engine.order.iter().find_map(|group| {
            group
                .operations
                .iter()
                .enumerate()
                .find_map(|(ordinal, operation)| {
                    group
                        .operation_id(ordinal)
                        .filter(|id| id.as_bytes() == bytes)
                        .map(|_| operation.id())
                })
        })
    }

    #[must_use]
    pub fn scalar(self, bytes: &[u8; 27]) -> Option<String> {
        let operation = self.operation(bytes[..25].try_into().ok()?)?;
        let offset = u16::from_be_bytes(bytes[25..].try_into().ok()?);
        Some(format!("{operation}/{offset}"))
    }
}
