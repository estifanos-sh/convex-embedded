use value::Writer;

use crate::SealError;

/// The longest message this crate signs, hashes or binds. An audience root's body, naming a table
/// of Convex's longest identifier and two ids of Convex's longest id, fits within it; an account
/// root's names a principal Convex does not bound, so this is the bound a signed entry holds it
/// to (docs/spec/sync/keys.yaml, Rooted).
pub(crate) const LONGEST: usize = 512;

/// A domain and the layout written after it, on the stack: what a signature, a digest or an HPKE
/// info covers, built with no allocation, and the one input [`crate::Device`] signs.
pub(crate) struct Message {
    bytes: [u8; LONGEST],
    length: usize,
}

impl Message {
    pub(crate) fn new(
        domain: &[u8],
        write: &mut dyn FnMut(&mut Writer<'_>),
    ) -> Result<Self, SealError> {
        let mut bytes = [0; LONGEST];
        let mut out = Writer::filling(&mut bytes);
        out.raw(domain);
        write(&mut out);
        let length = out
            .filled()
            .map_err(|_| SealError::limit("a signed message"))?;
        Ok(Self { bytes, length })
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.bytes[..self.length]
    }
}
