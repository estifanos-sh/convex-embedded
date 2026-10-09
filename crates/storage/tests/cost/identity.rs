//! Clearing an identity costs what the store holds, linearly: it deletes the identity's
//! partition by range, and sweeps the origin payloads no record references in one mark pass over
//! every identity's records, so its work and allocation grow in proportion to the rows, files and
//! mutations of the cleared identity and of every other.

use hegel::{generators as gs, Hegel, TestCase};
use storage::{CommitOptions, EmbeddedStore, MutationCall};
use testkit::{Dimension, Scaling, Shape, Work};

use crate::support::{self, doc_writes, file_write, issue, terminal_options};
use crate::HEAP;

fn envelope(mutation_id: &str, partition: &str) -> CommitOptions {
    terminal_options(
        MutationCall {
            args: storage::json::parse("{}").unwrap(),
            mutation_id: mutation_id.into(),
            name: "issues:write".into(),
        },
        "null",
        false,
        Some((
            format!(
                r#"{{"mutationId":"{mutation_id}","commitSeq":0,"merge":[],"partition":"{partition}"}}"#
            ),
            1,
        )),
    )
}

/// `rows` mutations of one row each and a file every `files`th, under `identity`.
fn fill(store: &EmbeddedStore, identity: &str, rows: usize, files: usize, title: &str) {
    store.identity().write(identity, None).expect("identity");
    for at in 0..rows {
        let id = format!("issues|{identity}{at:024}");
        store
            .doc()
            .commit(
                doc_writes(vec![issue(store, &id, &format!("{title}{at}"), "open")]),
                &envelope(&format!("{identity}:{at}"), identity),
            )
            .expect("commit");
        if at % files == 0 {
            file_write(
                store,
                &format!("{identity}-{at}"),
                format!("{title}{at}").as_bytes(),
            );
        }
    }
}

fn cleared(shape: &Shape, files: usize, title: &str) -> Work {
    let path = storage::testkit::Scratch::path("identity_clear_cost.db");
    let store =
        EmbeddedStore::open(path.to_str().expect("utf-8 path"), "", "identity:a").expect("open");
    store.setup(&support::schema()).expect("setup");
    fill(&store, "identity:b", shape.count("others"), files, title);
    fill(&store, "identity:a", shape.count("rows"), files, title);
    let before = store.work();
    let (usage, ()) = HEAP.measure(|| store.identity().clear().expect("clear"));
    Work::new()
        .with("work", store.work() - before)
        .with("bytes", usage.allocated)
}

#[test]
fn clearing_an_identity_costs_linear_work_in_what_the_store_holds_as_it_scales() {
    let scaling = Scaling::new(&[
        Dimension::linear("rows", 1, 50),
        Dimension::linear("others", 1, 50),
    ])
    .slack("work", 64)
    .slack("bytes", 64 * 1024);
    Hegel::new(|tc: TestCase| {
        let files = tc.draw(gs::integers::<usize>().min_value(1).max_value(8));
        let title = tc.draw(gs::text().max_size(32));
        scaling.check(&tc, &mut |shape| cleared(shape, files, &title));
    })
    .settings(support::settings(4))
    .run();
}
