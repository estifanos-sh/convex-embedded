//! A panic inside a store job on the mobile storage thread settles the call that panicked as
//! `EMBEDDED_INVARIANT`, every later call on that store, its close included, as
//! `EMBEDDED_STORE_ENDED`, and the same path reopens onto what was durable before it. A close
//! that panics answers `EMBEDDED_INVARIANT` itself, never success.

use binding::{Failure, StoreCall};
use hegel::{generators as gs, Hegel, TestCase};

use crate::support::{issue, issues, schema, Store};

fn settings() -> hegel::Settings {
    hegel::Settings::new()
        .test_cases(12)
        .derandomize(true)
        .database(None)
}

/// A call of each kind the storage thread answers: a commit, a read, and the identity read.
fn call(kind: u8, index: usize) -> StoreCall {
    let id = format!("issues|{index}");
    match kind {
        0 => issue(
            &id,
            "open",
            1.0 + f64::from(u16::try_from(index).expect("a small index")),
        ),
        1 => StoreCall::DocRead {
            table: "issues".to_owned(),
            id,
            merge: None,
        },
        _ => StoreCall::IdentityRead,
    }
}

fn code(result: Result<(), Failure>) -> String {
    match result {
        Ok(()) => "ok".to_owned(),
        Err(Failure(message)) => message
            .strip_prefix("[convex-embedded:")
            .and_then(|rest| rest.split_once(']'))
            .map_or(message.clone(), |(code, _)| code.to_owned()),
    }
}

fn answered(store: &Store, call: &StoreCall) -> Result<(), Failure> {
    store.call(call, &mut |input| {
        while input.byte().is_ok() {}
        Ok(())
    })
}

#[test]
fn a_panicking_store_job_ends_the_instance_and_the_path_reopens() {
    Hegel::new(|tc: TestCase| {
        let path = storage::testkit::Scratch::path("mobile-panic.db");
        let store = Store::open(&path);
        store
            .done(&StoreCall::Setup {
                schema: schema('0', vec![issues()]),
            })
            .expect("setup");
        let before = tc.draw(gs::integers::<usize>().max_value(3));
        let mut committed = Vec::new();
        for index in 0..before {
            let kind = tc.draw(gs::integers::<u8>().max_value(2));
            assert_eq!(code(answered(&store, &call(kind, index))), "ok");
            if kind == 0 {
                committed.push(index);
            }
        }
        store
            .done(&StoreCall::WalFenceWrite)
            .expect("wal.fence.write");

        storage::testkit::panic(&path.to_string_lossy());
        let kind = tc.draw(gs::integers::<u8>().max_value(2));
        let panicked = answered(&store, &call(kind, before));
        assert_eq!(code(panicked.clone()), "EMBEDDED_INVARIANT");
        assert!(
            panicked.is_err_and(|Failure(message)| message.contains("a store job panicked")),
            "the invariant names the panic"
        );
        for offset in 0..tc.draw(gs::integers::<usize>().max_value(4)) {
            let kind = tc.draw(gs::integers::<u8>().max_value(2));
            let later = answered(&store, &call(kind, before + 1 + offset));
            assert_eq!(code(later), "EMBEDDED_STORE_ENDED");
        }
        let closed = store
            .closed()
            .expect_err("an ended store answers its close with its end");
        assert!(closed.contains("EMBEDDED_STORE_ENDED"), "{closed}");

        let reopened = Store::open(&path);
        reopened
            .done(&StoreCall::Setup {
                schema: schema('0', vec![issues()]),
            })
            .expect("setup after reopen");
        for index in committed {
            let found = reopened
                .call(&call(1, index), &mut |input| {
                    input.option(&mut |input| {
                        while input.byte().is_ok() {}
                        Ok(())
                    })
                })
                .expect("doc.read after reopen");
            assert!(found.is_some(), "row {index} committed before the panic");
        }
        reopened.close();
    })
    .settings(settings())
    .run();
}

#[test]
fn a_panicking_close_answers_the_invariant_and_the_path_reopens() {
    Hegel::new(|tc: TestCase| {
        let path = storage::testkit::Scratch::path("mobile-close-panic.db");
        let store = Store::open(&path);
        store
            .done(&StoreCall::Setup {
                schema: schema('0', vec![issues()]),
            })
            .expect("setup");
        let committed = tc.draw(gs::integers::<usize>().max_value(3));
        for index in 0..committed {
            assert_eq!(code(answered(&store, &call(0, index))), "ok");
        }
        store
            .done(&StoreCall::WalFenceWrite)
            .expect("wal.fence.write");

        storage::testkit::panic(&path.to_string_lossy());
        let closed = store.closed().expect_err("a close that panicked fails");
        assert!(
            closed.contains("EMBEDDED_INVARIANT") && closed.contains("a store job panicked"),
            "{closed}"
        );

        let reopened = Store::open(&path);
        reopened
            .done(&StoreCall::Setup {
                schema: schema('0', vec![issues()]),
            })
            .expect("setup after reopen");
        for index in 0..committed {
            assert_eq!(code(answered(&reopened, &call(1, index))), "ok");
        }
        reopened.close();
    })
    .settings(settings())
    .run();
}
