use std::sync::Arc;

use crate::{Error, File, Io};

const SLOT: u64 = 4096;

/// What a store is: the log generation that continues it, the sequence of that log's first
/// frame, the frozen log a fold under way is writing into a segment, and the segments that hold
/// everything before, newest first. Two fixed slots hold the two latest versions; a publish
/// overwrites the older one, so a torn publish leaves the other.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Manifest {
    pub(crate) version: u64,
    pub(crate) generation: u64,
    pub(crate) first: u64,
    /// The frozen log's generation and first sequence; its frames all precede `first`.
    pub(crate) frozen: Option<(u64, u64)>,
    pub(crate) segments: Vec<u64>,
}

pub(crate) struct Slots {
    file: Arc<dyn File>,
}

impl Slots {
    /// The newest manifest the store's slots hold, read without creating their file; before the
    /// first publish, the empty store.
    pub(crate) fn newest(io: &dyn Io, name: &str) -> Result<Manifest, Error> {
        let path = format!("{name}.manifest");
        if !io.has(&path)? {
            return Ok(Self::empty());
        }
        Self::read(io.open(&path)?.as_ref())
    }

    /// The slots, and the newest manifest they hold; before the first publish, the empty store.
    pub(crate) fn open(io: &dyn Io, name: &str) -> Result<(Self, Manifest), Error> {
        let file = io.open(&format!("{name}.manifest"))?;
        let newest = Self::read(file.as_ref())?;
        Ok((Self { file }, newest))
    }

    fn empty() -> Manifest {
        Manifest {
            version: 0,
            generation: 1,
            first: 1,
            frozen: None,
            segments: Vec::new(),
        }
    }

    fn read(file: &dyn File) -> Result<Manifest, Error> {
        let mut newest = Self::empty();
        for slot in 0..2 {
            let mut bytes = vec![0; usize::try_from(SLOT).unwrap_or(4096)];
            let read = file.read(slot * SLOT, &mut bytes)?;
            if let Some(manifest) = Manifest::decode(&bytes[..read])
                && manifest.version > newest.version
            {
                newest = manifest;
            }
        }
        Ok(newest)
    }

    /// Writes `manifest` over the older slot and syncs it: from then on it is the store.
    pub(crate) fn publish(&self, manifest: &Manifest) -> Result<(), Error> {
        let bytes = manifest.encode();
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
    fn encode(&self) -> Vec<u8> {
        let mut payload = Vec::with_capacity(44 + 8 * self.segments.len());
        payload.extend_from_slice(&self.version.to_le_bytes());
        payload.extend_from_slice(&self.generation.to_le_bytes());
        payload.extend_from_slice(&self.first.to_le_bytes());
        let (frozen, frozen_first) = self.frozen.unwrap_or((0, 0));
        payload.extend_from_slice(&frozen.to_le_bytes());
        payload.extend_from_slice(&frozen_first.to_le_bytes());
        payload.extend_from_slice(&crate::frame::length(self.segments.len()).to_le_bytes());
        for segment in &self.segments {
            payload.extend_from_slice(&segment.to_le_bytes());
        }
        let mut out = Vec::with_capacity(8 + payload.len());
        out.extend_from_slice(&crate::checksum::of(&payload).to_le_bytes());
        out.extend_from_slice(&crate::frame::length(payload.len()).to_le_bytes());
        out.extend_from_slice(&payload);
        out
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        let (checksum, rest) = bytes.split_first_chunk::<4>()?;
        let (size, rest) = rest.split_first_chunk::<4>()?;
        let payload = rest.get(..usize::try_from(u32::from_le_bytes(*size)).ok()?)?;
        if crate::checksum::of(payload) != u32::from_le_bytes(*checksum) {
            return None;
        }
        let (head, rest) = payload.split_first_chunk::<40>()?;
        let &[version, generation, first, frozen, frozen_first] = head.as_chunks::<8>().0 else {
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
            version: u64::from_le_bytes(version),
            generation: u64::from_le_bytes(generation),
            first: u64::from_le_bytes(first),
            frozen: (frozen != 0).then_some((frozen, u64::from_le_bytes(frozen_first))),
            segments,
        })
    }
}
