use crate::{Reader, Refusal, Writer};

/// One bytes field held in the buffers it was built in, and written as one: a page's text,
/// behind its length, and its rows. Writing it copies each piece once, straight into the message.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Parts {
    pub pieces: Vec<Vec<u8>>,
}

impl Parts {
    pub fn encode(&self, out: &mut Writer) {
        out.count(self.pieces.iter().map(Vec::len).sum());
        for piece in &self.pieces {
            out.raw(piece);
        }
    }

    /// The field as one piece, read back as it was written.
    pub fn decode(input: &mut Reader<'_>) -> Result<Self, Refusal> {
        Ok(Self {
            pieces: vec![input.bytes()?],
        })
    }
}
