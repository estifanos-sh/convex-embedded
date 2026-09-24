fn deep_tree(depth: usize) -> serde_json::Value {
    let mut node = None;
    for level in (0..depth).rev() {
        let mut fields = serde_json::Map::new();
        fields.insert(
            "children".to_owned(),
            serde_json::Value::Array(node.into_iter().collect()),
        );
        fields.insert(
            "id".to_owned(),
            serde_json::Value::String(format!("generated:{level}")),
        );
        fields.insert(
            "value".to_owned(),
            serde_json::Value::String(level.to_string()),
        );
        node = Some(serde_json::Value::Object(fields));
    }
    serde_json::Value::Array(node.into_iter().collect())
}

#[test]
fn node_serializes_a_deep_projected_tree_without_recursive_serde() {
    let encoded = storage::MergeProjectedValue::decode(deep_tree(2048)).into_json();
    assert_eq!(encoded.matches("\"id\":").count(), 2048);
    assert!(encoded.contains("generated:0"));
    assert!(encoded.contains("generated:2047"));

    let mut table = serde_json::Map::new();
    table.insert("generated".to_owned(), deep_tree(2048));
    let observation = storage::MergeObservation {
        kind: storage::MergeFieldKind::Doc,
        epoch: 7,
        version: 11,
        observation: serde_json::Value::Object(table),
    }
    .into_json();
    assert_eq!(observation.matches("\"id\":").count(), 2048);
    assert!(observation.contains("\"epoch\":7"));
    assert!(observation.contains("\"version\":11"));
}
