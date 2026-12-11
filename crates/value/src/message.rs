/// docs/spec/runtime/value.yaml, Parted
#[derive(Debug, Default)]
pub struct Message {
    pub bytes: Vec<u8>,
    pub place: usize,
    pub pieces: Vec<Vec<u8>>,
}

impl Message {
    /// docs/spec/runtime/value.yaml, Parted
    #[must_use]
    pub fn len(&self) -> usize {
        self.bytes.len() + self.pieces.iter().map(Vec::len).sum::<usize>()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// docs/spec/runtime/value.yaml, Parted
    pub fn write_to(&self, mut out: &mut [u8]) {
        let (head, tail) = self.bytes.split_at(self.place);
        let pieces = std::iter::once(head)
            .chain(self.pieces.iter().map(Vec::as_slice))
            .chain(std::iter::once(tail));
        for piece in pieces {
            let Some(into) = out.split_off_mut(..piece.len()) else {
                return;
            };
            into.copy_from_slice(piece);
        }
    }

    /// docs/spec/runtime/value.yaml, Parted
    #[must_use]
    pub fn join(self) -> Vec<u8> {
        if self.pieces.is_empty() {
            return self.bytes;
        }
        let len = self.len();
        let Self {
            mut bytes,
            place,
            pieces,
        } = self;
        let tail = bytes.len() - place;
        bytes.resize(len, 0);
        bytes.copy_within(place..place + tail, len - tail);
        let mut at = place;
        for piece in pieces {
            bytes[at..at + piece.len()].copy_from_slice(&piece);
            at += piece.len();
        }
        bytes
    }
}

impl From<Vec<u8>> for Message {
    fn from(bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            place: 0,
            pieces: Vec::new(),
        }
    }
}
