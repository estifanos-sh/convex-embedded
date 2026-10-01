//! The Convex JSON codec: every settled value round-trips through its text, the document bound
//! measures that text without writing it, and nothing nested deeper than the store reads back is
//! taken.

use hegel::generators as gs;
use hegel::{Hegel, TestCase};
use storage::{json, StorageError, Value};
use value::MAX_DEPTH;

fn settings() -> hegel::Settings {
    hegel::Settings::new()
        .test_cases(300)
        .derandomize(true)
        .database(None)
}

fn settled(value: &Value) -> bool {
    match value {
        Value::CommitTs => false,
        Value::Array(items) => items.iter().all(settled),
        Value::Object(fields) => fields.values().all(settled),
        _ => true,
    }
}

#[test]
fn a_value_s_size_is_the_length_of_its_text() {
    Hegel::new(|tc: TestCase| {
        let value = Value::draw(&tc, 3);
        assert_eq!(json::size(&value), json::text(&value).len());
    })
    .settings(settings())
    .run();
}

#[test]
fn a_settled_value_round_trips_through_its_text() {
    Hegel::new(|tc: TestCase| {
        let value = Value::draw(&tc, 3);
        if !settled(&value) {
            return;
        }
        let read = json::parse(&json::text(&value)).expect("its own text parses");
        assert_eq!(read.encode(), value.encode());
    })
    .settings(settings())
    .run();
}

/// Convex JSON nesting `depth` containers, each an array or a one-key object as drawn, around a
/// `null`; built without recursion, so the test itself holds any depth.
fn nested(tc: &TestCase, depth: usize) -> String {
    let objects: Vec<bool> = (0..depth).map(|_| tc.draw(gs::booleans())).collect();
    let mut text = String::with_capacity(depth * 7 + 4);
    for object in &objects {
        text.push_str(if *object { r#"{"k":"# } else { "[" });
    }
    text.push_str("null");
    for object in objects.iter().rev() {
        text.push(if *object { '}' } else { ']' });
    }
    text
}

/// A depth near the bound, or far past it where a recursive parser would exhaust its stack.
fn depth(tc: &TestCase) -> usize {
    if tc.draw(gs::booleans()) {
        tc.draw(gs::integers::<usize>().max_value(2 * MAX_DEPTH + 2))
    } else {
        tc.draw(
            gs::integers::<usize>()
                .min_value(2 * MAX_DEPTH)
                .max_value(200_000),
        )
    }
}

#[test]
fn a_value_nested_past_the_depth_bound_is_refused_and_one_within_it_reads_back() {
    Hegel::new(|tc: TestCase| {
        let depth = depth(&tc);
        let text = nested(&tc, depth);
        for parsed in [json::parse(&text), json::parse_pending(&text)] {
            if depth <= MAX_DEPTH {
                let value = parsed.expect("a value within the bound parses");
                assert_eq!(
                    Value::decode(&value.encode()).expect("the store reads back what it took"),
                    value
                );
            } else {
                assert!(matches!(parsed, Err(StorageError::Decode { .. })));
            }
        }
    })
    .settings(settings())
    .run();
}
