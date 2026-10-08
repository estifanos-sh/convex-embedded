use merge::{
    decode_group, encode_group,
    protocol::{Container, ContainerKind},
    AuthoredOperation, Engine, GroupHeader,
};

fn engine() -> Engine {
    Engine::new(&[Container {
        id: String::new(),
        kind: ContainerKind::Text,
    }])
}

fn push(engine: &mut Engine, counter: u64, operations: &[AuthoredOperation]) -> [u8; 26] {
    let frame = encode_group(
        &GroupHeader {
            lineage: [0; 32],
            actor: [0x55; 16],
            counter,
            context_root: engine.context_root(),
            witness: engine.context_witness(&[0x55; 16]),
        },
        operations,
    )
    .unwrap();
    let group = decode_group(&frame).unwrap();
    let operation = merge::raw_position(&format!("{}:0", group.id)).unwrap();
    engine.deliver(&group);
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
                .text_scalars("", 0)
                .unwrap()
                .map(|scalar| scalar.value)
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
                .text_scalars("", 1)
                .unwrap()
                .next()
                .unwrap()
                .value,
            'B'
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
fn select_identity_and_name_reads_follow_rank_indexes() {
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
        text.materialized().text_scalar_at("", 0).expect("text");
        text.work("").expect("text work");
        {
            assert!(text.names().scalar(&unknown).is_none());
            assert_eq!(text.names().scalar(&raw).as_deref(), Some(name.as_str()));
            assert_eq!(
                text.materialized()
                    .text_scalar_at("", last)
                    .unwrap()
                    .unwrap()
                    .scalar_id
                    .as_str(),
                name
            );
        }
        let spent = text.work("").expect("text work");
        spent.visits + spent.predicates + spent.schedule
    };
    let small = measure(1_000);
    let large = measure(16_000);
    println!("cost matrix: select/get/name text n=1000 work={small} | n=16000 work={large}");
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
            context_root: engine.context_root(),
            witness: engine.context_witness(&[actor; 16]),
        },
        operations,
    )
    .unwrap()
}

fn delivered(engine: &mut Engine, frame: &[u8]) -> [u8; 26] {
    let group = decode_group(frame).unwrap();
    engine.deliver(&group);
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
