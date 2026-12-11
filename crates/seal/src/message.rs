use value::Writer;

use crate::SealError;
use crate::suite::PUBLIC;

/// docs/spec/sync/seal.yaml, Domains; docs/spec/sync/keys.yaml, Rooted
pub(crate) const LONGEST: usize = 512;
/// docs/spec/sync/seal.yaml, Domains
const CAPACITY: usize = LONGEST + PUBLIC + 8;

/// docs/spec/sync/seal.yaml, Domains
pub(crate) struct Message {
    bytes: [u8; CAPACITY],
    length: usize,
}

impl Message {
    pub(crate) fn new(
        domain: &[u8],
        write: &mut dyn FnMut(&mut Writer<'_>),
    ) -> Result<Self, SealError> {
        let mut bytes = [0; CAPACITY];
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
