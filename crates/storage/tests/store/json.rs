//! The Convex JSON codec: every settled value round-trips through its text, and the document
//! bound measures that text without writing it.

use hegel::{Hegel, TestCase};
use storage::{json, Value};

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
