//! docs/spec/storage/outbox.md, Base

use super::unreadable;
use crate::error::StorageError;
use value::Value;

/// docs/spec/storage/outbox.md, Base
pub(super) fn based(identity: &str, table: &str, key: &str, value: &Value) -> (Vec<u8>, usize) {
    let write = |out: &mut value::Writer| {
        out.str(table);
        out.id(key);
        value.write(out);
    };
    let mut measured = value::Writer::measure();
    write(&mut measured);
    let named = measured.size();
    measured.u64(1);
    measured.str(identity);
    let mut out = value::Writer::with_capacity(measured.size());
    write(&mut out);
    out.u64(1);
    out.str(identity);
    (out.finish(), named)
}

/// docs/spec/storage/outbox.md, Base
pub(super) fn partition<'a>(
    input: &mut value::Reader<'a>,
) -> Result<Option<&'a str>, value::Refusal> {
    Ok(match input.tag(2)? {
        0 => None,
        _ => Some(input.text()?),
    })
}

/// docs/spec/storage/outbox.md, Base
pub(super) const UNNAMED: [u8; 1] = [0];

/// docs/spec/storage/outbox.md, Base
#[cfg(feature = "counters")]
pub static NAMING: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// docs/spec/storage/outbox.md, Base
#[cfg(feature = "counters")]
pub(super) fn naming() {
    NAMING.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

#[cfg(not(feature = "counters"))]
pub(super) const fn naming() {}

/// docs/spec/storage/outbox.md, Base
pub(super) struct Based {
    identity: String,
    table: String,
    key: String,
    pub(super) value: Value,
}

impl Based {
    /// docs/spec/storage/outbox.md, Base
    pub(super) fn head(body: &[u8]) -> Result<(Option<&str>, &str, String), StorageError> {
        let mut input = value::Reader::new(body);
        let mut read = || -> Result<_, value::Refusal> {
            let table = input.text()?;
            let key = input.id()?;
            Value::skip(&mut input)?;
            let identity = partition(&mut input)?;
            input.finish()?;
            Ok((identity, table, key))
        };
        read().map_err(|_| unbased())
    }

    pub(super) fn decode(body: &[u8], identity: &str) -> Result<Self, StorageError> {
        let mut input = value::Reader::new(body);
        let mut read = || -> Result<Self, value::Refusal> {
            let (table, key, value) = (input.str()?, input.id()?, Value::read(&mut input)?);
            let identity = partition(&mut input)?.unwrap_or(identity).to_owned();
            input.finish()?;
            Ok(Self {
                identity,
                table,
                key,
                value,
            })
        };
        read().map_err(|_| unbased())
    }

    pub(super) fn body(&self) -> Vec<u8> {
        based(&self.identity, &self.table, &self.key, &self.value).0
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn unbased() -> StorageError {
    unreadable("a coded base is not its partition, table, key and fields")
}
