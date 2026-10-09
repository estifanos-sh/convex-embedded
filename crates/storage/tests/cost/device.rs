//! A device's reads, edits and mutations of a field it holds cost what they touch, flat in what
//! lies beside them: how many actors wrote the field, the row's other collaborative fields, marks
//! elsewhere in the text, writes the store has not folded, and writes waiting to be pushed; a
//! plain write of a wide row pays the row's width, as any row write does. Counted in engine keys
//! and heap blocks, warm: the field is hydrated before the measured call.

use hegel::{generators as gs, Hegel, TestCase};
use serde_json::json;
use storage::{
    CommitOptions, DocWrite, EmbeddedStore, FieldAt, MergeOperation, MutationCall, RowKey,
    WriteBatch,
};
use testkit::{Dimension, Scaling, Shape, Work};

use super::hydrate::{locate, pulled, pulled_id, words, written, Fixture};
use crate::support::{self, terminal_options};
use crate::HEAP;

/// The engine keys and heap blocks `run` spends.
fn spent(store: &EmbeddedStore, run: impl FnOnce()) -> (u64, u64) {
    let before = store.work();
    let (usage, ()) = HEAP.measure(run);
    (store.work() - before, usage.blocks)
}

fn work((keys, blocks): (u64, u64)) -> Work {
    Work::new().with("keys", keys).with("blocks", blocks)
}

/// The reads a device makes of a text: the scalars an edit anchors at, its first and another.
fn read(store: &EmbeddedStore, at: &FieldAt<'_>) {
    locate(store, at, 0);
    locate(store, at, 3);
}

/// An edit of row `n0`'s text `t0`: a letter at its start.
fn edit(fixture: &Fixture) {
    let operation = support::splice(
        &fixture.store,
        &FieldAt::new("notes", "n0", "t0"),
        0,
        0,
        "x",
    );
    fixture.commit("n0", "t0", operation, &CommitOptions::default());
}

/// `count` local rows, each its own commit, that maintenance has not folded.
fn backlog(fixture: &Fixture, count: usize) {
    for row in 0..count {
        fixture
            .store
            .doc()
            .commit(
                WriteBatch {
                    doc_writes: vec![DocWrite {
                        table: "notes".to_owned(),
                        id: format!("local{row}"),
                        data: storage::testkit::data(r#"{"title":"local"}"#),
                        cols: Vec::new(),
                        creation_time: 2.0,
                    }],
                    fresh_ids: vec![RowKey {
                        table: "notes".to_owned(),
                        document_id: format!("local{row}"),
                    }],
                    ..WriteBatch::default()
                },
                &support::inserting(format!("local{row}")),
            )
            .expect("local write");
    }
}

/// `count` edits of rows `n1` onward, each waiting to be pushed.
fn outbox(fixture: &Fixture, count: usize) {
    for row in 1..=count {
        fixture.commit(
            &format!("n{row}"),
            "t0",
            support::insert_text("end", "queued"),
            &queued(&format!("queued-{row}")),
        );
    }
}

fn queued(mutation: &str) -> CommitOptions {
    terminal_options(
        MutationCall {
            args: storage::json::parse("{}").unwrap(),
            mutation_id: mutation.to_owned(),
            name: "notes:edit".to_owned(),
        },
        "null",
        false,
        Some((
            format!(r#"{{"mutationId":"{mutation}","commitSeq":0,"merge":[]}}"#),
            1,
        )),
    )
}

/// A warm read and a warm edit of a text cost the same however many actors wrote it.
#[test]
fn a_text_reads_and_takes_an_edit_flat_in_its_writers_as_it_scales() {
    let scaling = Scaling::new(&[Dimension::constant("writers", 2, 4)])
        .slack("keys", 32)
        .slack("blocks", 256);
    Hegel::new(|tc: TestCase| {
        let groups = tc.draw(gs::integers::<usize>().min_value(40).max_value(80));
        scaling.check(&tc, &mut |shape| {
            let fixture = Fixture::new(1, 0);
            fixture
                .store
                .remote()
                .page()
                .write(pulled(written(shape.count("writers"), groups)))
                .expect("pull");
            let row = pulled_id();
            let at = FieldAt::new("notes", &row, "t0");
            read(&fixture.store, &at);
            work(spent(&fixture.store, || read(&fixture.store, &at)))
        });
    })
    .settings(support::settings(4))
    .run();
}

/// A warm edit of a pulled text allocates the same however many actors wrote it: what a commit
/// records of the field is its own group, never a summary of every writer's.
#[test]
fn a_text_takes_an_edit_allocating_flat_in_its_writers_as_it_scales() {
    let scaling = Scaling::new(&[Dimension::constant("writers", 4, 8)])
        .slack("bytes", 4_096)
        .slack("blocks", 256);
    Hegel::new(|tc: TestCase| {
        let groups = tc.draw(gs::integers::<usize>().min_value(80).max_value(120));
        scaling.check(&tc, &mut |shape| {
            let fixture = Fixture::new(1, 0);
            fixture
                .store
                .remote()
                .page()
                .write(pulled(written(shape.count("writers"), groups)))
                .expect("pull");
            let row = pulled_id();
            let at = FieldAt::new("notes", &row, "t0");
            let operation = support::splice(&fixture.store, &at, 0, 0, "x");
            fixture.commit(&row, "t0", operation, &CommitOptions::default());
            let operation = support::splice(&fixture.store, &at, 0, 0, "x");
            let (usage, ()) = HEAP.measure(|| {
                fixture.commit(&row, "t0", operation, &CommitOptions::default());
            });
            Work::new()
                .with("bytes", usage.allocated)
                .with("blocks", usage.blocks)
        });
    })
    .settings(support::settings(4))
    .run();
}

/// What a warm read and a warm edit of row `n0`'s text spend, each on its own.
fn read_and_edit(fixture: &Fixture) -> Work {
    let at = FieldAt::new("notes", "n0", "t0");
    read(&fixture.store, &at);
    edit(fixture);
    let read = spent(&fixture.store, || read(&fixture.store, &at));
    let edit = spent(&fixture.store, || edit(fixture));
    Work::new()
        .with("read keys", read.0)
        .with("read blocks", read.1)
        .with("edit keys", edit.0)
        .with("edit blocks", edit.1)
}

fn flat() -> Scaling {
    Scaling::new(&[
        Dimension::constant("fields", 2, 4),
        Dimension::constant("backlog", 10, 30),
        Dimension::constant("outbox", 4, 12),
    ])
    .slack("read keys", 32)
    .slack("read blocks", 256)
    .slack("edit keys", 64)
    .slack("edit blocks", 512)
}

/// A warm read and a warm edit of a text cost the same beside any number of other collaborative
/// fields in its row, any unfolded log, and any outbox of other rows' writes.
#[test]
fn a_text_reads_and_takes_an_edit_flat_beside_fields_backlog_and_outbox_as_it_scales() {
    let scaling = flat();
    Hegel::new(|tc: TestCase| {
        let groups = tc.draw(gs::integers::<usize>().min_value(1).max_value(16));
        scaling.check(&tc, &mut |shape: &Shape| {
            let fields = shape.count("fields");
            let fixture = Fixture::new(fields, shape.count("outbox") + 1);
            for field in 0..fields {
                words(&fixture, "n0", &format!("t{field}"), groups);
            }
            outbox(&fixture, shape.count("outbox"));
            backlog(&fixture, shape.count("backlog"));
            read_and_edit(&fixture)
        });
    })
    .settings(support::settings(6))
    .run();
}

/// A warm edit of a marked text costs the chunk it lands in, however many marks lie in chunks
/// elsewhere.
#[test]
fn a_text_takes_an_edit_flat_beside_marks_elsewhere_as_it_scales() {
    let scaling = Scaling::new(&[Dimension::constant("marks", 4, 12)])
        .slack("read keys", 32)
        .slack("read blocks", 512)
        .slack("edit keys", 64)
        .slack("edit blocks", 512);
    Hegel::new(|tc: TestCase| {
        let span = tc.draw(gs::integers::<usize>().min_value(1).max_value(8));
        scaling.check(&tc, &mut |shape| {
            let fixture = Fixture::new(1, 1);
            // Three insertions as long as a chunk weighs: the edit lands in the first, the marks
            // sit in the last.
            for _ in 0..3 {
                fixture.commit(
                    "n0",
                    "t0",
                    support::insert_text("end", &"m".repeat(4_096)),
                    &CommitOptions::default(),
                );
            }
            let at = FieldAt::new("notes", "n0", "t0");
            for mark in 0..shape.count("marks") {
                let first = locate(&fixture.store, &at, 8_192 + (mark * 13) % (4_096 - span));
                fixture.commit(
                    "n0",
                    "t0",
                    MergeOperation::Plan {
                        plan: storage::testkit::plan(&json!({"commands": [{
                            "type": "textMarkAssign", "slot": 0, "target": {"type": "root"},
                            "scalars": [{"ref": {"type": "externalScalar", "selector": first}, "count": span}],
                            "key": if mark % 2 == 0 { "bold" } else { "italic" },
                            "value": {"type": "boolean", "value": true},
                            "affinity": {"start": "fixed", "end": "fixed"},
                        }], "result": {"type": "null"}})
                        .to_string()).expect("plan"),
                        group: None,
                    },
                    &CommitOptions::default(),
                );
            }
            read_and_edit(&fixture)
        });
    })
    .settings(support::settings(4))
    .run();
}

/// A plain write of a row costs the row, which is linear in its collaborative fields' copies, and
/// a mutation's push envelope costs the same beside any outbox already waiting.
#[test]
fn a_mutation_costs_its_row_and_its_envelope_flat_in_the_outbox_as_it_scales() {
    let scaling = Scaling::new(&[
        Dimension::linear("fields", 2, 4),
        Dimension::constant("outbox", 4, 12),
    ])
    .slack("keys", 64)
    .slack("blocks", 512);
    Hegel::new(|tc: TestCase| {
        let groups = tc.draw(gs::integers::<usize>().min_value(1).max_value(4));
        scaling.check(&tc, &mut |shape| {
            let fields = shape.count("fields");
            let fixture = Fixture::new(fields, shape.count("outbox") + 1);
            for field in 0..fields {
                words(&fixture, "n0", &format!("t{field}"), groups);
            }
            outbox(&fixture, shape.count("outbox"));
            work(spent(&fixture.store, || {
                fixture
                    .store
                    .doc()
                    .commit(
                        WriteBatch {
                            doc_writes: vec![DocWrite {
                                table: "notes".to_owned(),
                                id: "n0".to_owned(),
                                data: storage::testkit::data(r#"{"title":"patched"}"#),
                                cols: Vec::new(),
                                creation_time: 1.0,
                            }],
                            ..WriteBatch::default()
                        },
                        &queued("patch"),
                    )
                    .expect("patch");
            }))
        });
    })
    .settings(support::settings(4))
    .run();
}
