use merge::protocol::Address;
use std::hint::black_box;

use hegel::{generators as gs, Hegel, TestCase};
use merge::{
    decode_group, encode_group,
    protocol::{CanonicalValue, ContainerKind},
    AuthoredOperation, Engine, GroupHeader,
};

use crate::HEAP;

fn allocated(run: impl FnOnce()) -> usize {
    usize::try_from(HEAP.measure(run).0.allocated).expect("bytes")
}

fn engine(kind: ContainerKind) -> Engine {
    Engine::new(kind)
}

fn push(engine: &mut Engine, counter: u64, operations: &[AuthoredOperation]) -> String {
    let frame = encode_group(
        &GroupHeader {
            lineage: [0; 32],
            actor: [0x55; 16],
            counter,
            context_root: engine.context_root(),
            witness: engine.context_witness(&[0x55; 16]),
        },
        operations,
    )
    .unwrap();
    let group = decode_group(&frame).unwrap();
    engine.deliver(&group);
    group.id.to_string()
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
fn a_page_allocates_only_its_own_entries() {
    let measure = |size: usize| {
        let map = map_of(size);
        let whole = allocated(|| {
            black_box(
                map.materialized()
                    .map_page(Address::Root, 0, usize::MAX)
                    .unwrap(),
            );
        });
        let map_page = allocated(|| {
            let (length, page) = map
                .materialized()
                .map_page(Address::Root, size / 2, 64)
                .unwrap();
            assert_eq!((length, page.len()), (size, 64));
            black_box(page);
        });
        (whole, map_page)
    };
    let (whole_small, map_small) = measure(1_000);
    let (whole_large, map_large) = measure(16_000);
    println!(
        "bytes per read: whole map 1k={whole_small} 16k={whole_large}; \
         map page 1k={map_small} 16k={map_large}"
    );
    let map = map_of(16_000);
    let (_, whole) = map
        .materialized()
        .map_page(Address::Root, 0, usize::MAX)
        .unwrap();
    let (_, page) = map
        .materialized()
        .map_page(Address::Root, 8_000, 64)
        .unwrap();
    assert_eq!(page, whole[8_000..8_064]);
    assert!(
        map_large < map_small * 2,
        "a map page allocated for the whole map"
    );
}

#[test]
fn a_warm_sequence_page_costs_its_output_not_the_sequence() {
    let measure = |size: usize| {
        let (sequence, _) = sequence_of(size);
        black_box(
            sequence
                .materialized()
                .sequence_page(Address::Root, 0, 1)
                .unwrap(),
        );
        point(|| {
            let (length, page) = sequence
                .materialized()
                .sequence_page(Address::Root, size / 2, 64)
                .unwrap();
            assert_eq!((length, page.len()), (size, 64));
            black_box(page);
        })
    };
    let small = measure(1_000);
    let large = measure(16_000);
    println!("cost matrix: warm sequence page n=1000 bytes={small} | n=16000 bytes={large}");
    let (sequence, _) = sequence_of(2_000);
    let (_, whole) = sequence
        .materialized()
        .sequence_page(Address::Root, 0, usize::MAX)
        .unwrap();
    let (_, page) = sequence
        .materialized()
        .sequence_page(Address::Root, 1_000, 64)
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
    let context_root = cell.context_root();
    let context = cell.context_witness(&[0x60; 16]);
    for writer in 0..concurrent {
        let frame = encode_group(
            &GroupHeader {
                lineage: [0; 32],
                actor: [0x60 + u8::try_from(writer).unwrap(); 16],
                counter: 0,
                context_root,
                witness: context.clone(),
            },
            &[assign(history + writer)],
        )
        .unwrap();
        cell.deliver(&decode_group(&frame).unwrap());
    }
    cell
}

/// A cell's value costs the same after ten times the assignments its writers replaced: the
/// replaced ones are history, never read.
#[test]
fn cell_reads_cost_the_same_after_ten_times_the_replaced_assignments() {
    Hegel::new(|tc: TestCase| {
        let values = tc.draw(gs::vecs(gs::text().max_size(24)).min_size(1).max_size(6));
        let history = tc.draw(gs::integers::<usize>().min_value(20).max_value(200));
        let concurrent = tc.draw(gs::integers::<usize>().min_value(0).max_value(8));
        let reads = |history: usize| {
            let cell = cell_of(history, concurrent, &values);
            let value = point(|| {
                black_box(cell.observe());
            });
            [("value", value)]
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
