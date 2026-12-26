//! docs/spec/storage/outbox.md, Records

#[cfg(feature = "counters")]
use super::file::Taken;
#[cfg(feature = "counters")]
use super::frame::Allocated;
#[cfg(feature = "counters")]
use super::frame::Frame;
#[cfg(feature = "counters")]
use super::frame::id_read;
#[cfg(feature = "counters")]
use super::frame::sealed_read;
#[cfg(feature = "counters")]
use crate::types::Seals;
#[cfg(feature = "counters")]
use value::Value;

/// docs/spec/storage/outbox.md, Frame, Records, Coded
#[cfg(feature = "counters")]
#[derive(Default, Debug)]
pub struct Anatomy {
    pub file: u64,
    pub(crate) frames: u64,
    pub sealing: u64,
    pub(crate) heads: u64,
    pub(crate) kinds: std::collections::BTreeMap<u8, u64>,
    pub calls: u64,
    pub live: u64,
    pub dead: u64,
    pub(crate) parts: std::collections::BTreeMap<&'static str, u64>,
}

/// docs/spec/storage/outbox.md, Live
#[cfg(feature = "counters")]
pub(super) enum Journal {
    Off,
    On(Changed),
}

/// docs/spec/storage/outbox.md, Live, Renames
#[cfg(feature = "counters")]
#[derive(Default)]
pub struct Changed {
    pub calls: std::collections::BTreeSet<String>,
    /// docs/spec/storage/outbox.md, Live, Renames
    pub renamed: Vec<(String, String, String)>,
}

#[cfg(feature = "counters")]
impl Changed {
    pub(super) fn take(&mut self, taken: Taken<'_>) {
        match taken {
            Taken::Call { id, .. } => {
                self.calls.insert(id.to_owned());
            }
            Taken::Settled(frames) => self.calls.extend(Frame::settled(frames).map(str::to_owned)),
            Taken::Bound(identity, pairs) => self.renamed.extend(
                pairs
                    .iter()
                    .map(|(from, to)| (identity.to_owned(), from.clone(), to.clone())),
            ),
            Taken::Based(..)
            | Taken::Store(_)
            | Taken::Batch(_)
            | Taken::Item(_)
            | Taken::Kept(_)
            | Taken::Cut(_) => {}
        }
    }
}

/// docs/spec/storage/outbox.md, Live
#[cfg(feature = "counters")]
pub struct Queued {
    pub id: String,
    pub partition: String,
    pub path: String,
    pub args: Value,
    pub inserts: Vec<(String, String)>,
    pub answered: bool,
    /// docs/spec/runtime/kernel.yaml, Gated
    pub gated: Option<Option<(String, String)>>,
}

#[cfg(feature = "counters")]
impl Anatomy {
    pub(super) fn coded(&mut self, body: &[u8]) -> Result<(), value::Refusal> {
        let mut input = value::Reader::new(body);
        let mut left = body.len();
        let mut took = |parts: &mut std::collections::BTreeMap<&'static str, u64>,
                        part,
                        input: &value::Reader<'_>| {
            let rest = input.rest().len();
            *parts.entry(part).or_default() += (left - rest) as u64;
            left = rest;
        };
        let parts = &mut self.parts;
        id_read(&mut input)?;
        took(parts, "id", &input);
        input.str()?;
        took(parts, "identity", &input);
        input.str()?;
        took(parts, "path", &input);
        Value::skip(&mut input)?;
        took(parts, "args", &input);
        for _ in 0..input.count()? {
            input.str()?;
            input.id()?;
        }
        took(parts, "inserts", &input);
        for _ in 0..input.count()? {
            let kind = input.tag(4)?;
            input.str()?;
            input.id()?;
            took(parts, "image heads", &input);
            if kind == 0 {
                continue;
            }
            input.f64()?;
            if kind == 2 {
                input.id()?;
            }
            took(parts, "image heads", &input);
            Value::skip(&mut input)?;
            took(parts, "image fields", &input);
            if kind >= 2 {
                for _ in 0..input.count()? {
                    input.str()?;
                }
                took(parts, "image heads", &input);
            }
        }
        sealed_read(&mut input)?;
        took(parts, "sealed", &input);
        Allocated::read(&mut input)?;
        took(parts, "allocated", &input);
        Seals::read(&mut input)?;
        took(parts, "seals", &input);
        if input.tag(8)? <= 1 {
            took(parts, "outcome", &input);
            input.array::<16>()?;
            took(parts, "claim root", &input);
            input.array::<16>()?;
            took(parts, "claim writer", &input);
            input.option(&mut |input| input.array::<32>())?;
            took(parts, "claim key", &input);
            input.u64()?;
            input.i64()?;
            input.i64()?;
            took(parts, "claim counts", &input);
            input.i64()?;
            took(parts, "claim time", &input);
        }
        took(parts, "outcome", &input);
        Ok(())
    }
}
