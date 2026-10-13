//! A collaborative field's feed (protocol §3.4): the canonical entries past the seq the replica
//! holds, one answer page a result of its `embedded:pull` subscription.

use sequence::Entry;
use value::Limits;

use crate::{
    codec::Object,
    fields::Fields,
    pull::Capability,
    push::{count, RuntimeWireIdentity},
    sync::Value,
    ConvexArgs, RemoteError, RemoteResult,
};

/// One feed answer: the entries past the seq it was asked from, the seq they reach, and the
/// capability of the newest seq it or the one it was read under reaches, which the replica keeps
/// for its next read.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FeedPage {
    pub entries: Vec<Entry>,
    pub seq: u64,
    pub capability: Capability,
}

impl FeedPage {
    /// The feed of `field` past `after`, under `capability`. An answer holds as many entries as
    /// one Convex array does, and the deployment's meter bounds it below that.
    pub(crate) fn args(
        runtime: &RuntimeWireIdentity,
        field: &str,
        after: u64,
        capability: &Capability,
    ) -> ConvexArgs {
        Object::default()
            .text("kind", "feed")
            .value("runtime", runtime.value())
            .text("field", field)
            .value("after", count(after))
            .value(
                "limit",
                count(u64::try_from(Limits::ARRAY_ITEMS).unwrap_or(u64::MAX)),
            )
            .value("seq", count(capability.seq))
            .text("cap", &capability.cap)
            .request()
    }

    pub(crate) fn decode(value: Value) -> RemoteResult<Self> {
        let mut fields = Fields::exact(value, "feed page", &["entries", "seq", "capability"])?;
        let entries = fields
            .array("entries")?
            .into_iter()
            .map(|entry| match entry {
                Value::Bytes(bytes) => Entry::decode(&bytes).map_err(|refusal| {
                    RemoteError::Protocol(format!("feed page: an entry: {refusal}"))
                }),
                _ => Err(RemoteError::protocol("feed page: an entry is not bytes")),
            })
            .collect::<RemoteResult<_>>()?;
        Ok(Self {
            entries,
            seq: fields.count("seq")?,
            capability: Capability::decode(fields.required("capability")?)?,
        })
    }
}
