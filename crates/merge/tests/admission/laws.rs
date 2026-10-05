//! Admission laws a wire group is judged by on delivery, each pinned by the refusal it must draw.

use std::collections::BTreeMap;

use merge::checkpoint::{actor_clock_root, context_digest, ActorClockLeaf, CausalScope};
use merge::protocol::{CanonicalValue, Container, ContainerKind, Group, ObjectEntry};
use merge::{decode_group, encode_group, AuthoredOperation, Engine, GroupHeader, Refusal};

const A: [u8; 16] = [0xaa; 16];
const B: [u8; 16] = [0xbb; 16];
const MAP: u8 = 3;

fn operation(actor: [u8; 16], counter: u64, ordinal: u16) -> [u8; 26] {
    let mut id = [0; 26];
    id[..16].copy_from_slice(&actor);
    id[16..24].copy_from_slice(&counter.to_be_bytes());
    id[24..].copy_from_slice(&ordinal.to_be_bytes());
    id
}

fn text(id: [u8; 26]) -> String {
    format!(
        "{}:{}:{}",
        merge::bytes::hex(&id[..16]),
        u64::from_be_bytes(id[16..24].try_into().expect("counter")),
        u16::from_be_bytes([id[24], id[25]])
    )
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
    seen: &[ActorClockLeaf],
    operations: &[AuthoredOperation],
) -> Group {
    let mut by_actor = BTreeMap::new();
    for leaf in seen {
        by_actor.insert(leaf.actor, *leaf);
    }
    let context: Vec<ActorClockLeaf> = by_actor.into_values().collect();
    let scope = CausalScope {
        lineage_key: [0; 32],
    };
    let header = GroupHeader {
        lineage: [0; 32],
        actor,
        counter,
        context_root: context_digest(&scope, &actor_clock_root(&context).expect("clock")),
        witness: merge::witness::Witness::full(&context),
    };
    decode_group(&encode_group(&header, operations).expect("encodes")).expect("decodes")
}

fn engine(kind: ContainerKind) -> Engine {
    Engine::new(&[Container {
        id: String::new(),
        kind,
    }])
    .expect("engine")
}

fn verdict(engine: &mut Engine, group: &Group) -> Option<Refusal> {
    engine.deliver(group).expect("delivers");
    engine.refusal(&group.id)
}

fn map_value(container: [u8; 26]) -> CanonicalValue {
    CanonicalValue::Container {
        container_id: text(container),
        kind: ContainerKind::Map,
    }
}

#[derive(Clone, Copy)]
enum Wrap {
    Bare,
    Object,
    Array,
}

/// `length` maps, each created and published into the one above it in a single group, the first
/// into the root map, each reference inside `wrap`.
fn ladder(length: u8, wrap: Wrap) -> Vec<AuthoredOperation> {
    let mut operations = Vec::new();
    for level in 0..length {
        let create = operation(A, 0, u16::from(level) * 2);
        let reference = map_value(create);
        operations.push(AuthoredOperation::ContainerCreate { kind: MAP });
        operations.push(AuthoredOperation::MapAssign {
            container: level
                .checked_sub(1)
                .map(|parent| operation(A, 0, u16::from(parent) * 2)),
            key: "k".to_owned(),
            value: match wrap {
                Wrap::Bare => reference,
                Wrap::Object => CanonicalValue::Object {
                    entries: vec![ObjectEntry {
                        key: "x".to_owned(),
                        value: reference,
                    }],
                },
                Wrap::Array => CanonicalValue::Array {
                    items: vec![reference],
                },
            },
        });
    }
    operations
}

#[test]
fn a_field_nests_to_sixteen_levels_and_no_deeper() {
    for (length, refused) in [(15, None), (16, Some(Refusal::LimitExceeded))] {
        let mut engine = engine(ContainerKind::Map);
        assert_eq!(
            verdict(&mut engine, &group(A, 0, &[], &ladder(length, Wrap::Bare))),
            refused,
            "{length} nested maps"
        );
    }
}

#[test]
fn an_object_or_array_around_a_reference_counts_as_a_level() {
    for wrap in [Wrap::Object, Wrap::Array] {
        for (length, refused) in [(7, None), (8, Some(Refusal::LimitExceeded))] {
            let mut engine = engine(ContainerKind::Map);
            assert_eq!(
                verdict(&mut engine, &group(A, 0, &[], &ladder(length, wrap))),
                refused,
                "{length} wrapped maps"
            );
        }
    }
}

/// A plain value written into the root map starts one level below the field, so it may hold
/// fifteen nested arrays or objects; a sixteenth reaches past the field's depth.
#[test]
fn nested_arrays_and_objects_in_a_value_reach_the_field_depth() {
    let nest = |levels: usize, object: bool| {
        (0..levels).fold(CanonicalValue::Null, |inner, _| {
            if object {
                CanonicalValue::Object {
                    entries: vec![ObjectEntry {
                        key: "x".to_owned(),
                        value: inner,
                    }],
                }
            } else {
                CanonicalValue::Array { items: vec![inner] }
            }
        })
    };
    for object in [false, true] {
        for (levels, refused) in [(15, None), (16, Some(Refusal::LimitExceeded))] {
            let mut engine = engine(ContainerKind::Map);
            let operations = [AuthoredOperation::MapAssign {
                container: None,
                key: "k".to_owned(),
                value: nest(levels, object),
            }];
            assert_eq!(
                verdict(&mut engine, &group(A, 0, &[], &operations)),
                refused,
                "{levels} levels, object {object}"
            );
        }
    }
}

#[test]
fn a_later_group_reads_a_container_depth_from_its_create() {
    let deepest = operation(A, 0, 28);
    let seen = [leaf(A, 0, 1)];
    let deeper = [
        AuthoredOperation::ContainerCreate { kind: MAP },
        AuthoredOperation::MapAssign {
            container: Some(deepest),
            key: "x".to_owned(),
            value: map_value(operation(A, 1, 0)),
        },
    ];
    let scalar = [AuthoredOperation::MapAssign {
        container: Some(deepest),
        key: "x".to_owned(),
        value: CanonicalValue::String {
            value: "leaf".to_owned(),
        },
    }];
    for (operations, refused) in [
        (&deeper[..], Some(Refusal::LimitExceeded)),
        (&scalar[..], None),
    ] {
        let mut engine = engine(ContainerKind::Map);
        assert_eq!(
            verdict(&mut engine, &group(A, 0, &[], &ladder(15, Wrap::Bare))),
            None
        );
        assert_eq!(
            verdict(&mut engine, &group(A, 1, &seen, operations)),
            refused
        );
    }
}

/// A leaf naming its own group or a later one of its actor is `selfDependency` whatever else the
/// context names and whatever the field holds, so the code does not depend on delivery order.
#[test]
fn a_self_leaf_is_self_dependency_whatever_else_the_context_names() {
    for seen in [
        vec![leaf(A, 0, 1), leaf(B, 3, 4)],
        vec![leaf(A, 0, 1)],
        vec![leaf(A, 2, 1)],
    ] {
        let mut engine = engine(ContainerKind::Map);
        let operations = [AuthoredOperation::MapAssign {
            container: None,
            key: "k".to_owned(),
            value: CanonicalValue::Null,
        }];
        assert_eq!(
            verdict(&mut engine, &group(A, 0, &seen, &operations)),
            Some(Refusal::SelfDependency)
        );
    }
}

/// A refusal claims no identity: a forgery of a group id refused on arrival leaves the genuine
/// group with that id to be judged on its own bytes (the shrunk parity history: one group, a copy
/// of it for another field delivered first).
#[test]
fn a_refused_forgery_claims_no_identity() {
    let operations = [AuthoredOperation::MapAssign {
        container: None,
        key: "k".to_owned(),
        value: CanonicalValue::Null,
    }];
    let genuine = group(A, 0, &[], &operations);
    let mut forged = genuine.clone();
    forged.lineage = forged.lineage.map(|byte| !byte);
    let mut engine = engine(ContainerKind::Map);
    assert_eq!(verdict(&mut engine, &forged), Some(Refusal::ForeignField));
    assert_eq!(verdict(&mut engine, &genuine), None);
    assert!(engine.applied(&genuine.id));
}

#[test]
fn a_sequence_move_names_an_element_the_field_holds() {
    let mut engine = engine(ContainerKind::Sequence);
    let operations = [AuthoredOperation::SequenceMove {
        container: None,
        element: operation(B, 9, 0),
        after: None,
    }];
    assert_eq!(
        verdict(&mut engine, &group(A, 0, &[], &operations)),
        Some(Refusal::UnknownReference)
    );
}

#[test]
fn a_placement_cannot_anchor_on_itself() {
    let mut engine = engine(ContainerKind::Sequence);
    let operations = [AuthoredOperation::SequenceInsert {
        container: None,
        after: Some(operation(A, 0, 0)),
        value: CanonicalValue::Null,
    }];
    assert_eq!(
        verdict(&mut engine, &group(A, 0, &[], &operations)),
        Some(Refusal::NoncausalReference)
    );
}

#[test]
fn a_text_insert_anchors_on_a_scalar_its_author_saw() {
    let mut engine = engine(ContainerKind::Text);
    let mut anchor = [0; 28];
    anchor[..26].copy_from_slice(&operation(B, 9, 0));
    let operations = [AuthoredOperation::TextInsert {
        container: None,
        after: Some(anchor),
        text: "a".to_owned(),
    }];
    assert_eq!(
        verdict(&mut engine, &group(A, 0, &[], &operations)),
        Some(Refusal::NoncausalReference)
    );
}

#[test]
fn a_tree_anchor_sits_under_the_parent_its_placement_names() {
    let parent = operation(A, 0, 0);
    let child = operation(A, 0, 1);
    let seed = [
        AuthoredOperation::TreeInsert {
            container: None,
            parent: None,
            after: None,
            value: CanonicalValue::Null,
        },
        AuthoredOperation::TreeInsert {
            container: None,
            parent: Some(parent),
            after: None,
            value: CanonicalValue::Null,
        },
    ];
    for (under, refused) in [
        (Some(parent), None),
        (None, Some(Refusal::CrossContainerReference)),
    ] {
        let mut engine = engine(ContainerKind::Tree);
        assert_eq!(verdict(&mut engine, &group(A, 0, &[], &seed)), None);
        let placed = [AuthoredOperation::TreeInsert {
            container: None,
            parent: under,
            after: Some(child),
            value: CanonicalValue::Null,
        }];
        assert_eq!(
            verdict(&mut engine, &group(A, 1, &[leaf(A, 0, 1)], &placed)),
            refused,
            "under {under:?}"
        );
    }
}

/// Precedence within one update: a frame whose context names a group the update carries later is
/// `dependencyCycle`, else one naming itself `selfDependency`, over drawn updates in a drawn order.
#[test]
fn a_leaf_naming_a_later_frame_of_the_update_is_a_cycle_before_a_self_leaf() {
    use hegel::{generators as gs, Hegel, TestCase};
    use merge::engine::Later;
    use merge::hash::HashMap;
    Hegel::new(|tc: TestCase| {
        let count = tc.draw(gs::integers::<u8>().min_value(2).max_value(6));
        let actors: Vec<[u8; 16]> = (1..=count).map(|at| [at; 16]).collect();
        let names: Vec<Vec<usize>> = (0..actors.len())
            .map(|_| {
                tc.draw(gs::vecs(gs::integers::<usize>().max_value(actors.len() - 1)).max_size(3))
            })
            .collect();
        let mut order: Vec<usize> = (0..actors.len()).collect();
        for at in (1..order.len()).rev() {
            order.swap(at, tc.draw(gs::integers::<usize>().max_value(at)));
        }
        let groups: Vec<Group> = order
            .iter()
            .map(|&author| {
                let seen: Vec<ActorClockLeaf> = names[author]
                    .iter()
                    .map(|&named| leaf(actors[named], 0, 1))
                    .collect();
                let operations = [AuthoredOperation::MapAssign {
                    container: None,
                    key: format!("k{author}"),
                    value: CanonicalValue::Null,
                }];
                group(actors[author], 0, &seen, &operations)
            })
            .collect();
        let positions: HashMap<String, usize> = groups
            .iter()
            .enumerate()
            .map(|(at, group)| (group.id.clone(), at))
            .collect();
        let position = |author: usize| order.iter().position(|&at| at == author).expect("placed");
        let mut engine = engine(ContainerKind::Map);
        for (at, group) in groups.iter().enumerate() {
            engine.deliver_in(group, false, Later::new(&positions, at));
            let author = order[at];
            let refusal = engine.refusal(&group.id);
            if names[author].iter().any(|&named| position(named) > at) {
                assert_eq!(
                    refusal,
                    Some(Refusal::DependencyCycle),
                    "{names:?} in {order:?}"
                );
            } else if names[author].contains(&author) {
                assert_eq!(
                    refusal,
                    Some(Refusal::SelfDependency),
                    "{names:?} in {order:?}"
                );
            } else {
                assert!(
                    !matches!(
                        refusal,
                        Some(Refusal::DependencyCycle | Refusal::SelfDependency)
                    ),
                    "{names:?} in {order:?}: {refusal:?}"
                );
            }
        }
    })
    .settings(crate::history::settings(200))
    .run();
}

/// An operation is judged against the kind of the container it writes: a group that writes a
/// root of one kind into a field whose root is another is `containerKindMismatch`, for every pair
/// of kinds.
#[cfg(feature = "testkit")]
#[test]
fn an_operation_into_a_root_of_another_kind_is_a_kind_mismatch() {
    use merge::testkit::{Edit, History, Step};
    const KINDS: [ContainerKind; 7] = [
        ContainerKind::Cell,
        ContainerKind::Count,
        ContainerKind::Set,
        ContainerKind::Map,
        ContainerKind::Sequence,
        ContainerKind::Text,
        ContainerKind::Tree,
    ];
    for written in KINDS {
        let frame = History::new(written)
            .author(&[Step(0, 0, vec![Edit(0, 0, 0, 0, 8)])])
            .into_iter()
            .flatten()
            .next()
            .expect("a write of the root authors a group");
        let group = decode_group(&frame).expect("an authored frame decodes");
        for held in KINDS {
            let mut engine = Engine::new(&[Container {
                id: String::new(),
                kind: held,
            }])
            .expect("an empty field");
            engine.deliver(&group).expect("a group delivers");
            let expected = (held != written).then_some(Refusal::ContainerKindMismatch);
            assert_eq!(
                engine.refusal(&group.id),
                expected,
                "{written:?} written into {held:?}"
            );
        }
    }
}
