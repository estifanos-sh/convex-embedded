//! Public-engine merge workloads. Run with `cargo bench -p merge --bench engine`.

use criterion::{
    black_box, criterion_group, criterion_main, BatchSize, BenchmarkId, Criterion, Throughput,
};
use merge::{
    protocol::{
        CanonicalValue, Container, ContainerKind, ContainerOwner, Group, MarkBoundaryAffinity,
        Operation, TextMarkAffinity,
    },
    Engine,
};

fn root(id: &str, kind: ContainerKind) -> Container {
    Container {
        id: id.to_owned(),
        kind,
    }
}

fn engine(root: Container) -> Engine {
    Engine::new("1", &[root]).expect("benchmark root is valid")
}

fn group(counter: usize, dependencies: Vec<String>, operations: Vec<Operation>) -> Group {
    let id = format!("bench:{counter}");
    Group {
        id,
        actor_id: "bench".to_owned(),
        counter: counter.to_string(),
        epoch: "1".to_owned(),
        dependency_group_ids: dependencies,
        context_root: None,
        context: Vec::new(),
        operations,
    }
}

fn group_id(counter: usize) -> String {
    format!("bench:{counter}")
}

fn operation_id(counter: usize, ordinal: usize) -> String {
    format!("bench:{counter}:{ordinal}")
}

fn text_groups(count: usize) -> Vec<Group> {
    (1..=count)
        .map(|counter| {
            let operation = operation_id(counter, 0);
            group(
                counter,
                if counter > 1 {
                    vec![group_id(counter - 1)]
                } else {
                    Vec::new()
                },
                vec![Operation::TextInsert {
                    id: operation.clone(),
                    container_id: "text".to_owned(),
                    after_scalar_id: (counter > 1)
                        .then(|| format!("{}/0", operation_id(counter - 1, 0))),
                    text: "x".to_owned(),
                }],
            )
        })
        .collect()
}

fn concurrent_text_groups(count: usize) -> Vec<Group> {
    (0..count)
        .map(|index| {
            let actor = format!("peer-{index:08}");
            let id = format!("{actor}:1");
            Group {
                id: id.clone(),
                actor_id: actor,
                counter: "1".to_owned(),
                epoch: "1".to_owned(),
                dependency_group_ids: Vec::new(),
                context_root: None,
                context: Vec::new(),
                operations: vec![Operation::TextInsert {
                    id: format!("{id}:0"),
                    container_id: "text".to_owned(),
                    after_scalar_id: None,
                    text: "x".to_owned(),
                }],
            }
        })
        .collect()
}

fn concurrent_sequence_insert_groups(count: usize) -> Vec<Group> {
    (0..count)
        .map(|index| {
            let actor = format!("peer-{index:08}");
            let group_id = format!("{actor}:1");
            let operation_id = format!("{group_id}:0");
            Group {
                id: group_id,
                actor_id: actor,
                counter: "1".to_owned(),
                epoch: "1".to_owned(),
                dependency_group_ids: Vec::new(),
                context_root: None,
                context: Vec::new(),
                operations: vec![Operation::SequenceInsert {
                    id: operation_id.clone(),
                    container_id: "sequence".to_owned(),
                    element_id: operation_id,
                    after_position_id: None,
                    value: CanonicalValue::String {
                        value: "x".to_owned(),
                    },
                }],
            }
        })
        .collect()
}

fn concurrent_sequence_move_groups(count: usize) -> Vec<Group> {
    let seed = Group {
        id: "seed:1".to_owned(),
        actor_id: "seed".to_owned(),
        counter: "1".to_owned(),
        epoch: "1".to_owned(),
        dependency_group_ids: Vec::new(),
        context_root: None,
        context: Vec::new(),
        operations: vec![Operation::SequenceInsert {
            id: "seed:0".to_owned(),
            container_id: "sequence".to_owned(),
            element_id: "seed:0".to_owned(),
            after_position_id: None,
            value: CanonicalValue::String {
                value: "seed".to_owned(),
            },
        }],
    };
    std::iter::once(seed.clone())
        .chain((0..count).map(|index| {
            let actor = format!("peer-{index:08}");
            let group_id = format!("{actor}:1");
            Group {
                id: group_id.clone(),
                actor_id: actor,
                counter: "1".to_owned(),
                epoch: "1".to_owned(),
                dependency_group_ids: vec![seed.id.clone()],
                context_root: None,
                context: Vec::new(),
                operations: vec![Operation::SequenceMove {
                    id: format!("{group_id}:0"),
                    container_id: "sequence".to_owned(),
                    element_id: "seed:0".to_owned(),
                    after_position_id: None,
                }],
            }
        }))
        .collect()
}

fn concurrent_tree_insert_groups(count: usize) -> Vec<Group> {
    (0..count)
        .map(|index| {
            let actor = format!("peer-{index:08}");
            let group_id = format!("{actor}:1");
            let operation_id = format!("{group_id}:0");
            Group {
                id: group_id,
                actor_id: actor,
                counter: "1".to_owned(),
                epoch: "1".to_owned(),
                dependency_group_ids: Vec::new(),
                context_root: None,
                context: Vec::new(),
                operations: vec![Operation::TreeInsert {
                    id: operation_id.clone(),
                    container_id: "tree".to_owned(),
                    node_id: operation_id,
                    parent_node_id: None,
                    after_position_id: None,
                    value: CanonicalValue::String {
                        value: "x".to_owned(),
                    },
                }],
            }
        })
        .collect()
}

fn concurrent_tree_move_groups(count: usize) -> Vec<Group> {
    let seed = Group {
        id: "seed:1".to_owned(),
        actor_id: "seed".to_owned(),
        counter: "1".to_owned(),
        epoch: "1".to_owned(),
        dependency_group_ids: Vec::new(),
        context_root: None,
        context: Vec::new(),
        operations: vec![Operation::TreeInsert {
            id: "seed:0".to_owned(),
            container_id: "tree".to_owned(),
            node_id: "seed:0".to_owned(),
            parent_node_id: None,
            after_position_id: None,
            value: CanonicalValue::String {
                value: "seed".to_owned(),
            },
        }],
    };
    std::iter::once(seed.clone())
        .chain((0..count).map(|index| {
            let actor = format!("peer-{index:08}");
            let group_id = format!("{actor}:1");
            Group {
                id: group_id.clone(),
                actor_id: actor,
                counter: "1".to_owned(),
                epoch: "1".to_owned(),
                dependency_group_ids: vec![seed.id.clone()],
                context_root: None,
                context: Vec::new(),
                operations: vec![Operation::TreeMove {
                    id: format!("{group_id}:0"),
                    container_id: "tree".to_owned(),
                    node_id: "seed:0".to_owned(),
                    parent_node_id: None,
                    after_position_id: None,
                }],
            }
        }))
        .collect()
}

fn marked_text_groups(count: usize) -> Vec<Group> {
    let mut groups = text_groups(count);
    groups.push(group(
        count + 1,
        vec![group_id(count)],
        vec![Operation::TextMarkAssign {
            id: operation_id(count + 1, 0),
            container_id: "text".to_owned(),
            scalar_ids: (1..=count)
                .map(|counter| format!("{}/0", operation_id(counter, 0)))
                .collect(),
            key: "style".to_owned(),
            value: CanonicalValue::String {
                value: "strong".to_owned(),
            },
            affinity: Some(TextMarkAffinity {
                start: MarkBoundaryAffinity::Fixed,
                end: MarkBoundaryAffinity::Fixed,
            }),
        }],
    ));
    groups
}

fn overlapping_marked_text_groups(count: usize) -> Vec<Group> {
    let mut groups = text_groups(count);
    let quarter = count / 4;
    let middle = count / 2;
    let three_quarters = quarter * 3;
    let marks = [
        (
            0,
            count,
            "style",
            "base",
            MarkBoundaryAffinity::Fixed,
            MarkBoundaryAffinity::Fixed,
        ),
        (
            quarter,
            count,
            "style",
            "trailing",
            MarkBoundaryAffinity::Expand,
            MarkBoundaryAffinity::Expand,
        ),
        (
            quarter,
            three_quarters,
            "style",
            "middle",
            MarkBoundaryAffinity::Fixed,
            MarkBoundaryAffinity::Fixed,
        ),
        (
            0,
            middle,
            "color",
            "red",
            MarkBoundaryAffinity::Expand,
            MarkBoundaryAffinity::Expand,
        ),
        (
            quarter,
            count,
            "color",
            "blue",
            MarkBoundaryAffinity::Fixed,
            MarkBoundaryAffinity::Fixed,
        ),
        (
            middle,
            count,
            "link",
            "https://example.invalid",
            MarkBoundaryAffinity::Fixed,
            MarkBoundaryAffinity::Fixed,
        ),
    ];
    for (index, (start, end, key, value, start_affinity, end_affinity)) in
        marks.into_iter().enumerate()
    {
        let counter = count + index + 1;
        groups.push(group(
            counter,
            vec![group_id(counter - 1)],
            vec![Operation::TextMarkAssign {
                id: operation_id(counter, 0),
                container_id: "text".to_owned(),
                scalar_ids: (start..end)
                    .map(|scalar| format!("{}/0", operation_id(scalar + 1, 0)))
                    .collect(),
                key: key.to_owned(),
                value: CanonicalValue::String {
                    value: value.to_owned(),
                },
                affinity: Some(TextMarkAffinity {
                    start: start_affinity,
                    end: end_affinity,
                }),
            }],
        ));
    }
    groups
}

fn map_retraction_groups(count: usize) -> Vec<Group> {
    let mut groups: Vec<_> = (1..=count)
        .map(|counter| {
            group(
                counter,
                if counter > 1 {
                    vec![group_id(counter - 1)]
                } else {
                    Vec::new()
                },
                vec![Operation::MapAssign {
                    id: operation_id(counter, 0),
                    container_id: "map".to_owned(),
                    key: "key".to_owned(),
                    value: CanonicalValue::String {
                        value: counter.to_string(),
                    },
                }],
            )
        })
        .collect();
    groups.push(group(
        count + 1,
        vec![group_id(count)],
        vec![Operation::MapRetract {
            id: operation_id(count + 1, 0),
            container_id: "map".to_owned(),
            key: "key".to_owned(),
        }],
    ));
    groups
}

fn owner_publication_groups(count: usize, nesting: usize) -> Vec<Group> {
    assert!(nesting > 0);
    (1..=count)
        .map(|counter| {
            let dynamic = format!("dynamic-{counter}");
            let host = if (counter - 1) % nesting == 0 {
                "root".to_owned()
            } else {
                format!("dynamic-{}", counter - 1)
            };
            group(
                counter,
                if counter > 1 {
                    vec![group_id(counter - 1)]
                } else {
                    Vec::new()
                },
                vec![
                    Operation::ContainerCreate {
                        id: dynamic.clone(),
                        kind: ContainerKind::Map,
                        owner: ContainerOwner {
                            operation_id: operation_id(counter, 1),
                            path: Vec::new(),
                        },
                    },
                    Operation::MapAssign {
                        id: operation_id(counter, 1),
                        container_id: host,
                        key: "child".to_owned(),
                        value: CanonicalValue::Container {
                            container_id: dynamic,
                            kind: ContainerKind::Map,
                        },
                    },
                ],
            )
        })
        .collect()
}

fn deliver(engine: &mut Engine, groups: &[Group]) {
    for group in groups {
        engine.deliver(group).expect("benchmark group is accepted");
    }
}

fn delivered_text_engine(groups: &[Group]) -> Engine {
    let mut engine = engine(root("text", ContainerKind::Text));
    deliver(&mut engine, groups);
    engine
}

fn reverse_delivered_engine(root: Container, groups: &[Group]) -> Engine {
    let mut engine = engine(root);
    for group in groups.iter().rev() {
        engine.deliver(group).expect("benchmark group is accepted");
    }
    engine
}

#[allow(
    clippy::too_many_lines,
    reason = "all engine workloads share one Criterion matrix for comparable output"
)]
fn bench_engine(c: &mut Criterion) {
    for count in [64, 256, 1_024, 4_096] {
        let text = text_groups(count);
        let mut apply = c.benchmark_group("engine/text_apply_linear");
        apply.throughput(Throughput::Elements(count as u64));
        apply.bench_with_input(BenchmarkId::from_parameter(count), &text, |b, text| {
            b.iter_batched(
                || engine(root("text", ContainerKind::Text)),
                |mut engine| {
                    deliver(&mut engine, text);
                    black_box(engine.context_root())
                },
                BatchSize::SmallInput,
            );
        });
        apply.finish();

        let concurrent = concurrent_text_groups(count);
        let mut concurrent_apply = c.benchmark_group("engine/text_apply_concurrent_reverse");
        concurrent_apply.throughput(Throughput::Elements(count as u64));
        concurrent_apply.bench_with_input(
            BenchmarkId::from_parameter(count),
            &concurrent,
            |b, concurrent| {
                b.iter_batched(
                    || engine(root("text", ContainerKind::Text)),
                    |mut engine| {
                        for group in concurrent.iter().rev() {
                            engine.deliver(group).expect("benchmark group is accepted");
                        }
                        black_box(engine.materialized().plain_text("text"))
                    },
                    BatchSize::SmallInput,
                );
            },
        );
        concurrent_apply.finish();

        let mut observe = c.benchmark_group("engine/text_observe_each_edit");
        observe.throughput(Throughput::Elements(count as u64));
        observe.bench_with_input(BenchmarkId::from_parameter(count), &text, |b, text| {
            b.iter_batched(
                || engine(root("text", ContainerKind::Text)),
                |mut engine| {
                    for group in text {
                        engine.deliver(group).expect("benchmark group is accepted");
                        black_box(engine.observe());
                    }
                },
                BatchSize::SmallInput,
            );
        });
        observe.finish();

        let marked = marked_text_groups(count);
        let mut marks = c.benchmark_group("engine/text_marked");
        marks.throughput(Throughput::Elements(count as u64));
        marks.bench_with_input(BenchmarkId::from_parameter(count), &marked, |b, marked| {
            b.iter_batched(
                || engine(root("text", ContainerKind::Text)),
                |mut engine| {
                    deliver(&mut engine, marked);
                    black_box(engine.observe())
                },
                BatchSize::SmallInput,
            );
        });
        marks.finish();

        let plain_engine = delivered_text_engine(&text);
        let single_mark_engine = delivered_text_engine(&marked);
        let overlapping_engine = delivered_text_engine(&overlapping_marked_text_groups(count));
        let mut materialization = c.benchmark_group("engine/text_materialization");
        materialization.throughput(Throughput::Elements(count as u64));
        materialization.bench_with_input(
            BenchmarkId::new("plain", count),
            &plain_engine,
            |b, engine| b.iter(|| black_box(engine.materialized().plain_text("text"))),
        );
        materialization.bench_with_input(
            BenchmarkId::new("single_mark", count),
            &single_mark_engine,
            |b, engine| b.iter(|| black_box(engine.materialized().text("text"))),
        );
        materialization.bench_with_input(
            BenchmarkId::new("overlapping_marks", count),
            &overlapping_engine,
            |b, engine| b.iter(|| black_box(engine.materialized().text("text"))),
        );
        materialization.bench_with_input(
            BenchmarkId::new("plain_overlapping_marks", count),
            &overlapping_engine,
            |b, engine| b.iter(|| black_box(engine.materialized().plain_text("text"))),
        );
        materialization.finish();

        let retracted = map_retraction_groups(count);
        let mut retractions = c.benchmark_group("engine/map_retraction");
        retractions.throughput(Throughput::Elements(count as u64));
        retractions.bench_with_input(
            BenchmarkId::from_parameter(count),
            &retracted,
            |b, retracted| {
                b.iter_batched(
                    || engine(root("map", ContainerKind::Map)),
                    |mut engine| {
                        deliver(&mut engine, retracted);
                        black_box(engine.observe())
                    },
                    BatchSize::SmallInput,
                );
            },
        );
        retractions.finish();
    }

    for (count, nesting) in [
        (1, 1),
        (8, 1),
        (8, 8),
        (32, 1),
        (32, 4),
        (128, 1),
        (128, 64),
    ] {
        let groups = owner_publication_groups(count, nesting);
        let mut owners = c.benchmark_group("engine/container_owner");
        owners.throughput(Throughput::Elements(count as u64));
        owners.bench_with_input(
            BenchmarkId::new("create", format!("{count}_depth_{nesting}")),
            &groups,
            |b, groups| {
                b.iter_batched(
                    || engine(root("root", ContainerKind::Map)),
                    |mut engine| {
                        deliver(&mut engine, groups);
                        black_box(engine.observe())
                    },
                    BatchSize::SmallInput,
                );
            },
        );
        owners.finish();
    }

    for count in [64, 256, 1_024, 4_096] {
        let sequence_inserts = reverse_delivered_engine(
            root("sequence", ContainerKind::Sequence),
            &concurrent_sequence_insert_groups(count),
        );
        let sequence_moves = reverse_delivered_engine(
            root("sequence", ContainerKind::Sequence),
            &concurrent_sequence_move_groups(count),
        );
        let mut sequence = c.benchmark_group("engine/sequence_concurrent_materialization");
        sequence.throughput(Throughput::Elements(count as u64));
        sequence.bench_with_input(
            BenchmarkId::new("same_anchor_inserts", count),
            &sequence_inserts,
            |b, engine| b.iter(|| black_box(engine.materialized().sequence("sequence"))),
        );
        sequence.bench_with_input(
            BenchmarkId::new("same_anchor_moves", count),
            &sequence_moves,
            |b, engine| b.iter(|| black_box(engine.materialized().sequence("sequence"))),
        );
        sequence.finish();

        let tree_inserts = reverse_delivered_engine(
            root("tree", ContainerKind::Tree),
            &concurrent_tree_insert_groups(count),
        );
        let tree_moves = reverse_delivered_engine(
            root("tree", ContainerKind::Tree),
            &concurrent_tree_move_groups(count),
        );
        let mut tree = c.benchmark_group("engine/tree_concurrent_materialization");
        tree.throughput(Throughput::Elements(count as u64));
        tree.bench_with_input(
            BenchmarkId::new("same_parent_inserts", count),
            &tree_inserts,
            |b, engine| {
                b.iter(|| {
                    black_box(
                        engine
                            .materialized()
                            .tree("tree")
                            .expect("tree materializes"),
                    )
                });
            },
        );
        tree.bench_with_input(
            BenchmarkId::new("same_parent_moves", count),
            &tree_moves,
            |b, engine| {
                b.iter(|| {
                    black_box(
                        engine
                            .materialized()
                            .tree("tree")
                            .expect("tree materializes"),
                    )
                });
            },
        );
        tree.finish();
    }
}

criterion_group!(benches, bench_engine);
criterion_main!(benches);
