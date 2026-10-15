use crate::{Reader, Refusal, Writer};

/// One bytes field held in the two buffers it was built in, and written as one: a page's text,
/// behind its length, and its rows. Writing it copies each part once, straight into the message.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Parts {
    pub head: Vec<u8>,
    pub tail: Vec<u8>,
}

impl Parts {
    pub fn encode(&self, out: &mut Writer) {
        out.count(self.head.len() + self.tail.len());
        out.raw(&self.head);
        out.raw(&self.tail);
    }

    /// The field as one part, read back as it was written.
    pub fn decode(input: &mut Reader<'_>) -> Result<Self, Refusal> {
        Ok(Self {
            head: input.bytes()?,
            tail: Vec::new(),
        })
    }
}
