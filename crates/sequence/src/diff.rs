//! docs/spec/fields/kinds.yaml, Diff

use crate::error::Error;
use crate::fits;
use crate::windows::{Window, streamed};

/// docs/spec/fields/cost.yaml, Linear
pub struct Diff;

impl Diff {
    /// docs/spec/fields/kinds.yaml, Diff
    pub fn text_windows<'b>(
        base: &dyn Fn() -> Box<dyn Iterator<Item = char> + 'b>,
        written: &str,
    ) -> Result<Vec<Window>, Error> {
        fits::text(written)?;
        Ok(streamed(base, written).0)
    }
}
