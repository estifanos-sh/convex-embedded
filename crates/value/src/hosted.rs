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
        Self::read(text).ok()
    }

    /// The id `text` spells, or why Convex's `DeveloperDocumentId::decode` (convex-backend
    /// `crates/value/src/id_v6.rs`) refuses it, its checks in Convex's order.
    pub fn read(text: &str) -> Result<Self, Undecoded> {
        let length = text.len();
        if !(Limits::SHORTEST_ID..=Limits::LONGEST_ID).contains(&length) {
            return Err(Undecoded::Length(length));
        }
        let mut bytes = [0u8; 24];
        let mut count = 0;
        let mut held = 0u32;
        let mut bits = 0u32;
        for char in text.bytes() {
            let digit = BASE32
                .iter()
                .position(|&held| held == char)
                .ok_or(Undecoded::Base32)?;
            held = ((held << 5) | u32::try_from(digit).map_err(|_| Undecoded::Base32)?) & 0xfff;
            bits += 5;
            if bits >= 8 {
                bits -= 8;
                *bytes.get_mut(count).ok_or(Undecoded::Length(length))? =
                    u8::try_from((held >> bits) & 0xff).map_err(|_| Undecoded::Base32)?;
                count += 1;
            }
        }
        let bytes = &bytes[..count];
        let mut reader = Reader::new(bytes);
        let table = reader.u32().map_err(|_| Undecoded::Table)?;
        if table == 0 {
            return Err(Undecoded::Table);
        }
        let at = bytes.len() - reader.rest().len();
        let (Some(body), Some(footer)) = (bytes.get(..at + 16), bytes.get(at + 16..at + 18)) else {
            return Err(Undecoded::Length(length));
        };
        let (mut low, mut high) = (0u8, 0u8);
        for &byte in body {
            low = low.wrapping_add(byte);
            high = high.wrapping_add(low);
        }
        if footer != [low, high] {
            return Err(Undecoded::Version {
                footer: u16::from_le_bytes([footer[0], footer[1]]),
                expected: u16::from_le_bytes([low, high]),
            });
        }
        if bytes.len() != at + 18 || bits >= 5 || (held & ((1 << bits) - 1)) != 0 {
            return Err(Undecoded::Length(length));
        }
        Ok(Self { table })
    }
}

/// Why text is no hosted id, as Convex's `IdDecodeError` says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Undecoded {
    Length(usize),
    Base32,
    Table,
    Version { footer: u16, expected: u16 },
}

impl core::fmt::Display for Undecoded {
    fn fmt(&self, out: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Length(length) => write!(out, "Unable to decode ID: Invalid ID length {length}"),
            Self::Base32 => out.write_str("Unable to decode ID: ID wasn't valid base32"),
            Self::Table => out.write_str("Unable to decode ID: Invalid table number"),
            Self::Version { footer, expected } => write!(
                out,
                "Unable to decode ID: Invalid ID version {footer} (expected {expected})"
            ),
        }
    }
}
