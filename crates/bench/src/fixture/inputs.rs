use std::path::Path;

use storage::StorageError;
use value::Time;

/// The wall clock a harness store opens at.
const EPOCH_MS: f64 = 1_700_000_000_000.0;

/// What a harness store opens with. Both are fixed by the store's own name, the last two
/// components of its path (its label and the store beneath it), so a gate reads the same ids, key
/// order and pages on every run and whatever ran before it in the process; two devices still
/// differ, as their labels do, since they must not share a replica id.
pub(crate) struct Inputs {
    pub(crate) entropy: [u8; 32],
    pub(crate) now: Time,
}

impl Inputs {
    pub(crate) fn open(path: &str) -> Result<Self, StorageError> {
        let mut name = 0xCBF2_9CE4_8422_2325_u64;
        for component in Path::new(path).iter().rev().take(2) {
            for byte in component.as_encoded_bytes().iter().chain(b"/") {
                name = (name ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01B3);
            }
        }
        let mut entropy = [0; 32];
        for (at, word) in (0..4_u64).enumerate() {
            let mut z = name
                .wrapping_add(word.wrapping_mul(0x9E37_79B9_7F4A_7C15))
                .wrapping_add(0x9E37_79B9_7F4A_7C15);
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            let bytes = (z ^ (z >> 31)).to_le_bytes();
            entropy[at * 8..at * 8 + 8].copy_from_slice(&bytes);
        }
        let now = Time::decode(0.0, EPOCH_MS).ok_or(StorageError::Clock)?;
        Ok(Self { entropy, now })
    }

    /// The seed an open that empties the store draws: the next of its entropy, as the core's
    /// reopen draws each open's, so the store it mints is not the one it replaced, whose batches
    /// the outbox still holds.
    pub(crate) fn emptied(&self) -> [u8; 32] {
        value::Entropy::new(self.entropy).read()
    }
}
