#![no_main]

use libfuzzer_sys::fuzz_target;
use merge::protocol::{Container, ContainerKind};

// Every frame of one update is delivered, in order, to two engines built alike: admission never
// panics, and both reach the same verdict for every group and render the same field.
fuzz_target!(|data: &[u8]| {
    let Ok(update) = merge::Update::decode(data) else {
        return;
    };
    let groups: Vec<_> = update
        .frames()
        .into_iter()
        .filter_map(|frame| merge::decode_group(frame).ok())
        .collect();
    let Some(first) = groups.first() else {
        return;
    };
    let root = [Container {
        id: String::new(),
        kind: ContainerKind::Map,
    }];
    let mut left = merge::Engine::new(&root).scoped(first.lineage);
    let mut right = left.clone();
    for group in &groups {
        left.deliver(group);
        right.deliver(group);
        assert_eq!(left.refusal(&group.id), right.refusal(&group.id));
    }
    assert_eq!(left.observe(), right.observe());
});
