//! Carry a checkpoint's frames into another epoch.
//!
//! A restore starts a new field generation on the history a revision kept. Every identity in that
//! history — actors, counters, operation ordinals — is epoch-independent, so the frames travel as
//! they are; only the epoch each prelude names and the context root it digests over that epoch
//! change. Rewriting them is what lets a group authored at the new epoch stand on the restored
//! groups: its leaves name the same actors at the same heights, and the deployment and every
//! replica derive the same root for them.

use crate::checkpoint::{actor_clock_root, context_digest, CausalScope, CheckpointError};
use crate::wire::{decode_group, WireError};

const EPOCH_AT: usize = 28;
const ROOT_AT: usize = 36;
const ROOT_END: usize = 68;

/// Why a checkpoint could not be carried into another epoch.
#[derive(Debug)]
pub enum RekeyError {
    Wire(WireError),
    Checkpoint(CheckpointError),
    Truncated,
}

impl From<WireError> for RekeyError {
    fn from(error: WireError) -> Self {
        Self::Wire(error)
    }
}

impl From<CheckpointError> for RekeyError {
    fn from(error: CheckpointError) -> Self {
        Self::Checkpoint(error)
    }
}

/// Rewrite one group frame, or a checkpoint of length-delimited frames, to `epoch`.
///
/// The output has the same framing as the input, so a checkpoint stays a checkpoint and a lone
/// frame stays a lone frame.
pub fn rekey(bytes: &[u8], epoch: u64) -> Result<Vec<u8>, RekeyError> {
    if decode_group(bytes).is_ok() {
        return rekey_frame(bytes, epoch);
    }
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let end = at.checked_add(4).ok_or(RekeyError::Truncated)?;
        let header = bytes.get(at..end).ok_or(RekeyError::Truncated)?;
        let length = u32::from_be_bytes([header[0], header[1], header[2], header[3]]);
        let frame_end = usize::try_from(length)
            .ok()
            .and_then(|length| end.checked_add(length))
            .ok_or(RekeyError::Truncated)?;
        let frame = bytes.get(end..frame_end).ok_or(RekeyError::Truncated)?;
        out.extend_from_slice(header);
        out.extend_from_slice(&rekey_frame(frame, epoch)?);
        at = frame_end;
    }
    Ok(out)
}

fn rekey_frame(frame: &[u8], epoch: u64) -> Result<Vec<u8>, RekeyError> {
    let group = decode_group(frame)?;
    let scope = CausalScope {
        lineage_key: [0u8; 32],
        epoch,
    };
    let root = context_digest(&scope, &actor_clock_root(&group.context)?);
    let mut out = frame.to_vec();
    out[EPOCH_AT..ROOT_AT].copy_from_slice(&epoch.to_be_bytes());
    out[ROOT_AT..ROOT_END].copy_from_slice(&root);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::rekey;
    use crate::encode::{encode_group, AuthoredOperation, GroupHeader};
    use crate::engine::Engine;
    use crate::protocol::{CanonicalValue, Container, ContainerKind};
    use crate::wire::decode_group;

    fn root() -> Container {
        Container {
            id: String::new(),
            kind: ContainerKind::Map,
        }
    }

    fn authored(engine: &Engine, actor: u8, counter: u64, epoch: u64, key: &str) -> Vec<u8> {
        let header = GroupHeader {
            actor: [actor; 16],
            counter,
            epoch,
            context_root: engine.context_root().expect("usable clock"),
            context: engine.context_leaves().expect("usable clock"),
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

    fn checkpoint(frames: &[Vec<u8>]) -> Vec<u8> {
        let mut out = Vec::new();
        for frame in frames {
            out.extend_from_slice(&u32::try_from(frame.len()).unwrap().to_be_bytes());
            out.extend_from_slice(frame);
        }
        out
    }

    #[test]
    fn a_rekeyed_checkpoint_replays_verified_at_the_new_epoch_with_the_same_heights() {
        let mut origin = Engine::new("3", &[root()]).expect("engine");
        let mut frames = Vec::new();
        for (actor, counter, key) in [(1, 1, "a"), (2, 1, "b"), (1, 2, "c")] {
            let frame = authored(&origin, actor, counter, 3, key);
            origin
                .deliver(&decode_group(&frame).expect("group"))
                .expect("applied");
            frames.push(frame);
        }
        let carried = rekey(&checkpoint(&frames), 7).expect("rekeyed");

        let mut restored = Engine::new("7", &[root()]).expect("engine");
        let mut at = 0;
        while at < carried.len() {
            let length = u32::from_be_bytes(carried[at..at + 4].try_into().unwrap()) as usize;
            let group = decode_group(&carried[at + 4..at + 4 + length]).expect("group");
            assert_eq!(group.epoch, "7");
            restored.deliver(&group).expect("applied at the new epoch");
            at += 4 + length;
        }
        assert_eq!(restored.context_leaves(), origin.context_leaves());
        assert_ne!(restored.context_root(), origin.context_root());
        assert_eq!(restored.observe(), origin.observe());

        let next = authored(&restored, 2, 2, 7, "d");
        restored
            .deliver(&decode_group(&next).expect("group"))
            .expect("a group authored on the restored base applies");
        assert!(restored.applied(&format!("{}:2", "02".repeat(16))));
    }

    #[test]
    fn a_lone_frame_keeps_its_framing() {
        let origin = Engine::new("0", &[root()]).expect("engine");
        let frame = authored(&origin, 9, 1, 0, "x");
        let carried = rekey(&frame, 1).expect("rekeyed");
        assert_eq!(carried.len(), frame.len());
        assert_eq!(decode_group(&carried).expect("group").epoch, "1");
        assert_eq!(rekey(&carried, 0).expect("back"), frame);
    }
}
