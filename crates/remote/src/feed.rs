//! A collaborative field's feed (docs/spec/fields/feeds.yaml, Feed), one answer page a result of its
//! `embedded:pull` subscription.

use std::collections::BTreeMap;

use sequence::{Entry, Own};
use value::Limits;

use crate::{
    codec::Object,
    fields::Fields,
    pull::Capability,
    push::{count, RuntimeWireIdentity},
    sync::Value,
    ConvexArgs, RemoteError, RemoteResult,
};

/// One feed answer: the entries past the seq it was asked from, each Head entry's record as the
/// deployment wrote it (by seq, under the record's Head writer), the seq they reach, and the
/// capability of the newest seq it or the one it was read under reaches, which the replica keeps
/// for its next read, and the oldest seq the field keeps but for pins, which a replica whose pin
/// stands below raises it past.
#[derive(Debug, Clone)]
pub(crate) struct FeedPage {
    pub entries: Vec<Entry>,
    pub heads: BTreeMap<u64, Own>,
    pub seq: u64,
    pub capability: Capability,
    pub kept: u64,
    /// The lineage pairs the entries introduce (docs/spec/storage/ids.md, Named).
    pub named: Vec<storage::RemoteIdMapping>,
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
        let mut fields = Fields::exact(
            value,
            "feed page",
            &["entries", "heads", "seq", "capability", "kept", "named"],
        )?;
        let entries: Vec<Entry> = fields
            .array("entries")?
            .into_iter()
            .map(|entry| match entry {
                Value::Bytes(bytes) => Entry::decode(&bytes).map_err(|refusal| {
                    RemoteError::Protocol(format!("feed page: an entry: {refusal}"))
                }),
                _ => Err(RemoteError::protocol("feed page: an entry is not bytes")),
            })
            .collect::<RemoteResult<_>>()?;
        let mut heads = BTreeMap::new();
        for head in fields.array("heads")? {
            let mut head = Fields::exact(head, "feed head", &["seq", "own"])?;
            let seq = head.count("seq")?;
            let Value::Bytes(bytes) = head.required("own")? else {
                return Err(RemoteError::protocol("feed head: its record is not bytes"));
            };
            let of = entries
                .binary_search_by_key(&seq, |entry| entry.seq)
                .ok()
                .and_then(|at| entries[at].head_of)
                .ok_or_else(|| RemoteError::protocol("feed head: no Head entry at its seq"))?;
            let own = Own::head(of.0, of.1, &bytes).map_err(|refusal| {
                RemoteError::Protocol(format!("feed head: its record: {refusal}"))
            })?;
            heads.insert(seq, own);
        }
        Ok(Self {
            entries,
            heads,
            seq: fields.count("seq")?,
            capability: Capability::decode(fields.required("capability")?)?,
            kept: fields.count("kept")?,
            named: crate::pull::named(fields.array("named")?)?,
        })
    }
}
