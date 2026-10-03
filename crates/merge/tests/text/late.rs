use merge::{
    decode_group, encode_group,
    protocol::{Container, ContainerKind},
    AuthoredOperation, Engine, GroupHeader,
};

use crate::HEAP;

#[test]
#[cfg(feature = "testkit")]
fn a_late_concurrent_insert_does_not_walk_a_higher_priority_subtree() {
    let measure = |count: u64| {
        let mut engine = Engine::new(
            "1",
            &[Container {
                id: String::new(),
                kind: ContainerKind::Text,
            }],
        )
        .expect("text engine");
        let late = decode_group(
            &encode_group(
                &GroupHeader {
                    lineage: [0; 32],
                    actor: [0x11; 16],
                    counter: 0,
                    epoch: 1,
                    context_root: engine.context_root().expect("root"),
                    witness: engine.context_witness(&[0x11; 16]).expect("context"),
                },
                &[AuthoredOperation::TextInsert {
                    container: None,
                    after: None,
                    text: "z".to_owned(),
                }],
            )
            .expect("late frame"),
        )
        .expect("late group");
        let mut after = None;
        for counter in 0..count {
            let frame = encode_group(
                &GroupHeader {
                    lineage: [0; 32],
                    actor: [0xaa; 16],
                    counter,
                    epoch: 1,
                    context_root: engine.context_root().expect("root"),
                    witness: engine.context_witness(&[0xaa; 16]).expect("context"),
                },
                &[AuthoredOperation::TextInsert {
                    container: None,
                    after,
                    text: "x".to_owned(),
                }],
            )
            .expect("frame");
            let group = decode_group(&frame).expect("group");
            after = Some(merge::raw_scalar(&format!("{}:0/0", group.id)).expect("scalar"));
            engine.deliver(&group).expect("append");
        }
        let mut samples = Vec::new();
        let mut peaks = Vec::new();
        for _ in 0..9 {
            let mut trial = engine.clone();
            trial.work("").expect("text work");
            let (usage, delivered) = HEAP.measure(|| trial.deliver(&late));
            delivered.expect("late insertion");
            let spent = trial.work("").expect("text work");
            samples.push(spent.visits + spent.predicates + spent.schedule);
            peaks.push(usage.peak);
        }
        engine.deliver(&late).expect("late insertion");
        let projection = engine.observe();
        let text = projection[""]["text"].as_str().expect("text");
        assert_eq!(text.len(), usize::try_from(count).expect("count") + 1);
        assert!(text.ends_with('z'));
        samples.sort_unstable();
        peaks.sort_unstable();
        (samples[4], peaks[4])
    };
    let small = measure(4_000);
    let large = measure(100_000);
    println!(
        "cost matrix: late concurrent root text n=4000 (work, peak bytes)={small:?} | n=100000 {large:?}"
    );
    assert!(
        large.0 < small.0.max(1) * 4,
        "late insertion walked retained history: {small:?} vs {large:?}"
    );
    assert!(
        large.1 < small.1 * 4,
        "late insertion copied retained history"
    );
}
