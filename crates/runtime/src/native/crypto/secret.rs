//! Digests, HMAC, AES-CBC, AES-CTR, AES-GCM, PBKDF2 and HKDF.

use aes::cipher::{Array, BlockCipherDecrypt, BlockCipherEncrypt, KeyInit};
use ghash::GHash;
use ghash::universal_hash::UniversalHash;
use hmac::{Hmac, Mac};
use sha1::Sha1;
use sha2::digest::block_api::EagerHash;
use sha2::{Digest, Sha256, Sha384, Sha512};

use super::{Hash, failed, size};
use crate::native::{Call, Fault};
use crate::sys::JSValue;

const BLOCK: usize = 16;

impl Hash {
    pub(super) fn digest(self, data: &[u8]) -> Vec<u8> {
        match self {
            Self::Sha1 => Sha1::digest(data).to_vec(),
            Self::Sha256 => Sha256::digest(data).to_vec(),
            Self::Sha384 => Sha384::digest(data).to_vec(),
            Self::Sha512 => Sha512::digest(data).to_vec(),
        }
    }
}

pub(super) fn digest(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let hash = Hash::decode(call, 0)?;
    let data = call.bytes(1)?;
    Ok(call.buffer(&hash.digest(data)))
}

fn mac<D: EagerHash>(secret: &[u8], data: &[u8]) -> Hmac<D> {
    let mut mac = <Hmac<D> as KeyInit>::new_from_slice(secret)
        .unwrap_or_else(|_| <Hmac<D> as KeyInit>::new(&Array::default()));
    mac.update(data);
    mac
}

fn sign(hash: Hash, secret: &[u8], data: &[u8]) -> Vec<u8> {
    match hash {
        Hash::Sha1 => mac::<Sha1>(secret, data).finalize().into_bytes().to_vec(),
        Hash::Sha256 => mac::<Sha256>(secret, data).finalize().into_bytes().to_vec(),
        Hash::Sha384 => mac::<Sha384>(secret, data).finalize().into_bytes().to_vec(),
        Hash::Sha512 => mac::<Sha512>(secret, data).finalize().into_bytes().to_vec(),
    }
}

pub(super) fn hmac(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let hash = Hash::decode(call, 0)?;
    let (secret, data) = (call.bytes(1)?, call.bytes(2)?);
    Ok(call.buffer(&sign(hash, secret, data)))
}

pub(super) fn hmac_verify(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let hash = Hash::decode(call, 0)?;
    let (secret, data, signature) = (call.bytes(1)?, call.bytes(2)?, call.bytes(3)?);
    let valid = match hash {
        Hash::Sha1 => mac::<Sha1>(secret, data).verify_slice(signature).is_ok(),
        Hash::Sha256 => mac::<Sha256>(secret, data).verify_slice(signature).is_ok(),
        Hash::Sha384 => mac::<Sha384>(secret, data).verify_slice(signature).is_ok(),
        Hash::Sha512 => mac::<Sha512>(secret, data).verify_slice(signature).is_ok(),
    };
    Ok(Call::boolean_value(valid))
}

/// AES of the key's length.
enum Aes {
    Aes128(aes::Aes128),
    Aes192(aes::Aes192),
    Aes256(aes::Aes256),
}

impl Aes {
    fn new(secret: &[u8]) -> Result<Self, Fault> {
        let made = match secret.len() {
            16 => aes::Aes128::new_from_slice(secret).map(Self::Aes128),
            24 => aes::Aes192::new_from_slice(secret).map(Self::Aes192),
            _ => aes::Aes256::new_from_slice(secret).map(Self::Aes256),
        };
        made.map_err(|_| failed("OperationError", "invalid key length"))
    }

    fn encrypt(&self, block: &mut [u8; BLOCK]) {
        let block: &mut aes::Block = block.into();
        match self {
            Self::Aes128(cipher) => cipher.encrypt_block(block),
            Self::Aes192(cipher) => cipher.encrypt_block(block),
            Self::Aes256(cipher) => cipher.encrypt_block(block),
        }
    }

    fn decrypt(&self, block: &mut [u8; BLOCK]) {
        let block: &mut aes::Block = block.into();
        match self {
            Self::Aes128(cipher) => cipher.decrypt_block(block),
            Self::Aes192(cipher) => cipher.decrypt_block(block),
            Self::Aes256(cipher) => cipher.decrypt_block(block),
        }
    }
}

fn block(bytes: &[u8]) -> [u8; BLOCK] {
    let mut out = [0u8; BLOCK];
    let count = bytes.len().min(BLOCK);
    out[..count].copy_from_slice(&bytes[..count]);
    out
}

/// AES-CBC with PKCS #7 padding; a ciphertext whose padding does not check is refused.
pub(super) fn cbc(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let encrypt = call.boolean(0);
    let (secret, iv, data) = (call.bytes(1)?, call.bytes(2)?, call.bytes(3)?);
    let cipher = Aes::new(secret)?;
    let mut chain = block(iv);
    if encrypt {
        let pad = BLOCK - data.len() % BLOCK;
        let mut out = Vec::with_capacity(data.len() + pad);
        for chunk in data.chunks(BLOCK).chain((pad == BLOCK).then_some(&[][..])) {
            let mut current = [u8::try_from(pad).unwrap_or(0); BLOCK];
            current[..chunk.len()].copy_from_slice(chunk);
            for (byte, previous) in current.iter_mut().zip(chain) {
                *byte ^= previous;
            }
            cipher.encrypt(&mut current);
            out.extend_from_slice(&current);
            chain = current;
        }
        return Ok(call.buffer(&out));
    }
    if data.is_empty() || data.len() % BLOCK != 0 {
        return Err(failed("OperationError", "invalid ciphertext"));
    }
    let mut out = Vec::with_capacity(data.len());
    for chunk in data.chunks(BLOCK) {
        let sealed = block(chunk);
        let mut current = sealed;
        cipher.decrypt(&mut current);
        for (byte, previous) in current.iter_mut().zip(chain) {
            *byte ^= previous;
        }
        out.extend_from_slice(&current);
        chain = sealed;
    }
    let pad = usize::from(out.last().copied().unwrap_or(0));
    let valid = (1..=BLOCK).contains(&pad)
        && out[out.len() - pad..]
            .iter()
            .all(|&byte| usize::from(byte) == pad);
    if !valid {
        return Err(failed("OperationError", "invalid ciphertext"));
    }
    out.truncate(out.len() - pad);
    Ok(call.buffer(&out))
}

/// AES-CTR as Web Crypto defines it: only the counter block's low `length` bits count, wrapping
/// within them while the rest of the block stays.
pub(super) fn ctr(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let (secret, counter) = (call.bytes(0)?, call.bytes(1)?);
    let length = size(call, 2)?.min(128);
    let data = call.bytes(3)?;
    let cipher = Aes::new(secret)?;
    let start = u128::from_be_bytes(block(counter));
    let mask = if length >= 128 {
        u128::MAX
    } else {
        (1u128 << length) - 1
    };
    let mut current = start;
    let mut out = Vec::with_capacity(data.len());
    for chunk in data.chunks(BLOCK) {
        let mut stream = current.to_be_bytes();
        cipher.encrypt(&mut stream);
        out.extend(chunk.iter().zip(stream).map(|(byte, key)| byte ^ key));
        current = (current & !mask) | (current.wrapping_add(1) & mask);
    }
    Ok(call.buffer(&out))
}

/// AES-GCM (NIST SP 800-38D) of any IV length and a tag of `tag` bytes.
pub(super) fn gcm(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let encrypt = call.boolean(0);
    let (secret, iv, additional) = (call.bytes(1)?, call.bytes(2)?, call.bytes(3)?);
    let tag = size(call, 4)?.min(BLOCK);
    let data = call.bytes(5)?;
    let cipher = Aes::new(secret)?;
    let mut hashing = [0u8; BLOCK];
    cipher.encrypt(&mut hashing);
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
    let (sealed, body) = if encrypt {
        (None, data)
    } else {
        let split = data.len().saturating_sub(tag);
        (Some(&data[split..]), &data[..split])
    };
    let mut out = Vec::with_capacity(body.len() + tag);
    let mut counter = u128::from_be_bytes(first);
    for chunk in body.chunks(BLOCK) {
        let low = u32::try_from(counter & u128::from(u32::MAX)).unwrap_or(0);
        counter = (counter & !u128::from(u32::MAX)) | u128::from(low.wrapping_add(1));
        let mut stream = counter.to_be_bytes();
        cipher.encrypt(&mut stream);
        out.extend(chunk.iter().zip(stream).map(|(byte, key)| byte ^ key));
    }
    let ciphertext = if encrypt { &out[..] } else { body };
    let mut hash = GHash::new(&key);
    hash.update_padded(additional);
    hash.update_padded(ciphertext);
    hash.update(&[Array::from(lengths(additional.len(), ciphertext.len()))]);
    let mut full: [u8; BLOCK] = hash.finalize().into();
    let mut mask = first;
    cipher.encrypt(&mut mask);
    for (byte, key) in full.iter_mut().zip(mask) {
        *byte ^= key;
    }
    match sealed {
        None => {
            out.extend_from_slice(&full[..tag]);
            Ok(call.buffer(&out))
        }
        Some(given) => {
            let differs = given
                .iter()
                .zip(&full[..tag])
                .fold(0u8, |acc, (a, b)| acc | (a ^ b));
            if differs != 0 || given.len() != tag {
                return Err(failed("OperationError", "Decryption failed"));
            }
            Ok(call.buffer(&out))
        }
    }
}

/// GHASH's final block: the bit lengths of the additional data and the ciphertext.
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

pub(super) fn pbkdf2(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let hash = Hash::decode(call, 0)?;
    let (secret, salt) = (call.bytes(1)?, call.bytes(2)?);
    let rounds = u32::try_from(size(call, 3)?).unwrap_or(u32::MAX);
    let mut out = vec![0u8; size(call, 4)?];
    match hash {
        Hash::Sha1 => pbkdf2::pbkdf2_hmac::<Sha1>(secret, salt, rounds, &mut out),
        Hash::Sha256 => pbkdf2::pbkdf2_hmac::<Sha256>(secret, salt, rounds, &mut out),
        Hash::Sha384 => pbkdf2::pbkdf2_hmac::<Sha384>(secret, salt, rounds, &mut out),
        Hash::Sha512 => pbkdf2::pbkdf2_hmac::<Sha512>(secret, salt, rounds, &mut out),
    }
    Ok(call.buffer(&out))
}

pub(super) fn hkdf(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let hash = Hash::decode(call, 0)?;
    let (secret, salt, info) = (call.bytes(1)?, call.bytes(2)?, call.bytes(3)?);
    let mut out = vec![0u8; size(call, 4)?];
    let expanded = match hash {
        Hash::Sha1 => hkdf::Hkdf::<Sha1>::new(Some(salt), secret).expand(info, &mut out),
        Hash::Sha256 => hkdf::Hkdf::<Sha256>::new(Some(salt), secret).expand(info, &mut out),
        Hash::Sha384 => hkdf::Hkdf::<Sha384>::new(Some(salt), secret).expand(info, &mut out),
        Hash::Sha512 => hkdf::Hkdf::<Sha512>::new(Some(salt), secret).expand(info, &mut out),
    };
    expanded.map_err(|_| {
        failed(
            "OperationError",
            "requested length exceeds the maximum for HKDF",
        )
    })?;
    Ok(call.buffer(&out))
}
