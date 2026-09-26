use binding::{MigrationCandidate, StoreCall};

use crate::support::{schema, Store};

#[test]
fn a_prepared_candidate_without_a_stale_generation_names_no_cleanup_generation() {
    let store = Store::open(&storage::testkit::Scratch::path(
        "mobile-prepare-candidate.db",
    ));
    store
        .done(&StoreCall::Setup {
            schema: schema('0', vec![]),
        })
        .expect("setup");
    let candidate = store
        .call(
            &StoreCall::MigrationPrepare {
                schema: schema('0', vec![]),
            },
            &mut |input| MigrationCandidate::decode(input),
        )
        .expect("migration.prepare");
    assert_eq!(candidate.cleanup_generation, None);
    store.close();
}

#[test]
fn a_queue_policy_write_answers_false_then_true_as_collection_completes() {
    let store = Store::open(&storage::testkit::Scratch::path(
        "mobile-policy-completion.db",
    ));
    store
        .done(&StoreCall::Setup {
            schema: schema('0', vec![]),
        })
        .expect("setup");
    let generation = store
        .call(
            &StoreCall::MigrationPrepare {
                schema: schema('1', vec![]),
            },
            &mut |input| MigrationCandidate::decode(input),
        )
        .expect("migration.prepare")
        .candidate_generation;
    let write = |collect_complete: bool| {
        store.call(
            &StoreCall::MigrationPolicyWrite {
                generation,
                policy: serde_json::json!({
                    "collectComplete": collect_complete,
                    "cursor": null,
                    "thresholds": [],
                })
                .to_string(),
            },
            &mut |input| input.bool(),
        )
    };
    assert_eq!(write(false), Ok(false));
    assert_eq!(write(true), Ok(true));
    store.close();
}
