//! docs/spec/principles.yaml, Cost

#[derive(Default)]
pub struct Owed {
    bytes: Vec<u8>,
    written: usize,
    pub moved: u64,
}

impl Owed {
    #[must_use]
    pub fn owed(&self) -> &[u8] {
        self.bytes.get(self.written..).unwrap_or_default()
    }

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

    #[cfg(feature = "stream")]
    pub(crate) const fn tail(&mut self) -> &mut Vec<u8> {
        &mut self.bytes
    }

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
