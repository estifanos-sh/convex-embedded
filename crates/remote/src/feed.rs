//! A feed over a set of collaborative fields (docs/spec/fields/feeds.yaml, Feed), each field's
//! answer page a slot of its `embedded:pull` subscription's result.

use std::collections::BTreeMap;

use sequence::{Entry, Own};

use crate::{
    codec::Object,
    fields::{Fields, Mark},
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
    /// The mark of `seq` (docs/spec/sync/drift.yaml, Marked).
    pub mark: Option<Mark>,
    pub capability: Capability,
    pub kept: u64,
    /// The lineage pairs the entries introduce (docs/spec/storage/ids.md, Named).
    pub named: Vec<storage::RemoteIdMapping>,
}

impl FeedPage {
    pub(crate) fn field(
        field: &str,
        after: u64,
        mark: Option<&Mark>,
        capability: &Capability,
    ) -> Value {
        let named = Object::default()
            .text("field", field)
            .value("after", count(after));
        match mark {
            Some(mark) => named.value("mark", Value::Bytes(mark.to_vec())),
            None => named,
        }
        .value("seq", count(capability.seq))
        .text("cap", &capability.cap)
        .finish()
    }

    /// The feed of `fields`: as many entries of each as one Convex array holds, the deployment's
    /// meter bounding it below that.
    pub(crate) fn args(runtime: &RuntimeWireIdentity, fields: Vec<Value>) -> ConvexArgs {
        Object::default()
            .text("kind", "feed")
            .value("runtime", runtime.value())
            .value("fields", Value::Array(fields))
            .request()
    }

    pub(crate) fn decode(value: Value) -> RemoteResult<Self> {
        let mut fields = Fields::exact(
            value,
            "feed page",
            &[
                "entries",
                "heads",
                "seq",
                "mark",
                "capability",
                "kept",
                "named",
            ],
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
            mark: fields.mark("mark")?,
            capability: Capability::decode(fields.required("capability")?)?,
            kept: fields.count("kept")?,
            named: crate::pull::named(fields.array("named")?)?,
        })
    }
}
