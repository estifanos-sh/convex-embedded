//! A checkpoint carried into another epoch replays at that epoch with the same heights.

use merge::checkpoint::Checkpoint;
use merge::engine::Engine;
use merge::protocol::{CanonicalValue, Container, ContainerKind};
use merge::{decode_group, encode_group, AuthoredOperation, GroupHeader};

fn root() -> Container {
    Container {
        id: String::new(),
        kind: ContainerKind::Map,
    }
}

fn authored(engine: &Engine, actor: u8, counter: u64, epoch: u64, key: &str) -> Vec<u8> {
    let header = GroupHeader {
        lineage: [0; 32],
        actor: [actor; 16],
        counter,
        epoch,
        context_root: engine.context_root().expect("usable clock"),
        witness: engine.context_witness(&[actor; 16]).expect("usable clock"),
    };
    encode_group(
        &header,
        &[AuthoredOperation::MapAssign {
            container: None,
            key: key.to_owned(),
            value: CanonicalValue::Null,
        }],
    )
    .expect("canonical group")
}

#[test]
fn a_rekeyed_checkpoint_replays_verified_at_the_new_epoch_with_the_same_heights() {
    let mut origin = Engine::new("3", &[root()]).expect("engine");
    let mut frames = Vec::new();
    for (actor, counter, key) in [(1, 0, "a"), (2, 0, "b"), (1, 1, "c")] {
        let frame = authored(&origin, actor, counter, 3, key);
        origin
            .deliver(&decode_group(&frame).expect("group"))
            .expect("applied");
        frames.push(frame);
    }
    let checkpoint = Checkpoint::new(frames.iter().map(Vec::as_slice).collect());
    let encoded = checkpoint.encode();
    assert_eq!(Checkpoint::decode(&encoded).expect("framed"), checkpoint);
    let carried = checkpoint.rekey(7).expect("rekeyed");

    let mut restored = Engine::new("7", &[root()]).expect("engine");
    let carried = Checkpoint::decode(&carried).expect("framed");
    assert_eq!(carried.frames().len(), frames.len());
    for frame in carried.frames() {
        let group = decode_group(frame).expect("group");
        assert_eq!(group.epoch, "7");
        restored.deliver(&group).expect("applied at the new epoch");
    }
    assert_eq!(
        restored.context_witness(&[0x33; 16]),
        origin.context_witness(&[0x33; 16])
    );
    assert_ne!(restored.context_root(), origin.context_root());
    assert_eq!(restored.observe(), origin.observe());

    let next = authored(&restored, 2, 1, 7, "d");
    restored
        .deliver(&decode_group(&next).expect("group"))
        .expect("a group authored on the restored base applies");
    assert!(restored.applied(&format!("{}:1", "02".repeat(16))));
}

#[test]
fn rekeying_back_restores_the_original_bytes() {
    let origin = Engine::new("0", &[root()]).expect("engine");
    let frame = authored(&origin, 9, 1, 0, "x");
    let checkpoint = Checkpoint::new(vec![frame.as_slice()]);
    let carried = checkpoint.rekey(1).expect("rekeyed");
    assert_eq!(carried.len(), frame.len() + 4);
    let carried = Checkpoint::decode(&carried).expect("framed");
    assert_eq!(decode_group(carried.frames()[0]).expect("group").epoch, "1");
    assert_eq!(carried.rekey(0).expect("back"), checkpoint.encode());
}

#[test]
fn a_truncated_or_overrun_checkpoint_does_not_decode() {
    let origin = Engine::new("0", &[root()]).expect("engine");
    let frame = authored(&origin, 9, 1, 0, "x");
    let encoded = Checkpoint::new(vec![frame.as_slice()]).encode();
    assert!(Checkpoint::decode(&encoded[..3]).is_err());
    assert!(Checkpoint::decode(&encoded[..encoded.len() - 1]).is_err());
    assert_eq!(
        Checkpoint::decode(&[]).expect("empty").frames(),
        Vec::<&[u8]>::new()
    );
    assert!(Checkpoint::decode(&[0, 0, 0, 0])
        .expect("one empty frame")
        .rekey(1)
        .is_err());
}
