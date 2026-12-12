//! docs/spec/storage/layout.md, Chunks

#[derive(Debug, Default)]
pub(crate) struct Chunks {
    full: Vec<Vec<u8>>,
    open: Vec<u8>,
    held: usize,
    before: usize,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Mark {
    full: usize,
    open: usize,
}

impl Chunks {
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

    pub(crate) fn push(&mut self, bytes: &[u8]) {
        self.room(bytes.len()).extend_from_slice(bytes);
    }

    pub(crate) fn len(&self) -> usize {
        self.before + self.open.len()
    }

    pub(crate) fn mark(&self) -> Mark {
        Mark {
            full: self.full.len(),
            open: self.open.len(),
        }
    }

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

    pub(crate) fn finish(mut self) -> Vec<Vec<u8>> {
        if !self.open.is_empty() {
            self.full.push(self.open);
        }
        self.full
    }
}
