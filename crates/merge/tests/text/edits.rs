use std::{hint::black_box, time::Instant};

use merge::{
    protocol::{Container, ContainerKind, Group, Operation},
    Engine,
};

fn group(counter: usize, after: Option<String>, text: String) -> Group {
    Group {
        lineage: [0; 32],
        id: format!("scale:{counter}"),
        actor_id: "scale".to_owned(),
        counter: counter.to_string(),
        epoch: "1".to_owned(),
        dependency_group_ids: (counter > 1)
            .then(|| format!("scale:{}", counter - 1))
            .into_iter()
            .collect(),
        context_root: None,
        witness: merge::witness::Witness::default(),
        operations: vec![Operation::TextInsert {
            id: format!("scale:{counter}:0"),
            container_id: "text".to_owned(),
            after_scalar_id: after,
            text,
        }],
    }
}

fn seeded(scalars: usize) -> (Engine, usize) {
    let mut engine = Engine::new(
        "1",
        &[Container {
            id: "text".to_owned(),
            kind: ContainerKind::Text,
        }],
    )
    .expect("text root");
    let mut remaining = scalars;
    let mut counter = 1;
    let mut after = None;
    while remaining > 0 {
        let count = remaining.min(16_000);
        engine
            .deliver(&group(counter, after, "a".repeat(count)))
            .expect("seed text");
        after = Some(format!("scale:{counter}:0/{}", count - 1));
        counter += 1;
        remaining -= count;
    }
    (engine, counter)
}

fn seeded_groups(groups: usize) -> (Engine, usize) {
    let mut engine = Engine::new(
        "1",
        &[Container {
            id: "text".to_owned(),
            kind: ContainerKind::Text,
        }],
    )
    .expect("text root");
    for counter in 1..=groups {
        let after = (counter > 1).then(|| format!("scale:{}:0/0", counter - 1));
        engine
            .deliver(&group(counter, after, "a".to_owned()))
            .expect("seed group");
    }
    (engine, groups + 1)
}

#[test]
#[ignore = "release-only edit slope measurement"]
fn text_fork_and_one_edit_scale() {
    for scalars in [4_000, 100_000] {
        let (base, counter) = seeded(scalars);
        let mut forks = Vec::new();
        let mut edits = Vec::new();
        for run in 0..5 {
            let start = Instant::now();
            let mut fork = base.clone();
            forks.push(start.elapsed().as_micros());
            let edit = Group {
                lineage: [0; 32],
                id: format!("edit-{scalars}-{run}:1"),
                actor_id: format!("edit-{scalars}-{run}"),
                counter: "1".to_owned(),
                epoch: "1".to_owned(),
                dependency_group_ids: vec![format!("scale:{}", counter - 1)],
                context_root: None,
                witness: merge::witness::Witness::default(),
                operations: vec![Operation::TextInsert {
                    id: format!("edit-{scalars}-{run}:1:0"),
                    container_id: "text".to_owned(),
                    after_scalar_id: Some("scale:1:0/0".to_owned()),
                    text: "x".to_owned(),
                }],
            };
            let start = Instant::now();
            fork.deliver(&edit).expect("one edit");
            edits.push(start.elapsed().as_micros());
            black_box(fork);
        }
        forks.sort_unstable();
        edits.sort_unstable();
        eprintln!(
            "TEXT_EDIT_SCALE scalars={scalars} fork_us={} edit_us={}",
            forks[2], edits[2]
        );
    }
}

#[test]
#[ignore = "release-only history slope measurement"]
fn text_fork_and_one_edit_scale_with_group_history() {
    for groups in [4_000, 100_000] {
        let start = Instant::now();
        let (base, counter) = seeded_groups(groups);
        let build = start.elapsed();
        let start = Instant::now();
        let mut fork = base.clone();
        let clone = start.elapsed();
        let edit = group(counter, Some("scale:1:0/0".to_owned()), "x".to_owned());
        let start = Instant::now();
        fork.deliver(&edit).expect("one edit");
        let edited = start.elapsed();
        eprintln!(
            "TEXT_GROUP_SCALE groups={groups} build_ms={} fork_us={} edit_us={}",
            build.as_millis(),
            clone.as_micros(),
            edited.as_micros()
        );
        black_box((base, fork));
    }
}
