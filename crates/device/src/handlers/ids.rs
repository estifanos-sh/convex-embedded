//! Document ids: the ones this device mints (`<table>|<32 hex>`, one random prefix a partition and
//! then a counter) and the deployment's own (base32 of a table number, sixteen bytes and a
//! checksum, convex-backend `id_v6.rs`), which a device maps to the ids it holds rows under.

use value::{Limits, Minted, Reader};

const BASE32: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";

/// Mints this runtime's local document ids: one random prefix, then a counter. The deployment
/// binds a prefix to the identity that first inserts under it, so each partition mints under a
/// prefix of its own.
pub(crate) struct Ids {
    prefix: u64,
    counter: u64,
}

impl Ids {
    pub(crate) const fn new(prefix: u64) -> Self {
        Self { prefix, counter: 0 }
    }

    pub(crate) fn renew(&mut self, prefix: u64) {
        self.prefix = prefix;
        self.counter = 0;
    }

    pub(crate) fn fresh(&mut self, table: &str) -> String {
        let counter = self.counter;
        self.counter += 1;
        format!("{table}|{:016x}{counter:016x}", self.prefix)
    }
}

/// The table a local id was minted for, or `None` for anything that is not a local id.
pub(crate) fn owner(id: &str) -> Option<&str> {
    Minted::decode(id).map(|minted| minted.table)
}

/// The table number `id` carries when it is a hosted id.
pub(crate) fn hosted(id: &str) -> Option<u32> {
    if id.len() < Limits::SHORTEST_ID || id.len() > Limits::LONGEST_ID {
        return None;
    }
    let mut bytes: Vec<u8> = Vec::with_capacity(24);
    let mut held = 0u32;
    let mut bits = 0u32;
    for char in id.bytes() {
        let digit = BASE32.iter().position(|&held| held == char)?;
        held = ((held << 5) | u32::try_from(digit).ok()?) & 0xfff;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            bytes.push(u8::try_from((held >> bits) & 0xff).ok()?);
        }
    }
    if bits >= 5 || (held & ((1 << bits) - 1)) != 0 {
        return None;
    }
    let mut reader = Reader::new(&bytes);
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
    (bytes[at + 16] == low && bytes[at + 17] == high).then_some(table)
}
