use std::cell::RefCell;

use crate::{Reader, Refusal, Writer};

/// One bytes field held in the buffers it was built in: a page's text, behind its length, and its
/// rows. A writer moves its pieces into the message rather than copying them
/// ([`Writer::parts`]), so a `Parts` is written once.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Parts {
    len: usize,
    pieces: RefCell<Vec<Vec<u8>>>,
}

impl Parts {
    #[must_use]
    pub fn new(pieces: Vec<Vec<u8>>) -> Self {
        Self {
            len: pieces.iter().map(Vec::len).sum(),
            pieces: RefCell::new(pieces),
        }
    }

    /// The bytes the pieces hold together.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.len
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// How many pieces it holds.
    #[must_use]
    pub fn count(&self) -> usize {
        self.pieces.borrow().len()
    }

    /// The bytes the pieces hold together, in one buffer.
    #[must_use]
    pub fn concat(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.len);
        for piece in self.pieces.borrow().iter() {
            out.extend_from_slice(piece);
        }
        out
    }

    /// The pieces, moved out.
    pub(crate) fn take(&self) -> Vec<Vec<u8>> {
        self.pieces.take()
    }

    pub fn encode(&self, out: &mut Writer) {
        out.parts(self);
    }

    /// The field as one piece, read back as it was written.
    pub fn decode(input: &mut Reader<'_>) -> Result<Self, Refusal> {
        Ok(Self::new(vec![input.bytes()?]))
    }
}
