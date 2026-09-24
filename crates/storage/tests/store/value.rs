use storage::ColValue;

/// The shared fixture pins what both bindings do with a well-formed marker. This pins the one
/// thing only the escaped path can get wrong: a marker that is not exactly sixteen hexadecimal
/// digits names no double, and must be refused rather than read as some other one.
#[test]
fn a_float_marker_carries_its_bits_and_a_malformed_one_is_refused() {
    let value: ColValue = serde_json::from_str(r#"{"real":{"$float":"7ff8000000000000"}}"#)
        .expect("a marker of sixteen hexadecimal digits decodes");
    assert!(matches!(value, ColValue::Real(real) if real.is_nan()));

    for marker in ["7ff800000000000", "7ff80000000000000", "7ff800000000000z"] {
        let payload = format!(r#"{{"real":{{"$float":"{marker}"}}}}"#);
        let error =
            serde_json::from_str::<ColValue>(&payload).expect_err("a malformed marker is refused");
        assert!(error.to_string().contains("16 hexadecimal digits"));
    }
}
