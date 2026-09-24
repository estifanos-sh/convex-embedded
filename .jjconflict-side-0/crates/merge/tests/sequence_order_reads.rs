use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    hint::black_box,
};

use merge::{
    decode_group, encode_group,
    engine::MaterializedPositionAnchor,
    protocol::{CanonicalValue, Container, ContainerKind},
    token::{PositionAffinity, PositionKind},
    AuthoredOperation, Engine, GroupHeader,
};

thread_local! {
    static BYTES: Cell<usize> = const { Cell::new(0) };
}

struct Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        BYTES.with(|bytes| bytes.set(bytes.get() + layout.size()));
        unsafe { System.alloc(layout) }
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        BYTES.with(|bytes| bytes.set(bytes.get() + size));
        unsafe { System.realloc(pointer, layout, size) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        unsafe { System.dealloc(pointer, layout) };
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

fn allocated(run: impl FnOnce()) -> usize {
    let before = BYTES.with(Cell::get);
    run();
    BYTES.with(Cell::get) - before
}

const BATCH: usize = 200;

struct Sequence {
    engine: Engine,
    counter: u64,
    placements: Vec<String>,
}

impl Sequence {
    fn new() -> Self {
        Self {
            engine: Engine::new(
                "1",
                &[Container {
                    id: String::new(),
                    kind: ContainerKind::Sequence,
                }],
            )
            .unwrap(),
            counter: 0,
            placements: Vec::new(),
        }
    }

    fn push(&mut self, operations: &[AuthoredOperation]) -> String {
        let header = GroupHeader {
            actor: [0x55; 16],
            counter: self.counter,
            epoch: 1,
            context_root: self.engine.context_root().unwrap(),
            context: self.engine.context_leaves().unwrap(),
        };
        self.counter += 1;
        self.deliver(&header, operations)
    }

    fn deliver(&mut self, header: &GroupHeader, operations: &[AuthoredOperation]) -> String {
        let frame = encode_group(header, operations).unwrap();
        let group = decode_group(&frame).unwrap();
        self.engine.deliver(&group).unwrap();
        for (ordinal, operation) in operations.iter().enumerate() {
            if matches!(
                operation,
                AuthoredOperation::SequenceInsert { .. } | AuthoredOperation::SequenceMove { .. }
            ) {
                self.placements.push(format!("{}:{ordinal}", group.id));
            }
        }
        group.id
    }

    /// `size` elements, each appended after the last: the anchor chain a person typing a list
    /// builds, which is the deepest shape an ordered container takes.
    fn appended(size: usize) -> Self {
        let mut sequence = Self::new();
        let mut after = None;
        for batch in (0..size).collect::<Vec<_>>().chunks(BATCH) {
            let mut operations = Vec::new();
            for index in batch {
                operations.push(AuthoredOperation::SequenceInsert {
                    container: None,
                    after,
                    value: CanonicalValue::String {
                        value: format!("e{index}"),
                    },
                });
                let id = format!("{}:{}", sequence.group_id(), operations.len() - 1);
                after = Some(merge::raw_position(&id).unwrap());
            }
            sequence.push(&operations);
        }
        sequence
    }

    fn group_id(&self) -> String {
        format!("{}:{}", merge::bytes::hex(&[0x55; 16]), self.counter)
    }

    /// One element inserted in the middle of the sequence.
    fn edit(&mut self) {
        let anchor = merge::raw_position(&self.placements[self.placements.len() / 2]).unwrap();
        self.push(&[AuthoredOperation::SequenceInsert {
            container: None,
            after: Some(anchor),
            value: CanonicalValue::String {
                value: "edit".to_owned(),
            },
        }]);
    }

    /// The reads a list view makes after an edit: a one-item page halfway down, the page a
    /// captured index resolves, the index of a held position, and the end.
    fn read(&self, size: usize) {
        let materialized = self.engine.materialized();
        let (length, page) = materialized.sequence_page("", size / 2, 1).unwrap();
        assert_eq!(page.len(), 1);
        black_box((length, page));
        black_box(materialized.sequence_page("", size / 4, 1).unwrap());
        let anchor = &self.placements[size / 3];
        black_box(
            materialized
                .position_index(
                    "",
                    None,
                    PositionKind::Sequence,
                    PositionAffinity::Right,
                    MaterializedPositionAnchor::Position(anchor),
                )
                .unwrap(),
        );
        black_box(
            materialized
                .position_index(
                    "",
                    None,
                    PositionKind::Sequence,
                    PositionAffinity::Right,
                    MaterializedPositionAnchor::End,
                )
                .unwrap(),
        );
    }
}

/// The bytes a list view allocates reading a sequence of `size` right after one edit to it.
fn reads_after_an_edit(size: usize) -> usize {
    let mut sequence = Sequence::appended(size);
    sequence.read(size);
    sequence.edit();
    allocated(|| sequence.read(size))
}

#[test]
fn reads_after_an_edit_cost_their_output_not_the_sequence() {
    let small = reads_after_an_edit(4_000);
    let large = reads_after_an_edit(64_000);
    println!("bytes read after an edit: 4k={small} 64k={large}");
    assert!(
        large <= small * 2,
        "reading a sequence after an edit re-derived its order: 4k={small} 64k={large}"
    );
}

#[test]
fn every_placement_resolves_to_where_the_page_shows_it() {
    let mut sequence = Sequence::appended(300);
    for _ in 0..40 {
        sequence.edit();
    }
    let element = sequence.placements[10].clone();
    let raw = merge::raw_position(&element).unwrap();
    sequence.push(&[
        AuthoredOperation::SequenceMove {
            container: None,
            element: raw,
            after: None,
        },
        AuthoredOperation::SequenceRetract {
            container: None,
            element: merge::raw_position(&sequence.placements[20]).unwrap(),
        },
    ]);
    let materialized = sequence.engine.materialized();
    let whole = materialized.sequence("").unwrap();
    let (length, _) = materialized.sequence_page("", 0, 0).unwrap();
    assert_eq!(length, whole.len());
    for (index, entry) in whole.iter().enumerate() {
        let (_, page) = materialized.sequence_page("", index, 1).unwrap();
        assert_eq!(page.as_slice(), std::slice::from_ref(entry));
        for (affinity, expected) in [
            (PositionAffinity::Right, index),
            (PositionAffinity::Left, index + 1),
        ] {
            assert_eq!(
                materialized
                    .position_index(
                        "",
                        None,
                        PositionKind::Sequence,
                        affinity,
                        MaterializedPositionAnchor::Position(&entry.position_id),
                    )
                    .unwrap(),
                Some(expected),
                "{}",
                entry.position_id
            );
        }
    }
    assert_eq!(
        materialized
            .position_index(
                "",
                None,
                PositionKind::Sequence,
                PositionAffinity::Right,
                MaterializedPositionAnchor::End,
            )
            .unwrap(),
        Some(whole.len())
    );
}

fn value(label: String) -> CanonicalValue {
    CanonicalValue::String { value: label }
}

/// `size` elements all inserted at the start: every one lands in the same gap.
fn same_gap(size: usize) -> Sequence {
    let mut sequence = Sequence::new();
    for batch in (0..size).collect::<Vec<_>>().chunks(BATCH) {
        let operations = batch
            .iter()
            .map(|index| AuthoredOperation::SequenceInsert {
                container: None,
                after: None,
                value: value(format!("g{index}")),
            })
            .collect::<Vec<_>>();
        sequence.push(&operations);
    }
    sequence
}

/// A seed element, then `size` more inserted after it by concurrent writers who all saw only the
/// seed: one fork of siblings ordered by writer priority alone.
fn fork(size: usize) -> Sequence {
    let mut sequence = Sequence::new();
    sequence.push(&[AuthoredOperation::SequenceInsert {
        container: None,
        after: None,
        value: value("seed".to_owned()),
    }]);
    let anchor = merge::raw_position(&sequence.placements[0]).unwrap();
    let context_root = sequence.engine.context_root().unwrap();
    let context = sequence.engine.context_leaves().unwrap();
    // 250 inserts a writer keeps a million within the 4,096 writers one causal context names.
    for (writer, batch) in (0..size).collect::<Vec<_>>().chunks(250).enumerate() {
        let mut actor = [0x10; 16];
        actor[8..].copy_from_slice(&u64::try_from(writer + 1).unwrap().to_be_bytes());
        let operations = batch
            .iter()
            .map(|index| AuthoredOperation::SequenceInsert {
                container: None,
                after: Some(anchor),
                value: value(format!("f{index}")),
            })
            .collect::<Vec<_>>();
        sequence.deliver(
            &GroupHeader {
                actor,
                counter: 0,
                epoch: 1,
                context_root,
                context: context.clone(),
            },
            &operations,
        );
    }
    sequence
}

/// `size` appended elements, a group retracting a batch of them, and that group hidden again:
/// the retracted elements come back.
fn resurrection(size: usize) -> Sequence {
    let mut sequence = Sequence::appended(size);
    let retracted = (0..BATCH)
        .map(|at| AuthoredOperation::SequenceRetract {
            container: None,
            element: merge::raw_position(&sequence.placements[at * (size / BATCH)]).unwrap(),
        })
        .collect::<Vec<_>>();
    let group = sequence.push(&retracted);
    let target = merge::raw_position(&format!("{group}:0")).unwrap();
    let mut hidden = [0; 24];
    hidden.copy_from_slice(&target[..24]);
    sequence.push(&[AuthoredOperation::GroupVisibilityAssign {
        group: hidden,
        visible: false,
    }]);
    let (length, _) = sequence
        .engine
        .materialized()
        .sequence_page("", 0, 0)
        .unwrap();
    assert_eq!(length, size, "every retracted element came back");
    sequence
}

/// A million elements in each adversarial shape: every insert at one gap, a fork of concurrent
/// writers at one anchor, and a batch retracted then resurrected. The reads a list view makes
/// right after the last edit must cost their output, not the million.
#[test]
#[ignore = "release-only million-element adversarial sequence gates"]
fn million_element_sequences_read_their_output_after_an_edit() {
    for (label, build) in [
        ("same gap", &same_gap as &dyn Fn(usize) -> Sequence),
        ("fork", &fork as &dyn Fn(usize) -> Sequence),
        ("resurrection", &resurrection as &dyn Fn(usize) -> Sequence),
        (
            "appended",
            &Sequence::appended as &dyn Fn(usize) -> Sequence,
        ),
    ] {
        let mut small = build(4_000);
        small.edit();
        let small_bytes = allocated(|| small.read(4_000));
        let mut large = build(1_000_000);
        large.edit();
        let large_bytes = allocated(|| large.read(1_000_000));
        println!("{label}: bytes read after an edit 4k={small_bytes} 1M={large_bytes}");
        assert!(
            large_bytes <= small_bytes * 2,
            "{label}: 4k={small_bytes} 1M={large_bytes}"
        );
    }
}

#[test]
fn adversarial_shapes_read_their_output_after_an_edit() {
    for (label, build) in [
        ("same gap", &same_gap as &dyn Fn(usize) -> Sequence),
        ("fork", &fork as &dyn Fn(usize) -> Sequence),
        ("resurrection", &resurrection as &dyn Fn(usize) -> Sequence),
    ] {
        let mut small = build(4_000);
        small.edit();
        let small_bytes = allocated(|| small.read(4_000));
        let mut large = build(64_000);
        large.edit();
        let large_bytes = allocated(|| large.read(64_000));
        println!("{label}: bytes read after an edit 4k={small_bytes} 64k={large_bytes}");
        assert!(
            large_bytes <= small_bytes * 2,
            "{label}: 4k={small_bytes} 64k={large_bytes}"
        );
    }
}
