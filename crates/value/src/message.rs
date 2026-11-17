/// An encoded message held in the buffers it was built in: the bytes its writer held, and the
/// pieces of the [`crate::Parts`] it wrote, moved in rather than copied, standing at `place` among
/// those bytes. Its bytes, in order, are `bytes[..place]`, each piece, then `bytes[place..]`.
#[derive(Debug, Default)]
pub struct Message {
    pub bytes: Vec<u8>,
    pub place: usize,
    pub pieces: Vec<Vec<u8>>,
}

impl Message {
    /// The bytes it holds in all.
    #[must_use]
    pub fn len(&self) -> usize {
        self.bytes.len() + self.pieces.iter().map(Vec::len).sum::<usize>()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Writes its bytes, in order, into `out`, which holds exactly `len()` of them: one copy of
    /// each byte, where `join` makes a buffer first. A shorter `out` ends the write where it runs
    /// out.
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

    /// Its bytes as one buffer, for a host that reads them contiguous: the writer's own, the bytes
    /// past `place` moved to its end and each piece copied in before them, once, in the room a
    /// reply sized for its whole keeps.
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
