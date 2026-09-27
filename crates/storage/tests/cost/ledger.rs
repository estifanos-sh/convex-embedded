//! Pruning the ledger costs what it deletes: beside 1x and 10x mutations the ledger keeps (here
//! failed ones, which no prune takes), deleting the commits and mutations below a bound spends
//! the same engine work.

use crate::support::{commit, doc_writes, issue};
use storage::testkit::schema;
use storage::{EmbeddedStore, MutationCall};

fn kept(failed: usize) -> u64 {
    let path = storage::testkit::Scratch::path(&format!("ledger_kept_{failed}.db"));
    let store = EmbeddedStore::open(path.to_str().expect("utf-8 path"), "", "").expect("open");
    store.setup(&schema()).expect("setup");
    for at in 0..failed {
        let call = MutationCall {
            args: "{}".into(),
            mutation_id: format!("failed-{at:06}"),
            name: "issues:send".into(),
        };
        store.mutation().cache().read(&call).expect("accept");
        store
            .mutation()
            .fail(&call.mutation_id, "handler failed")
            .expect("fail");
    }
    for at in 0..4 {
        commit(
            &store,
            doc_writes(vec![issue(&store, &format!("i{at}"), "t", "open")]),
        );
    }
    let before = store.work();
    store.ledger().delete(i64::MAX).expect("delete");
    store.work() - before
}

#[test]
fn pruning_the_ledger_costs_the_same_at_1x_and_10x_kept_mutations() {
    let small = kept(200);
    let large = kept(2_000);
    println!("ledger: delete 1x={small} 10x={large}");
    assert!(
        large <= small + 8,
        "a ledger prune grows with the mutations it keeps: 1x={small} 10x={large}"
    );
}
