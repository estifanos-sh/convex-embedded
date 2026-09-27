//! Whether a group's requirements hold on the field it lands in, as the device judges its own
//! group, over hand-shaped cases each law needs. The host is held to the device's verdicts on
//! drawn histories that carry requirements by the parity property.

use merge::protocol::{CanonicalValue, Container, ContainerKind};
use merge::token::{PositionAffinity, PositionAnchor};
use merge::{
    bytes::hex, decode_group, decode_requirements, encode_group, AuthoredOperation, Boundary,
    Engine, GroupHeader, Holds, Selector,
};

fn text(value: &str) -> CanonicalValue {
    CanonicalValue::String {
        value: value.to_owned(),
    }
}

fn assign(value: &str) -> AuthoredOperation {
    AuthoredOperation::MapAssign {
        container: None,
        key: "status".to_owned(),
        value: text(value),
    }
}

fn add(value: &str) -> AuthoredOperation {
    AuthoredOperation::SetAdd {
        container: None,
        value: text(value),
    }
}

fn retract(value: &str) -> AuthoredOperation {
    AuthoredOperation::SetRetract {
        container: None,
        value: text(value),
    }
}

fn actor(index: u8) -> [u8; 16] {
    [index; 16]
}

fn operation(index: u8, counter: u64) -> [u8; 25] {
    ordinal(index, counter, 0)
}

fn ordinal(index: u8, counter: u64, ordinal: u8) -> [u8; 25] {
    let mut id = [0u8; 25];
    id[..16].copy_from_slice(&actor(index));
    id[16..24].copy_from_slice(&counter.to_be_bytes());
    id[24] = ordinal;
    id
}

fn require(selector: Selector, evidence: Option<[u8; 25]>) -> AuthoredOperation {
    AuthoredOperation::Require {
        container: None,
        selector,
        holds: Holds::Operation(evidence),
    }
}

fn id(operation: [u8; 25]) -> String {
    format!(
        "{}:{}:{}",
        hex(&operation[..16]),
        u64::from_be_bytes(operation[16..24].try_into().expect("counter")),
        operation[24]
    )
}

fn scalar(operation: [u8; 25], offset: u16) -> [u8; 27] {
    let mut id = [0; 27];
    id[..25].copy_from_slice(&operation);
    id[25..].copy_from_slice(&offset.to_be_bytes());
    id
}

fn gap(left: bool, anchor: PositionAnchor) -> Boundary {
    Boundary {
        affinity: if left {
            PositionAffinity::Left
        } else {
            PositionAffinity::Right
        },
        anchor,
    }
}

/// A container of `kind` created and published under `key` of the root map.
fn published(key: &str, code: u8, kind: ContainerKind, create: [u8; 25]) -> Vec<AuthoredOperation> {
    vec![
        AuthoredOperation::ContainerCreate { kind: code },
        AuthoredOperation::MapAssign {
            container: None,
            key: key.to_owned(),
            value: CanonicalValue::Container {
                container_id: id(create),
                kind,
            },
        },
    ]
}

fn touch() -> AuthoredOperation {
    AuthoredOperation::MapAssign {
        container: None,
        key: "touch".to_owned(),
        value: text("t"),
    }
}

struct Case {
    name: &'static str,
    kind: &'static str,
    history: Vec<(u8, u64, Vec<AuthoredOperation>)>,
    candidate: Vec<AuthoredOperation>,
    held: bool,
}

fn cases() -> Vec<Case> {
    let status = || Selector::Key("status".to_owned());
    let member = || Selector::Member(text("x"));
    let replaced = || {
        vec![
            (1, 0, vec![assign("blocked")]),
            (2, 0, vec![assign("review")]),
        ]
    };
    vec![
        Case {
            name: "a key held by its current assignment",
            kind: "doc",
            history: replaced(),
            candidate: vec![assign("done"), require(status(), Some(operation(2, 0)))],
            held: true,
        },
        Case {
            name: "a key whose assignment was replaced",
            kind: "doc",
            history: replaced(),
            candidate: vec![assign("done"), require(status(), Some(operation(1, 0)))],
            held: false,
        },
        Case {
            name: "a key required empty that is held",
            kind: "doc",
            history: replaced(),
            candidate: vec![assign("done"), require(status(), None)],
            held: false,
        },
        Case {
            name: "a key required empty that is",
            kind: "doc",
            history: vec![(1, 0, vec![assign("blocked")])],
            candidate: vec![
                AuthoredOperation::MapAssign {
                    container: None,
                    key: "owner".to_owned(),
                    value: text("ada"),
                },
                require(Selector::Key("owner".to_owned()), None),
            ],
            held: true,
        },
        Case {
            name: "a set member held by one of its adds",
            kind: "set",
            history: vec![(1, 0, vec![add("x")]), (2, 0, vec![add("x")])],
            candidate: vec![add("y"), require(member(), Some(operation(1, 0)))],
            held: true,
        },
        Case {
            name: "a set member whose add was retracted",
            kind: "set",
            history: vec![(1, 0, vec![add("x")]), (2, 0, vec![retract("x")])],
            candidate: vec![add("y"), require(member(), Some(operation(1, 0)))],
            held: false,
        },
    ]
    .into_iter()
    .chain(placed())
    .collect()
}

/// Requirements on placements and ranges: a sequence element, a tree node, a sequence range, and
/// a text range, each held and each made stale by a later move or retraction.
fn placed() -> Vec<Case> {
    [
        element_placed(),
        tree_placed(),
        range_placed(),
        text_placed(),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// A sequence holding elements `a` then `b`.
fn sequence() -> Vec<(u8, u64, Vec<AuthoredOperation>)> {
    let list = ordinal(1, 0, 0);
    let a = ordinal(1, 1, 0);
    vec![
        (1, 0, published("list", 4, ContainerKind::Sequence, list)),
        (
            1,
            1,
            vec![
                AuthoredOperation::SequenceInsert {
                    container: Some(list),
                    after: None,
                    value: text("a"),
                },
                AuthoredOperation::SequenceInsert {
                    container: Some(list),
                    after: Some(a),
                    value: text("b"),
                },
            ],
        ),
    ]
}

/// The sequence with `a` moved after `b`.
fn moved() -> Vec<(u8, u64, Vec<AuthoredOperation>)> {
    let list = ordinal(1, 0, 0);
    let [a, b] = [0, 1].map(|at| ordinal(1, 1, at));
    let mut history = sequence();
    history.push((
        2,
        0,
        vec![AuthoredOperation::SequenceMove {
            container: Some(list),
            element: a,
            after: Some(b),
        }],
    ));
    history
}

/// A sequence element, held and made stale by a later move.
fn element_placed() -> Vec<Case> {
    let list = ordinal(1, 0, 0);
    let a = ordinal(1, 1, 0);
    let element = |evidence| {
        vec![
            touch(),
            AuthoredOperation::Require {
                container: Some(list),
                selector: Selector::Element(a),
                holds: Holds::Operation(Some(evidence)),
            },
        ]
    };
    vec![
        Case {
            name: "an element held by its insert",
            kind: "doc",
            history: sequence(),
            candidate: element(a),
            held: true,
        },
        Case {
            name: "an element a later move repositioned",
            kind: "doc",
            history: moved(),
            candidate: element(a),
            held: false,
        },
        Case {
            name: "an element held by the move that repositioned it",
            kind: "doc",
            history: moved(),
            candidate: element(ordinal(2, 0, 0)),
            held: true,
        },
    ]
}

/// A sequence range, held and made stale by a later move.
fn range_placed() -> Vec<Case> {
    let list = ordinal(1, 0, 0);
    let [a, b] = [0, 1].map(|at| ordinal(1, 1, at));
    let range = |members: Vec<[u8; 25]>| {
        vec![
            touch(),
            AuthoredOperation::Require {
                container: Some(list),
                selector: Selector::SequenceRange {
                    from: gap(true, PositionAnchor::Start),
                    to: gap(false, PositionAnchor::End),
                },
                holds: Holds::Placements(members),
            },
        ]
    };
    vec![
        Case {
            name: "a sequence range whose members are unchanged",
            kind: "doc",
            history: sequence(),
            candidate: range(vec![a, b]),
            held: true,
        },
        Case {
            name: "a sequence range a move reordered",
            kind: "doc",
            history: moved(),
            candidate: range(vec![a, b]),
            held: false,
        },
        Case {
            name: "a sequence range read after the move",
            kind: "doc",
            history: moved(),
            candidate: range(vec![b, ordinal(2, 0, 0)]),
            held: true,
        },
        Case {
            name: "a sequence range from the gap after its first member",
            kind: "doc",
            history: sequence(),
            candidate: vec![
                touch(),
                AuthoredOperation::Require {
                    container: Some(list),
                    selector: Selector::SequenceRange {
                        from: gap(true, PositionAnchor::Position(a)),
                        to: gap(false, PositionAnchor::End),
                    },
                    holds: Holds::Placements(vec![b]),
                },
            ],
            held: true,
        },
    ]
}

/// A tree node, held and made stale by a later reparenting move.
fn tree_placed() -> Vec<Case> {
    let tree = ordinal(1, 0, 0);
    let node = ordinal(1, 1, 0);
    let planted = || {
        vec![
            (1, 0, published("tree", 6, ContainerKind::Tree, tree)),
            (
                1,
                1,
                vec![AuthoredOperation::TreeInsert {
                    container: Some(tree),
                    parent: None,
                    after: None,
                    value: text("n"),
                }],
            ),
        ]
    };
    let replanted = || {
        let mut history = planted();
        history.push((
            2,
            0,
            vec![
                AuthoredOperation::TreeInsert {
                    container: Some(tree),
                    parent: None,
                    after: None,
                    value: text("m"),
                },
                AuthoredOperation::TreeMove {
                    container: Some(tree),
                    node,
                    parent: Some(ordinal(2, 0, 0)),
                    after: None,
                },
            ],
        ));
        history
    };
    let rooted = || {
        vec![
            touch(),
            AuthoredOperation::Require {
                container: Some(tree),
                selector: Selector::Node(node),
                holds: Holds::Operation(Some(node)),
            },
        ]
    };
    vec![
        Case {
            name: "a node held by its insert",
            kind: "doc",
            history: planted(),
            candidate: rooted(),
            held: true,
        },
        Case {
            name: "a node a later move reparented",
            kind: "doc",
            history: replanted(),
            candidate: rooted(),
            held: false,
        },
    ]
}

/// Text ranges, held and made stale by a later retraction.
fn text_placed() -> Vec<Case> {
    let typed = ordinal(1, 0, 0);
    let written = || {
        vec![(
            1,
            0,
            vec![AuthoredOperation::TextInsert {
                container: None,
                after: None,
                text: "abc".to_owned(),
            }],
        )]
    };
    let struck = || {
        let mut history = written();
        history.push((
            2,
            0,
            vec![AuthoredOperation::TextRetract {
                container: None,
                scalars: vec![scalar(typed, 1)],
            }],
        ));
        history
    };
    let span = |from, members: Vec<u16>| {
        vec![
            AuthoredOperation::TextInsert {
                container: None,
                after: Some(scalar(typed, 2)),
                text: "x".to_owned(),
            },
            AuthoredOperation::Require {
                container: None,
                selector: Selector::TextRange {
                    from,
                    to: gap(false, PositionAnchor::End),
                },
                holds: Holds::Scalars(members.into_iter().map(|at| scalar(typed, at)).collect()),
            },
        ]
    };
    vec![
        Case {
            name: "a text range whose scalars are all shown",
            kind: "text",
            history: written(),
            candidate: span(gap(true, PositionAnchor::Start), vec![0, 1, 2]),
            held: true,
        },
        Case {
            name: "a text range a retraction thinned",
            kind: "text",
            history: struck(),
            candidate: span(gap(true, PositionAnchor::Start), vec![0, 1, 2]),
            held: false,
        },
        Case {
            name: "a text range after a scalar's gap",
            kind: "text",
            history: struck(),
            candidate: span(gap(true, PositionAnchor::Scalar(scalar(typed, 0))), vec![2]),
            held: true,
        },
    ]
}

fn root(kind: &str) -> ContainerKind {
    match kind {
        "set" => ContainerKind::Set,
        "text" => ContainerKind::Text,
        _ => ContainerKind::Map,
    }
}

fn authored(engine: &Engine, index: u8, counter: u64, operations: &[AuthoredOperation]) -> Vec<u8> {
    let header = GroupHeader {
        lineage: [0; 32],
        actor: actor(index),
        counter,
        epoch: 0,
        context_root: engine.context_root().expect("root"),
        context: engine.context_leaves().expect("leaves"),
    };
    encode_group(&header, operations).expect("encodes")
}

#[test]
fn the_device_judges_every_requirement_case_as_it_states() {
    for case in cases() {
        let mut engine = Engine::new(
            "0",
            &[Container {
                id: String::new(),
                kind: root(case.kind),
            }],
        )
        .expect("engine");
        for (index, counter, operations) in &case.history {
            let frame = authored(&engine, *index, *counter, operations);
            engine
                .deliver(&decode_group(&frame).expect("decodes"))
                .expect("delivers");
        }
        let candidate = authored(&engine, 9, 0, &case.candidate);
        let verdict = engine.require(&decode_requirements(&candidate).expect("decodes"));
        assert_eq!(verdict.is_ok(), case.held, "{}", case.name);
    }
}

/// Tree visits one node requirement spends beside `nodes` other nodes, each group well under the
/// group's operation bound.
fn node_requirement_visits(nodes: u64) -> usize {
    let tree = ordinal(1, 0, 0);
    let mut engine = Engine::new(
        "0",
        &[Container {
            id: String::new(),
            kind: ContainerKind::Map,
        }],
    )
    .expect("engine");
    let deliver = |engine: &mut Engine, counter: u64, operations: Vec<AuthoredOperation>| {
        let frame = authored(engine, 1, counter, &operations);
        engine
            .deliver(&decode_group(&frame).expect("decodes"))
            .expect("delivers");
    };
    deliver(
        &mut engine,
        0,
        published("tree", 6, ContainerKind::Tree, tree),
    );
    for batch in 0..nodes.div_ceil(64) {
        let count = (nodes - batch * 64).min(64);
        deliver(
            &mut engine,
            batch + 1,
            (0..count)
                .map(|_| AuthoredOperation::TreeInsert {
                    container: Some(tree),
                    parent: None,
                    after: None,
                    value: text("n"),
                })
                .collect(),
        );
    }
    let node = ordinal(1, 1, 0);
    let candidate = authored(
        &engine,
        9,
        0,
        &[
            touch(),
            AuthoredOperation::Require {
                container: Some(tree),
                selector: Selector::Node(node),
                holds: Holds::Operation(Some(node)),
            },
        ],
    );
    let requirements = decode_requirements(&candidate).expect("decodes");
    let tree = id(tree);
    assert!(engine.work(&tree).is_some());
    assert!(engine.require(&requirements).is_ok());
    engine.work(&tree).expect("a tree").visits
}

/// A node requirement reads the node it names: its work does not follow the tree's size.
#[test]
fn a_node_requirement_costs_one_node_whatever_the_tree_holds() {
    let small = node_requirement_visits(64);
    let large = node_requirement_visits(640);
    assert!(small <= 2, "visits at 64 nodes: {small}");
    assert_eq!(large, small, "visits at 640 nodes: {large}, at 64: {small}");
}
