//! One update as it travels: a single group frame, or a checkpoint of them.

use crate::checkpoint::Checkpoint;
use crate::WireError;

/// A frame's first four bytes are its own length; a checkpoint's are its first frame's, which is
/// four less than the whole. That prefix alone decides which grammar the rest is held to, so a
/// malformed frame is refused as a frame rather than re-read as a checkpoint.
pub enum Update<'a> {
    Frame(&'a [u8]),
    Checkpoint(Checkpoint<'a>),
}

impl<'a> Update<'a> {
    /// The update `bytes` are; a container whose frames run past its end is truncated, and so are
    /// empty bytes, since an update carries at least one frame.
    pub fn decode(bytes: &'a [u8]) -> Result<Self, WireError> {
        if bytes.is_empty() {
            return Err(WireError::Truncated);
        }
        let declared = bytes
            .get(..4)
            .and_then(|prefix| usize::try_from(u32::from_be_bytes(prefix.try_into().ok()?)).ok());
        if declared == Some(bytes.len()) {
            return Ok(Self::Frame(bytes));
        }
        Checkpoint::decode(bytes)
            .map(Self::Checkpoint)
            .map_err(|_| WireError::Truncated)
    }

    #[must_use]
    pub fn frames(&self) -> Vec<&'a [u8]> {
        match self {
            Self::Frame(frame) => vec![frame],
            Self::Checkpoint(checkpoint) => checkpoint.frames().to_vec(),
        }
    }
}
