use merge::checkpoint::{actor_clock_root, ActorClockLeaf};
use merge::testkit::ClockTree;

#[test]
fn a_tree_built_leaf_by_leaf_has_the_canonical_root_and_leaves() {
    let mut tree = ClockTree::default();
    let mut leaves = Vec::new();
    for step in 0u64..300 {
        let mut actor = [0u8; 16];
        actor[0] = u8::try_from(step * 37 % 251).expect("byte");
        actor[15] = u8::try_from(step % 7).expect("byte");
        let leaf = ActorClockLeaf {
            actor,
            through_counter: step,
            terminal_height: step * 3 % 17,
        };
        leaves.retain(|held: &ActorClockLeaf| held.actor != actor);
        leaves.push(leaf);
        tree = tree.with(&leaf);
        assert_eq!(
            tree.root(),
            actor_clock_root(&leaves).expect("clock"),
            "step {step}"
        );
        leaves.sort_by_key(|leaf| leaf.actor);
        assert!(tree.leaves().eq(leaves.iter()), "step {step}");
        assert_eq!(tree.len(), leaves.len());
        assert_eq!(tree.get(&actor), Some(&leaf));
    }
    assert_eq!(
        ClockTree::default().root(),
        actor_clock_root(&[]).expect("clock")
    );
}
