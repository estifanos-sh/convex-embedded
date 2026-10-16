//! A growing byte string held in chunks that are never moved: a full chunk is kept and a new one
//! opened as large as what is written next or every chunk before it together, so the chunks hold
//! at most about twice what they are given and growing copies nothing. Writing it out joins the
//! chunks once, in the buffer that needs them contiguous.

/// Bytes written in chunks; see the module.
#[derive(Debug, Default)]
pub(crate) struct Chunks {
    full: Vec<Vec<u8>>,
    open: Vec<u8>,
    /// Bytes the chunks were allocated with, every one of them.
    held: usize,
    /// Bytes written before the open chunk.
    before: usize,
}

/// Where a [`Chunks`] ends, which [`Chunks::truncate`] cuts back to.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Mark {
    full: usize,
    open: usize,
}

impl Chunks {
    /// The open chunk with room for `bytes` more.
    fn room(&mut self, bytes: usize) -> &mut Vec<u8> {
        if self.open.capacity() - self.open.len() < bytes {
            let size = bytes.max(self.held);
            self.held += size;
            let full = std::mem::replace(&mut self.open, Vec::with_capacity(size));
            if full.capacity() > 0 {
                self.before += full.len();
                self.full.push(full);
            }
        }
        &mut self.open
    }

    /// Appends `bytes`, contiguous in one chunk.
    pub(crate) fn push(&mut self, bytes: &[u8]) {
        self.room(bytes.len()).extend_from_slice(bytes);
    }

    /// The bytes written.
    pub(crate) fn len(&self) -> usize {
        self.before + self.open.len()
    }

    pub(crate) fn mark(&self) -> Mark {
        Mark {
            full: self.full.len(),
            open: self.open.len(),
        }
    }

    /// Drops every byte written since `mark`.
    pub(crate) fn truncate(&mut self, mark: Mark) {
        if self.full.len() > mark.full {
            self.full.truncate(mark.full + 1);
            if let Some(open) = self.full.pop() {
                self.open = open;
            }
            self.before = self.full.iter().map(Vec::len).sum();
        }
        self.open.truncate(mark.open);
    }

    /// The chunks, in order.
    pub(crate) fn finish(mut self) -> Vec<Vec<u8>> {
        if !self.open.is_empty() {
            self.full.push(self.open);
        }
        self.full
    }
}
