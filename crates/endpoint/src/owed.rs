//! The bytes the relay's socket owes, which its writer takes from the front as far as the socket
//! takes them: the written prefix is reclaimed only once it is at least half of what is held, so
//! a partial write moves nothing and each byte moves at most once after it was queued
//! (docs/spec/principles.yaml, Cost), as `unsent.rs` holds a link's bytes.

#[derive(Default)]
pub struct Owed {
    bytes: Vec<u8>,
    written: usize,
    /// Bytes moved to reclaim a written prefix.
    pub moved: u64,
}

impl Owed {
    /// What the socket has not taken yet.
    #[must_use]
    pub fn owed(&self) -> &[u8] {
        self.bytes.get(self.written..).unwrap_or_default()
    }

    /// The socket took the first `wrote` bytes owed.
    pub fn wrote(&mut self, wrote: usize) {
        self.written = (self.written + wrote).min(self.bytes.len());
        if self.written == self.bytes.len() {
            self.bytes.clear();
            self.written = 0;
        } else if self.written * 2 >= self.bytes.len() {
            self.moved += (self.bytes.len() - self.written) as u64;
            self.bytes.drain(..self.written);
            self.written = 0;
        }
    }

    pub fn extend(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
    }

    /// The buffer behind what is owed, appended to by whoever seals into it.
    #[cfg(feature = "stream")]
    pub(crate) const fn tail(&mut self) -> &mut Vec<u8> {
        &mut self.bytes
    }

    /// Where the bytes owed end, counted from the first owed.
    #[must_use]
    pub fn len(&self) -> usize {
        self.bytes.len() - self.written
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn clear(&mut self) {
        self.bytes.clear();
        self.written = 0;
    }
}
