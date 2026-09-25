//! A value round-trips through its one encoding, and the decoder admits only canonical bytes:
//! whatever it reads encodes back to exactly what it read.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};

use hegel::{generators as gs, Hegel, TestCase};
use value::{Shape, Value, Writer, MAX_DEPTH};

fn settings() -> hegel::Settings {
    hegel::Settings::new()
        .test_cases(300)
        .derandomize(true)
        .database(None)
}

/// Equal as encoded: a NaN equals the NaN it reads back as.
fn same(left: &Value, right: &Value) -> bool {
    left.encode() == right.encode()
}

fn nan(value: &Value) -> bool {
    match value {
        Value::Float64(value) => value.is_nan(),
        Value::Array(items) => items.iter().any(nan),
        Value::Object(fields) => fields.values().any(nan),
        _ => false,
    }
}

#[test]
fn every_value_round_trips_through_its_encoding() {
    let cases = AtomicUsize::new(0);
    Hegel::new(|tc: TestCase| {
        cases.fetch_add(1, Ordering::Relaxed);
        let value = Value::draw(&tc, 3);
        let bytes = value.encode();
        let read = Value::decode(&bytes).expect("its own encoding decodes");
        assert!(same(&read, &value));
        assert_eq!(read.encode(), bytes);
        if !nan(&value) {
            assert_eq!(read, value);
        }
    })
    .settings(settings())
    .run();
    assert!(
        cases.into_inner() >= 100,
        "the law ran on too few drawn values"
    );
}

#[test]
fn the_decoder_admits_only_canonical_bytes() {
    Hegel::new(|tc: TestCase| {
        let bytes = Value::draw(&tc, 3).encode();
        let mut changed = bytes.clone();
        let at = tc.draw(gs::integers::<usize>().max_value(bytes.len()));
        match tc.draw(gs::integers::<u8>().max_value(2)) {
            0 if at < bytes.len() => changed[at] = tc.draw(gs::integers::<u8>()),
            1 => changed.insert(at, tc.draw(gs::integers::<u8>())),
            _ => changed.truncate(at),
        }
        if let Ok(read) = Value::decode(&changed) {
            assert_eq!(read.encode(), changed);
        }
    })
    .settings(settings())
    .run();
}

#[test]
fn every_nan_encodes_as_one_and_no_other_nan_decodes() {
    let quiet = Value::Float64(f64::NAN).encode();
    let other = Value::Float64(f64::from_bits(0x7ff8_0000_0000_0001)).encode();
    assert_eq!(quiet, other);
    let mut forged = Writer::new();
    forged.byte(2);
    forged.f64(f64::from_bits(0xfff8_0000_0000_0000));
    assert!(Value::decode(&forged.finish()).is_err());
}

#[test]
fn object_fields_are_read_only_in_ascending_order_each_once() {
    let fields = |names: &[&str]| {
        let mut out = Writer::new();
        out.byte(8);
        out.count(names.len());
        for name in names {
            out.str(name);
            out.byte(0);
        }
        out.finish()
    };
    let object = Value::Object(BTreeMap::from([
        ("a".to_owned(), Value::Null),
        ("b".to_owned(), Value::Null),
    ]));
    assert_eq!(Value::decode(&fields(&["a", "b"])), Ok(object));
    assert!(Value::decode(&fields(&["b", "a"])).is_err());
    assert!(Value::decode(&fields(&["a", "a"])).is_err());
}

#[test]
fn nesting_past_the_depth_limit_is_refused_without_recursing_further() {
    let nested = |depth: usize| {
        let mut out = Writer::new();
        for _ in 0..depth {
            out.byte(7);
            out.count(1);
        }
        out.byte(0);
        out.finish()
    };
    assert!(Value::decode(&nested(MAX_DEPTH)).is_ok());
    assert!(Value::decode(&nested(MAX_DEPTH + 1)).is_err());
    assert!(Value::decode(&nested(100_000)).is_err());
}

#[test]
fn a_row_round_trips_under_its_shape_and_its_value_is_the_same_under_every_shape() {
    Hegel::new(|tc: TestCase| {
        let written = Shape::draw(&tc);
        let row = written.row(&tc);
        let bytes = written.encode(&row);
        let read = written.decode(&bytes).expect("its own encoding decodes");
        assert!(same(
            &Value::Object(read.clone()),
            &Value::Object(row.clone())
        ));
        assert_eq!(written.encode(&read), bytes);
        let changed = Shape::draw(&tc);
        let migrated = changed
            .decode(&changed.encode(&read))
            .expect("a row migrated to another shape decodes");
        assert!(same(&Value::Object(migrated), &Value::Object(row)));
    })
    .settings(settings())
    .run();
}

#[test]
fn a_row_decoder_admits_only_canonical_bytes() {
    Hegel::new(|tc: TestCase| {
        let shape = Shape::draw(&tc);
        let bytes = shape.encode(&shape.row(&tc));
        let mut changed = bytes.clone();
        let at = tc.draw(gs::integers::<usize>().max_value(bytes.len()));
        match tc.draw(gs::integers::<u8>().max_value(2)) {
            0 if at < bytes.len() => changed[at] = tc.draw(gs::integers::<u8>()),
            1 => changed.insert(at, tc.draw(gs::integers::<u8>())),
            _ => changed.truncate(at),
        }
        if let Ok(read) = shape.decode(&changed) {
            assert_eq!(shape.encode(&read), changed);
        }
    })
    .settings(settings())
    .run();
}

#[test]
fn a_row_names_no_field_twice() {
    let shape = Shape::new(["a".to_owned()]);
    let mut out = Writer::new();
    out.byte(0);
    out.count(1);
    out.str("a");
    out.byte(0);
    assert!(shape.decode(&out.finish()).is_err());
    let mut out = Writer::new();
    out.byte(0b10);
    out.count(0);
    assert!(shape.decode(&out.finish()).is_err());
}
