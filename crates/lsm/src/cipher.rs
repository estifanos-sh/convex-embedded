//! docs/spec/storage/lsm.yaml, Sealed; docs/spec/storage/cipher.md, Units, Nonce, Data

use std::sync::atomic::{AtomicU64, Ordering};

use aes::Aes256;
use aes::cipher::consts::U16;
use aes::cipher::typenum::Unsigned as _;
use aes::cipher::{
    Array, BlockCipherEncBackend, BlockCipherEncClosure, BlockCipherEncrypt as _, BlockSizeUser,
    KeyInit as _, ParBlocks,
};
use ghash::GHash;
use ghash::universal_hash::UniversalHash as _;
use zeroize::Zeroize as _;

/// docs/spec/storage/lsm.yaml, Sealed
pub const NONCE: usize = 12;
/// docs/spec/storage/lsm.yaml, Sealed
pub const TAG: usize = 16;
const BLOCK: usize = 16;
/// docs/spec/storage/lsm.yaml, Sealed
const DATA: usize = 1 + 16 + 32;

/// docs/spec/storage/lsm.yaml, Sealed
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

/// docs/spec/storage/lsm.yaml, Sealed
pub struct Key {
    secret: [u8; 32],
    fresh: [u8; 32],
}

impl Key {
    /// docs/spec/storage/lsm.yaml, Sealed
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

/// docs/spec/storage/lsm.yaml, Sealed
pub struct Data {
    bytes: [u8; DATA],
    len: usize,
}

impl Data {
    /// docs/spec/storage/lsm.yaml, Sealed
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

/// docs/spec/storage/lsm.yaml, Sealed
pub struct Cipher {
    aes: Aes256,
    hash: GHash,
    salt: [u8; NONCE],
    /// docs/spec/storage/lsm.yaml, Sealed
    drawn: AtomicU64,
    /// docs/spec/storage/lsm.yaml, Sealed
    store: [u8; 16],
    /// docs/spec/storage/lsm.yaml, Sealed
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

    /// docs/spec/storage/lsm.yaml, Sealed; docs/spec/storage/outbox.md, Frame; docs/spec/storage/cipher.md, Outbox
    #[must_use]
    pub fn beside(key: &Key) -> Self {
        let cipher = Self::new(key);
        cipher.drawn.store(1 << 63, Ordering::Relaxed);
        cipher
    }

    /// docs/spec/storage/lsm.yaml, Sealed
    pub(crate) const fn fresh(&self) -> [u8; 16] {
        self.fresh
    }

    /// docs/spec/storage/lsm.yaml, Sealed
    pub(crate) const fn bind(&mut self, store: [u8; 16]) {
        self.store = store;
    }

    #[must_use]
    pub const fn store(&self) -> &[u8; 16] {
        &self.store
    }

    /// docs/spec/storage/lsm.yaml, Sealed
    #[must_use]
    pub fn nonce(&self) -> [u8; NONCE] {
        let count = self.drawn.fetch_add(1, Ordering::Relaxed);
        let nonce = Self::add(self.salt, count);
        #[cfg(feature = "counters")]
        crate::counted::AEAD.seal(&nonce);
        nonce
    }

    /// docs/spec/storage/cipher.md, Nonce
    #[must_use]
    pub fn salt(&self) -> [u8; NONCE] {
        let mut block = self.drawn_block();
        let mut salt = [0; NONCE];
        salt.copy_from_slice(&block[..NONCE]);
        block.zeroize();
        salt
    }

    /// docs/spec/storage/lsm.yaml, Sealed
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

    /// docs/spec/storage/cipher.md, Nonce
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

    /// docs/spec/storage/lsm.yaml, Sealed
    #[must_use]
    pub fn seal(&self, aad: &Data, nonce: &[u8; NONCE], data: &mut [u8]) -> [u8; TAG] {
        let mut stream = self.stream(aad, nonce);
        stream.seal(self, data);
        stream.finish()
    }

    /// docs/spec/storage/lsm.yaml, Sealed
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

    /// docs/spec/storage/lsm.yaml, Sealed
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

/// docs/spec/storage/lsm.yaml, Sealed
pub struct Stream {
    keys: Keys,
    absorb: Absorb,
    mask: [u8; BLOCK],
}

impl Stream {
    /// docs/spec/storage/lsm.yaml, Sealed
    pub fn seal(&mut self, cipher: &Cipher, data: &mut [u8]) {
        self.keys.apply(&cipher.aes, data);
        self.absorb.take(data);
    }

    /// docs/spec/storage/lsm.yaml, Sealed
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

/// docs/spec/storage/lsm.yaml, Sealed
struct Keys {
    base: [u8; BLOCK],
    counter: u32,
    /// docs/spec/storage/lsm.yaml, Sealed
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
        if !blocks.is_empty() {
            aes.encrypt_with_backend(Keyed { keys: self, blocks });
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

/// docs/spec/storage/lsm.yaml, Sealed
struct Keyed<'a> {
    keys: &'a mut Keys,
    blocks: &'a mut [u8],
}

impl BlockSizeUser for Keyed<'_> {
    type BlockSize = U16;
}

impl BlockCipherEncClosure for Keyed<'_> {
    fn call<B: BlockCipherEncBackend<BlockSize = U16>>(self, backend: &B) {
        let batch = B::ParBlocksSize::USIZE;
        let mut stream = ParBlocks::<B>::default();
        for lanes in self.blocks.chunks_mut(BLOCK * batch) {
            let count = lanes.len() / BLOCK;
            for block in &mut stream[..count] {
                *block = Array::from(self.keys.next());
            }
            if count == batch {
                backend.encrypt_par_blocks((&mut stream).into());
            } else {
                backend.encrypt_tail_blocks((&mut stream[..count]).into());
            }
            for (bytes, key) in lanes.chunks_mut(BLOCK).zip(stream.iter()) {
                xor(bytes, key);
            }
        }
        for key in &mut stream {
            key.zeroize();
        }
    }
}

/// docs/spec/storage/lsm.yaml, Sealed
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

/// docs/spec/storage/lsm.yaml, Sealed
#[cfg(feature = "counters")]
#[must_use]
pub fn bench() -> Key {
    static OPENS: AtomicU64 = AtomicU64::new(1);
    let mut fresh = [0; 32];
    fresh[..8].copy_from_slice(&OPENS.fetch_add(1, Ordering::Relaxed).to_le_bytes());
    Key::new([7; 32], fresh)
}
