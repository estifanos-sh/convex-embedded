//! The causal-context root a clock digests to, over drawn clocks, lineages and epochs.
#![cfg(feature = "testkit")]

#[path = "support/history.rs"]
mod history;

use hegel::{generators as gs, tuples, Hegel, TestCase};
use merge::checkpoint::{
    actor_clock_root, context_digest, ActorClockLeaf, CausalScope, FieldLineage,
};

fn root(leaves: &[ActorClockLeaf], lineage: &FieldLineage, epoch: u64) -> [u8; 32] {
    context_digest(
        &CausalScope::new(lineage, epoch),
        &actor_clock_root(leaves).expect("distinct actors"),
    )
}

/// A root binds every leaf's counter and height, the lineage and the epoch, and is independent of
/// the order the leaves are listed in; heights and counters keep all 64 bits.
#[test]
fn a_context_root_binds_every_leaf_its_lineage_and_its_epoch() {
    Hegel::new(|tc: TestCase| {
        let drawn: std::collections::BTreeMap<u128, (u64, u64)> = tc
            .draw(
                gs::vecs(tuples!(
                    gs::integers::<u128>().min_value(1),
                    gs::integers::<u64>(),
                    gs::integers::<u64>().min_value(1),
                ))
                .max_size(40),
            )
            .into_iter()
            .map(|(actor, counter, height)| (actor, (counter, height)))
            .collect();
        let leaves: Vec<ActorClockLeaf> = drawn
            .iter()
            .map(
                |(actor, (through_counter, terminal_height))| ActorClockLeaf {
                    actor: actor.to_be_bytes(),
                    through_counter: *through_counter,
                    terminal_height: *terminal_height,
                },
            )
            .collect();
        let (table, row, field): (String, String, String) = tc.draw(tuples!(
            gs::text().max_size(8),
            gs::text().max_size(8),
            gs::text().max_size(8),
        ));
        let lineage = FieldLineage::Final {
            table: table.clone(),
            hosted_row_id: row,
            field,
        };
        let epoch = tc.draw(gs::integers::<u64>().max_value(u64::MAX - 1));
        let expected = root(&leaves, &lineage, epoch);
        let mut reversed = leaves.clone();
        reversed.reverse();
        if actor_clock_root(&reversed).is_ok() {
            assert_eq!(root(&reversed, &lineage, epoch), expected);
        }
        assert_ne!(root(&leaves, &lineage, epoch + 1), expected);
        let moved = FieldLineage::Final {
            table: format!("{table}x"),
            hosted_row_id: String::new(),
            field: String::new(),
        };
        if moved != lineage {
            assert_ne!(root(&leaves, &moved, epoch), expected);
        }
        if !leaves.is_empty() {
            let at = tc.draw(gs::integers::<usize>().max_value(leaves.len() - 1));
            let mut raised = leaves.clone();
            raised[at].terminal_height = raised[at].terminal_height.wrapping_add(1).max(1);
            if raised[at] != leaves[at] {
                assert_ne!(root(&raised, &lineage, epoch), expected);
            }
            let mut advanced = leaves;
            advanced[at].through_counter = advanced[at].through_counter.wrapping_add(1);
            assert_ne!(root(&advanced, &lineage, epoch), expected);
        }
    })
    .settings(history::settings(300))
    .run();
}

#[test]
fn a_duplicated_actor_is_refused() {
    let leaf = ActorClockLeaf {
        actor: [7; 16],
        through_counter: 1,
        terminal_height: 1,
    };
    assert!(actor_clock_root(&[leaf, leaf]).is_err());
}

/// A checkpoint failure is closed and says which: a frame that runs past the bytes is reported
/// as that, not as a blank error.
#[test]
fn a_truncated_checkpoint_says_why_it_is_refused() {
    let error = merge::checkpoint::Checkpoint::decode(&[0, 0, 0, 9, 1])
        .expect_err("a frame longer than the bytes");
    assert_eq!(error.to_string(), "checkpoint frame runs past its end");
}
