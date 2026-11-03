//! A collaborative field's snapshot (docs/spec/fields/feeds.yaml, Snapshot), whose `open` also
//! answers which of the opener's pending records the pinned version holds.

use crate::{
    codec::Object,
    fields::{Fields, Mark},
    pull::Capability,
    push::{count, epoch, ReplicaId, RuntimeWireIdentity},
    sync::{ConvexError, FunctionResult, Value},
    ConvexArgs, RemoteError, RemoteResult,
};

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Opened {
    pub hold: Option<String>,
    pub seq: u64,
    /// The mark of `seq` (docs/spec/sync/drift.yaml, Marked).
    pub mark: Option<Mark>,
    pub root: [u8; 32],
    pub tops: Vec<u8>,
    pub held: Vec<u64>,
    pub capability: Capability,
    /// docs/spec/fields/pins.yaml, Opened
    pub pinned: Option<u64>,
}

/// One answer page of a held snapshot, and where the next read goes on from.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SnapshotPage {
    pub pages: Vec<Vec<u8>>,
    pub next: Vec<u8>,
    pub done: bool,
}

/// The requests of snapshots, each naming several fields, each field under the capability its
/// caller's page disclosed; the deployment answers them in order, as many as it holds room for.
pub(crate) struct Snapshot<'a> {
    pub runtime: &'a RuntimeWireIdentity,
    pub epoch: &'a storage::Epoch,
}

impl Snapshot<'_> {
    /// One field of an `open`, naming every record the replica holds pending in it: the
    /// deployment answers each its batch placed at or below the pinned seq. It is exact because
    /// each pending record's push went before it on the replica's one session, which runs them in
    /// order.
    /// docs/spec/fields/pins.yaml, Opened: `pin` asks the field's first pin at the version opened.
    pub(crate) fn opens(field: &str, pending: &[u64], capability: &Capability, pin: bool) -> Value {
        let open = Object::default()
            .text("field", field)
            .value("pending", Self::runs(pending))
            .value("seq", count(capability.seq))
            .text("cap", &capability.cap);
        if pin {
            open.value("pin", Value::Boolean(true))
        } else {
            open
        }
        .finish()
    }

    pub(crate) fn open(
        &self,
        deployment: &str,
        replica: &ReplicaId,
        fields: Vec<Value>,
    ) -> ConvexArgs {
        Object::default()
            .text("kind", "open")
            .text("deployment", deployment)
            .value("epoch", epoch(self.epoch))
            .text("replicaId", replica.as_str())
            .value("runtime", self.runtime.value())
            .value("fields", Value::Array(fields))
            .request()
    }

    /// `pending`, ascending, as its runs of consecutive counters, so the request grows with the
    /// runs and not the records.
    fn runs(pending: &[u64]) -> Value {
        let mut runs = Vec::new();
        let mut at = 0;
        while let Some(&low) = pending.get(at) {
            let mut high = low;
            at += 1;
            while let Some(&next) = pending
                .get(at)
                .filter(|&&next| next <= high.saturating_add(1))
            {
                high = high.max(next);
                at += 1;
            }
            runs.push(
                Object::default()
                    .value("low", count(low))
                    .value("high", count(high))
                    .finish(),
            );
        }
        Value::Array(runs)
    }

    pub(crate) fn reads(hold: &str, after: &[u8], cap: &str) -> Value {
        Object::default()
            .text("hold", hold)
            .value("after", Value::Bytes(after.to_vec()))
            .text("cap", cap)
            .finish()
    }

    pub(crate) fn read(&self, reads: Vec<Value>) -> ConvexArgs {
        Object::default()
            .text("kind", "snapshot")
            .value("runtime", self.runtime.value())
            .value("reads", Value::Array(reads))
            .request()
    }

    pub(crate) fn closes(hold: &str, cap: &str) -> Value {
        Object::default()
            .text("hold", hold)
            .text("cap", cap)
            .finish()
    }

    pub(crate) fn close(&self, holds: Vec<Value>) -> ConvexArgs {
        Object::default()
            .text("kind", "close")
            .value("epoch", epoch(self.epoch))
            .value("runtime", self.runtime.value())
            .value("holds", Value::Array(holds))
            .request()
    }

    /// Each field's answer to a request, in the order the request named them, under `key`: its
    /// value, or what the deployment threw for it alone. Fields past the last answered were not
    /// reached.
    pub(crate) fn answers(value: Value, key: &'static str) -> RemoteResult<Vec<FunctionResult>> {
        let mut fields = Fields::exact(value, "snapshot answers", &[key])?;
        fields
            .array(key)?
            .into_iter()
            .map(|answer| {
                let refused = match &answer {
                    Value::Object(map) if map.contains_key("refused") => answer,
                    _ => return Ok(FunctionResult::Value(answer)),
                };
                let refused = Fields::exact(refused, "snapshot refusal", &["refused"])?
                    .required("refused")?;
                let mut refused = Fields::exact(refused, "snapshot refusal", &["message", "data"])?;
                Ok(FunctionResult::ConvexError(ConvexError {
                    message: refused.string("message")?,
                    data: refused.required("data")?,
                }))
            })
            .collect()
    }
}

impl Opened {
    /// The answer to an `open` that named `pending`, ascending: `held` is those of them the
    /// answer's runs hold; the snapshot's first answer page, which the open read; and the lineage
    /// pairs the snapshot's value names (docs/spec/storage/ids.md, Named).
    pub(crate) fn decode(
        value: Value,
        pending: &[u64],
    ) -> RemoteResult<(Self, Value, Vec<storage::RemoteIdMapping>)> {
        let mut fields = Fields::exact(
            value,
            "opened snapshot",
            &[
                "hold",
                "seq",
                "mark",
                "root",
                "tops",
                "held",
                "capability",
                "page",
                "named",
                "pinned",
            ],
        )?;
        let page = fields.required("page")?;
        let runs = Self::runs(fields.array("held")?)?;
        let mut run = runs.iter().peekable();
        let held = pending
            .iter()
            .copied()
            .filter(|&counter| {
                while run.next_if(|&&(_, high)| high < counter).is_some() {}
                run.peek().is_some_and(|&&(low, _)| low <= counter)
            })
            .collect();
        let opened = Self {
            hold: fields.present_string("hold")?,
            seq: fields.count("seq")?,
            mark: fields.mark("mark")?,
            root: fields.digest("root")?,
            tops: fields.bytes("tops")?,
            held,
            capability: Capability::decode(fields.required("capability")?)?,
            pinned: fields.optional_count("pinned")?,
        };
        let named = crate::pull::named(fields.array("named")?)?;
        Ok((opened, page, named))
    }

    /// Runs of counters, each `{ low, high }`, ascending and disjoint.
    fn runs(values: Vec<Value>) -> RemoteResult<Vec<(u64, u64)>> {
        let mut runs: Vec<(u64, u64)> = Vec::with_capacity(values.len());
        for value in values {
            let mut run = Fields::exact(value, "held run", &["low", "high"])?;
            let (low, high) = (run.count("low")?, run.count("high")?);
            if high < low || runs.last().is_some_and(|&(_, last)| low <= last) {
                return Err(run.invalid("low", "runs ascending and disjoint"));
            }
            runs.push((low, high));
        }
        Ok(runs)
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
            next: fields.bytes("next")?,
            done: fields.boolean("done")?,
        })
    }
}
