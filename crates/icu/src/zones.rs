//! Time zone rules (`zoneinfo64.res`, the file ICU4C reads them from), read through the pack at
//! the first call that needs them, for `Temporal`. V8 hands `temporal_capi` the same data.

use std::rc::Rc;

use pack::Lease;
use timezone_provider::provider::NormalizerAndResolver;
use timezone_provider::zoneinfo64::ZoneInfo64TzdbProvider;
use zoneinfo64::ZoneInfo64;

use crate::data::Reader;
use crate::{failed, Error};

pub use timezone_provider::provider::TimeZoneProvider;

/// The provider `Temporal` computes with: names normalized as CLDR spells them, offsets from the
/// rules.
pub type Provider = ZoneInfo64TzdbProvider<'static>;

/// The entry ICU4C's time zone rules are installed as.
const ENTRY: &str = "icu/zoneinfo64.res";

/// The provider over the lease its rules live in. The rules borrow the lease's bytes, so the
/// provider is declared first: it drops before the bytes do.
struct Held {
    provider: Provider,
    _lease: Lease,
}

/// The time zone rules of one engine.
pub struct Zones {
    reader: Rc<Reader>,
    held: Option<Held>,
}

impl Zones {
    pub(crate) fn new(reader: Rc<Reader>) -> Self {
        Self { reader, held: None }
    }

    /// The provider, reading the rules at the first call.
    pub fn provider(&mut self) -> Result<&Provider, Error> {
        if self.held.is_none() {
            self.held = Some(self.read()?);
        }
        self.held
            .as_ref()
            .map(|held| &held.provider)
            .ok_or_else(|| failed(-1))
    }

    fn read(&self) -> Result<Held, Error> {
        let lease = self.reader.lease(ENTRY)?;
        let bytes = lease.as_ref();
        // SAFETY: a `u32` is four bytes any of which is a valid value, and the lease starts 16-byte
        // aligned, so the words are the bytes it holds.
        let (head, words, tail) = unsafe { bytes.align_to::<u32>() };
        if !head.is_empty() || !tail.is_empty() {
            return Err(failed(-1));
        }
        // SAFETY: the bytes stay where they are until the lease drops, which `Held` keeps for as
        // long as the provider that reads them.
        let words: &'static [u32] =
            unsafe { std::slice::from_raw_parts(words.as_ptr(), words.len()) };
        let rules = ZoneInfo64::try_from_u32s(words).map_err(|_| failed(-1))?;
        Ok(Held {
            provider: NormalizerAndResolver::new(rules),
            _lease: lease,
        })
    }
}
