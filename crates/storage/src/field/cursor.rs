use base64::Engine as _;
use merge::checkpoint::CausalScope;
use sha2::{Digest, Sha256};

const PAYLOAD_BYTES: usize = 88;
const ENCODED_BYTES: usize = PAYLOAD_BYTES + 32;

pub(crate) struct ScopedCursor<'a> {
    pub(crate) domain: &'a [u8],
    pub(crate) key: [u8; 32],
    pub(crate) scope: &'a CausalScope,
    pub(crate) version: i64,
    pub(crate) max_encoded_bytes: usize,
}

impl ScopedCursor<'_> {
    pub(crate) fn encode(&self, selector: &[u8], offset: u64) -> Result<String, String> {
        let mut payload = Vec::with_capacity(PAYLOAD_BYTES);
        payload.extend_from_slice(&self.scope.lineage_key);
        payload.extend_from_slice(&self.scope.epoch.to_be_bytes());
        payload.extend_from_slice(&self.version.to_be_bytes());
        payload.extend_from_slice(&selector_digest(self.domain, selector));
        payload.extend_from_slice(&offset.to_be_bytes());
        let seal = hmac_sha256(&self.key, &[self.domain, &payload]);
        payload.extend_from_slice(&seal);
        let encoded = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(payload);
        if encoded.len() > self.max_encoded_bytes {
            return Err("cursor exceeds its byte bound".to_owned());
        }
        Ok(encoded)
    }

    pub(crate) fn decode(&self, selector: &[u8], encoded: &str) -> Result<u64, String> {
        if encoded.is_empty() || encoded.len() > self.max_encoded_bytes || encoded.contains('=') {
            return Err("cursor encoding is invalid".to_owned());
        }
        let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(encoded)
            .map_err(|_| "cursor encoding is invalid".to_owned())?;
        if bytes.len() != ENCODED_BYTES {
            return Err("cursor encoding is invalid".to_owned());
        }
        let (payload, seal) = bytes.split_at(PAYLOAD_BYTES);
        let expected = hmac_sha256(&self.key, &[self.domain, payload]);
        if !constant_time_equal(seal, &expected) {
            return Err("cursor seal is invalid".to_owned());
        }
        if payload[..32] != self.scope.lineage_key
            || payload[32..40] != self.scope.epoch.to_be_bytes()
            || payload[40..48] != self.version.to_be_bytes()
            || payload[48..80] != selector_digest(self.domain, selector)
        {
            return Err("cursor scope or materialized cut mismatch".to_owned());
        }
        let mut offset = [0; 8];
        offset.copy_from_slice(&payload[80..88]);
        Ok(u64::from_be_bytes(offset))
    }
}

fn selector_digest(domain: &[u8], selector: &[u8]) -> [u8; 32] {
    let mut digest = Sha256::new();
    digest.update(domain);
    digest.update(selector);
    digest.finalize().into()
}

fn hmac_sha256(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut block = [0; 64];
    if key.len() > block.len() {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner_pad = [0x36; 64];
    let mut outer_pad = [0x5c; 64];
    for index in 0..64 {
        inner_pad[index] ^= block[index];
        outer_pad[index] ^= block[index];
    }
    let mut inner = Sha256::new();
    inner.update(inner_pad);
    for part in parts {
        inner.update(part);
    }
    let inner = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(outer_pad);
    outer.update(inner);
    outer.finalize().into()
}

fn constant_time_equal(left: &[u8], right: &[u8]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .fold(0_u8, |difference, (left, right)| {
                difference | (left ^ right)
            })
            == 0
}
