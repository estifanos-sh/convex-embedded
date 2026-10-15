//! A collaborative field's snapshot (protocol §3.4): `open` through `embedded:push` pins the head
//! under a hold and answers which of the opener's pending records it holds, each `read` through
//! `embedded:pull` is one answer page of it, and `close` releases the hold once installed.

use crate::{
    codec::Object,
    fields::Fields,
    pull::Capability,
    push::{count, ReplicaId, RuntimeWireIdentity},
    sync::Value,
    ConvexArgs, RemoteError, RemoteResult,
};

/// What `open` answered: the hold, the head's seq and root it pinned, the tops of the version it
/// pinned (a text's order and view tops, which its pages are read from; empty for any other kind),
/// which of the opener's pending records it holds, and the capability of its seq.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Opened {
    pub hold: String,
    pub seq: u64,
    pub root: [u8; 32],
    pub tops: Vec<u8>,
    pub held: Vec<u64>,
    pub capability: Capability,
}

/// One answer page of a held snapshot, and where the next read goes on from.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SnapshotPage {
    pub pages: Vec<Vec<u8>>,
    pub next: u64,
    pub done: bool,
}

/// The requests of one snapshot, each under the capability its caller's page disclosed.
pub(crate) struct Snapshot<'a> {
    pub runtime: &'a RuntimeWireIdentity,
    pub field: &'a str,
}

impl Snapshot<'_> {
    /// `open`, naming every record the replica holds pending in the field: the deployment answers
    /// each its batch placed at or below the pinned seq. It is exact because each pending record's
    /// push went before it on the replica's one session, which runs them in order (f.39).
    pub(crate) fn open(
        &self,
        deployment: &str,
        replica: &ReplicaId,
        pending: &[u64],
        capability: &Capability,
    ) -> ConvexArgs {
        Object::default()
            .text("kind", "open")
            .text("deployment", deployment)
            .text("replicaId", replica.as_str())
            .value("runtime", self.runtime.value())
            .text("field", self.field)
            .value(
                "pending",
                Value::Array(pending.iter().map(|counter| count(*counter)).collect()),
            )
            .value("seq", count(capability.seq))
            .text("cap", &capability.cap)
            .request()
    }

    pub(crate) fn read(&self, hold: &str, after: u64, cap: &str) -> ConvexArgs {
        Object::default()
            .text("kind", "snapshot")
            .value("runtime", self.runtime.value())
            .text("hold", hold)
            .value("after", count(after))
            .text("cap", cap)
            .request()
    }

    pub(crate) fn close(&self, hold: &str, cap: &str) -> ConvexArgs {
        Object::default()
            .text("kind", "close")
            .value("runtime", self.runtime.value())
            .text("hold", hold)
            .text("cap", cap)
            .request()
    }
}

impl Opened {
    pub(crate) fn decode(value: Value) -> RemoteResult<Self> {
        let mut fields = Fields::exact(
            value,
            "opened snapshot",
            &["hold", "seq", "root", "tops", "count", "held", "capability"],
        )?;
        let held = fields.counts("held")?;
        fields.count("count")?;
        Ok(Self {
            hold: fields.string("hold")?,
            seq: fields.count("seq")?,
            root: fields.digest("root")?,
            tops: fields.bytes("tops")?,
            held,
            capability: Capability::decode(fields.required("capability")?)?,
        })
    }
}

impl SnapshotPage {
    pub(crate) fn decode(value: Value) -> RemoteResult<Self> {
        let mut fields = Fields::exact(value, "snapshot page", &["pages", "next", "done"])?;
        let pages = fields
            .array("pages")?
            .into_iter()
            .map(|page| match page {
                Value::Bytes(bytes) => Ok(bytes),
                _ => Err(RemoteError::protocol("snapshot page: a page is not bytes")),
            })
            .collect::<RemoteResult<_>>()?;
        Ok(Self {
            pages,
            next: fields.count("next")?,
            done: fields.boolean("done")?,
        })
    }
}
