//! docs/spec/runtime/limits/fields.yaml, Fits

use value::Large;

use crate::error::Error;

pub(crate) fn text(text: &str) -> Result<(), Error> {
    Large::refusal(2 + text.len()).map_or(Ok(()), |refusal| Err(Error::limit(refusal)))
}
