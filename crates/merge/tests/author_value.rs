use merge::protocol::{CanonicalValue, ObjectEntry};
use merge::{GroupAuthor, GroupAuthorView, GroupHeader};

fn author() -> GroupAuthor {
    GroupAuthor::new(
        GroupHeader {
            actor: [0x31; 16],
            counter: 1,
            epoch: 7,
            context_root: merge::engine::empty_context_root(7),
            context: Vec::new(),
        },
        GroupAuthorView::from_observation(
            merge::protocol::ContainerKind::Map,
            &serde_json::json!({"": {"kind": "map", "entries": {}}}),
        )
        .expect("root view"),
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
