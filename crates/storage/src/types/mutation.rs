use std::collections::BTreeMap;

use super::doc::RowChange;

/// A queued push.
#[derive(Debug, Clone, PartialEq)]
pub struct QueuedPush {
    pub push: super::push::Push,
    /// docs/spec/fields/log.yaml, Reads: the rows its run read, none for a push queued by a store
    /// that kept no read set.
    pub reads: Vec<(String, String)>,
    /// docs/spec/fields/log.yaml, Prepared: each held field of those rows, as (table, row, name),
    /// that holds a record of this device no fold folded.
    pub unfolded: Vec<(String, String, String)>,
    /// docs/spec/sync/peers.yaml, Ranked: the room frames built in its commit.
    pub frames: Vec<crate::room::Pushed>,
    /// docs/spec/sync/peers.yaml, Departed: the envelopes its run sealed again to a moved row's
    /// new audience.
    pub swaps: Vec<Swap>,
}

/// docs/spec/sync/peers.yaml, Departed: a sealed field of a row a record moved to another audience,
/// sealed again by the mover's device to the destination's newest generation: the row's table and
/// its id in the store, the field, the digest under `Domain::VALUE` of the envelope it held as the
/// run met it, and the envelope that replaces it, which the deployment swaps in after the handler's
/// replay only while the row still holds the envelope that digest names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Swap {
    pub table: String,
    pub row: String,
    pub field: String,
    pub digest: [u8; 32],
    pub envelope: Vec<u8>,
}

/// docs/spec/sync/peers.yaml, Effects: what a record's run wrote, by row. Each image holds the
/// plain fields its row's writes set, every field of an inserted or replaced row; `unset` names, by
/// image, the fields they unset, a replace's those the row held before; a deleted row is its
/// delete. Never the rest of the row its after-image holds.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Writes {
    pub images: Vec<super::push::Image>,
    pub unset: Vec<super::push::Unset>,
}

impl Writes {
    #[must_use]
    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut out = value::Writer::new();
        out.list(&self.images, &mut |out, image| image.encode(out));
        out.list(&self.unset, &mut |out, unset| unset.encode(out));
        out.finish()
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, value::Refusal> {
        let mut input = value::Reader::new(bytes);
        let written = Self {
            images: input.list(&mut |input| super::push::Image::decode(input))?,
            unset: input.list(&mut |input| super::push::Unset::decode(input))?,
        };
        input.finish()?;
        Ok(written)
    }

    /// What the run wrote of each row, by table and id: the image of the fields it set and the
    /// fields it unset, none of a row it deleted; one pass, for `unset` follows its images' order.
    #[must_use]
    pub(crate) fn rows(&self) -> BTreeMap<(&str, &str), (&value::Object, &[String])> {
        let mut unset = self.unset.iter().peekable();
        self.images
            .iter()
            .enumerate()
            .filter_map(|(at, image)| {
                let fields = unset
                    .next_if(|unset| usize::try_from(unset.image) == Ok(at))
                    .map_or(&[][..], |unset| unset.fields.as_slice());
                match image {
                    super::push::Image::Value {
                        table,
                        row_id,
                        value: value::Value::Object(set),
                        ..
                    } => Some(((table.as_str(), row_id.as_str()), (set, fields))),
                    _ => None,
                }
            })
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CommitSource {
    Local,
    Remote,
    Device,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CommitChanges {
    Include,
    Omit,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CommitPush {
    pub(crate) mutation_id: String,
    pub(crate) record: super::push::Push,
    pub(crate) now_ms: i64,
    /// The worker whose page made the call, when it crossed to the leader from a follower's.
    pub(crate) author: Option<String>,
    /// Resolve markers only in each after-image's value, preserving the logical replay record.
    pub after_images_commit_ts: bool,
    /// docs/spec/fields/base.yaml, Device
    pub(crate) handed: Option<u64>,
    pub(crate) declared: Vec<(String, String)>,
    /// The record's frame while a session is open, which the queuing commit completes with the
    /// record's counter and rows (docs/spec/sync/peers.yaml, Effects).
    pub(crate) framed: Option<Box<Framed>>,
    /// docs/spec/fields/log.yaml, Reads: the rows of tables holding held fields its run read and
    /// did not insert, by table and the row's id in the store.
    pub(crate) reads: Vec<(String, String)>,
    /// What its run wrote, which the store keeps beside the push until it settles.
    pub(crate) written: Writes,
    /// docs/spec/sync/peers.yaml, Departed
    pub(crate) swaps: Vec<Swap>,
}

/// A record's frame, and what each row its images write held before the run of the fields it
/// set, by image: none for a row it inserts or deletes.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Framed {
    pub(crate) frame: super::push::Frame,
    pub(crate) before: Vec<Option<value::Object>>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CommitMutation {
    None,
    Terminal {
        owner: String,
        mutation_id: String,
        result: value::Value,
    },
}

/// Exact private metadata attached to a commit.
#[derive(Debug, Clone, PartialEq)]
pub struct CommitOptions {
    pub(crate) source: CommitSource,
    pub(crate) mutation: CommitMutation,
    pub push: Option<CommitPush>,
    pub(crate) changes: CommitChanges,
    /// Request transaction-local allocation and substitution of `db.vars.commitTs`.
    /// The floor is store-global rather than identity or generation scoped.
    pub commit_ts: bool,
    /// Resolve the terminal or existing result's pending commit timestamps.
    pub mutation_result_commit_ts: bool,
}

impl Default for CommitOptions {
    fn default() -> Self {
        Self {
            source: CommitSource::Local,
            mutation: CommitMutation::None,
            push: None,
            changes: CommitChanges::Include,
            commit_ts: false,
            mutation_result_commit_ts: false,
        }
    }
}

impl CommitOptions {
    #[must_use]
    pub(crate) fn is_local(&self) -> bool {
        self.source == CommitSource::Local
    }

    #[must_use]
    pub(crate) fn is_device(&self) -> bool {
        self.source == CommitSource::Device
    }

    #[must_use]
    pub(crate) fn includes_changes(&self) -> bool {
        self.changes == CommitChanges::Include
    }
}

/// Metadata returned after a batch commits.
#[derive(Debug, Clone, PartialEq)]
pub struct CommitResult {
    pub commit_seq: i64,
    /// Allocated only for a transaction which requested `commit_ts`.
    pub commit_ts: Option<i64>,
    pub changed_tables: Vec<String>,
    /// Every row the batch wrote or deleted.
    pub rows: Vec<super::doc::RowKey>,
    pub changes: Vec<RowChange>,
    /// The engine's maintenance machine's answer to this commit: the budget in frames of one
    /// step the host runs next, or 0 for none. The commit already paid
    /// its own share of fold and merge work.
    pub maintenance: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MutationRecord {
    pub error: Option<String>,
    pub mutation_id: String,
    pub result: Option<value::Value>,
    pub status: MutationStatus,
}

/// Durable mutation lifecycle status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MutationStatus {
    Committed,
    Failed,
    /// The deployment's own mutation, taken by the session of the core that wrote the receipt:
    /// only that session could send it again under its request id, so a replay it did not answer
    /// is indeterminate.
    Sent,
}

impl MutationStatus {
    /// The status as the store keeps it, one byte.
    #[must_use]
    pub(crate) const fn ordinal(self) -> i64 {
        match self {
            Self::Committed => 0,
            Self::Failed => 1,
            Self::Sent => 2,
        }
    }

    #[must_use]
    pub(crate) const fn decode(ordinal: i64) -> Option<Self> {
        match ordinal {
            0 => Some(Self::Committed),
            1 => Some(Self::Failed),
            2 => Some(Self::Sent),
            _ => None,
        }
    }
}

/// A SHA-256 digest, as a record names it.
pub type Digest = value::Digest;
