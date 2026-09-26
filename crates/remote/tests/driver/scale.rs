//! A pull turn costs the results it plans, not the subscriptions it holds: planning one result,
//! and settling a page write, allocate the same with 1x and 10x live subscriptions, and planning
//! every subscription's result once allocates linearly.

use super::*;

use crate::HEAP;

fn subscription(index: usize) -> RemoteSubscription {
    RemoteSubscription {
        pull_fn: "documents:read".to_owned(),
        pull_args: serde_json::json!({ "id": format!("srv{index}") }),
        result_cache_key: format!("documents:read:srv{index}"),
        cursor: None,
    }
}

/// A connected driver holding `count` live subscriptions, and their keys.
fn subscribed(count: usize) -> (RemoteDriver, Vec<String>) {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let mut driver = test_driver(
        documents_merge_store(&format!("remote-scale-{count}.db")),
        TraceTransport { trace },
    );
    driver.session.connected = true;
    let subscriptions = (0..count).map(subscription).collect::<Vec<_>>();
    let mut keys = Vec::with_capacity(count);
    for subscription in &subscriptions {
        let key = remote::driver::testkit::remote_subscription_key(subscription).unwrap();
        let subscriber_id = driver.session.base.subscribe(
            remote::protocol::pull_function().unwrap().into_udf_path(),
            remote::pull::args(&driver.session.config.runtime, &subscription.pull_args).unwrap(),
        );
        activate(
            &mut driver.subscriptions.active,
            PullSubscription {
                last_result: None,
                last_failed_result: None,
                key: key.clone(),
                subscriber_id,
                cursor: None,
            },
        );
        keys.push(key);
    }
    driver.subscriptions.scope = keyed(subscriptions);
    (driver, keys)
}

/// Allocations to plan one result, to plan every subscription's result, and to settle the
/// retired set after a page write, with `count` subscriptions live.
fn planned(count: usize) -> (u64, u64, u64) {
    let (mut driver, keys) = subscribed(count);
    let (one, ()) = HEAP.measure(|| {
        crate::task::block_on(async {
            driver
                .enqueue_result(FunctionResult::Value(empty_pull_page()), &keys[count / 2])
                .await
                .unwrap();
        });
    });
    let (mut driver, keys) = subscribed(count);
    let (every, ()) = HEAP.measure(|| {
        crate::task::block_on(async {
            for key in &keys {
                driver
                    .enqueue_result(FunctionResult::Value(empty_pull_page()), key)
                    .await
                    .unwrap();
            }
        });
    });
    let (retired, ()) = HEAP.measure(|| {
        driver
            .subscriptions
            .remove_retired(&mut driver.session)
            .unwrap();
    });
    (one.blocks, every.blocks, retired.blocks)
}

/// `large / small` to one decimal, for the cost matrix line.
fn ratio(small: u64, large: u64) -> String {
    let tenths = large * 10 / small.max(1);
    format!("{}.{}x", tenths / 10, tenths % 10)
}

#[test]
fn a_pull_turn_costs_its_results_not_its_subscriptions() {
    let (one_1, every_1, retired_1) = planned(20);
    let (one_10, every_10, retired_10) = planned(200);
    println!(
        "cost matrix: pull lane allocations with 20/200 subscriptions: one result {one_1}/{one_10} \
         ({}), every result {every_1}/{every_10} ({}), retired settle \
         {retired_1}/{retired_10} ({})",
        ratio(one_1, one_10),
        ratio(every_1, every_10),
        ratio(retired_1, retired_10),
    );
    assert!(
        one_10 <= one_1 * 2,
        "one result costs every subscription: 20={one_1} 200={one_10}"
    );
    assert!(
        every_10 <= every_1 * 11,
        "planning every result is quadratic in subscriptions: 20={every_1} 200={every_10}"
    );
    assert!(
        retired_10 <= retired_1 * 2,
        "settling a page write costs every subscription: 20={retired_1} 200={retired_10}"
    );
}
