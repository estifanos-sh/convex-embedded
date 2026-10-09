#![allow(
    dead_code,
    reason = "shared by a test binary and the bench binary, each using a subset"
)]

use merge::protocol::{Address, CanonicalValue, Operation};
use merge::testkit::{Closure, GroupRecord, OpRef};
use merge::{NodeId, OperationId, PositionId};
use std::sync::Arc;

/// The operation a test names `name`: its actor spells the name, so ids order as names do.
pub(crate) fn id(name: &str) -> OperationId {
    assert!(
        (1..=16).contains(&name.len()),
        "a test names an operation in one to sixteen bytes"
    );
    let mut bytes = [0; 26];
    bytes[..name.len()].copy_from_slice(name.as_bytes());
    bytes[23] = 1;
    OperationId::decode(&bytes).expect("a named operation")
}

pub(crate) fn node(name: &str) -> NodeId {
    NodeId::from_operation(id(name))
}

pub(crate) fn position(name: &str) -> PositionId {
    PositionId::from_operation(id(name))
}

/// The tree every test operation writes into.
pub(crate) fn tree() -> Address {
    Address::Created(id("tree"))
}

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
            identity: merge::GroupId::from_parts(identity, counter as u64),
            height,
            sequence: index,
            operations: vec![operation],
            closure: Closure::Prefix,
        }),
        ordinal: 0,
    }
}

pub(crate) fn insert(id: &str, parent: Option<&str>, after: Option<&str>) -> Operation {
    Operation::TreeInsert {
        id: self::id(id),
        container_id: tree(),
        parent_node_id: parent.map(self::id),
        after_position_id: after.map(self::id),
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
        id: self::id(id),
        container_id: tree(),
        node_id: self::id(node),
        parent_node_id: parent.map(self::id),
        after_position_id: after.map(self::id),
    }
}

pub(crate) fn retraction(id: &str, node: &str) -> Operation {
    Operation::TreeRetract {
        id: self::id(id),
        container_id: tree(),
        node_id: self::id(node),
    }
}
