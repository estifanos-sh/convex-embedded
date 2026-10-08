use crate::author;

use merge::protocol::{CanonicalValue, ObjectEntry};
use merge::{Author, GroupHeader};

fn author() -> Author {
    Author::new(
        GroupHeader {
            lineage: [0; 32],
            actor: [0x31; 16],
            counter: 1,
            context_root: merge::engine::empty_context_root(&[0; 32]),
            witness: merge::witness::Witness::default(),
        },
        merge::protocol::ContainerKind::Map,
        std::sync::Arc::new(author::Observed::default()),
    )
    .expect("author")
}

#[test]
fn malformed_canonical_values_are_refused_without_consuming_an_ordinal() {
    let mut author = author();
    let invalid = [
        CanonicalValue::Integer {
            value: "1".repeat(1_000),
        },
        CanonicalValue::Float {
            bits: "7FF8000000000000".to_owned(),
        },
        CanonicalValue::Float {
            bits: "7ff0000000000001".to_owned(),
        },
        CanonicalValue::Float {
            bits: "10000000000000000".to_owned(),
        },
        CanonicalValue::Bytes {
            base64: "not base64".to_owned(),
        },
        CanonicalValue::Object {
            entries: vec![
                ObjectEntry {
                    key: "b".to_owned(),
                    value: CanonicalValue::Null,
                },
                ObjectEntry {
                    key: "a".to_owned(),
                    value: CanonicalValue::Null,
                },
            ],
        },
        CanonicalValue::Object {
            entries: vec![
                ObjectEntry {
                    key: "a".to_owned(),
                    value: CanonicalValue::Null,
                },
                ObjectEntry {
                    key: "a".to_owned(),
                    value: CanonicalValue::Null,
                },
            ],
        },
    ];
    for value in invalid {
        assert!(author.map_assign(None, "invalid", value).is_err());
    }
    author
        .map_assign(
            None,
            "valid",
            CanonicalValue::Integer {
                value: "1".to_owned(),
            },
        )
        .expect("valid value");
    assert_eq!(author.finish().expect("finish").operation_ids.len(), 1);
}

fn drawn(tc: &hegel::TestCase, depth: usize) -> CanonicalValue {
    use hegel::generators as gs;
    let text = |tc: &hegel::TestCase| tc.draw(gs::text().max_size(4));
    match tc.draw(gs::integers::<u8>().max_value(if depth == 0 { 6 } else { 8 })) {
        0 => CanonicalValue::Null,
        1 => CanonicalValue::Boolean {
            value: tc.draw(gs::booleans()),
        },
        2 => CanonicalValue::String { value: text(tc) },
        3 => CanonicalValue::Integer { value: text(tc) },
        4 => CanonicalValue::Float { bits: text(tc) },
        5 => CanonicalValue::Bytes { base64: text(tc) },
        6 => CanonicalValue::Container {
            container_id: text(tc),
            kind: merge::protocol::ContainerKind::decode(tc.draw(gs::sampled_from(vec![
                "cell", "count", "set", "map", "sequence", "text", "tree",
            ])))
            .expect("a kind name"),
        },
        7 => CanonicalValue::Array {
            items: (0..tc.draw(gs::integers::<usize>().max_value(3)))
                .map(|_| drawn(tc, depth - 1))
                .collect(),
        },
        _ => CanonicalValue::Object {
            entries: (0..tc.draw(gs::integers::<usize>().max_value(3)))
                .map(|_| ObjectEntry {
                    key: text(tc),
                    value: drawn(tc, depth - 1),
                })
                .collect(),
        },
    }
}

/// A value's observation spells exactly the canonical text a set keys the value by, field for
/// field and in the same order, for any drawn value.
#[test]
fn an_observed_value_spells_its_canonical_text() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let value = drawn(&tc, 3);
        assert_eq!(
            value.observe().to_string(),
            serde_json::to_string(&value).unwrap()
        );
    })
    .settings(testkit::settings(200))
    .run();
}
