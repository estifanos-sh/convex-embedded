use merge::{
    decode_group, encode_group,
    engine::MaterializedPositionAnchor,
    protocol::{CanonicalValue, Container, ContainerKind, MarkBoundaryAffinity, TextMarkAffinity},
    token::{PositionAffinity, PositionKind},
    AuthoredOperation, Engine, GroupHeader,
};

fn engine() -> Engine {
    Engine::new(
        "1",
        &[Container {
            id: String::new(),
            kind: ContainerKind::Text,
        }],
    )
    .unwrap()
}

fn push(engine: &mut Engine, counter: u64, operations: &[AuthoredOperation]) -> [u8; 25] {
    let frame = encode_group(
        &GroupHeader {
            lineage: [0; 32],
            actor: [0x55; 16],
            counter,
            epoch: 1,
            context_root: engine.context_root().unwrap(),
            witness: engine.context_witness(&[0x55; 16]).unwrap(),
        },
        operations,
    )
    .unwrap();
    let group = decode_group(&frame).unwrap();
    let operation = merge::raw_position(&format!("{}:0", group.id)).unwrap();
    engine.deliver(&group).unwrap();
    operation
}

fn scalar(operation: [u8; 25], offset: u16) -> [u8; 27] {
    let mut scalar = [0; 27];
    scalar[..25].copy_from_slice(&operation);
    scalar[25..].copy_from_slice(&offset.to_be_bytes());
    scalar
}

fn range(operation: [u8; 25]) -> [u8; 27] {
    scalar(operation, 0)
}

fn chain(interior: u64) -> (Engine, Vec<[u8; 25]>) {
    let mut text = engine();
    let mut after = None;
    let mut operations = Vec::new();
    for counter in 0..interior + 2 {
        let value = if counter == 0 {
            "A"
        } else if counter == interior + 1 {
            "B"
        } else {
            "x"
        };
        let operation = push(
            &mut text,
            counter,
            &[AuthoredOperation::TextInsert {
                container: None,
                after,
                text: value.to_owned(),
            }],
        );
        after = Some(scalar(operation, 0));
        operations.push(operation);
    }
    (text, operations)
}

#[test]
fn symbolic_fixture_names_keep_their_wire_identity_lookup() {
    let mut text = engine();
    let actor = merge::bytes::hex(&[0x55; 16]);
    text.deliver(&merge::protocol::Group {
        lineage: [0; 32],
        id: "symbolic-group".to_owned(),
        actor_id: actor,
        counter: "0".to_owned(),
        epoch: "1".to_owned(),
        dependency_group_ids: Vec::new(),
        context_root: None,
        witness: merge::witness::Witness::default(),
        operations: vec![merge::protocol::Operation::TextInsert {
            id: "symbolic-insert".to_owned(),
            container_id: String::new(),
            after_scalar_id: None,
            text: "x".to_owned(),
        }],
    })
    .unwrap();
    let mut raw = [0; 25];
    raw[..16].fill(0x55);
    assert_eq!(text.names().operation(&raw), Some("symbolic-insert"));
    raw[..16].fill(0x66);
    assert_eq!(text.names().operation(&raw), None);
}

#[test]
#[cfg(feature = "testkit")]
fn two_visible_scalars_skip_a_growing_retracted_interior() {
    let measure = |size: u64| {
        let (mut text, operations) = chain(size);
        let interior = operations[1..operations.len() - 1]
            .iter()
            .map(|operation| scalar(*operation, 0))
            .collect::<Vec<_>>();
        for (batch, scalars) in interior.chunks(256).enumerate() {
            push(
                &mut text,
                size + 2 + u64::try_from(batch).unwrap(),
                &[AuthoredOperation::TextRetract {
                    container: None,
                    scalars: scalars.to_vec(),
                }],
            );
        }
        let page = || {
            let value = text
                .materialized()
                .text_cursor("", 0)
                .unwrap()
                .map(|span| span.text)
                .collect::<String>();
            assert_eq!(value, "AB");
            std::hint::black_box(value);
        };
        text.work("").expect("text work");
        page();
        let spent = text.work("").expect("text work");
        let work = spent.visits + spent.predicates + spent.schedule;
        assert_eq!(
            text.materialized()
                .text_cursor("", 1)
                .unwrap()
                .next()
                .unwrap()
                .text,
            "B"
        );
        work
    };
    let small = measure(1_000);
    let large = measure(16_000);
    println!(
        "cost matrix: two-scalar page text hidden=1000 work={small} | hidden=16000 work={large}"
    );
    assert!(
        large < small.max(1) * 4,
        "page traversed hidden retained history: {small} at 1k, {large} at 16k"
    );
}

#[test]
#[cfg(feature = "testkit")]
fn stable_position_select_and_identity_reads_follow_rank_indexes() {
    let measure = |size: u64| {
        let mut text = engine();
        let mut after = None;
        for counter in 0..size {
            let operation = push(
                &mut text,
                counter,
                &[AuthoredOperation::TextInsert {
                    container: None,
                    after,
                    text: "x".to_owned(),
                }],
            );
            after = Some(scalar(operation, 0));
        }
        let raw = after.unwrap();
        let name = text.names().scalar(&raw).unwrap();
        let mut unknown = raw;
        unknown[..16].fill(0x66);
        let last = usize::try_from(size - 1).unwrap();
        text.materialized().text_length("").expect("text length");
        text.work("").expect("text work");
        {
            assert!(text.names().scalar(&unknown).is_none());
            assert_eq!(text.names().scalar(&raw).as_deref(), Some(name.as_str()));
            assert_eq!(
                text.materialized()
                    .position_index(
                        "",
                        None,
                        PositionKind::Text,
                        PositionAffinity::Right,
                        MaterializedPositionAnchor::Scalar(&name)
                    )
                    .unwrap(),
                Some(last)
            );
            assert_eq!(
                text.materialized()
                    .position_index(
                        "",
                        None,
                        PositionKind::Text,
                        PositionAffinity::Left,
                        MaterializedPositionAnchor::End
                    )
                    .unwrap(),
                Some(last + 1)
            );
            assert_eq!(
                text.materialized()
                    .text_scalar_at("", last)
                    .unwrap()
                    .unwrap()
                    .scalar_id
                    .as_str(),
                name
            );
            assert_eq!(
                text.materialized()
                    .text_scalar("", &name)
                    .unwrap()
                    .unwrap()
                    .value,
                'x'
            );
        }
        let spent = text.work("").expect("text work");
        spent.visits + spent.predicates + spent.schedule
    };
    let small = measure(1_000);
    let large = measure(16_000);
    println!("cost matrix: rank/select/get/name text n=1000 work={small} | n=16000 work={large}");
    assert!(
        large < small.max(1) * 4,
        "point operation traversed retained history: {small} at 1k, {large} at 16k"
    );
}

#[test]
fn hidden_anchor_ranks_survive_retraction_and_visibility_resurrection() {
    let mut text = engine();
    let insertion = push(
        &mut text,
        0,
        &[AuthoredOperation::TextInsert {
            container: None,
            after: None,
            text: "A🙂B".to_owned(),
        }],
    );
    let anchor = text.names().scalar(&scalar(insertion, 1)).unwrap();
    let retract = push(
        &mut text,
        1,
        &[AuthoredOperation::TextRetract {
            container: None,
            scalars: vec![scalar(insertion, 1)],
        }],
    );
    for affinity in [PositionAffinity::Left, PositionAffinity::Right] {
        assert_eq!(
            text.materialized()
                .position_index(
                    "",
                    None,
                    PositionKind::Text,
                    affinity,
                    MaterializedPositionAnchor::Scalar(&anchor)
                )
                .unwrap(),
            Some(1)
        );
    }
    assert!(text
        .materialized()
        .text_scalar("", &anchor)
        .unwrap()
        .is_none());
    push(
        &mut text,
        2,
        &[AuthoredOperation::GroupVisibilityAssign {
            group: retract[..24].try_into().unwrap(),
            visible: false,
        }],
    );
    assert_eq!(
        text.materialized()
            .text_scalar_at("", 1)
            .unwrap()
            .unwrap()
            .value,
        '🙂'
    );
    assert_eq!(
        text.materialized()
            .position_index(
                "",
                None,
                PositionKind::Text,
                PositionAffinity::Left,
                MaterializedPositionAnchor::Scalar(&anchor)
            )
            .unwrap(),
        Some(2)
    );
    assert_eq!(
        text.materialized()
            .position_index(
                "",
                None,
                PositionKind::Text,
                PositionAffinity::Right,
                MaterializedPositionAnchor::Scalar(&anchor)
            )
            .unwrap(),
        Some(1)
    );
}

#[test]
fn marked_hidden_interior_resurrects_in_a_fork_without_changing_its_base() {
    let (mut base, operations) = chain(256);
    let retract = push(
        &mut base,
        258,
        &[AuthoredOperation::TextRetract {
            container: None,
            scalars: operations[1..257].iter().copied().map(range).collect(),
        }],
    );
    push(
        &mut base,
        259,
        &[AuthoredOperation::TextMarkAssign {
            container: None,
            scalars: [operations[0], operations[257]]
                .into_iter()
                .map(range)
                .collect(),
            key: "strong".to_owned(),
            value: CanonicalValue::Boolean { value: true },
            affinity: TextMarkAffinity {
                start: MarkBoundaryAffinity::Fixed,
                end: MarkBoundaryAffinity::Fixed,
            },
        }],
    );
    let before = base.observe();
    let old_anchor = base.names().scalar(&scalar(operations[128], 0)).unwrap();
    let mut fork = base.clone();
    push(
        &mut fork,
        260,
        &[AuthoredOperation::GroupVisibilityAssign {
            group: retract[..24].try_into().unwrap(),
            visible: false,
        }],
    );
    let spans = fork
        .materialized()
        .text_cursor("", 0)
        .unwrap()
        .collect::<Vec<_>>();
    assert_eq!(
        spans
            .iter()
            .map(|span| span.text.as_str())
            .collect::<String>(),
        format!("A{}B", "x".repeat(256))
    );
    assert_eq!(
        spans
            .iter()
            .filter(|span| !span.marks.is_empty())
            .map(|span| span.text.as_str())
            .collect::<Vec<_>>(),
        ["A", "B"]
    );
    assert_eq!(
        fork.materialized()
            .position_index(
                "",
                None,
                PositionKind::Text,
                PositionAffinity::Right,
                MaterializedPositionAnchor::Scalar(&old_anchor)
            )
            .unwrap(),
        Some(128)
    );
    assert_eq!(
        base.materialized()
            .position_index(
                "",
                None,
                PositionKind::Text,
                PositionAffinity::Right,
                MaterializedPositionAnchor::Scalar(&old_anchor)
            )
            .unwrap(),
        Some(1)
    );
    assert!(base
        .materialized()
        .text_scalar("", &old_anchor)
        .unwrap()
        .is_none());
    assert_eq!(
        base.materialized()
            .text_cursor("", 0)
            .unwrap()
            .map(|span| span.text)
            .collect::<String>(),
        "AB"
    );
    assert_eq!(base.observe(), before);
}
