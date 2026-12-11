use std::cell::{Ref, RefCell};

use crate::{Reader, Refusal, Writer};

/// docs/spec/runtime/value.yaml, Parted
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

    /// docs/spec/runtime/value.yaml, Parted
    #[must_use]
    pub const fn len(&self) -> usize {
        self.len
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// docs/spec/runtime/value.yaml, Parted
    #[must_use]
    pub fn count(&self) -> usize {
        self.pieces.borrow().len()
    }

    /// docs/spec/runtime/value.yaml, Parted
    #[must_use]
    pub fn pieces(&self) -> Ref<'_, [Vec<u8>]> {
        Ref::map(self.pieces.borrow(), Vec::as_slice)
    }

    /// docs/spec/runtime/value.yaml, Parted
    pub(crate) fn take(&self) -> Vec<Vec<u8>> {
        self.pieces.take()
    }

    pub fn encode(&self, out: &mut Writer) {
        out.parts(self);
    }

    /// docs/spec/runtime/value.yaml, Parted
    pub fn decode(input: &mut Reader<'_>) -> Result<Self, Refusal> {
        Ok(Self::new(vec![input.bytes()?]))
    }
}
