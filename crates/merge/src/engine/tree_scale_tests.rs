use std::hint::black_box;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

use super::super::{Closure, GroupRecord, OpRef};
use super::TreeState;
use crate::protocol::{CanonicalValue, Operation};
use crate::token::PositionAffinity;

fn measure<R>(run: impl FnOnce() -> R) -> (std::time::Duration, R) {
    let started = Instant::now();
    let result = run();
    let elapsed = started.elapsed();
    (elapsed, result)
}

fn retained_tree(nodes: usize, placements: usize) -> TreeState {
    let moves = placements - nodes;
    let mut operations = (0..nodes)
        .map(|index| Operation::TreeInsert {
            id: format!("node:{index}"),
            container_id: "tree".into(),
            node_id: format!("node:{index}"),
            parent_node_id: None,
            after_position_id: None,
            value: CanonicalValue::Null,
        })
        .collect::<Vec<_>>();
    for index in 0..moves - 1 {
        operations.push(Operation::TreeMove {
            id: format!("move:{index}"),
            container_id: "tree".into(),
            node_id: "node:0".into(),
            parent_node_id: Some("node:1".into()),
            after_position_id: (index > 0).then(|| format!("move:{}", index - 1)),
        });
    }
    operations.push(Operation::TreeMove {
        id: "move:keeper".into(),
        container_id: "tree".into(),
        node_id: "node:1".into(),
        parent_node_id: Some("node:0".into()),
        after_position_id: None,
    });
    let actor = crate::identity::ActorId::decode(&[1; 16]).unwrap();
    let mut state = TreeState::default();
    for (group_index, chunk) in operations.chunks(128).enumerate() {
        let counter = group_index + 1;
        let group = Arc::new(GroupRecord {
            id: Arc::from(format!("group:{counter}")),
            actor: Arc::from("01".repeat(16)),
            counter: Arc::from(counter.to_string()),
            actor_key: None,
            counter_number: None,
            identity: Some(crate::GroupId::from_parts(actor, counter as u64)),
            height: counter,
            sequence: group_index,
            dependencies: Vec::new(),
            operations: chunk.to_vec(),
            closure: Closure::Prefix,
        });
        for ordinal in 0..group.operations.len() {
            let op = OpRef {
                group: Arc::clone(&group),
                ordinal,
            };
            state.operations.insert(op.priority(), op);
        }
    }
    state
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release cost gate")]
fn retained_tree_placements_bound_cold_and_warm_reads() {
    for (nodes, placements) in [
        (4_000, 4_016),
        (4_000, 16_000),
        (4_000, 100_000),
        (100_000, 100_016),
        (100_000, 200_000),
    ] {
        let state = retained_tree(nodes, placements);
        let mut visits = 0;
        let (topology_time, topology) = measure(|| state.topology_counted(&mut visits));
        assert_eq!(topology.roots.len(), nodes - 1);
        drop(topology);
        let (cold_time, read) = measure(|| state.read());
        let root_count = read.list(None, 0).len();
        let node = read
            .entries
            .iter()
            .find(|entry| entry.node_id == "node:0")
            .unwrap()
            .production_node_id
            .unwrap();
        let anchor = format!("move:{}", (placements - nodes - 1) / 2);

        read.visits.store(0, Ordering::Relaxed);
        let (get_time, ()) = measure(|| {
            for _ in 0..1_024 {
                black_box(read.get(&node).unwrap());
            }
        });
        assert_eq!(read.visits.load(Ordering::Relaxed), 1_024);

        read.visits.store(0, Ordering::Relaxed);
        let (page_time, ()) = measure(|| {
            for _ in 0..1_024 {
                black_box(read.list(None, root_count / 2).next().unwrap());
            }
        });
        assert_eq!(read.visits.load(Ordering::Relaxed), 1_024);

        read.visits.store(0, Ordering::Relaxed);
        let (child_page_time, ()) = measure(|| {
            for _ in 0..1_024 {
                black_box(read.list(Some("node:0"), 0).next().unwrap());
            }
        });
        assert_eq!(read.visits.load(Ordering::Relaxed), 1_024);

        read.visits.store(0, Ordering::Relaxed);
        let (full_time, ()) = measure(|| {
            for offset in (0..root_count).step_by(64) {
                for entry in read.list(None, offset).take(64) {
                    black_box(entry);
                }
            }
        });
        assert_eq!(read.visits.load(Ordering::Relaxed), root_count);

        assert_eq!(
            read.position(Some("node:0"), "move:keeper", PositionAffinity::Right),
            Some(0)
        );
        assert_eq!(
            read.position(Some("node:0"), "move:keeper", PositionAffinity::Left),
            Some(1)
        );
        assert_eq!(
            read.position(Some("node:1"), &anchor, PositionAffinity::Right),
            Some(0)
        );
        assert_eq!(
            read.position(Some("node:1"), &anchor, PositionAffinity::Left),
            Some(0)
        );

        let (position_time, ()) = measure(|| {
            for _ in 0..1_024 {
                black_box(
                    read.position(Some("node:1"), &anchor, PositionAffinity::Right)
                        .unwrap(),
                );
            }
        });
        assert!(visits <= 8 * placements);
        eprintln!(
            "TREE_RETAINED N={nodes} P={placements} topology={topology_time:?}/{visits}visits cold={cold_time:?} get={get_time:?} page1={page_time:?} child_page1={child_page_time:?} full64={full_time:?} position={position_time:?}",
        );
    }
}
