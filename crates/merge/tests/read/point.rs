use std::hint::black_box;

use hegel::{generators as gs, Hegel, TestCase};
use merge::{
    decode_group, encode_group,
    engine::SlotName,
    protocol::{CanonicalValue, Container, ContainerKind},
    AuthoredOperation, Engine, GroupHeader,
};

use crate::HEAP;

fn allocated(run: impl FnOnce()) -> usize {
    usize::try_from(HEAP.measure(run).0.allocated).expect("bytes")
}

fn engine(kind: ContainerKind) -> Engine {
    Engine::new(
        "1",
        &[Container {
            id: String::new(),
            kind,
        }],
    )
    .unwrap()
}

fn push(engine: &mut Engine, counter: u64, operations: &[AuthoredOperation]) -> String {
    let frame = encode_group(
        &GroupHeader {
            lineage: [0; 32],
            actor: [0x55; 16],
            counter,
            epoch: 1,
            context_root: engine.context_root().unwrap(),
            witness: engine.context_witness(&[0x55; 16]).unwrap(),
        },
        operations,
    )
    .unwrap();
    let group = decode_group(&frame).unwrap();
    engine.deliver(&group).unwrap();
    group.id
}

fn text(value: String) -> CanonicalValue {
    CanonicalValue::String { value }
}

/// Bytes one point read allocates once the container's derived state is warm.
fn point(mut read: impl FnMut()) -> usize {
    read();
    allocated(read)
}

const BATCH: usize = 200;

fn map_of(size: usize) -> Engine {
    let mut map = engine(ContainerKind::Map);
    for (counter, batch) in (0..size).collect::<Vec<_>>().chunks(BATCH).enumerate() {
        let operations = batch
            .iter()
            .map(|index| AuthoredOperation::MapAssign {
                container: None,
                key: format!("k{index:08}"),
                value: text(format!("v{index}")),
            })
            .collect::<Vec<_>>();
        push(&mut map, u64::try_from(counter).unwrap(), &operations);
    }
    map
}

fn set_of(size: usize) -> Engine {
    let mut set = engine(ContainerKind::Set);
    for (counter, batch) in (0..size).collect::<Vec<_>>().chunks(BATCH).enumerate() {
        let operations = batch
            .iter()
            .map(|index| AuthoredOperation::SetAdd {
                container: None,
                value: text(format!("m{index:08}")),
            })
            .collect::<Vec<_>>();
        push(&mut set, u64::try_from(counter).unwrap(), &operations);
    }
    set
}

fn sequence_of(size: usize) -> (Engine, String) {
    let mut sequence = engine(ContainerKind::Sequence);
    let mut first = String::new();
    for (counter, batch) in (0..size).collect::<Vec<_>>().chunks(BATCH).enumerate() {
        let operations = batch
            .iter()
            .map(|index| AuthoredOperation::SequenceInsert {
                container: None,
                after: None,
                value: text(format!("e{index}")),
            })
            .collect::<Vec<_>>();
        let group = push(&mut sequence, u64::try_from(counter).unwrap(), &operations);
        if counter == 0 {
            first = format!("{group}:0");
        }
    }
    (sequence, first)
}

#[test]
fn point_reads_cost_the_same_in_a_container_sixteen_times_larger() {
    let flat = |label: &str, measure: &dyn Fn(usize) -> usize| {
        let small = measure(1_000);
        let large = measure(16_000);
        println!("cost matrix: point read {label} n=1000 bytes={small} | n=16000 bytes={large}");
        assert!(
            large < small.max(64) * 4,
            "{label} read traversed the container: {small} bytes at 1k, {large} at 16k"
        );
    };
    flat("map key", &|size| {
        let map = map_of(size);
        let key = format!("k{:08}", size / 2);
        point(|| {
            black_box(map.materialized().map_entry("", &key).unwrap().unwrap());
        })
    });
    flat("set member", &|size| {
        let set = set_of(size);
        let member = text(format!("m{:08}", size / 2));
        point(|| {
            assert!(set.materialized().set_contains("", &member).unwrap());
        })
    });
    flat("sequence element", &|size| {
        let (sequence, first) = sequence_of(size);
        point(|| {
            black_box(
                sequence
                    .materialized()
                    .sequence_entry("", &first)
                    .unwrap()
                    .unwrap(),
            );
        })
    });
}

#[test]
fn point_reads_agree_with_the_whole_container() {
    let map = map_of(500);
    for entry in map.materialized().map("").unwrap() {
        assert_eq!(
            map.materialized().map_entry("", &entry.key).unwrap(),
            Some(entry)
        );
    }
    assert_eq!(map.materialized().map_entry("", "absent").unwrap(), None);

    let set = set_of(500);
    for member in set.materialized().set("").unwrap() {
        assert!(set.materialized().set_contains("", &member).unwrap());
    }
    assert!(!set
        .materialized()
        .set_contains("", &text("absent".to_owned()))
        .unwrap());

    let (sequence, _) = sequence_of(500);
    for entry in sequence.materialized().sequence("").unwrap() {
        assert_eq!(
            sequence
                .materialized()
                .sequence_entry("", &entry.element_id)
                .unwrap(),
            Some(entry)
        );
    }
}

/// A small deterministic generator, so a failing sequence replays exactly.
struct Draw(u64);

impl Draw {
    fn below(&mut self, bound: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % u64::try_from(bound).unwrap()).unwrap()
    }
}

fn raw(id: &str) -> [u8; 25] {
    merge::raw_position(id).unwrap()
}

#[test]
fn a_sequence_element_read_agrees_with_the_derived_order_under_moves_retractions_and_hiding() {
    for seed in 1..=64_u64 {
        let mut draw = Draw(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let mut sequence = engine(ContainerKind::Sequence);
        let mut elements: Vec<String> = Vec::new();
        let mut placements: Vec<String> = Vec::new();
        let mut groups: Vec<String> = Vec::new();
        for counter in 0..40_u64 {
            let mut operations = Vec::new();
            for ordinal in 0..3 {
                let after = (!placements.is_empty() && draw.below(3) > 0)
                    .then(|| raw(&placements[draw.below(placements.len())]));
                match draw.below(if elements.is_empty() { 1 } else { 5 }) {
                    0 | 1 => {
                        operations.push(AuthoredOperation::SequenceInsert {
                            container: None,
                            after,
                            value: text(format!("{seed}:{counter}:{ordinal}")),
                        });
                    }
                    2 | 3 => operations.push(AuthoredOperation::SequenceMove {
                        container: None,
                        element: raw(&elements[draw.below(elements.len())]),
                        after,
                    }),
                    _ => operations.push(AuthoredOperation::SequenceRetract {
                        container: None,
                        element: raw(&elements[draw.below(elements.len())]),
                    }),
                }
            }
            if !groups.is_empty() && draw.below(8) == 0 {
                let target = raw(&format!("{}:0", groups[draw.below(groups.len())]));
                let mut group = [0; 24];
                group.copy_from_slice(&target[..24]);
                operations.push(AuthoredOperation::GroupVisibilityAssign {
                    group,
                    visible: draw.below(2) == 0,
                });
            }
            let group = push(&mut sequence, counter, &operations);
            for (ordinal, operation) in operations.iter().enumerate() {
                let id = format!("{group}:{ordinal}");
                match operation {
                    AuthoredOperation::SequenceInsert { .. } => {
                        elements.push(id.clone());
                        placements.push(id);
                    }
                    AuthoredOperation::SequenceMove { .. } => placements.push(id),
                    _ => {}
                }
            }
            groups.push(group);
            let rendered = sequence.materialized().sequence("").unwrap();
            for element in &elements {
                let derived = rendered
                    .iter()
                    .find(|entry| &entry.element_id == element)
                    .cloned();
                assert_eq!(
                    sequence.materialized().sequence_entry("", element).unwrap(),
                    derived,
                    "seed {seed} group {counter} element {element}"
                );
            }
        }
    }
}

#[test]
fn a_page_allocates_only_its_own_entries() {
    let measure = |size: usize| {
        let map = map_of(size);
        let set = set_of(size);
        let whole = allocated(|| {
            black_box(map.materialized().map("").unwrap());
        });
        let map_page = allocated(|| {
            let (length, page) = map.materialized().map_page("", size / 2, 64).unwrap();
            assert_eq!((length, page.len()), (size, 64));
            black_box(page);
        });
        let set_page = allocated(|| {
            let (length, page) = set.materialized().set_page("", size / 2, 64).unwrap();
            assert_eq!((length, page.len()), (size, 64));
            black_box(page);
        });
        (whole, map_page, set_page)
    };
    let (whole_small, map_small, set_small) = measure(1_000);
    let (whole_large, map_large, set_large) = measure(16_000);
    println!(
        "bytes per read: whole map 1k={whole_small} 16k={whole_large}; \
         map page 1k={map_small} 16k={map_large}; set page 1k={set_small} 16k={set_large}"
    );
    let map = map_of(16_000);
    let whole = map.materialized().map("").unwrap();
    let (_, page) = map.materialized().map_page("", 8_000, 64).unwrap();
    assert_eq!(page, whole[8_000..8_064]);
    let set = set_of(16_000);
    let members = set.materialized().set("").unwrap();
    let (_, page) = set.materialized().set_page("", 8_000, 64).unwrap();
    assert_eq!(page, members[8_000..8_064]);
    assert!(
        map_large < map_small * 2,
        "a map page allocated for the whole map"
    );
    assert!(
        set_large < set_small * 2,
        "a set page allocated for the whole set"
    );
}

#[test]
fn a_warm_sequence_page_costs_its_output_not_the_sequence() {
    let measure = |size: usize| {
        let (sequence, _) = sequence_of(size);
        black_box(sequence.materialized().sequence_page("", 0, 1).unwrap());
        point(|| {
            let (length, page) = sequence
                .materialized()
                .sequence_page("", size / 2, 64)
                .unwrap();
            assert_eq!((length, page.len()), (size, 64));
            black_box(page);
        })
    };
    let small = measure(1_000);
    let large = measure(16_000);
    println!("cost matrix: warm sequence page n=1000 bytes={small} | n=16000 bytes={large}");
    let (sequence, _) = sequence_of(2_000);
    let whole = sequence.materialized().sequence("").unwrap();
    let (_, page) = sequence
        .materialized()
        .sequence_page("", 1_000, 64)
        .unwrap();
    assert_eq!(page, whole[1_000..1_064]);
    assert!(
        large < small.max(64) * 4,
        "a warm sequence page re-derived the order: {small} bytes at 1k, {large} at 16k"
    );
}

/// A root cell assigned `history` times in a row by one writer, then once by each of `concurrent`
/// writers that had all seen that history and none of each other.
fn cell_of(history: usize, concurrent: usize, values: &[String]) -> Engine {
    let mut cell = engine(ContainerKind::Cell);
    let assign = |at: usize| AuthoredOperation::CellAssign {
        container: None,
        value: text(format!("{}{at}", values[at % values.len()])),
    };
    for at in 0..history {
        push(&mut cell, u64::try_from(at).unwrap(), &[assign(at)]);
    }
    let context_root = cell.context_root().unwrap();
    let context = cell.context_witness(&[0x60; 16]).unwrap();
    for writer in 0..concurrent {
        let frame = encode_group(
            &GroupHeader {
                lineage: [0; 32],
                actor: [0x60 + u8::try_from(writer).unwrap(); 16],
                counter: 0,
                epoch: 1,
                context_root,
                witness: context.clone(),
            },
            &[assign(history + writer)],
        )
        .unwrap();
        cell.deliver(&decode_group(&frame).unwrap()).unwrap();
    }
    cell
}

/// A cell's value, its conflict, and the first page of its contributions cost the same after ten
/// times the assignments its writers replaced: the replaced ones are history, never read.
#[test]
fn cell_reads_cost_the_same_after_ten_times_the_replaced_assignments() {
    Hegel::new(|tc: TestCase| {
        let values = tc.draw(gs::vecs(gs::text().max_size(24)).min_size(1).max_size(6));
        let history = tc.draw(gs::integers::<usize>().min_value(20).max_value(200));
        let concurrent = tc.draw(gs::integers::<usize>().min_value(0).max_value(8));
        let limit = tc.draw(gs::integers::<usize>().min_value(1).max_value(64));
        let reads = |history: usize| {
            let cell = cell_of(history, concurrent, &values);
            let value = point(|| {
                black_box(cell.materialized().cell("").unwrap());
            });
            let conflict = point(|| {
                let (total, page) = cell
                    .materialized()
                    .contributions("", SlotName::Cell, true, 0, limit)
                    .unwrap();
                assert_eq!(total, concurrent.max(1));
                black_box(page);
            });
            let page = point(|| {
                black_box(
                    cell.materialized()
                        .contributions("", SlotName::Cell, false, 0, limit)
                        .unwrap(),
                );
            });
            [("value", value), ("conflict", conflict), ("page", page)]
        };
        for ((label, one), (_, ten)) in reads(history).into_iter().zip(reads(history * 10)) {
            println!("cell {label} history={history} concurrent={concurrent} x1={one} x10={ten}");
            assert!(
                ten <= one + one / 4 + 1_024,
                "a cell's {label} read grew with its history: {one} bytes, then {ten}"
            );
        }
    })
    .settings(
        hegel::Settings::new()
            .test_cases(20)
            .derandomize(true)
            .database(None),
    )
    .run();
}
