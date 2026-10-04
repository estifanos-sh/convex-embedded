use merge::{
    decode_group, encode_group,
    engine::MaterializedPositionAnchor,
    protocol::{Container, ContainerKind},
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

fn push(engine: &mut Engine, counter: u64, operations: &[AuthoredOperation]) -> [u8; 26] {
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

fn scalar(operation: [u8; 26], offset: u16) -> [u8; 28] {
    let mut scalar = [0; 28];
    scalar[..26].copy_from_slice(&operation);
    scalar[26..].copy_from_slice(&offset.to_be_bytes());
    scalar
}

fn chain(interior: u64) -> (Engine, Vec<[u8; 26]>) {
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
    let mut raw = [0; 26];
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

fn authored(engine: &Engine, actor: u8, counter: u64, operations: &[AuthoredOperation]) -> Vec<u8> {
    encode_group(
        &GroupHeader {
            lineage: [0; 32],
            actor: [actor; 16],
            counter,
            epoch: 1,
            context_root: engine.context_root().unwrap(),
            witness: engine.context_witness(&[actor; 16]).unwrap(),
        },
        operations,
    )
    .unwrap()
}

fn delivered(engine: &mut Engine, frame: &[u8]) -> [u8; 26] {
    let group = decode_group(frame).unwrap();
    engine.deliver(&group).unwrap();
    merge::raw_position(&format!("{}:0", group.id)).unwrap()
}

/// The last offset a scalar identity spells, 65,535, ends its insertion like any other. A mark
/// whose author never saw what was inserted after that offset, ending on it or starting there,
/// covers exactly what it names, and the text reads whole around it.
#[test]
fn a_mark_at_the_last_offset_covers_what_it_names() {
    use merge::protocol::{CanonicalValue, MarkBoundaryAffinity, TextMarkAffinity};
    let mut text = engine();
    let inserted = authored(
        &text,
        0x55,
        0,
        &[AuthoredOperation::TextInsert {
            container: None,
            after: None,
            text: "a".repeat(65_536),
        }],
    );
    let full = delivered(&mut text, &inserted);
    let last = scalar(full, u16::MAX);
    let mark = |key: &str, scalars: Vec<[u8; 28]>| AuthoredOperation::TextMarkAssign {
        container: None,
        scalars,
        key: key.to_owned(),
        value: CanonicalValue::Boolean { value: true },
        affinity: TextMarkAffinity {
            start: MarkBoundaryAffinity::Fixed,
            end: MarkBoundaryAffinity::Fixed,
        },
    };
    let ending = authored(
        &text,
        0x55,
        1,
        &[mark("ending", vec![scalar(full, u16::MAX - 1), last])],
    );
    let alone = authored(&text, 0x55, 1, &[mark("alone", vec![last])]);
    let after = authored(
        &text,
        0x66,
        0,
        &[AuthoredOperation::TextInsert {
            container: None,
            after: Some(last),
            text: "y".to_owned(),
        }],
    );
    delivered(&mut text, &after);
    for (frame, key) in [(ending, "ending"), (alone, "alone")] {
        let mut marked = text.clone();
        delivered(&mut marked, &frame);
        let read: Vec<_> = marked
            .materialized()
            .text_scalars("", 65_533)
            .unwrap()
            .map(|scalar| {
                let keys: Vec<_> = scalar.marks.iter().map(|mark| mark.key.clone()).collect();
                (scalar.value, keys)
            })
            .collect();
        let on = |covered: bool| {
            if covered {
                vec![key.to_owned()]
            } else {
                vec![]
            }
        };
        assert_eq!(
            read,
            [
                ('a', vec![]),
                ('a', on(key == "ending")),
                ('a', on(true)),
                ('y', vec![]),
            ],
            "{key}"
        );
    }
}
