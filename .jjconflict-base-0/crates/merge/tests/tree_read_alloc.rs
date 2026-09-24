use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::hint::black_box;

use merge::engine::MaterializedPositionAnchor;
use merge::protocol::{CanonicalValue, Container, ContainerKind, Group, Operation};
use merge::token::{PositionAffinity, PositionKind};
use merge::Engine;

thread_local! {
    static CALLS: Cell<usize> = const { Cell::new(0) };
    static BYTES: Cell<usize> = const { Cell::new(0) };
}

struct Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        CALLS.with(|calls| calls.set(calls.get() + 1));
        BYTES.with(|bytes| bytes.set(bytes.get() + layout.size()));
        unsafe { System.alloc(layout) }
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        CALLS.with(|calls| calls.set(calls.get() + 1));
        BYTES.with(|bytes| bytes.set(bytes.get() + size));
        unsafe { System.realloc(pointer, layout, size) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        unsafe { System.dealloc(pointer, layout) };
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

fn measure(run: impl FnOnce()) -> (usize, usize) {
    let before_calls = CALLS.with(Cell::get);
    let before_bytes = BYTES.with(Cell::get);
    run();
    (
        CALLS.with(Cell::get) - before_calls,
        BYTES.with(Cell::get) - before_bytes,
    )
}

fn group(actor: u8, dependencies: &[String], operations: Vec<Operation>) -> Group {
    let actor_id = format!("{actor:02x}").repeat(16);
    Group {
        id: format!("{actor_id}:1"),
        actor_id,
        counter: "1".into(),
        epoch: "1".into(),
        dependency_group_ids: dependencies.to_vec(),
        context_root: None,
        context: Vec::new(),
        operations,
    }
}

fn fixture() -> (Engine, String, String, String, String) {
    let mut engine = Engine::new(
        "1",
        &[Container {
            id: "tree".into(),
            kind: ContainerKind::Tree,
        }],
    )
    .unwrap();
    let seed_id = format!("{}:1", "01".repeat(16));
    let alice_id = format!("{}:1", "02".repeat(16));
    let left = format!("{seed_id}:0");
    let right = format!("{seed_id}:1");
    let seed = group(
        1,
        &[],
        [left.as_str(), right.as_str()]
            .into_iter()
            .map(|node_id| Operation::TreeInsert {
                id: node_id.into(),
                container_id: "tree".into(),
                node_id: node_id.into(),
                parent_node_id: None,
                after_position_id: None,
                value: CanonicalValue::Null,
            })
            .collect(),
    );
    let alice = group(
        2,
        std::slice::from_ref(&seed.id),
        (0..16)
            .map(|ordinal| Operation::TreeMove {
                id: format!("{alice_id}:{ordinal}"),
                container_id: "tree".into(),
                node_id: left.clone(),
                parent_node_id: Some(right.clone()),
                after_position_id: (ordinal > 0).then(|| format!("{alice_id}:{}", ordinal - 1)),
            })
            .collect(),
    );
    let bob_id = format!("{}:1", "03".repeat(16));
    let bob = group(
        3,
        std::slice::from_ref(&seed.id),
        vec![Operation::TreeMove {
            id: format!("{bob_id}:0"),
            container_id: "tree".into(),
            node_id: right.clone(),
            parent_node_id: Some(left.clone()),
            after_position_id: None,
        }],
    );
    for authored in [&seed, &alice, &bob] {
        engine.deliver(authored).unwrap();
    }
    (engine, left, right, alice_id, bob_id)
}

#[test]
fn borrowed_tree_parent_reads_do_not_allocate() {
    let (engine, left, right, alice_id, bob_id) = fixture();
    let read = engine.materialized().tree_read("tree").unwrap();
    let root = read.list(None, 0).next().unwrap();
    assert_eq!(root.node_id, left);
    assert_eq!(read.list(Some(&left), 0).next().unwrap().node_id, right);
    assert_eq!(read.list(Some(&right), 0).len(), 0);
    let node = root.production_node_id.unwrap();
    let get = measure(|| {
        for _ in 0..1_024 {
            black_box(read.get(&node).unwrap());
        }
    });
    let child_page = measure(|| {
        for _ in 0..1_024 {
            black_box(read.list(Some(&left), 0).next().unwrap());
        }
    });
    let anchor = format!("{alice_id}:7");
    let visible_anchor = format!("{bob_id}:0");
    let position_at = |parent, anchor, affinity| {
        engine
            .materialized()
            .position_index(
                "tree",
                parent,
                PositionKind::Tree,
                affinity,
                MaterializedPositionAnchor::Position(anchor),
            )
            .unwrap()
            .unwrap()
    };
    assert_eq!(position_at(None, &left, PositionAffinity::Right), 0);
    assert_eq!(position_at(None, &left, PositionAffinity::Left), 1);
    assert_eq!(
        position_at(Some(&left), &visible_anchor, PositionAffinity::Right),
        0
    );
    assert_eq!(
        position_at(Some(&left), &visible_anchor, PositionAffinity::Left),
        1
    );
    assert_eq!(
        position_at(Some(&right), &anchor, PositionAffinity::Right),
        0
    );
    assert_eq!(
        position_at(Some(&right), &anchor, PositionAffinity::Left),
        0
    );
    let position = measure(|| {
        for _ in 0..1_024 {
            black_box(position_at(Some(&right), &anchor, PositionAffinity::Right));
        }
    });
    let visible_position = measure(|| {
        for _ in 0..1_024 {
            black_box(position_at(
                Some(&left),
                &visible_anchor,
                PositionAffinity::Right,
            ));
        }
    });
    eprintln!(
        "TREE_PARENT_ALLOC get={}calls/{}B child_page={}calls/{}B losing_position={}calls/{}B visible_position={}calls/{}B",
        get.0,
        get.1,
        child_page.0,
        child_page.1,
        position.0,
        position.1,
        visible_position.0,
        visible_position.1
    );
    assert_eq!(get.0, 0);
    assert_eq!(child_page.0, 0);
    assert_eq!(position.0, 0);
    assert_eq!(visible_position.0, 0);
}
