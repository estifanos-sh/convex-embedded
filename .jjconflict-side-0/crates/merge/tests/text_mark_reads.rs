use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    hint::black_box,
    time::{Duration, Instant},
};

use merge::{
    decode_group, encode_group,
    protocol::{CanonicalValue, Container, ContainerKind, MarkBoundaryAffinity, TextMarkAffinity},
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

fn median(mut read: impl FnMut()) -> Duration {
    let mut samples = Vec::new();
    for _ in 0..9 {
        let started = Instant::now();
        for _ in 0..8 {
            read();
        }
        samples.push(started.elapsed() / 8);
    }
    samples.sort();
    samples[4]
}

fn push(engine: &mut Engine, counter: u64, operations: &[AuthoredOperation]) -> [u8; 25] {
    let frame = encode_group(
        &GroupHeader {
            actor: [0x55; 16],
            counter,
            epoch: 1,
            context_root: engine.context_root().unwrap(),
            context: engine.context_leaves().unwrap(),
        },
        operations,
    )
    .unwrap();
    let group = decode_group(&frame).unwrap();
    engine.deliver(&group).unwrap();
    merge::raw_position(&format!("{}:0", group.id)).unwrap()
}

/// One insert of `size` scalars and `marks` marks each covering all of them.
fn marked(size: usize, marks: usize) -> (Engine, Vec<[u8; 27]>) {
    let mut text = Engine::new(
        "1",
        &[Container {
            id: String::new(),
            kind: ContainerKind::Text,
        }],
    )
    .unwrap();
    let insert = push(
        &mut text,
        0,
        &[AuthoredOperation::TextInsert {
            container: None,
            after: None,
            text: "x".repeat(size),
        }],
    );
    let scalars = (0..size)
        .map(|offset| {
            let mut scalar = [0; 27];
            scalar[..25].copy_from_slice(&insert);
            scalar[25..].copy_from_slice(&u16::try_from(offset).unwrap().to_be_bytes());
            scalar
        })
        .collect::<Vec<_>>();
    for mark in 0..marks {
        push(
            &mut text,
            1 + u64::try_from(mark).unwrap(),
            &[AuthoredOperation::TextMarkAssign {
                container: None,
                scalars: scalars.clone(),
                key: format!("m{mark}"),
                value: CanonicalValue::Boolean { value: true },
                affinity: TextMarkAffinity {
                    start: MarkBoundaryAffinity::Fixed,
                    end: MarkBoundaryAffinity::Fixed,
                },
            }],
        );
    }
    (text, scalars)
}

/// One 64-scalar page of marked text, the shape a storage text page reads.
fn page(text: &Engine, start: usize) {
    let scalars = text
        .materialized()
        .text_scalars("", start)
        .unwrap()
        .take(64)
        .collect::<Vec<_>>();
    black_box(scalars);
}

#[test]
#[ignore = "release-only measurement of marked text reads"]
fn marked_page_latency_by_size() {
    for marks in [1, 64] {
        for size in [2_000, 8_000, 32_000] {
            let (mut text, scalars) = marked(size, marks);
            let render = |text: &Engine| {
                black_box(text.materialized().text("").unwrap()[size / 2..size / 2 + 64].to_vec());
            };
            let whole = median(|| render(&text));
            let warm = median(|| page(&text, size / 2));
            let mut counter = 1 + u64::try_from(marks).unwrap();
            let mut edited = |read: &dyn Fn(&Engine)| {
                push(
                    &mut text,
                    counter,
                    &[AuthoredOperation::TextInsert {
                        container: None,
                        after: scalars.last().copied(),
                        text: "y".to_owned(),
                    }],
                );
                counter += 1;
                let started = Instant::now();
                read(&text);
                started.elapsed()
            };
            let mut samples = (0..9)
                .map(|_| edited(&|text| page(text, size / 2)))
                .collect::<Vec<_>>();
            samples.sort();
            let mut rendered = (0..9).map(|_| edited(&render)).collect::<Vec<_>>();
            rendered.sort();
            let (text, _) = marked(size, marks);
            let bytes = allocated(|| page(&text, size / 2));
            let old_bytes = allocated(|| render(&text));
            println!(
                "marks={marks} size={size}: page warm {warm:?}, after edit {:?}, first {bytes} B | whole render cached {whole:?}, after edit {:?}, first {old_bytes} B",
                samples[4],
                rendered[4]
            );
        }
    }
}

/// Bytes a 64-scalar marked page allocates in the middle of `size` scalars under `marks` marks:
/// the first read, a warm read, and the first read after one appended scalar.
fn page_costs(size: usize, marks: usize) -> [usize; 3] {
    let (mut text, scalars) = marked(size, marks);
    let cold = allocated(|| page(&text, size / 2));
    let warm = allocated(|| page(&text, size / 2));
    push(
        &mut text,
        1 + u64::try_from(marks).unwrap(),
        &[AuthoredOperation::TextInsert {
            container: None,
            after: scalars.last().copied(),
            text: "y".to_owned(),
        }],
    );
    let edited = allocated(|| page(&text, size / 2));
    [cold, warm, edited]
}

#[test]
fn a_marked_page_costs_its_output_not_the_document() {
    let small = page_costs(2_000, 16);
    let large = page_costs(32_000, 16);
    for (name, index) in [
        ("first read", 0),
        ("warm read", 1),
        ("read after an edit", 2),
    ] {
        assert!(
            large[index] <= 2 * small[index],
            "{name}: {} B at 32k scalars vs {} B at 2k",
            large[index],
            small[index]
        );
    }
}
