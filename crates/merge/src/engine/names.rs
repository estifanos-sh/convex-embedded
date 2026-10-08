//! The name the applied groups spell a production identity by.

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
        self.engine
            .container_names
            .get(container_id)
            .map(String::as_str)
    }

    #[must_use]
    pub fn node(self, node_id: &NodeId) -> Option<&'a str> {
        match self.find(node_id.operation().as_bytes())? {
            Operation::TreeInsert { node_id, .. } => Some(node_id),
            _ => None,
        }
    }

    #[must_use]
    pub fn operation(self, bytes: &[u8; 26]) -> Option<&'a str> {
        self.find(bytes).map(Operation::id)
    }

    #[must_use]
    pub fn scalar(self, bytes: &[u8; 28]) -> Option<String> {
        let operation = self.operation(bytes[..26].try_into().ok()?)?;
        let offset = u16::from_be_bytes(bytes[26..].try_into().ok()?);
        Some(format!("{operation}/{offset}"))
    }

    /// The applied operation whose production identity is `bytes`.
    fn find(self, bytes: &[u8; 26]) -> Option<&'a Operation> {
        let counter = u64::from_be_bytes(bytes[16..24].try_into().ok()?);
        let group_id = format!("{}:{counter}", crate::bytes::hex(&bytes[..16]));
        let ordinal = usize::from(u16::from_be_bytes([bytes[24], bytes[25]]));
        self.engine
            .reachable
            .get(&group_id)?
            .operations
            .get(ordinal)
    }
}
