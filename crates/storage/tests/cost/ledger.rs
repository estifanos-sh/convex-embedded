//! Pruning the ledger costs what it deletes: the commits below its bound, whatever mutations the
//! ledger keeps beside them (here failed ones, which no prune takes).

use crate::support::{self, commit, doc_writes, issue};
use storage::testkit::schema;
use storage::{EmbeddedStore, MutationCall};
use testkit::{Dimension, Scaling, Shape, Work};

fn pruned(shape: &Shape) -> Work {
    let path = storage::testkit::Scratch::path("ledger_kept.db");
    let store = EmbeddedStore::open(path.to_str().expect("utf-8 path"), "", "").expect("open");
    store.setup(&schema()).expect("setup");
    for at in 0..shape.count("failed") {
        let call = MutationCall {
            args: storage::json::parse("{}").unwrap(),
            mutation_id: format!("failed-{at:06}"),
            name: "issues:send".into(),
        };
        store.mutation().cache().read(&call).expect("accept");
        store
            .mutation()
            .fail(&call.mutation_id, "handler failed")
            .expect("fail");
    }
    for at in 0..shape.count("commits") {
        commit(
            &store,
            doc_writes(vec![issue(&store, &format!("i{at}"), "t", "open")]),
        );
    }
    let before = store.work();
    store.ledger().delete(i64::MAX).expect("delete");
    Work::new().with("delete", store.work() - before)
}

#[test]
fn pruning_the_ledger_costs_what_it_deletes_as_it_scales() {
    Scaling::new(&[
        Dimension::constant("failed", 1, 200),
        Dimension::linear("commits", 1, 8),
    ])
    .slack("delete", 8)
    .run(support::settings(6), pruned);
}
