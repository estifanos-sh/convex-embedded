//! docs/spec/runtime/icu.yaml, Zoned

use std::rc::Rc;

use pack::Lease;
use timezone_provider::provider::NormalizerAndResolver;
use timezone_provider::zoneinfo64::ZoneInfo64TzdbProvider;
use zoneinfo64::ZoneInfo64;

use crate::data::Reader;
use crate::{Error, failed};

pub use timezone_provider::provider::TimeZoneProvider;

/// docs/spec/runtime/icu.yaml, Zoned
pub type Provider = ZoneInfo64TzdbProvider<'static>;

/// docs/spec/runtime/icu.yaml, Zoned
const ENTRY: &str = "icu/zoneinfo64.res";

/// docs/spec/runtime/icu.yaml, Zoned
struct Held {
    provider: Provider,
    _lease: Lease,
}

/// docs/spec/runtime/icu.yaml, Zoned
pub struct Zones {
    held: Option<Held>,
    reader: Rc<Reader>,
}

impl Zones {
    pub(crate) fn new(reader: Rc<Reader>) -> Self {
        Self { reader, held: None }
    }

    /// docs/spec/runtime/icu.yaml, Zoned
    #[inline(never)]
    pub fn provider(&mut self) -> Result<&Provider, Error> {
        let held = match self.held.take() {
            Some(held) => held,
            None => self.read()?,
        };
        Ok(&self.held.insert(held).provider)
    }

    fn read(&self) -> Result<Held, Error> {
        let lease = self.reader.lease(ENTRY)?;
        let bytes = lease.as_ref();
        // SAFETY: docs/spec/runtime/icu.yaml, Called
        let (head, words, tail) = unsafe { bytes.align_to::<u32>() };
        if !head.is_empty() || !tail.is_empty() {
            return Err(failed(-1));
        }
        // SAFETY: docs/spec/runtime/icu.yaml, Called
        let words: &'static [u32] =
            unsafe { std::slice::from_raw_parts(words.as_ptr(), words.len()) };
        let rules = ZoneInfo64::try_from_u32s(words).map_err(|_| failed(-1))?;
        Ok(Held {
            provider: NormalizerAndResolver::new(rules),
            _lease: lease,
        })
    }
}
