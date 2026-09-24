#![no_main]

use libfuzzer_sys::fuzz_target;
use merge::checkpoint::Checkpoint;
use merge::hashing::sha256;
use merge::protocol::{Container, ContainerKind};

const ROOT: [Container; 1] = [Container {
    id: String::new(),
    kind: ContainerKind::Map,
}];

/// What a publication stores beside a checkpoint's bytes: their digest and the clock root the
/// fold reached. Both are derived; neither is trusted over the bytes.
struct Published {
    bytes: Vec<u8>,
    digest: [u8; 32],
    root: Option<[u8; 32]>,
}

/// A restore: the bytes must match their digest, and the frames they hold must reach the root the
/// publication names, or nothing is served.
fn restore(published: &Published) -> Option<merge::Engine> {
    if sha256(&[&published.bytes]) != published.digest {
        return None;
    }
    let checkpoint = Checkpoint::decode(&published.bytes).ok()?;
    let groups: Vec<_> = checkpoint
        .frames()
        .iter()
        .map(|frame| merge::decode_group(frame).ok())
        .collect::<Option<_>>()?;
    let first = groups.first()?;
    let mut engine = merge::Engine::new(&first.epoch, &ROOT)
        .ok()?
        .scoped(first.lineage);
    for group in &groups {
        engine.deliver_trusted(group).ok()?;
    }
    (engine.context_root() == published.root).then_some(engine)
}

// A random admissible history is published, then exactly one byte of its page, its digest, or its
// root is corrupted. A restore of the intact publication serves the canonical field; a restore of
// a corrupt one refuses, and never serves a value.
fuzz_target!(|data: &[u8]| {
    let [target, high, low, update @ ..] = data else {
        return;
    };
    let Ok(update) = merge::Update::decode(update) else {
        return;
    };
    let groups: Vec<_> = update
        .frames()
        .into_iter()
        .filter_map(|frame| Some((frame, merge::decode_group(frame).ok()?)))
        .collect();
    let Some((_, first)) = groups.first() else {
        return;
    };
    let Ok(canonical) = merge::Engine::new(&first.epoch, &ROOT) else {
        return;
    };
    let mut canonical = canonical.scoped(first.lineage);
    let mut admitted = Vec::new();
    for (frame, group) in &groups {
        if canonical.deliver(group).is_ok() && canonical.applied(&group.id) {
            admitted.push(*frame);
        }
    }
    if admitted.is_empty() {
        return;
    }
    let mut canonical = merge::Engine::new(&first.epoch, &ROOT)
        .expect("engine")
        .scoped(first.lineage);
    for frame in &admitted {
        let group = merge::decode_group(frame).expect("admitted frame decodes");
        canonical.deliver(&group).expect("admitted frame delivers");
    }
    let bytes = Checkpoint::new(admitted).encode();
    let mut published = Published {
        digest: sha256(&[&bytes]),
        root: canonical.context_root(),
        bytes,
    };
    let restored = restore(&published).expect("an intact publication restores");
    assert_eq!(restored.observe(), canonical.observe());

    let at = usize::from(u16::from_be_bytes([*high, *low]));
    match target % 3 {
        0 => {
            let at = at % published.bytes.len();
            published.bytes[at] ^= 1 | (target >> 2);
        }
        1 => published.digest[at % 32] ^= 1,
        _ => match published.root.as_mut() {
            Some(root) => root[at % 32] ^= 1,
            None => published.root = Some([0; 32]),
        },
    }
    assert!(
        restore(&published).is_none(),
        "a corrupt publication is refused"
    );
});
