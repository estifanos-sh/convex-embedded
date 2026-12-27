//! docs/spec/runtime/engine.yaml, Crypto

use aes::cipher::consts::U16;
use aes::cipher::{Array, BlockCipherDecrypt, BlockCipherEncrypt, BlockSizeUser, KeyInit};
use ghash::GHash;
use ghash::universal_hash::UniversalHash;
use hmac::{Hmac, Mac as _};
use sha2::Digest;
use sha2::digest::block_api::EagerHash;

use super::algorithm::{Hash, by_hash};
use super::key::Scheme;
use super::{failed, size};
use crate::native::{Call, Fault};
use crate::value::Held;

const BLOCK: usize = 16;

/// docs/spec/runtime/engine.yaml, Crypto
pub(super) struct Mac;

/// docs/spec/runtime/engine.yaml, Crypto
trait Cipher {
    fn encrypt(&self, block: &mut [u8; BLOCK]);

    fn decrypt(&self, block: &mut [u8; BLOCK]);
}

/// docs/spec/runtime/engine.yaml, Crypto
struct Aes(Box<dyn Cipher>);

/// docs/spec/runtime/engine.yaml, Crypto
struct Counter {
    block: u128,
    mask: u128,
}

impl Hash {
    pub(super) fn digest(self, data: &[u8]) -> Vec<u8> {
        by_hash!(self, D => D::digest(data).to_vec())
    }

    fn sign(self, secret: &[u8], data: &[u8]) -> Vec<u8> {
        by_hash!(self, D => mac::<D>(secret, data).finalize().into_bytes().to_vec())
    }

    fn verify(self, secret: &[u8], data: &[u8], signature: &[u8]) -> bool {
        by_hash!(self, D => mac::<D>(secret, data).verify_slice(signature).is_ok())
    }
}

fn mac<D: EagerHash>(secret: &[u8], data: &[u8]) -> Hmac<D> {
    let mut mac = <Hmac<D> as KeyInit>::new_from_slice(secret)
        .unwrap_or_else(|_| <Hmac<D> as KeyInit>::new(&Array::default()));
    mac.update(data);
    mac
}

impl Scheme for Mac {
    fn sign(&self, call: &mut Call<'_>, key: &[u8], data: &[u8]) -> Result<Vec<u8>, Fault> {
        Ok(Hash::decode(call, 3)?.sign(key, data))
    }

    fn verify(
        &self,
        call: &Call<'_>,
        key: &[u8],
        data: &[u8],
        signature: &[u8],
    ) -> Result<bool, Fault> {
        Ok(Hash::decode(call, 3)?.verify(key, data, signature))
    }
}

pub(super) fn digest<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let hash = Hash::decode(call, 0)?;
    let data = call.bytes(1)?;
    Ok(call.ctx.buffer(&hash.digest(data))?)
}

impl<C> Cipher for C
where
    C: BlockCipherEncrypt + BlockCipherDecrypt + BlockSizeUser<BlockSize = U16>,
{
    fn encrypt(&self, block: &mut [u8; BLOCK]) {
        self.encrypt_block(block.into());
    }

    fn decrypt(&self, block: &mut [u8; BLOCK]) {
        self.decrypt_block(block.into());
    }
}

impl Aes {
    fn open(secret: &[u8]) -> Result<Self, Fault> {
        let made: Result<Box<dyn Cipher>, _> = match secret.len() {
            16 => aes::Aes128::new_from_slice(secret).map(|cipher| Box::new(cipher) as _),
            24 => aes::Aes192::new_from_slice(secret).map(|cipher| Box::new(cipher) as _),
            _ => aes::Aes256::new_from_slice(secret).map(|cipher| Box::new(cipher) as _),
        };
        made.map(Self)
            .map_err(|_| failed("OperationError", "invalid key length"))
    }
}

impl Counter {
    fn step(&mut self) {
        self.block = (self.block & !self.mask) | (self.block.wrapping_add(1) & self.mask);
    }

    /// docs/spec/runtime/engine.yaml, Crypto
    fn apply(mut self, cipher: &Aes, data: &[u8], out: &mut Vec<u8>) {
        for chunk in data.chunks(BLOCK) {
            let mut stream = self.block.to_be_bytes();
            cipher.0.encrypt(&mut stream);
            out.extend(chunk.iter().zip(stream).map(|(byte, key)| byte ^ key));
            self.step();
        }
    }
}

fn block(bytes: &[u8]) -> [u8; BLOCK] {
    let mut out = [0u8; BLOCK];
    let count = bytes.len().min(BLOCK);
    out[..count].copy_from_slice(&bytes[..count]);
    out
}

fn mixed(block: [u8; BLOCK], with: [u8; BLOCK]) -> [u8; BLOCK] {
    (u128::from_ne_bytes(block) ^ u128::from_ne_bytes(with)).to_ne_bytes()
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn ciphertext() -> Fault {
    failed("OperationError", "invalid ciphertext")
}

/// docs/spec/runtime/engine.yaml, Crypto
pub(super) fn cbc<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let encrypt = call.boolean(0);
    let (secret, iv, data) = (call.bytes(1)?, call.bytes(2)?, call.bytes(3)?);
    let cipher = Aes::open(secret)?;
    let mut chain = block(iv);
    if encrypt {
        let pad = BLOCK - data.len() % BLOCK;
        let mut out = Vec::with_capacity(data.len() + pad);
        let (blocks, rest) = data.as_chunks::<BLOCK>();
        let mut last = [u8::try_from(pad).unwrap_or(0); BLOCK];
        last[..rest.len()].copy_from_slice(rest);
        for &plain in blocks.iter().chain([&last]) {
            let mut current = mixed(plain, chain);
            cipher.0.encrypt(&mut current);
            out.extend_from_slice(&current);
            chain = current;
        }
        return Ok(call.ctx.buffer(&out)?);
    }
    if data.is_empty() || data.len() % BLOCK != 0 {
        return Err(ciphertext());
    }
    let mut out = Vec::with_capacity(data.len());
    for chunk in data.chunks(BLOCK) {
        let sealed = block(chunk);
        let mut current = sealed;
        cipher.0.decrypt(&mut current);
        out.extend_from_slice(&mixed(current, chain));
        chain = sealed;
    }
    let pad = usize::from(out.last().copied().unwrap_or(0));
    let valid = (1..=BLOCK).contains(&pad)
        && out[out.len() - pad..]
            .iter()
            .all(|&byte| usize::from(byte) == pad);
    if !valid {
        return Err(ciphertext());
    }
    out.truncate(out.len() - pad);
    Ok(call.ctx.buffer(&out)?)
}

/// docs/spec/runtime/engine.yaml, Crypto
pub(super) fn ctr<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let (secret, counter) = (call.bytes(0)?, call.bytes(1)?);
    let length = size(call, 2)?.min(128);
    let data = call.bytes(3)?;
    let cipher = Aes::open(secret)?;
    let counter = Counter {
        block: u128::from_be_bytes(block(counter)),
        mask: u128::MAX
            .checked_shr(u32::try_from(128 - length).unwrap_or(0))
            .unwrap_or(0),
    };
    let mut out = Vec::with_capacity(data.len());
    counter.apply(&cipher, data, &mut out);
    Ok(call.ctx.buffer(&out)?)
}

/// docs/spec/runtime/engine.yaml, Crypto
pub(super) fn gcm<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let encrypt = call.boolean(0);
    let (secret, iv, additional) = (call.bytes(1)?, call.bytes(2)?, call.bytes(3)?);
    let tag = size(call, 4)?.min(BLOCK);
    let data = call.bytes(5)?;
    let cipher = Aes::open(secret)?;
    let mut hashing = [0u8; BLOCK];
    cipher.0.encrypt(&mut hashing);
    let key = Array::from(hashing);
    let first = if iv.len() == 12 {
        let mut first = [0u8; BLOCK];
        first[..12].copy_from_slice(iv);
        first[15] = 1;
        first
    } else {
        let mut hash = GHash::new(&key);
        hash.update_padded(iv);
        hash.update(&[Array::from(lengths(0, iv.len()))]);
        hash.finalize().into()
    };
    let mut counter = Counter {
        block: u128::from_be_bytes(first),
        mask: u128::from(u32::MAX),
    };
    counter.step();
    let mut mask = first;
    cipher.0.encrypt(&mut mask);
    let authentic = |ciphertext: &[u8]| {
        let mut hash = GHash::new(&key);
        hash.update_padded(additional);
        hash.update_padded(ciphertext);
        hash.update(&[Array::from(lengths(additional.len(), ciphertext.len()))]);
        mixed(hash.finalize().into(), mask)
    };
    let mut out = Vec::with_capacity(data.len() + tag);
    if encrypt {
        counter.apply(&cipher, data, &mut out);
        let full = authentic(&out);
        out.extend_from_slice(&full[..tag]);
    } else {
        let (body, given) = data.split_at(data.len().saturating_sub(tag));
        let differs = given
            .iter()
            .zip(&authentic(body)[..tag])
            .fold(0u8, |acc, (a, b)| acc | (a ^ b));
        if differs != 0 || given.len() != tag {
            return Err(failed("OperationError", "Decryption failed"));
        }
        counter.apply(&cipher, body, &mut out);
    }
    Ok(call.ctx.buffer(&out)?)
}

/// docs/spec/runtime/engine.yaml, Crypto
fn lengths(additional: usize, ciphertext: usize) -> [u8; BLOCK] {
    let bits = |bytes: usize| {
        u64::try_from(bytes)
            .unwrap_or(u64::MAX)
            .wrapping_mul(8)
            .to_be_bytes()
    };
    let mut out = [0u8; BLOCK];
    out[..8].copy_from_slice(&bits(additional));
    out[8..].copy_from_slice(&bits(ciphertext));
    out
}

pub(super) fn pbkdf2<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let hash = Hash::decode(call, 0)?;
    let (secret, salt) = (call.bytes(1)?, call.bytes(2)?);
    let rounds = u32::try_from(size(call, 3)?).unwrap_or(u32::MAX);
    let mut out = vec![0u8; size(call, 4)?];
    by_hash!(hash, D => pbkdf2::pbkdf2_hmac::<D>(secret, salt, rounds, &mut out));
    Ok(call.ctx.buffer(&out)?)
}

pub(super) fn hkdf<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let hash = Hash::decode(call, 0)?;
    let (secret, salt, info) = (call.bytes(1)?, call.bytes(2)?, call.bytes(3)?);
    let mut out = vec![0u8; size(call, 4)?];
    let expanded =
        by_hash!(hash, D => hkdf::Hkdf::<D>::new(Some(salt), secret).expand(info, &mut out));
    expanded.map_err(|_| {
        failed(
            "OperationError",
            "requested length exceeds the maximum for HKDF",
        )
    })?;
    Ok(call.ctx.buffer(&out)?)
}
