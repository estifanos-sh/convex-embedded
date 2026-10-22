use crate::{Limits, Reader};

const BASE32: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";

/// A document id the deployment mints: base32 of a table number, sixteen random bytes and a
/// two-byte checksum (convex-backend `id_v6.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hosted {
    pub table: u32,
}

impl Hosted {
    /// The id `text` spells, or `None` for text of any other shape or whose checksum fails.
    #[must_use]
    pub fn decode(text: &str) -> Option<Self> {
        if text.len() < Limits::SHORTEST_ID || text.len() > Limits::LONGEST_ID {
            return None;
        }
        let mut bytes = [0u8; 24];
        let mut count = 0;
        let mut held = 0u32;
        let mut bits = 0u32;
        for char in text.bytes() {
            let digit = BASE32.iter().position(|&held| held == char)?;
            held = ((held << 5) | u32::try_from(digit).ok()?) & 0xfff;
            bits += 5;
            if bits >= 8 {
                bits -= 8;
                *bytes.get_mut(count)? = u8::try_from((held >> bits) & 0xff).ok()?;
                count += 1;
            }
        }
        if bits >= 5 || (held & ((1 << bits) - 1)) != 0 {
            return None;
        }
        let bytes = &bytes[..count];
        let mut reader = Reader::new(bytes);
        let table = reader.u32().ok()?;
        let at = bytes.len() - reader.rest().len();
        if table == 0 || bytes.len() != at + 18 {
            return None;
        }
        let (mut low, mut high) = (0u8, 0u8);
        for &byte in &bytes[..at + 16] {
            low = low.wrapping_add(byte);
            high = high.wrapping_add(low);
        }
        (bytes[at + 16] == low && bytes[at + 17] == high).then_some(Self { table })
    }
}
