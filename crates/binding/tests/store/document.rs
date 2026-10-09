use std::collections::BTreeMap;

use binding::{DocWrite, Value, WriteBatch};
use hegel::generators as gs;
use hegel::{Hegel, TestCase};

const MAX_DOCUMENT_BYTES: usize = 1024 * 1024;

fn batch(data: Value) -> WriteBatch {
    WriteBatch {
        doc_writes: vec![DocWrite {
            table: "t".into(),
            id: "row".into(),
            data,
            cols: vec![],
            creation_time: 1.0,
            pending_commit_ts: false,
        }],
        deletes: vec![],
        merge_ops: vec![],
        merge_seeds: vec![],
        fresh_ids: vec![],
        data_only_ids: vec![],
        id_mappings: vec![],
        schedules: vec![],
        completes: None,
        cancels: Vec::new(),
    }
}

/// A document is kept up to Convex's 1 MiB of JSON exactly, and one past it is refused with the
/// typed `limitExceeded`, before anything is written.
#[test]
fn a_document_is_kept_to_one_mebibyte_and_refused_limit_exceeded_past_it() {
    Hegel::new(|tc: TestCase| {
        let over = tc.draw(gs::integers::<usize>().min_value(0).max_value(2));
        let mut fields = BTreeMap::new();
        fields.insert("a".to_owned(), Value::String(String::new()));
        let framing = storage::json::size(&Value::Object(fields.clone()));
        let fit = MAX_DOCUMENT_BYTES + over - framing;
        fields.insert("a".to_owned(), Value::String("x".repeat(fit)));
        let data = Value::Object(fields);
        assert_eq!(storage::json::size(&data), MAX_DOCUMENT_BYTES + over);
        let converted = storage::WriteBatch::try_from(batch(data));
        if over == 0 {
            assert!(converted.is_ok());
        } else {
            let failure = converted.expect_err("refused").0;
            assert!(
                failure.starts_with("[convex-embedded:EMBEDDED_INADMISSIBLE]")
                    && failure.ends_with("limitExceeded"),
                "{failure}"
            );
        }
    })
    .settings(
        hegel::Settings::new()
            .test_cases(10)
            .derandomize(true)
            .database(None),
    )
    .run();
}
