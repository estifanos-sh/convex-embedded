//! A forked engine that takes one concurrent write to a map or set copies what the write touches,
//! not the container: the storage store forks a field's engine for every author and commit, so a map's whole
//! state copied per write would make each write cost the map. Bytes allocated are counted on this
//! thread; wall time is not asserted.

use merge::{
    protocol::{CanonicalValue, ContainerKind},
    Author,
};

use crate::{replica::Replica, HEAP};

/// Bytes one concurrent write allocates on a fork of an engine whose root container of `kind`
/// holds `keys` entries, written by an author who saw only the first.
fn fork_write_bytes(kind: ContainerKind, keys: usize, write: &dyn Fn(&mut Author)) -> u64 {
    let mut a = Replica::new(0xaa, kind);
    let mut b = None;
    for index in 1..=keys {
        a.write(|author| {
            match kind {
                ContainerKind::Set => author.set_add(
                    None,
                    CanonicalValue::String {
                        value: format!("member-{index}"),
                    },
                ),
                _ => author.map_assign(
                    None,
                    format!("key-{index}"),
                    CanonicalValue::Boolean { value: true },
                ),
            }
            .expect("assign")
        });
        b.get_or_insert_with(|| a.fork(0xbb));
    }
    let (concurrent, ()) = b.expect("a first key").write(write);
    let mut fork = a.engine.clone();
    let (usage, ()) = HEAP.measure(|| fork.deliver(&concurrent).expect("concurrent write"));
    usage.allocated
}

/// One concurrent write.
type Write = Box<dyn Fn(&mut Author)>;

#[test]
fn a_concurrent_write_on_a_fork_copies_what_it_touches() {
    let member = || CanonicalValue::String {
        value: "member-1".to_owned(),
    };
    let writes: [(&str, ContainerKind, Write); 4] = [
        (
            "map retract",
            ContainerKind::Map,
            Box::new(|author| {
                author.map_retract(None, "key-1").expect("retract");
            }),
        ),
        (
            "map assign",
            ContainerKind::Map,
            Box::new(|author| {
                author
                    .map_assign(None, "key-1", CanonicalValue::Boolean { value: false })
                    .expect("assign");
            }),
        ),
        (
            "set retract",
            ContainerKind::Set,
            Box::new(move |author| {
                author.set_retract(None, member()).expect("retract");
            }),
        ),
        (
            "set add",
            ContainerKind::Set,
            Box::new(move |author| {
                author.set_add(None, member()).expect("add");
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
