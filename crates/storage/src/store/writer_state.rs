use sha2::{Digest, Sha256};

use super::{hex, FieldAt, StorageError};

const KEY_PREFIX: &str = "merge_writer:";
pub(super) const RECORD_BYTES: usize = 25;
const STORED_BYTES: usize = RECORD_BYTES + 4;
const ACTOR_DRAW_LIMIT: usize = 16;

/// One field's writer identity and the next group counter it will author with.
#[derive(Clone)]
pub(crate) struct MergeWriterState {
    pub(super) actor: [u8; 16],
    pub(super) next_counter: Option<u64>,
}

impl MergeWriterState {
    pub(super) fn key(identity_key: &str, at: &FieldAt<'_>, epoch: i64) -> String {
        let mut hasher = Sha256::new();
        for part in [
            identity_key.as_bytes(),
            at.table.as_bytes(),
            at.row_id.as_bytes(),
            at.field.as_bytes(),
        ] {
            hasher.update(u64::try_from(part.len()).unwrap_or(u64::MAX).to_be_bytes());
            hasher.update(part);
        }
        hasher.update(epoch.to_be_bytes());
        format!("{KEY_PREFIX}{}", hex(&hasher.finalize()))
    }

    fn draw() -> [u8; 16] {
        #[cfg(any(test, feature = "testkit"))]
        if let Some(actor) = super::MERGE_ACTOR_DRAWS.with(|slot| {
            slot.borrow_mut()
                .as_mut()
                .map(|draws| draws.pop_front().unwrap_or([0; 16]))
        }) {
            return actor;
        }
        *uuid::Uuid::new_v4().as_bytes()
    }

    pub(super) fn actor() -> Result<[u8; 16], StorageError> {
        for _ in 0..ACTOR_DRAW_LIMIT {
            let actor = Self::draw();
            if actor != [0u8; 16] && actor != crate::field::SEED_ACTOR {
                return Ok(actor);
            }
        }
        Err(StorageError::Unsatisfiable(
            "merge actor entropy exhausted".to_owned(),
        ))
    }

    fn crc32(bytes: &[u8]) -> u32 {
        let mut checksum = u32::MAX;
        for byte in bytes {
            checksum ^= u32::from(*byte);
            for _ in 0..8 {
                checksum = (checksum >> 1) ^ if checksum & 1 == 1 { 0xedb8_8320 } else { 0 };
            }
        }
        checksum ^ u32::MAX
    }

    pub(super) fn encode(&self) -> [u8; STORED_BYTES] {
        let mut encoded = [0; STORED_BYTES];
        encoded[..16].copy_from_slice(&self.actor);
        let counter = if let Some(counter) = self.next_counter {
            counter
        } else {
            encoded[16] = 1;
            u64::MAX
        };
        encoded[17..25].copy_from_slice(&counter.to_be_bytes());
        let checksum = Self::crc32(&encoded[..RECORD_BYTES]);
        encoded[RECORD_BYTES..].copy_from_slice(&checksum.to_be_bytes());
        encoded
    }

    pub(super) fn decode(encoded: &[u8]) -> Result<Self, StorageError> {
        let corrupt = || StorageError::Unsatisfiable("merge writer state is corrupt".to_owned());
        if encoded.len() != STORED_BYTES {
            return Err(corrupt());
        }
        let actor: [u8; 16] = encoded[..16].try_into().map_err(|_| corrupt())?;
        if actor == [0; 16] || actor == crate::field::SEED_ACTOR {
            return Err(corrupt());
        }
        let checksum =
            u32::from_be_bytes(encoded[RECORD_BYTES..].try_into().map_err(|_| corrupt())?);
        if checksum != Self::crc32(&encoded[..RECORD_BYTES]) {
            return Err(corrupt());
        }
        let counter = u64::from_be_bytes(encoded[17..25].try_into().map_err(|_| corrupt())?);
        let next_counter = match (encoded[16], counter) {
            (0, counter) => Some(counter),
            (1, u64::MAX) => None,
            _ => return Err(corrupt()),
        };
        Ok(Self {
            actor,
            next_counter,
        })
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn record_encode(actor: [u8; 16], next_counter: Option<u64>) -> (Vec<u8>, String) {
        let encoded = Self {
            actor,
            next_counter,
        }
        .encode();
        let [record @ .., c0, c1, c2, c3] = encoded;
        let checksum = u32::from_be_bytes([c0, c1, c2, c3]);
        (record.to_vec(), format!("{checksum:08x}"))
    }
}
