//! The in-process device and deployment the store gates and the memory rows share: real stores,
//! one a device, driven through the field store's receivers against a deployment on the same
//! engine. With `RICH=1` the field is a text with marks, and every handler is the kinds
//! harness's rich application (`merge::apps::mutate`).

pub mod device;
pub mod inputs;

use std::path::Path;

/// The id a device mints for the `at`th row of `table`.
pub fn minted(table: &str, at: usize) -> String {
    value::Minted {
        table,
        bits: u128::try_from(at).unwrap_or_default().to_be_bytes(),
    }
    .text()
}

pub struct Random(pub u64);

impl Random {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

pub fn fresh(dir: &Path, name: &str) -> String {
    let path = dir.join(name);
    if path.exists()
        && let Err(error) = std::fs::remove_dir_all(&path)
    {
        eprintln!("{}: {error}", path.display());
    }
    if let Err(error) = std::fs::create_dir_all(&path) {
        eprintln!("{}: {error}", path.display());
    }
    path.join("store").to_string_lossy().into_owned()
}

/// A deployment's id for the `at`th row of table number 10001 (convex-backend
/// `crates/value/src/id_v6.rs`): base32 of the table number's varint, sixteen bytes and their
/// Fletcher-16 checksum, so the store packs it as it packs every id a deployment hands it.
pub fn convex_id(at: usize) -> String {
    numbered_id(10_001, at)
}

/// A Convex id of the row `at` of the table numbered `number`, from 128 to 16,383.
pub fn numbered_id(number: u16, at: usize) -> String {
    let digit = |value: u32| {
        let at = usize::try_from(value & 31).unwrap_or(0);
        char::from(
            b"0123456789abcdefghjkmnpqrstvwxyz"
                .get(at)
                .copied()
                .unwrap_or(b'0'),
        )
    };
    let [low_byte, high_byte] = number.to_le_bytes();
    let mut bytes = vec![0x80 | (low_byte & 0x7f), (high_byte << 1) | (low_byte >> 7)];
    bytes.extend_from_slice(&u128::try_from(at).unwrap_or(u128::MAX).to_be_bytes());
    let (mut low, mut high) = (0u8, 0u8);
    for byte in &bytes {
        low = low.wrapping_add(*byte);
        high = high.wrapping_add(low);
    }
    bytes.extend_from_slice(&[low, high]);
    let mut out = String::new();
    let (mut held, mut bits) = (0u32, 0u32);
    for byte in bytes {
        held = (held << 8 | u32::from(byte)) & 0xFFFF;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(digit(held >> bits));
        }
    }
    if bits > 0 {
        out.push(digit(held << (5 - bits)));
    }
    out
}
