//! AES-256-GCM (NIST SP 800-38D) over every unit the engine and the store's arenas lay down: a
//! log frame, a segment block, a segment's table, a manifest slot and an arena record are each one
//! message under the store's key, and its tag is the unit's one integrity check
//! (docs/spec/storage/cipher.md). A manifest slot's or arena record's nonce is the open's salt with
//! the count of nonces drawn since the open added into its last eight bytes, stored with the unit;
//! a log frame's or segment block's is a salt drawn for its log run or segment, with the unit's
//! sequence or number added, stored once (docs/spec/storage/cipher.md, Nonce). The additional data names the unit's kind, the store and where the unit lies, so no unit reads in
//! another's place.
//!
//! The keystream is made `LANES` counter blocks at a time, which the AES instructions pipeline,
//! and the hash takes every whole block of a call at once; a message is sealed in place, in one
//! call or across many, so no unit is copied to be sealed.

use std::sync::atomic::{AtomicU64, Ordering};

use aes::Aes256;
use aes::cipher::{Array, BlockCipherEncrypt as _, KeyInit as _};
use ghash::GHash;
use ghash::universal_hash::UniversalHash as _;
use zeroize::Zeroize as _;

/// The bytes of a nonce.
pub const NONCE: usize = 12;
/// The bytes of a tag.
pub const TAG: usize = 16;
const BLOCK: usize = 16;
/// Counter blocks the keystream is made in at once.
const LANES: usize = 8;
/// The most additional data a unit takes: its kind, the store's id and a header of 32 bytes.
const DATA: usize = 1 + 16 + 32;

/// What a unit is: the first byte of its additional data, so no tag holds for a unit of another
/// kind.
#[derive(Clone, Copy)]
#[repr(u8)]
pub enum Kind {
    Block = 2,
    Table = 3,
    Manifest = 4,
    Arena = 5,
    /// docs/spec/storage/outbox.md, Key
    Outbox = 6,
    /// docs/spec/storage/segments.md, Partitions
    Part = 7,
    /// docs/spec/storage/segments.md, Partitions
    Filter = 8,
}

/// The store's key and the fresh bytes of this open: what an engine opens under.
pub struct Key {
    secret: [u8; 32],
    fresh: [u8; 32],
}

impl Key {
    /// `secret` is the store's key; `fresh` is 32 random bytes drawn for this open alone, the
    /// salt of its nonces and the id of a store this open creates.
    #[must_use]
    pub const fn new(secret: [u8; 32], fresh: [u8; 32]) -> Self {
        Self { secret, fresh }
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        self.secret.zeroize();
        self.fresh.zeroize();
    }
}

/// The additional data of one unit, built on the stack.
pub struct Data {
    bytes: [u8; DATA],
    len: usize,
}

impl Data {
    /// The data of a unit of `kind` in the store `store` (zeros for a manifest slot, which holds
    /// the id), then `fields`, at most 32 bytes.
    #[must_use]
    pub fn new(kind: Kind, store: &[u8; 16], fields: &[&[u8]]) -> Self {
        let mut bytes = [0; DATA];
        bytes[0] = kind as u8;
        bytes[1..17].copy_from_slice(store);
        let mut len = 17;
        for field in fields {
            let end = (len + field.len()).min(DATA);
            bytes[len..end].copy_from_slice(&field[..end - len]);
            len = end;
        }
        Self { bytes, len }
    }

    fn bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

/// The store's key, expanded, and the nonces of this open.
pub struct Cipher {
    aes: Aes256,
    hash: GHash,
    salt: [u8; NONCE],
    /// Counted nonces and salts drawn since the open.
    drawn: AtomicU64,
    /// The id of the store the engine opened, which every unit but a manifest slot names.
    store: [u8; 16],
    /// A new store's id, when this open creates one.
    fresh: [u8; 16],
}

impl Cipher {
    #[must_use]
    pub fn new(key: &Key) -> Self {
        let aes = Aes256::new(&Array::from(key.secret));
        let mut zero = Array::from([0u8; BLOCK]);
        aes.encrypt_block(&mut zero);
        let hash = GHash::new(&zero);
        zero.zeroize();
        let mut salt = [0; NONCE];
        salt.copy_from_slice(&key.fresh[..NONCE]);
        let mut fresh = [0; 16];
        fresh.copy_from_slice(&key.fresh[NONCE..NONCE + 16]);
        Self {
            aes,
            hash,
            salt,
            drawn: AtomicU64::new(0),
            store: [0; 16],
            fresh,
        }
    }

    /// A cipher under the same key and open whose counted nonces lie past 2^63, so none meets
    /// one the engine's cipher of the open draws (docs/spec/storage/outbox.md, Frame).
    #[must_use]
    pub fn beside(key: &Key) -> Self {
        let cipher = Self::new(key);
        cipher.drawn.store(1 << 63, Ordering::Relaxed);
        cipher
    }

    /// The id a store this open creates takes.
    pub(crate) const fn fresh(&self) -> [u8; 16] {
        self.fresh
    }

    /// Binds the cipher to the store `store`, which every unit after the manifest names.
    pub(crate) const fn bind(&mut self, store: [u8; 16]) {
        self.store = store;
    }

    #[must_use]
    pub const fn store(&self) -> &[u8; 16] {
        &self.store
    }

    /// The next message's nonce.
    #[must_use]
    pub fn nonce(&self) -> [u8; NONCE] {
        let count = self.drawn.fetch_add(1, Ordering::Relaxed);
        let nonce = Self::add(self.salt, count);
        #[cfg(feature = "counters")]
        crate::counted::AEAD.seal(&nonce);
        nonce
    }

    /// A fresh salt for a run of log frames or a segment, each unit sealed under the salt with its
    /// position added (docs/spec/storage/cipher.md, Nonce): the block cipher over a nonce drawn
    /// for it alone, with the block counter no message under a nonce takes, so no two salts of
    /// any open meet but by chance, and none is a keystream block any message uses.
    #[must_use]
    pub fn salt(&self) -> [u8; NONCE] {
        let mut block = self.drawn_block();
        let mut salt = [0; NONCE];
        salt.copy_from_slice(&block[..NONCE]);
        block.zeroize();
        salt
    }

    /// Sixteen pseudorandom bytes drawn as a salt is, for an id no unit is sealed under.
    #[must_use]
    pub fn id(&self) -> [u8; 16] {
        self.drawn_block()
    }

    fn drawn_block(&self) -> [u8; BLOCK] {
        let count = self.drawn.fetch_add(1, Ordering::Relaxed);
        let mut block = [0u8; BLOCK];
        block[..NONCE].copy_from_slice(&Self::add(self.salt, count));
        let mut block = Array::from(block);
        self.aes.encrypt_block(&mut block);
        block.into()
    }

    /// The nonce of the unit at `position` under `salt`: a log frame's sequence, a segment
    /// block's number.
    #[must_use]
    pub fn at(salt: [u8; NONCE], position: u64) -> [u8; NONCE] {
        Self::add(salt, position)
    }

    fn add(mut nonce: [u8; NONCE], count: u64) -> [u8; NONCE] {
        let (_, low) = nonce.split_at_mut(NONCE - 8);
        let mut tail = [0; 8];
        tail.copy_from_slice(low);
        low.copy_from_slice(&u64::from_be_bytes(tail).wrapping_add(count).to_be_bytes());
        nonce
    }

    /// Seals `data` in place under `nonce` and `aad`, answering its tag.
    #[must_use]
    pub fn seal(&self, aad: &Data, nonce: &[u8; NONCE], data: &mut [u8]) -> [u8; TAG] {
        let mut stream = self.stream(aad, nonce);
        stream.seal(self, data);
        stream.finish()
    }

    /// Opens `data` in place when `tag` is its tag under `nonce` and `aad`; leaves it as it was
    /// and answers false otherwise.
    #[must_use]
    pub fn open(&self, aad: &Data, nonce: &[u8; NONCE], data: &mut [u8], tag: &[u8]) -> bool {
        #[cfg(feature = "counters")]
        crate::counted::AEAD.open();
        let Stream {
            mut keys,
            mut absorb,
            mask,
        } = self.stream(aad, nonce);
        absorb.take(data);
        let held = absorb.finish(mask);
        let differs = held
            .iter()
            .zip(tag)
            .fold(u8::from(tag.len() != TAG), |acc, (a, b)| acc | (a ^ b));
        if differs != 0 {
            return false;
        }
        keys.apply(&self.aes, data);
        true
    }

    /// A message sealed across many calls, its tag once they are done.
    #[must_use]
    pub fn stream(&self, aad: &Data, nonce: &[u8; NONCE]) -> Stream {
        let mut first = [0u8; BLOCK];
        first[..NONCE].copy_from_slice(nonce);
        first[BLOCK - 1] = 1;
        let mut mask = Array::from(first);
        self.aes.encrypt_block(&mut mask);
        let mut hash = self.hash.clone();
        hash.update_padded(aad.bytes());
        Stream {
            keys: Keys {
                base: first,
                counter: 1,
                spare: [0; BLOCK],
                used: BLOCK,
            },
            absorb: Absorb {
                hash,
                open: [0; BLOCK],
                held: 0,
                total: 0,
                aad: aad.len as u64,
            },
            mask: mask.into(),
        }
    }
}

/// One message being sealed: its keystream, its hash and the mask its tag takes.
pub struct Stream {
    keys: Keys,
    absorb: Absorb,
    mask: [u8; BLOCK],
}

impl Stream {
    /// Seals the next `data` of the message in place.
    pub fn seal(&mut self, cipher: &Cipher, data: &mut [u8]) {
        self.keys.apply(&cipher.aes, data);
        self.absorb.take(data);
    }

    /// The message's tag.
    #[must_use]
    pub fn finish(self) -> [u8; TAG] {
        self.absorb.finish(self.mask)
    }
}

impl Drop for Keys {
    fn drop(&mut self) {
        self.spare.zeroize();
    }
}

/// The counter-mode keystream, carried between calls a block at a time.
struct Keys {
    base: [u8; BLOCK],
    counter: u32,
    /// The keystream block a call ended inside, `used` bytes of it spent.
    spare: [u8; BLOCK],
    used: usize,
}

impl Keys {
    fn apply(&mut self, aes: &Aes256, data: &mut [u8]) {
        let take = (BLOCK - self.used).min(data.len());
        xor(&mut data[..take], &self.spare[self.used..self.used + take]);
        self.used += take;
        let rest = &mut data[take..];
        let whole = rest.len() / BLOCK * BLOCK;
        let (blocks, tail) = rest.split_at_mut(whole);
        for lanes in blocks.chunks_mut(BLOCK * LANES) {
            let mut stream = [Array::from([0u8; BLOCK]); LANES];
            let count = lanes.len() / BLOCK;
            for block in &mut stream[..count] {
                *block = Array::from(self.next());
            }
            aes.encrypt_blocks(&mut stream[..count]);
            for (bytes, key) in lanes.chunks_mut(BLOCK).zip(&stream) {
                xor(bytes, key);
            }
            for key in &mut stream {
                key.zeroize();
            }
        }
        if !tail.is_empty() {
            let mut key = Array::from(self.next());
            aes.encrypt_block(&mut key);
            self.spare = key.into();
            key.zeroize();
            xor(tail, &self.spare[..tail.len()]);
            self.used = tail.len();
        }
    }

    fn next(&mut self) -> [u8; BLOCK] {
        self.counter = self.counter.wrapping_add(1);
        let mut block = self.base;
        block[BLOCK - 4..].copy_from_slice(&self.counter.to_be_bytes());
        block
    }
}

/// GHASH over the ciphertext, carried between calls a block at a time.
struct Absorb {
    hash: GHash,
    open: [u8; BLOCK],
    held: usize,
    total: u64,
    aad: u64,
}

impl Absorb {
    fn take(&mut self, mut bytes: &[u8]) {
        self.total += bytes.len() as u64;
        if self.held > 0 {
            let take = (BLOCK - self.held).min(bytes.len());
            self.open[self.held..self.held + take].copy_from_slice(&bytes[..take]);
            self.held += take;
            bytes = &bytes[take..];
            if self.held < BLOCK {
                return;
            }
            self.hash.update(&[Array::from(self.open)]);
            self.held = 0;
        }
        let (blocks, rest) = Array::slice_as_chunks(bytes);
        self.hash.update(blocks);
        self.open[..rest.len()].copy_from_slice(rest);
        self.held = rest.len();
    }

    fn finish(mut self, mask: [u8; BLOCK]) -> [u8; TAG] {
        if self.held > 0 {
            self.hash.update_padded(&self.open[..self.held]);
        }
        let mut lengths = [0u8; BLOCK];
        lengths[..8].copy_from_slice(&self.aad.wrapping_mul(8).to_be_bytes());
        lengths[8..].copy_from_slice(&self.total.wrapping_mul(8).to_be_bytes());
        self.hash.update(&[Array::from(lengths)]);
        let mut tag: [u8; TAG] = self.hash.finalize().into();
        xor(&mut tag, &mask);
        tag
    }
}

fn xor(data: &mut [u8], key: &[u8]) {
    for (byte, key) in data.iter_mut().zip(key) {
        *byte ^= key;
    }
}

/// The bench's one key, under which every engine it opens is sealed, each open with its own salt.
#[cfg(feature = "counters")]
#[must_use]
pub fn bench() -> Key {
    static OPENS: AtomicU64 = AtomicU64::new(1);
    let mut fresh = [0; 32];
    fresh[..8].copy_from_slice(&OPENS.fetch_add(1, Ordering::Relaxed).to_le_bytes());
    Key::new([7; 32], fresh)
}
