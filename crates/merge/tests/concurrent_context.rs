//! Two actors editing one text concurrently, each group rooted in the context its author held.
//!
//! Every replica applies the same history in its own delivery order; the materialized text must
//! not depend on that order, and no rooted group may stay withheld once everything it saw is
//! applied.

use std::collections::BTreeMap;

use merge::{
    checkpoint::{actor_clock_root, context_digest, ActorClockLeaf, CausalScope},
    engine::Engine,
    protocol::{Container, ContainerKind, Group, Operation},
};

const A: [u8; 16] = [0xaa; 16];
const B: [u8; 16] = [0xbb; 16];

fn actor_id(actor: [u8; 16]) -> String {
    merge::bytes::hex(&actor)
}

fn root(leaves: &[ActorClockLeaf]) -> [u8; 32] {
    let scope = CausalScope {
        lineage_key: [0u8; 32],
        epoch: 1,
    };
    let mut by_actor = BTreeMap::new();
    for leaf in leaves {
        by_actor.insert(leaf.actor, *leaf);
    }
    let leaves: Vec<ActorClockLeaf> = by_actor.into_values().collect();
    context_digest(&scope, &actor_clock_root(&leaves).unwrap())
}

fn leaf(actor: [u8; 16], counter: u64, height: u64) -> ActorClockLeaf {
    ActorClockLeaf {
        actor,
        through_counter: counter,
        terminal_height: height,
    }
}

fn group(
    actor: [u8; 16],
    counter: u64,
    after: Option<&str>,
    text: &str,
    seen: &[ActorClockLeaf],
) -> Group {
    let id = format!("{}:{counter}", actor_id(actor));
    authored(
        actor,
        counter,
        seen,
        Operation::TextInsert {
            id: format!("{id}:0"),
            container_id: "text".to_owned(),
            after_scalar_id: after.map(str::to_owned),
            text: text.to_owned(),
        },
    )
}

fn retract(actor: [u8; 16], counter: u64, scalar: &str, seen: &[ActorClockLeaf]) -> Group {
    let id = format!("{}:{counter}", actor_id(actor));
    authored(
        actor,
        counter,
        seen,
        Operation::TextRetract {
            id: format!("{id}:0"),
            container_id: "text".to_owned(),
            scalar_ids: vec![scalar.to_owned()],
        },
    )
}

fn authored(actor: [u8; 16], counter: u64, seen: &[ActorClockLeaf], operation: Operation) -> Group {
    let id = format!("{}:{counter}", actor_id(actor));
    Group {
        id: id.clone(),
        actor_id: actor_id(actor),
        counter: counter.to_string(),
        epoch: "1".to_owned(),
        dependency_group_ids: Vec::new(),
        context_root: Some(root(seen)),
        context: {
            let mut leaves = seen.to_vec();
            leaves.sort_by_key(|leaf| leaf.actor);
            leaves
        },
        operations: vec![operation],
    }
}

fn materialize(order: &[&Group]) -> String {
    let mut engine = Engine::new(
        "1",
        &[Container {
            id: "text".to_owned(),
            kind: ContainerKind::Text,
        }],
    )
    .unwrap();
    for group in order {
        engine.deliver(group).unwrap();
    }
    engine
        .materialized()
        .plain_text("text")
        .unwrap_or_default()
        .iter()
        .map(|scalar| scalar.value)
        .collect()
}

#[test]
fn concurrent_rooted_groups_merge_the_same_in_every_delivery_order() {
    let a_id = actor_id(A);
    let b_id = actor_id(B);
    let a0 = group(A, 0, None, "A", &[]);
    let b0 = group(B, 0, None, "B", &[]);
    let both = [leaf(A, 0, 1), leaf(B, 0, 1)];
    let a1 = group(A, 1, Some(&format!("{a_id}:0:0/0")), "a", &both);
    let b1 = group(B, 1, Some(&format!("{b_id}:0:0/0")), "b", &both);
    // Each actor applied its own second group before seeing the other's.
    let a2 = group(
        A,
        2,
        Some(&format!("{a_id}:1:0/0")),
        "a",
        &[leaf(A, 1, 2), leaf(B, 0, 1)],
    );
    let b2 = group(
        B,
        2,
        Some(&format!("{b_id}:1:0/0")),
        "b",
        &[leaf(A, 0, 1), leaf(B, 1, 2)],
    );

    let server = materialize(&[&a0, &b0, &a1, &b1, &a2, &b2]);
    let replica_a = materialize(&[&a0, &b0, &a1, &a2, &b1, &b2]);
    let replica_b = materialize(&[&b0, &a0, &b1, &b2, &a1, &a2]);
    let mut sorted: Vec<char> = server.chars().collect();
    sorted.sort_unstable();
    assert_eq!(
        sorted.iter().collect::<String>(),
        "ABaabb",
        "a concurrent group was withheld"
    );
    assert_eq!(replica_a, server, "replica A merged in a different order");
    assert_eq!(replica_b, server, "replica B merged in a different order");
}

/// One editor deletes the tail of a line while the other appends to it: each side applies its own
/// run first and the other's afterwards, which is exactly the order a live replica sees.
#[test]
fn concurrent_tail_deletes_and_appends_merge_the_same_in_every_delivery_order() {
    let a_id = actor_id(A);
    let b_id = actor_id(B);
    let seed = group(A, 0, None, "xyz", &[]);
    let seen_seed = [leaf(A, 0, 1)];
    let b0 = group(B, 0, Some(&format!("{a_id}:0:0/2")), "1", &seen_seed);
    let b1 = group(
        B,
        1,
        Some(&format!("{b_id}:0:0/0")),
        "2",
        &[leaf(A, 0, 1), leaf(B, 0, 2)],
    );
    let b2 = group(
        B,
        2,
        Some(&format!("{b_id}:1:0/0")),
        "3",
        &[leaf(A, 0, 1), leaf(B, 1, 3)],
    );
    let a1 = retract(A, 1, &format!("{a_id}:0:0/2"), &seen_seed);
    let a2 = retract(A, 2, &format!("{a_id}:0:0/1"), &[leaf(A, 1, 2)]);
    let a3 = retract(A, 3, &format!("{a_id}:0:0/0"), &[leaf(A, 2, 3)]);

    let server = materialize(&[&seed, &b0, &a1, &b1, &a2, &b2, &a3]);
    let replica_a = materialize(&[&seed, &a1, &a2, &a3, &b0, &b1, &b2]);
    let replica_b = materialize(&[&seed, &b0, &b1, &b2, &a1, &a2, &a3]);
    assert_eq!(
        server, "123",
        "a concurrent group was withheld or misplaced"
    );
    assert_eq!(replica_a, server, "replica A merged in a different order");
    assert_eq!(replica_b, server, "replica B merged in a different order");
}

#[test]
fn a_missing_leaf_does_not_bypass_a_wrong_context_digest() {
    let a = group(A, 0, None, "A", &[]);
    let mut b = group(B, 0, None, "B", &[leaf(A, 0, 1)]);
    b.context_root.as_mut().unwrap()[0] ^= 1;
    assert_eq!(materialize(&[&a, &b]), "A");
    assert_eq!(materialize(&[&b, &a]), "A");
}

#[test]
fn a_missing_leaf_does_not_bypass_a_wrong_terminal_height() {
    let a = group(A, 0, None, "A", &[]);
    let b = group(B, 0, None, "B", &[leaf(A, 0, 9)]);
    assert_eq!(materialize(&[&a, &b]), "A");
    assert_eq!(materialize(&[&b, &a]), "A");
}

#[test]
fn siblings_released_together_do_not_know_each_other() {
    use merge::protocol::CanonicalValue;

    let c = [0xcc; 16];
    let operation = |actor, retract| {
        let id = format!("{}:0:0", actor_id(actor));
        let value = CanonicalValue::String {
            value: "v".to_owned(),
        };
        if retract {
            Operation::SetRetract {
                id,
                container_id: "set".to_owned(),
                value,
            }
        } else {
            Operation::SetAdd {
                id,
                container_id: "set".to_owned(),
                value,
            }
        }
    };
    let a = authored(A, 0, &[], operation(A, false));
    let b = authored(B, 0, &[leaf(A, 0, 1)], operation(B, true));
    let c = authored(c, 0, &[leaf(A, 0, 1)], operation(c, false));
    let observe = |groups: [&Group; 3]| {
        let mut engine = Engine::new(
            "1",
            &[Container {
                id: "set".to_owned(),
                kind: ContainerKind::Set,
            }],
        )
        .unwrap();
        for group in groups {
            engine.deliver(group).unwrap();
        }
        engine.observe()
    };
    assert_eq!(observe([&b, &c, &a]), observe([&a, &b, &c]));
}

#[test]
fn admitting_work_does_not_revisit_irreparable_contexts() {
    use std::time::Instant;

    let measure = |rejected: u64| {
        let mut engine = Engine::new(
            "1",
            &[Container {
                id: "text".to_owned(),
                kind: ContainerKind::Text,
            }],
        )
        .unwrap();
        let mut invalid = group(A, 0, None, "?", &[]);
        invalid.context_root.as_mut().unwrap()[0] ^= 1;
        for counter in 0..rejected {
            invalid.id = format!("{}:{counter}", actor_id(A));
            invalid.counter = counter.to_string();
            if let Operation::TextInsert { id, .. } = &mut invalid.operations[0] {
                *id = format!("{}:0", invalid.id);
            }
            engine.deliver(&invalid).unwrap();
        }
        let valid = group(B, 0, None, "B", &[]);
        let mut samples = Vec::new();
        for _ in 0..64 {
            let started = Instant::now();
            let mut transaction = engine.transaction();
            transaction.deliver(&valid).unwrap();
            assert!(transaction.engine().applied(&valid.id));
            assert!(!transaction.rollback().applied(&valid.id));
            samples.push(started.elapsed());
        }
        samples.sort_unstable();
        samples[samples.len() / 2]
    };
    let small = measure(4_000);
    let large = measure(100_000);
    eprintln!("withheld_invalid_contexts 4k={small:?} 100k={large:?}");
    assert!(
        large < small * 4,
        "admission revisits withheld contexts: {small:?} -> {large:?}"
    );
}
