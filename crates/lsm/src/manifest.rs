use std::sync::Arc;

use crate::{Error, File, Io};

const SLOT: u64 = 4096;

/// What a store is: the log generation that continues it, the sequence of that log's first
/// frame, and the segments that hold everything before it, newest first. Two fixed slots hold the
/// two latest versions; a publish overwrites the older one, so a torn publish leaves the other.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Manifest {
    pub(crate) version: u64,
    pub(crate) generation: u64,
    pub(crate) first: u64,
    pub(crate) segments: Vec<u64>,
}

pub(crate) struct Slots {
    file: Arc<dyn File>,
}

impl Slots {
    /// The slots, and the newest manifest they hold; before the first publish, the empty store.
    pub(crate) fn open(io: &dyn Io, name: &str) -> Result<(Self, Manifest), Error> {
        let file = io.open(&format!("{name}.manifest"))?;
        let mut newest = Manifest {
            version: 0,
            generation: 1,
            first: 1,
            segments: Vec::new(),
        };
        for slot in 0..2 {
            let mut bytes = vec![0; usize::try_from(SLOT).unwrap_or(4096)];
            let read = file.read(slot * SLOT, &mut bytes)?;
            if let Some(manifest) = Manifest::decode(&bytes[..read]) {
                if manifest.version > newest.version {
                    newest = manifest;
                }
            }
        }
        Ok((Self { file }, newest))
    }

    /// Writes `manifest` over the older slot and syncs it: from then on it is the store.
    pub(crate) fn publish(&self, manifest: &Manifest) -> Result<(), Error> {
        let bytes = manifest.encode();
        if bytes.len() as u64 > SLOT {
            return Err(Error::corrupt(
                "manifest",
                "more segments than a slot holds",
            ));
        }
        self.file.write((manifest.version % 2) * SLOT, &bytes)?;
        self.file.sync().map_err(|_| Error::Indeterminate)
    }
}

impl Manifest {
    fn encode(&self) -> Vec<u8> {
        let mut payload = Vec::with_capacity(28 + 8 * self.segments.len());
        payload.extend_from_slice(&self.version.to_le_bytes());
        payload.extend_from_slice(&self.generation.to_le_bytes());
        payload.extend_from_slice(&self.first.to_le_bytes());
        payload.extend_from_slice(&crate::frame::length(self.segments.len()).to_le_bytes());
        for segment in &self.segments {
            payload.extend_from_slice(&segment.to_le_bytes());
        }
        let mut out = Vec::with_capacity(8 + payload.len());
        out.extend_from_slice(&crc32c::crc32c(&payload).to_le_bytes());
        out.extend_from_slice(&crate::frame::length(payload.len()).to_le_bytes());
        out.extend_from_slice(&payload);
        out
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        let crc = u32::from_le_bytes(bytes.get(0..4)?.try_into().ok()?);
        let size = usize::try_from(u32::from_le_bytes(bytes.get(4..8)?.try_into().ok()?)).ok()?;
        let payload = bytes.get(8..8usize.checked_add(size)?)?;
        if size < 28 || crc32c::crc32c(payload) != crc {
            return None;
        }
        let word = |at: usize| -> Option<u64> {
            Some(u64::from_le_bytes(
                payload.get(at..at + 8)?.try_into().ok()?,
            ))
        };
        let count =
            usize::try_from(u32::from_le_bytes(payload.get(24..28)?.try_into().ok()?)).ok()?;
        let segments = (0..count)
            .map(|index| word(28 + 8 * index))
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            version: word(0)?,
            generation: word(8)?,
            first: word(16)?,
            segments,
        })
    }
}
