#![no_main]

use libfuzzer_sys::fuzz_target;
use merge::bytes::hex;
use merge::checkpoint::Checkpoint;
use merge::hashing::sha256;
use merge::protocol::{Container, ContainerKind};
use storage::testkit::merge_restore_field;
use storage::MergeFieldKind;

const ROOT: [Container; 1] = [Container {
    id: String::new(),
    kind: ContainerKind::Map,
}];

/// The field canonical replay renders from these frames, delivering each as a verified group, or
/// `None` when any is refused.
fn canonical(frames: &[&[u8]]) -> Option<merge::Engine> {
    let groups: Vec<_> = frames
        .iter()
        .map(|frame| merge::decode_group(frame).ok())
        .collect::<Option<_>>()?;
    // Unscoped, as the device restore it is compared with is: a frame naming a field lineage is
    // refused by both.
    let mut engine = merge::Engine::new(&groups.first()?.epoch, &ROOT).ok()?;
    for group in &groups {
        engine.deliver(group).ok()?;
        if engine.refusal(&group.id).is_some() {
            return None;
        }
    }
    Some(engine)
}

// The device's own restore, fed an admissible history: intact, it reinstates the field canonical
// replay renders. With one byte of its bytes or its hash flipped it refuses. With a byte flipped
// and the hash recomputed to match, it refuses or reinstates what canonical replay of the altered
// bytes renders, and never panics.
fuzz_target!(|data: &[u8]| {
    let [target, high, low, update @ ..] = data else {
        return;
    };
    let Ok(update) = merge::Update::decode(update) else {
        return;
    };
    // A group id names one frame; a second frame under it is a conflict the storage layer refuses
    // on its own, so a history here holds each id once.
    let mut ids = std::collections::HashSet::new();
    let frames: Vec<&[u8]> = update
        .frames()
        .into_iter()
        .filter(|frame| merge::decode_group(frame).is_ok_and(|group| ids.insert(group.id)))
        .collect();
    let Some((frames, engine)) = (1..=frames.len())
        .rev()
        .find_map(|count| canonical(&frames[..count]).map(|engine| (&frames[..count], engine)))
    else {
        return;
    };
    let Some(epoch) = merge::decode_group(frames[0])
        .ok()
        .and_then(|group| group.epoch.parse::<i64>().ok())
    else {
        return;
    };
    let bytes = Checkpoint::new(frames.to_vec()).encode();
    let hash = hex(&sha256(&[&bytes]));
    // A withheld group's root is never checked until its leaves arrive, so a history holding one
    // may be refused by the restore that must vouch for it; one with every group applied may not.
    let applied = frames
        .iter()
        .all(|frame| merge::decode_group(frame).is_ok_and(|group| engine.applied(&group.id)));
    match merge_restore_field(MergeFieldKind::Doc, bytes.clone(), hash.clone(), epoch) {
        Ok((restored_hash, _, value)) => {
            assert_eq!(
                restored_hash, hash,
                "a restore into its own epoch keeps its bytes"
            );
            assert_eq!(
                value,
                engine.observe(),
                "a restore reads as canonical replay"
            );
        }
        Err(error) => assert!(!applied, "an applied history restores: {error}"),
    }

    let at = usize::from(u16::from_be_bytes([*high, *low]));
    match target % 3 {
        0 => {
            let mut bytes = bytes;
            let at = at % bytes.len();
            bytes[at] ^= 1 | (target >> 2);
            assert!(merge_restore_field(MergeFieldKind::Doc, bytes, hash, epoch).is_err());
        }
        1 => {
            let mut hash = hash.into_bytes();
            let at = at % hash.len();
            hash[at] = if hash[at] == b'0' { b'1' } else { b'0' };
            let hash = String::from_utf8(hash).expect("hex");
            assert!(merge_restore_field(MergeFieldKind::Doc, bytes, hash, epoch).is_err());
        }
        _ => {
            let mut bytes = bytes;
            let at = at % bytes.len();
            bytes[at] ^= 1 | (target >> 2);
            let hash = hex(&sha256(&[&bytes]));
            if let Ok((_, _, value)) =
                merge_restore_field(MergeFieldKind::Doc, bytes.clone(), hash, epoch)
            {
                let replayed = Checkpoint::decode(&bytes)
                    .ok()
                    .and_then(|checkpoint| canonical(checkpoint.frames()));
                if let Some(replayed) = replayed {
                    assert_eq!(
                        value,
                        replayed.observe(),
                        "an admitted page reads as its replay"
                    );
                }
            }
        }
    }
});
