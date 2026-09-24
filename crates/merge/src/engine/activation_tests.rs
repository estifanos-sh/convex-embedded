//! Law: a write to a container re-examines the children whose owners it moved, never every child
//! the container holds. The gate counts children activation examined; wall time is not asserted.

use std::sync::atomic::Ordering;

use super::Engine;
use crate::protocol::{CanonicalValue, Container, ContainerKind, ContainerOwner, Group, Operation};

struct Writer {
    actor: [u8; 16],
    counter: u64,
}

impl Writer {
    fn group(&mut self, engine: &Engine, operations: impl FnOnce(&str) -> Vec<Operation>) -> Group {
        let id = format!("{}:{}", crate::bytes::hex(&self.actor), self.counter);
        self.counter += 1;
        Group {
            id: id.clone(),
            actor_id: crate::bytes::hex(&self.actor),
            counter: (self.counter - 1).to_string(),
            epoch: "1".to_owned(),
            dependency_group_ids: Vec::new(),
            context_root: engine.context_root(),
            context: engine.context_leaves().unwrap_or_default(),
            operations: operations(&id),
        }
    }
}

/// Children examined when `b`, which saw only the first paragraph, retracts a root key of a
/// document of `blocks` paragraphs published under the root map.
fn visits(blocks: usize) -> usize {
    let mut engine = Engine::new(
        "1",
        &[Container {
            id: "root".to_owned(),
            kind: ContainerKind::Map,
        }],
    )
    .expect("engine");
    let mut a = Writer {
        actor: [0xaa; 16],
        counter: 0,
    };
    let mut b = Writer {
        actor: [0xbb; 16],
        counter: 0,
    };
    let mut view = None;
    for block in 0..blocks {
        let group = a.group(&engine, |id| {
            vec![
                Operation::ContainerCreate {
                    id: format!("{id}:0"),
                    kind: ContainerKind::Text,
                    owner: ContainerOwner {
                        operation_id: format!("{id}:1"),
                        path: Vec::new(),
                    },
                },
                Operation::MapAssign {
                    id: format!("{id}:1"),
                    container_id: "root".to_owned(),
                    key: format!("block-{block}"),
                    value: CanonicalValue::Container {
                        container_id: format!("{id}:0"),
                        kind: ContainerKind::Text,
                    },
                },
            ]
        });
        engine.deliver(&group).expect("paragraph");
        if view.is_none() {
            view = Some(engine.clone());
        }
    }
    let retract = b.group(&view.expect("a paragraph"), |id| {
        vec![Operation::MapRetract {
            id: format!("{id}:0"),
            container_id: "root".to_owned(),
            key: "missing".to_owned(),
        }]
    });
    let before = engine.activation_visits.load(Ordering::Relaxed);
    engine.deliver(&retract).expect("concurrent retract");
    engine.activation_visits.load(Ordering::Relaxed) - before
}

#[test]
fn a_root_write_examines_the_children_it_moved_not_every_child() {
    let (small, large) = (visits(25), visits(1_600));
    assert!(
        large <= small.max(1) * 2,
        "a root write examined every child: {small} at 25 paragraphs, {large} at 1600"
    );
}
