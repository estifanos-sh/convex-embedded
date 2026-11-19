use std::sync::Arc;

use crate::cipher::{Cipher, Data, Kind, NONCE, TAG};
use crate::{Error, File, Io};

const SLOT: u64 = 4096;
/// A slot's nonce and payload length, before its sealed payload and tag.
const HEAD: usize = NONCE + 4;

/// What a store is: the log generation that continues it, the sequence of that log's first
/// frame, the frozen log a fold under way is writing into a segment, and the segments that hold
/// everything before, newest first. Two fixed slots hold the two latest versions; a publish
/// overwrites the older one, so a torn publish leaves the other. Each slot is sealed under the
/// store's key, and names the store's id, which every other unit's additional data carries.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Manifest {
    pub(crate) version: u64,
    pub(crate) store: [u8; 16],
    pub(crate) generation: u64,
    pub(crate) first: u64,
    /// The frozen log's generation and first sequence; its frames all precede `first`.
    pub(crate) frozen: Option<(u64, u64)>,
    pub(crate) segments: Vec<u64>,
}

pub(crate) struct Slots {
    file: Arc<dyn File>,
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn foreign() -> Error {
    Error::corrupt(
        "manifest",
        "no slot opens under the store's key: another key or another layout wrote it",
    )
}

impl Slots {
    /// The newest manifest the store's slots hold, read without creating their file; before the
    /// first publish, the empty store.
    pub(crate) fn newest(io: &dyn Io, name: &str, cipher: &Cipher) -> Result<Manifest, Error> {
        let path = format!("{name}.manifest");
        if !io.has(&path)? {
            return Ok(Self::empty());
        }
        Self::read(io.open(&path)?.as_ref(), cipher)
    }

    /// The slots, and the newest manifest they hold; before the first publish, the empty store.
    pub(crate) fn open(
        io: &dyn Io,
        name: &str,
        cipher: &Cipher,
    ) -> Result<(Self, Manifest), Error> {
        let file = io.open(&format!("{name}.manifest"))?;
        let newest = Self::read(file.as_ref(), cipher)?;
        Ok((Self { file }, newest))
    }

    fn empty() -> Manifest {
        Manifest {
            version: 0,
            store: [0; 16],
            generation: 1,
            first: 1,
            frozen: None,
            segments: Vec::new(),
        }
    }

    /// The newest slot that opens. A slot of zeros was never written; one that holds bytes no
    /// slot's key opens was torn, or sealed under another key or by another layout: when neither
    /// slot opens and one holds bytes, the store cannot be read (docs/spec/storage/cipher.md, Key).
    fn read(file: &dyn File, cipher: &Cipher) -> Result<Manifest, Error> {
        let mut newest = Self::empty();
        let mut written = false;
        for slot in 0..2 {
            let mut bytes = vec![0; usize::try_from(SLOT).unwrap_or(4096)];
            let read = file.read(slot * SLOT, &mut bytes)?;
            let bytes = &mut bytes[..read];
            written |= bytes.iter().any(|&byte| byte != 0);
            if let Some(manifest) = Manifest::decode(bytes, slot, cipher)
                && manifest.version > newest.version
            {
                newest = manifest;
            }
        }
        if written && newest.version == 0 {
            return Err(foreign());
        }
        Ok(newest)
    }

    /// Writes `manifest` over the older slot and syncs it: from then on it is the store.
    pub(crate) fn publish(&self, manifest: &Manifest, cipher: &Cipher) -> Result<(), Error> {
        let bytes = manifest.encode(manifest.version % 2, cipher);
        if bytes.len() as u64 > SLOT {
            return Err(Error::Limit {
                what: "the manifest's segments",
                bound: "a slot",
            });
        }
        self.file.write((manifest.version % 2) * SLOT, &bytes)?;
        self.file.order().map_err(|_| Error::Indeterminate)
    }
}

impl Manifest {
    fn data(slot: u64, length: [u8; 4]) -> Data {
        Data::new(Kind::Manifest, &[0; 16], &[&slot.to_le_bytes(), &length])
    }

    fn encode(&self, slot: u64, cipher: &Cipher) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEAD + 60 + 8 * self.segments.len() + TAG);
        let nonce = cipher.nonce();
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&[0; 4]);
        let payload = &mut out;
        payload.extend_from_slice(&self.version.to_le_bytes());
        payload.extend_from_slice(&self.store);
        payload.extend_from_slice(&self.generation.to_le_bytes());
        payload.extend_from_slice(&self.first.to_le_bytes());
        let (frozen, frozen_first) = self.frozen.unwrap_or((0, 0));
        payload.extend_from_slice(&frozen.to_le_bytes());
        payload.extend_from_slice(&frozen_first.to_le_bytes());
        payload.extend_from_slice(&crate::frame::length(self.segments.len()).to_le_bytes());
        for segment in &self.segments {
            payload.extend_from_slice(&segment.to_le_bytes());
        }
        let length = crate::frame::length(out.len() - HEAD).to_le_bytes();
        out[NONCE..HEAD].copy_from_slice(&length);
        let tag = cipher.seal(&Self::data(slot, length), &nonce, &mut out[HEAD..]);
        out.extend_from_slice(&tag);
        out
    }

    /// The manifest slot `slot` holds in `bytes`, opened in place, when it opens.
    fn decode(bytes: &mut [u8], slot: u64, cipher: &Cipher) -> Option<Self> {
        let (head, rest) = bytes.split_first_chunk_mut::<HEAD>()?;
        let nonce: [u8; NONCE] = *head.first_chunk()?;
        let length: [u8; 4] = *head.last_chunk()?;
        let size = usize::try_from(u32::from_le_bytes(length)).ok()?;
        let (payload, rest) = rest.split_at_mut_checked(size)?;
        let tag = rest.get(..TAG)?;
        if !cipher.open(&Self::data(slot, length), &nonce, payload, tag) {
            return None;
        }
        let payload = &*payload;
        let (version, payload) = payload.split_first_chunk::<8>()?;
        let (store, payload) = payload.split_first_chunk::<16>()?;
        let (head, rest) = payload.split_first_chunk::<32>()?;
        let &[generation, first, frozen, frozen_first] = head.as_chunks::<8>().0 else {
            return None;
        };
        let (count, rest) = rest.split_first_chunk::<4>()?;
        let segments = rest
            .as_chunks::<8>()
            .0
            .get(..usize::try_from(u32::from_le_bytes(*count)).ok()?)?
            .iter()
            .map(|word| u64::from_le_bytes(*word))
            .collect();
        let frozen = u64::from_le_bytes(frozen);
        Some(Self {
            version: u64::from_le_bytes(*version),
            store: *store,
            generation: u64::from_le_bytes(generation),
            first: u64::from_le_bytes(first),
            frozen: (frozen != 0).then_some((frozen, u64::from_le_bytes(frozen_first))),
            segments,
        })
    }
}
