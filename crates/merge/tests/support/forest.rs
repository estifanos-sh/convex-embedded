#![allow(
    dead_code,
    reason = "shared by a test binary and the bench binary, each using a subset"
)]

use merge::protocol::{CanonicalValue, Operation};
use merge::testkit::{Closure, GroupRecord, OpRef};
use std::sync::Arc;

pub(crate) fn live_op(index: usize, operation: Operation) -> OpRef {
    op_at(index, index + 1, 1, operation)
}

/// One operation in its own group, at `height` by actor `actor`: a lower height than an earlier
/// delivery is a concurrent group that sorts below it.
pub(crate) fn op_at(index: usize, height: usize, actor: u8, operation: Operation) -> OpRef {
    let identity = merge::testkit::ActorId::decode(&[actor; 16]).unwrap();
    let counter = index + 1;
    OpRef {
        group: Arc::new(GroupRecord {
            id: Arc::from(format!("group:{counter}")),
            actor: Arc::from(format!("{actor:02x}").repeat(16)),
            counter: Arc::from(counter.to_string()),
            actor_key: None,
            counter_number: None,
            identity: Some(merge::GroupId::from_parts(identity, counter as u64)),
            height,
            sequence: index,
            dependencies: Vec::new(),
            operations: vec![operation],
            closure: Closure::Prefix,
        }),
        ordinal: 0,
    }
}

pub(crate) fn insert(id: &str, parent: Option<&str>, after: Option<&str>) -> Operation {
    Operation::TreeInsert {
        id: id.into(),
        container_id: "tree".into(),
        node_id: id.into(),
        parent_node_id: parent.map(Into::into),
        after_position_id: after.map(Into::into),
        value: CanonicalValue::Null,
    }
}

pub(crate) fn movement(
    id: &str,
    node: &str,
    parent: Option<&str>,
    after: Option<&str>,
) -> Operation {
    Operation::TreeMove {
        id: id.into(),
        container_id: "tree".into(),
        node_id: node.into(),
        parent_node_id: parent.map(Into::into),
        after_position_id: after.map(Into::into),
    }
}
