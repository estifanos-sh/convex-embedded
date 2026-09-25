use serde_json::{json, Value as JsonValue};

fn request(size: i64) -> Result<String, String> {
    remote::testkit::envelope(
        &json!({
            "request": "upload",
            "localStorageId": "blob",
            "sha256": "digest",
            "size": size,
            "runtime": { "schemaHash": "s", "moduleGraphHash": "m", "contractId": "c" },
        })
        .to_string(),
    )
}

#[test]
fn an_upload_of_a_safe_size_is_requested() {
    for size in [0, 3, 9_007_199_254_740_991] {
        let args: JsonValue = serde_json::from_str(&request(size).unwrap()).unwrap();
        assert_eq!(args["localStorageId"], "blob", "size {size}");
    }
}

#[test]
fn an_upload_of_an_unsafe_size_is_refused() {
    for size in [-1, 9_007_199_254_740_992] {
        let refusal = request(size).unwrap_err();
        assert!(refusal.contains("safe integer"), "size {size}: {refusal}");
    }
}
