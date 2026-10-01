//! Clearing an identity costs what the store holds, linearly: it deletes the identity's
//! partition by range, and sweeps the origin payloads no record references in one mark pass over
//! every identity's records. Ten times the drawn rows, files and mutations, of the cleared
//! identity and of another, spend within ten times the work and allocation.

use hegel::{generators as gs, Hegel, TestCase};
use storage::{CommitOptions, EmbeddedStore, MutationCall};

use crate::support::{self, doc_writes, file_write, issue, terminal_options};
use crate::HEAP;

fn envelope(mutation_id: &str, partition: &str) -> CommitOptions {
    terminal_options(
        MutationCall {
            args: "{}".into(),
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

fn cleared(case: usize, rows: usize, files: usize, title: &str) -> (u64, u64) {
    let path = storage::testkit::Scratch::path(&format!("identity_clear_cost_{case}_{rows}.db"));
    let store =
        EmbeddedStore::open(path.to_str().expect("utf-8 path"), "", "identity:a").expect("open");
    store.setup(&support::schema()).expect("setup");
    fill(&store, "identity:b", rows, files, title);
    fill(&store, "identity:a", rows, files, title);
    let before = store.work();
    let (usage, ()) = HEAP.measure(|| store.identity().clear().expect("clear"));
    (store.work() - before, usage.allocated)
}

#[test]
fn clearing_an_identity_costs_linear_work_at_1x_and_10x_what_the_store_holds() {
    let mut case = 0;
    Hegel::new(|tc: TestCase| {
        let files = tc.draw(gs::integers::<usize>().min_value(1).max_value(8));
        let title = tc.draw(gs::text().max_size(32));
        case += 1;
        let one = cleared(case, 50, files, &title);
        let ten = cleared(case, 500, files, &title);
        eprintln!("CLEAR files={files} x1={one:?} x10={ten:?}");
        assert!(ten.0 <= 12 * one.0 + 64, "work {one:?}, then {ten:?}");
        assert!(
            ten.1 <= 12 * one.1 + 64 * 1024,
            "allocation {one:?}, then {ten:?}"
        );
    })
    .settings(support::settings(4))
    .run();
}
