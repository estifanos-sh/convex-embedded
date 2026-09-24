//! A forked engine that takes one concurrent write to a map or set copies what the write touches,
//! not the container: the storage store forks a field's engine for every author and commit, so a map's whole
//! state copied per write would make each write cost the map. Bytes allocated are counted on this
//! thread; wall time is not asserted.

#[path = "support/protocol.rs"]
mod protocol;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use crate::protocol::{CanonicalValue, Container, ContainerKind, Group, Operation};

thread_local! {
    static ALLOCATED: Cell<usize> = const { Cell::new(0) };
}

struct Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATED.with(|allocated| allocated.set(allocated.get() + layout.size()));
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

fn group(id: &str, dependencies: &[String], operation: Operation) -> Group {
    let (actor, counter) = id.split_once(':').expect("group id");
    Group {
        id: id.to_owned(),
        actor_id: actor.to_owned(),
        counter: counter.to_owned(),
        epoch: "1".to_owned(),
        dependency_group_ids: dependencies.to_vec(),
        context_root: None,
        context: Vec::new(),
        operations: vec![operation],
    }
}

/// Bytes one concurrent write allocates on a fork of an engine whose root container of `kind`
/// holds `keys` entries.
fn fork_write_bytes(kind: ContainerKind, keys: usize, write: &dyn Fn(&str) -> Operation) -> usize {
    let mut engine = merge::Engine::new(
        "1",
        &[Container {
            id: "root".to_owned(),
            kind,
        }],
    )
    .expect("engine");
    for index in 1..=keys {
        let dependencies = if index == 1 {
            Vec::new()
        } else {
            vec![format!("a:{}", index - 1)]
        };
        engine
            .deliver(&group(
                &format!("a:{index}"),
                &dependencies,
                match kind {
                    ContainerKind::Set => Operation::SetAdd {
                        id: format!("a:{index}:0"),
                        container_id: "root".to_owned(),
                        value: CanonicalValue::String {
                            value: format!("member-{index}"),
                        },
                    },
                    _ => Operation::MapAssign {
                        id: format!("a:{index}:0"),
                        container_id: "root".to_owned(),
                        key: format!("key-{index}"),
                        value: CanonicalValue::Boolean { value: true },
                    },
                },
            ))
            .expect("assign");
    }
    let concurrent = group("b:1", &["a:1".to_owned()], write("b:1:0"));
    let mut fork = engine.clone();
    let before = ALLOCATED.with(Cell::get);
    fork.deliver(&concurrent).expect("concurrent write");
    ALLOCATED.with(Cell::get) - before
}

/// One concurrent write, by the operation id it is given.
type Write = Box<dyn Fn(&str) -> Operation>;

#[test]
fn a_concurrent_write_on_a_fork_copies_what_it_touches() {
    let member = || CanonicalValue::String {
        value: "member-1".to_owned(),
    };
    let writes: [(&str, ContainerKind, Write); 4] = [
        (
            "map retract",
            ContainerKind::Map,
            Box::new(|id| Operation::MapRetract {
                id: id.to_owned(),
                container_id: "root".to_owned(),
                key: "key-1".to_owned(),
            }),
        ),
        (
            "map assign",
            ContainerKind::Map,
            Box::new(|id| Operation::MapAssign {
                id: id.to_owned(),
                container_id: "root".to_owned(),
                key: "key-1".to_owned(),
                value: CanonicalValue::Boolean { value: false },
            }),
        ),
        (
            "set retract",
            ContainerKind::Set,
            Box::new(move |id| Operation::SetRetract {
                id: id.to_owned(),
                container_id: "root".to_owned(),
                value: member(),
            }),
        ),
        (
            "set add",
            ContainerKind::Set,
            Box::new(move |id| Operation::SetAdd {
                id: id.to_owned(),
                container_id: "root".to_owned(),
                value: member(),
            }),
        ),
    ];
    for (name, kind, write) in &writes {
        let small = fork_write_bytes(*kind, 32, write.as_ref());
        let large = fork_write_bytes(*kind, 2_048, write.as_ref());
        println!("concurrent {name}: {small} bytes at 32 entries, {large} at 2048");
        assert!(
            large <= small * 2,
            "a concurrent {name} on a fork copied the container: {small} bytes at 32 entries, \
             {large} at 2048"
        );
    }
}
