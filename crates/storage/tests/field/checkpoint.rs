//! A checkpoint is admitted whole or not at all, whatever container kinds its groups write.

use crate::support;
use hegel::{generators as gs, TestCase};
use serde_json::Value;

/// After any drawn document history's admitted prefix, a checkpoint carrying the rest with one
/// drawn group's context root forged is refused, and the field reads, and reopens, exactly as the
/// prefix left it: none of the forged group's predecessors in the checkpoint lands. The same
/// checkpoint unforged is admitted. Each drawn history publishes and edits containers of one drawn
/// kind, so every kind's operations ride in a refused checkpoint.
#[test]
fn a_checkpoint_with_one_inadmissible_group_lands_none_of_its_groups() {
    hegel::Hegel::new(|tc: TestCase| {
        let kind = support::history::kind(&tc);
        let frames = support::history::frames(&tc, kind, [0; 32]);
        assert!(
            frames.len() >= 3,
            "{kind:?}: the opening authors three groups"
        );
        let split = tc.draw(
            gs::integers::<usize>()
                .min_value(1)
                .max_value(frames.len() - 1),
        );
        let (accepted, rest) = frames.split_at(split);
        let forged_at = tc.draw(gs::integers::<usize>().max_value(rest.len() - 1));
        let mut forged = rest.to_vec();
        let root = merge::Prelude::offset("contextRoot").unwrap();
        forged[forged_at][root] ^= tc.draw(gs::integers::<u8>().min_value(1));
        let outcome = storage::testkit::semantic_attempt("doc", "checkpoint", accepted, &forged);
        if outcome["error"]
            .as_str()
            .is_some_and(|error| error.starts_with("accepted prefix refused"))
        {
            return;
        }
        assert_eq!(outcome["error"], Value::Null, "{kind:?}: {outcome}");
        assert_eq!(outcome["admission"], "refused", "{kind:?}: {outcome}");
        assert_eq!(outcome["after"], outcome["before"], "{kind:?}: {outcome}");
        assert_eq!(
            outcome["reopened"], outcome["before"],
            "{kind:?}: {outcome}"
        );
        let clean = storage::testkit::semantic_attempt("doc", "checkpoint", accepted, rest);
        assert!(
            clean["admission"] == "admitted" || clean["code"] == "requirementNotHeld",
            "{kind:?}: {clean}"
        );
    })
    .settings(support::settings(120))
    .run();
}
