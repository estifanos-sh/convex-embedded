//! The `cases/` corpus, evaluated in Rust rather than merely decoded.
//!
//! `protocol.rs` decodes every normative case and checks that it names a registered law, which its
//! own name says: it decodes. Nothing in Rust ran a delivery through the reference evaluator and
//! compared it against the fixture's `expected`, so every convergence, priority, retraction,
//! placement, and cycle property in the corpus was closed by the TypeScript subject alone. The
//! evaluator existed the whole time — `SemanticSubject::observe` already calls it — it was just
//! never pointed at these fixtures.

#[allow(dead_code)]
#[path = "support/codec_reference.rs"]
mod codec_reference;
#[path = "support/limits_reference.rs"]
mod limits_reference;
#[path = "support/protocol.rs"]
mod protocol;

#[path = "support/reference.rs"]
mod reference;

use std::{fs, path::PathBuf};

use crate::protocol::{Manifest, Scenario};

fn corpus() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../protocol/merge")
}

fn read(path: &str) -> Vec<u8> {
    fs::read(corpus().join(path)).unwrap_or_else(|error| panic!("cannot read {path}: {error}"))
}

#[test]
fn rust_independently_evaluates_every_normative_case() {
    let manifest = Manifest::decode_json(&read("manifest.json")).expect("valid manifest");
    assert!(
        !manifest.cases.is_empty(),
        "a corpus with no cases would make this test vacuous"
    );
    let mut evaluated = 0_usize;
    for file in &manifest.cases {
        let path = &file.path;
        let scenario = Scenario::decode_json(&read(path))
            .unwrap_or_else(|error| panic!("invalid case {path}: {error}"));
        assert!(
            !scenario.deliveries.is_empty(),
            "case {path} declares no delivery, so it asserts nothing about convergence"
        );
        // Every delivery order must reach the same expected state: that is the convergence claim
        // the corpus is making, and evaluating one order would not test it.
        for delivery in &scenario.deliveries {
            let actual = reference::evaluate(&scenario, delivery);
            assert_eq!(
                actual, scenario.expected,
                "case {path} diverged under delivery {delivery:?}"
            );
            evaluated += 1;
        }
        // A prefix names a partial delivery and the state it must expose, which is where the
        // corpus records what a group whose cause has not arrived may contribute.
        for prefix in &scenario.prefixes {
            let actual = reference::evaluate(&scenario, &prefix.delivery);
            assert_eq!(
                actual, prefix.expected,
                "case {path} diverged under prefix {:?}",
                prefix.delivery
            );
            evaluated += 1;
        }
    }
    assert!(
        evaluated >= manifest.cases.len(),
        "every case must contribute at least one evaluation"
    );
}
