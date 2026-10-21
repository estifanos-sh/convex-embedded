use std::cell::Cell;

use storage::StorageError;
use value::Time;

thread_local! {
    static OPENED: Cell<u64> = const { Cell::new(0) };
}

/// The wall clock a harness store opens at.
const EPOCH_MS: f64 = 1_700_000_000_000.0;

/// What a harness store opens with. Both are fixed by the order stores open in, so a counted gate
/// reads the same ids, key order and pages on every run; the nth store's entropy still differs
/// from every other's, since two devices must not share a replica id.
pub(crate) struct Inputs {
    pub(crate) entropy: [u8; 32],
    pub(crate) now: Time,
}

impl Inputs {
    pub(crate) fn open() -> Result<Self, StorageError> {
        let nth = OPENED.with(|opened| {
            opened.set(opened.get() + 1);
            opened.get()
        });
        let mut entropy = [0; 32];
        for (at, word) in (0..4_u64).enumerate() {
            let mut z = nth
                .wrapping_mul(4)
                .wrapping_add(word)
                .wrapping_add(0x9E37_79B9_7F4A_7C15);
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            let bytes = (z ^ (z >> 31)).to_le_bytes();
            entropy[at * 8..at * 8 + 8].copy_from_slice(&bytes);
        }
        let now = Time::decode(0.0, EPOCH_MS).ok_or(StorageError::Clock)?;
        Ok(Self { entropy, now })
    }
}
