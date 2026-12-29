use std::sync::Arc;

use crate::cipher::{Cipher, Data, Kind, NONCE, TAG};
use crate::{Error, File, Io};

const SLOT: u64 = 4096;
/// docs/spec/storage/lsm.yaml, Manifest
const HEAD: usize = NONCE + 4;

/// docs/spec/storage/lsm.yaml, Manifest
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Manifest {
    pub(crate) version: u64,
    pub(crate) store: [u8; 16],
    pub(crate) generation: u64,
    pub(crate) first: u64,
    /// docs/spec/storage/lsm.yaml, Manifest
    pub(crate) frozen: Option<(u64, u64)>,
    pub(crate) segments: Vec<u64>,
    /// docs/spec/storage/lsm.yaml, Manifest
    pub(crate) next: u64,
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
    /// docs/spec/storage/lsm.yaml, Manifest
    pub(crate) fn newest(io: &dyn Io, name: &str, cipher: &Cipher) -> Result<Manifest, Error> {
        let path = format!("{name}.manifest");
        if !io.has(&path)? {
            return Ok(Self::empty());
        }
        Self::read(io.open(&path)?.as_ref(), cipher)
    }

    /// docs/spec/storage/lsm.yaml, Manifest
    pub(crate) fn open(io: &dyn Io, name: &str) -> Result<Self, Error> {
        let file = io.open(&format!("{name}.manifest"))?;
        Ok(Self { file })
    }

    fn empty() -> Manifest {
        Manifest {
            version: 0,
            store: [0; 16],
            generation: 1,
            first: 1,
            frozen: None,
            segments: Vec::new(),
            next: 1,
        }
    }

    /// docs/spec/storage/lsm.yaml, Manifest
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

    /// docs/spec/storage/lsm.yaml, Manifest
    pub(crate) fn publish(&self, manifest: &Manifest, cipher: &Cipher) -> Result<(), Error> {
        let bytes = manifest.encode(manifest.version % 2, cipher);
        if bytes.len() as u64 > SLOT {
            return Err(Error::Limit {
                what: "the manifest's segments",
                bound: "a slot",
            });
        }
        self.file.write((manifest.version % 2) * SLOT, &bytes)?;
        self.order()
    }

    /// docs/spec/storage/lsm.yaml, Opened
    pub(crate) fn order(&self) -> Result<(), Error> {
        self.file.order().map_err(|_| Error::Indeterminate)
    }
}

impl Manifest {
    /// docs/spec/storage/lsm.yaml, Manifest; docs/spec/storage/segments.md, Clear
    pub(crate) fn segmented(&self, segments: Vec<u64>) -> Self {
        Self {
            version: self.version + 1,
            segments,
            ..*self
        }
    }

    fn data(slot: u64, length: [u8; 4]) -> Data {
        Data::new(Kind::Manifest, &[0; 16], &[&slot.to_le_bytes(), &length])
    }

    fn encode(&self, slot: u64, cipher: &Cipher) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEAD + 68 + 8 * self.segments.len() + TAG);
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
        payload.extend_from_slice(&self.next.to_le_bytes());
        let length = crate::frame::length(out.len() - HEAD).to_le_bytes();
        out[NONCE..HEAD].copy_from_slice(&length);
        let tag = cipher.seal(&Self::data(slot, length), &nonce, &mut out[HEAD..]);
        out.extend_from_slice(&tag);
        out
    }

    /// docs/spec/storage/lsm.yaml, Manifest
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
        let (segments, after) = rest
            .as_chunks::<8>()
            .0
            .split_at_checked(usize::try_from(u32::from_le_bytes(*count)).ok()?)?;
        let next = u64::from_le_bytes(*after.first()?);
        let segments = segments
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
            next,
        })
    }
}
