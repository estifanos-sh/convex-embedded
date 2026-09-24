use node::batch::{JsCountSpec, JsReadSpec, JsScalar, JsWriteBatch};
use node::schema::JsSchema;
use node::testkit::binding::Decode;

use crate::convert::{js_count_spec, js_read_spec, js_scalar, js_schema, js_write_batch};

/// The same files `crates/mobile` deserializes, decoded here into the objects napi hands the
/// `to_*` converters. Building them from that JSON rather than from a second set of literals is
/// what makes the two sides comparable at all: one file, two converter families, and every
/// `Option` resolved as napi resolves an absent or null JS property.
const SCHEMA_FIXTURE: &str = include_str!("../../../fixtures/schema.json");
const SCALAR_FIXTURE: &str = include_str!("../../../fixtures/scalar.json");
const READ_FIXTURE: &str = include_str!("../../../fixtures/read.json");
const WRITE_FIXTURE: &str = include_str!("../../../fixtures/write.json");

#[test]
fn resolves_every_shared_schema_fixture_case_to_its_recorded_golden() {
    compare(SCHEMA_FIXTURE, |case| {
        outcome(js_schema(&case["schema"]).and_then(JsSchema::decode))
    });
}

#[test]
fn resolves_every_shared_scalar_fixture_case_to_its_recorded_golden() {
    compare(SCALAR_FIXTURE, |case| {
        outcome(JsScalar::decode(js_scalar(&case["scalar"])))
    });
}

#[test]
fn resolves_every_shared_read_fixture_case_to_its_recorded_golden() {
    compare(READ_FIXTURE, |case| {
        let spec = &case["spec"];
        match case["kind"].as_str().expect("case declares a shape") {
            "read" => outcome(js_read_spec(spec).and_then(JsReadSpec::decode)),
            _ => outcome(js_count_spec(spec).and_then(JsCountSpec::decode)),
        }
    });
}

#[test]
fn resolves_every_shared_write_fixture_case_to_its_recorded_golden() {
    compare(WRITE_FIXTURE, |case| {
        outcome(js_write_batch(&case["batch"]).and_then(JsWriteBatch::decode))
    });
}

fn compare(fixture: &str, resolve: impl Fn(&serde_json::Value) -> (&'static str, String)) {
    let fixture: serde_json::Value = serde_json::from_str(fixture).expect("fixture parses");
    let cases = fixture["cases"].as_array().expect("fixture declares cases");
    assert!(!cases.is_empty());
    // Every case is compared before anything is asserted: a differential fixture that stops at
    // its first divergence reports one drift and hides the rest.
    let mut drift = Vec::new();
    for case in cases {
        let name = case["name"].as_str().expect("case declares a name");
        let expected = &case["node"];
        let (key, actual) = resolve(case);
        if expected[key].as_str() != Some(actual.as_str()) {
            drift.push(format!(
                "{name}\n  recorded {expected}\n  actual   {{\"{key}\": {actual:?}}}"
            ));
        }
    }
    assert!(drift.is_empty(), "\n{}", drift.join("\n"));
}

fn outcome<T: std::fmt::Debug>(result: napi::Result<T>) -> (&'static str, String) {
    match result {
        Ok(value) => ("value", format!("{value:?}")),
        Err(error) => ("error", error.reason),
    }
}
