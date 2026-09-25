use base64::Engine as _;
use napi::bindgen_prelude::Uint8Array;
use node::batch::{JsScalar, JsWriteBatch};
use node::schema::JsSchema;
use node::testkit::binding::{
    col_keys, commit_result, merge_manifest, merge_materialization, Decode,
};
use storage::ColValue;

use crate::convert::{js_scalar, js_schema, js_write_batch};

/// One drawn scalar: its tagged spelling as the TypeScript side sends it, and the column value
/// the binding must decode it to.
fn scalar(tc: &hegel::TestCase) -> (serde_json::Value, ColValue) {
    use hegel::generators as gs;
    use hegel::Generator;
    match tc.draw(gs::integers::<u8>().max_value(5)) {
        0 => {
            let text: String = tc.draw(gs::text());
            (serde_json::json!({ "text": text }), ColValue::Text(text))
        }
        1 => {
            let int = tc.draw(gs::integers::<i64>());
            (
                serde_json::json!({ "int": int.to_string() }),
                ColValue::Integer(int),
            )
        }
        2 => {
            let bits = if tc.draw(gs::booleans()) {
                tc.draw(
                    gs::sampled_from(vec![
                        0x8000_0000_0000_0000_u64,
                        0x7ff8_0000_0000_0000,
                        0x7ff0_0000_0000_0000,
                        0xfff0_0000_0000_0000,
                    ])
                    .print_as_debug(),
                )
            } else {
                tc.draw(gs::integers::<u64>())
            };
            let real = f64::from_bits(bits);
            (
                serde_json::json!({ "real": { "$float": format!("{:016x}", real.to_bits()) } }),
                ColValue::Real(real),
            )
        }
        3 => {
            let flag = tc.draw(gs::booleans());
            (serde_json::json!({ "bool": flag }), ColValue::Bool(flag))
        }
        4 => (serde_json::json!({ "undef": true }), ColValue::Undefined),
        _ => (serde_json::json!({}), ColValue::Null),
    }
}

fn same(left: &ColValue, right: &ColValue) -> bool {
    match (left, right) {
        (ColValue::Real(left), ColValue::Real(right)) => left.to_bits() == right.to_bits(),
        _ => left == right,
    }
}

/// Length-prefixed column keys decode to the keys they carry; a trailing byte or a cut refuses.
fn assert_column_keys(tc: &hegel::TestCase) {
    use hegel::generators as gs;
    let keys: Vec<Vec<u8>> =
        tc.draw(gs::vecs(gs::vecs(gs::integers::<u8>()).max_size(6)).max_size(4));
    let mut encoded = u32::try_from(keys.len())
        .expect("count")
        .to_le_bytes()
        .to_vec();
    for key in &keys {
        encoded.extend(u32::try_from(key.len()).expect("length").to_le_bytes());
        encoded.extend(key);
    }
    assert_eq!(
        col_keys(&Uint8Array::new(encoded.clone())).expect("keys decode"),
        keys
    );
    let mut trailing = encoded.clone();
    trailing.push(tc.draw(gs::integers::<u8>()));
    assert_eq!(
        col_keys(&Uint8Array::new(trailing))
            .expect_err("a trailing byte refuses")
            .reason,
        "encoded column key payload has 1 trailing bytes"
    );
    if !keys.is_empty() {
        let cut = encoded[..encoded.len() - 1].to_vec();
        assert!(col_keys(&Uint8Array::new(cut)).is_err());
    }
}

/// The napi encoders carry drawn payload bytes out unchanged.
fn assert_encoders(payload: &[u8]) {
    let commit = commit_result(
        storage::CommitResult {
            commit_seq: 2,
            commit_ts: Some(2),
            changed_tables: vec!["documents".to_owned()],
            changes: Vec::new(),
            wal_checkpoint_due: false,
            merge_ops: vec![storage::MergeWireOp {
                effect_id: "effect:1".to_owned(),
                actor_id: "00000000000000000000000000000001".to_owned(),
                table: "documents".to_owned(),
                row_id: "documents:1".to_owned(),
                field: "body".to_owned(),
                kind: storage::MergeFieldKind::Text,
                paged: false,
                payload: payload.to_vec(),
                hash: "hash:1".to_owned(),
                intent: serde_json::json!({ "op": "splice", "index": 0, "delete": 0, "insert": "x" }),
            }],
        },
        true,
    );
    assert_eq!(commit.commit_ts.as_deref(), Some("2"));
    assert_eq!(commit.merge_ops[0].kind, "text");
    assert_eq!(
        commit.merge_ops[0].payload,
        base64::engine::general_purpose::STANDARD.encode(payload)
    );

    let manifest = merge_manifest(storage::MergeFieldManifest {
        table: "documents".to_owned(),
        row_id: "documents:1".to_owned(),
        field: "body".to_owned(),
        kind: storage::MergeFieldKind::Text,
        epoch: 2,
        version: 2,
        frontier: payload.to_vec(),
        accepted_frontier: payload.to_vec(),
        accepted_cursor: None,
        checkpoint: None,
        held: true,
    });
    assert_eq!(manifest.kind, "text");
    assert_eq!(manifest.frontier.to_vec(), payload);
    let materialized = merge_materialization(storage::MergeMaterialization {
        field: "body".to_owned(),
        kind: storage::MergeFieldKind::Text,
        bytes: payload.to_vec(),
        hash: "materialized:1".to_owned(),
    });
    assert_eq!(materialized.kind, "text");
    assert_eq!(materialized.bytes.to_vec(), payload);
}

/// Every value the TypeScript side can hand the napi converters reaches the store as the value it
/// spells: tagged scalars bit for bit (NaN, −0 and the infinities included), a write batch carrying
/// them as columns, and the length-prefixed column keys, whose trailing or truncated bytes refuse.
#[test]
fn drawn_values_cross_the_napi_converters_as_they_are_spelled() {
    use hegel::generators as gs;
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let scalars: Vec<(serde_json::Value, ColValue)> = (0..tc
            .draw(gs::integers::<usize>().min_value(1).max_value(6)))
            .map(|_| scalar(&tc))
            .collect();
        for (spelled, expected) in &scalars {
            let decoded = JsScalar::decode(js_scalar(spelled)).expect("a tagged scalar decodes");
            assert!(same(&decoded, expected), "{spelled} decoded as {decoded:?}");
        }
        let cols: Vec<serde_json::Value> = scalars
            .iter()
            .enumerate()
            .map(|(index, (spelled, _))| {
                let mut col = spelled.clone();
                col["name"] = serde_json::json!(format!("c{index}"));
                col
            })
            .collect();
        let payload: Vec<u8> = tc.draw(gs::vecs(gs::integers::<u8>()).max_size(8));
        let batch = serde_json::json!({
            "docWrites": [{
                "table": "documents",
                "id": "documents:1",
                "data": "{}",
                "cols": cols,
                "creationTime": 1,
            }],
            "deletes": [],
            "mergeOps": [{
                "table": "documents",
                "id": "documents:1",
                "field": "body",
                "kind": "field.merge",
                "update": payload,
            }],
        });
        JsWriteBatch::decode(js_write_batch(&batch).expect("write batch shape"))
            .expect("a write batch of drawn columns decodes");
        let mut missing = batch;
        missing["docWrites"][0]
            .as_object_mut()
            .expect("doc write")
            .remove("id");
        assert_eq!(
            js_write_batch(&missing)
                .and_then(JsWriteBatch::decode)
                .expect_err("a write without an id refuses")
                .reason,
            "Missing field `id`"
        );

        let names: Vec<String> = tc.draw(gs::vecs(gs::text().min_size(1).max_size(8)).max_size(4));
        let schema = serde_json::json!({
            "hash": "drawn",
            "tables": [{
                "name": "documents",
                "placement": "replicated",
                "columns": names.iter().map(|name| serde_json::json!({ "name": name })).collect::<Vec<_>>(),
                "mergeFields": [{ "field": "body", "kind": "text" }],
                "localFields": [],
                "indexes": [],
            }],
        });
        JsSchema::decode(js_schema(&schema).expect("schema shape")).expect("a drawn schema decodes");
        assert_column_keys(&tc);
        assert_encoders(&payload);
    })
    .settings(
        hegel::Settings::new()
            .test_cases(200)
            .derandomize(true)
            .database(None),
    )
    .run();
}
