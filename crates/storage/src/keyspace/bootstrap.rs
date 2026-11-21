//! The bootstrap table, which outlives every generation: `[bootstrap][key]` → the value's bytes.

use super::Keys;
use super::key::Key;
use super::record::Record;
use super::table::Table;
use crate::error::StorageError;

pub(crate) const ACTIVE_GENERATION_KEY: &str = "active_generation";
pub(crate) const NEXT_GENERATION_KEY: &str = "next_generation";
pub(crate) const ACTIVE_CONTRACT_KEY: &str = "active_contract";
pub(crate) const CANDIDATE_GENERATION_KEY: &str = "candidate_generation";
pub(crate) const CANDIDATE_SOURCE_KEY: &str = "candidate_source";
pub(crate) const CANDIDATE_CONTRACT_KEY: &str = "candidate_contract";
pub(crate) const CANDIDATE_COPY_STATE_KEY: &str = "candidate_copy_state";
pub(crate) const CANDIDATE_MATERIALIZE_STATE_KEY: &str = "candidate_materialize_state";
pub(crate) const CANDIDATE_FINALIZE_STATE_KEY: &str = "candidate_finalize_state";
pub(crate) const CANDIDATE_COPY_CURSOR_KEY: &str = "candidate_copy_cursor";
pub(crate) const CANDIDATE_MATERIALIZE_CURSOR_KEY: &str = "candidate_materialize_cursor";
pub(crate) const CANDIDATE_CHECK_CURSOR_KEY: &str = "candidate_check_cursor";
pub(crate) const CANDIDATE_QUEUE_POLICY_STATE_KEY: &str = "candidate_queue_policy_state";
pub(crate) const CANDIDATE_QUEUE_POLICY_CURSOR_KEY: &str = "candidate_queue_policy_cursor";
pub(crate) const CANDIDATE_DELETE_STATE_KEY: &str = "candidate_delete_state";
pub(crate) const DELETED_GENERATIONS_KEY: &str = "deleted_generations";
pub(crate) const COMMIT_TS_FLOOR_KEY: &str = "commit_ts_floor_ns";
pub(crate) const LEADER_FENCE_KEY: &str = "leader_fence";
pub(crate) const DEPLOYMENT_KEY: &str = "deployment";
pub(crate) const EPOCH_KEY: &str = "epoch";
pub(crate) const OUTBOX_KEY: &str = "outbox";
/// docs/spec/storage/outbox.md, Left: the position recorded for a file of calls an open left.
pub(crate) const OUTBOX_LEFT_KEY: &str = "outbox_left";

/// docs/spec/storage/outbox.md, Stale: the key that holds that `identity`'s partition was carried.
pub(crate) fn carried_key(identity: &str) -> String {
    format!("carried:{identity}")
}

/// Declares the plain-text states one bootstrap key holds: each is written and compared only as
/// its enum's text, and `ALL` names every variant, so the layout samples (`store::records`) write
/// each one a store can hold.
macro_rules! states {
    ($(#[$doc:meta])* $name:ident { $($variant:ident = $text:literal),+ $(,)? }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(crate) enum $name {
            $($variant),+
        }

        impl $name {
            pub(crate) const ALL: &'static [Self] = &[$(Self::$variant),+];

            pub(crate) const fn text(self) -> &'static str {
                match self {
                    $(Self::$variant => $text),+
                }
            }

            pub(crate) const fn bytes(self) -> &'static [u8] {
                self.text().as_bytes()
            }

            pub(crate) fn decode(bytes: &[u8]) -> Option<Self> {
                Self::ALL.iter().copied().find(|state| state.bytes() == bytes)
            }
        }
    };
}

states! {
    /// Where a candidate's copy stands: its replicas, the tables it carries, the holds on the
    /// files they name, then its origin records.
    CopyState {
        Pending = "pending",
        Replicas = "replicas",
        Tables = "tables",
        Holds = "holds",
        Origins = "origins",
        Complete = "complete",
    }
}

states! {
    /// Where a candidate's materialization stands: its origin records, then its documents.
    MaterializeState {
        Pending = "pending",
        Running = "running",
        Documents = "documents",
        Complete = "complete",
    }
}

states! {
    /// Whether a candidate's cutover has started.
    FinalizeState {
        Pending = "pending",
        Running = "running",
    }
}

states! {
    /// Where a candidate's queued-mutation policy stands.
    PolicyState {
        Collecting = "collecting",
        Associate = "associate",
        Apply = "apply",
        Cleanup = "cleanup",
        Complete = "complete",
    }
}

states! {
    /// Whether a stale candidate's deletion was authorized.
    DeleteState {
        Authorized = "authorized",
    }
}

/// A bootstrap number (a generation, the leader fence, a timestamp floor), as its decimal text.
pub(crate) fn number(value: i64) -> Vec<u8> {
    value.to_string().into_bytes()
}

/// The generations a store deleted: their count, then each.
pub(crate) fn generations(generations: &[i64]) -> Vec<u8> {
    let count = i64::try_from(generations.len()).unwrap_or(i64::MAX);
    generations
        .iter()
        .fold(Record::default().int(count), |record, generation| {
            record.int(*generation)
        })
        .into_bytes()
}

/// docs/spec/storage/outbox.md, Stale.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Synced {
    pub(crate) epoch: u64,
    pub(crate) end: u64,
}

impl Synced {
    pub(crate) fn encode(self) -> Vec<u8> {
        let mut out = self.epoch.to_be_bytes().to_vec();
        out.extend_from_slice(&self.end.to_be_bytes());
        out
    }

    pub(crate) fn decode(bytes: &[u8]) -> Option<Self> {
        let (epoch, end) = bytes.split_first_chunk::<8>()?;
        Some(Self {
            epoch: u64::from_be_bytes(*epoch),
            end: u64::from_be_bytes(<[u8; 8]>::try_from(end).ok()?),
        })
    }
}

/// What a store's keyspace holds before it is opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Layout {
    Empty,
    Bootstrapped,
    /// Keys, but no bootstrap record: not a store this layout wrote.
    Foreign,
}

impl Keys<'_> {
    pub(crate) fn bootstrap_read(&mut self, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        self.read(self.table(Table::Bootstrap).text(key))
    }

    pub(crate) fn bootstrap_write(&mut self, key: &str, value: &[u8]) {
        let key = self.table(Table::Bootstrap).text(key).into_bytes();
        self.write(key, value.to_vec());
    }

    pub(crate) fn bootstrap_delete(&mut self, key: &str) {
        let key = self.table(Table::Bootstrap).text(key).into_bytes();
        self.delete(key);
    }

    /// Reads the bootstrap table before the whole keyspace: an unbounded seek touches every
    /// segment, and a bootstrapped store answers without one.
    pub(crate) fn layout(&mut self) -> Result<Layout, StorageError> {
        if self.held(&self.table(Table::Bootstrap))? {
            return Ok(Layout::Bootstrapped);
        }
        Ok(if self.held(&Key::default())? {
            Layout::Foreign
        } else {
            Layout::Empty
        })
    }
}

/// What the bootstrap and origin tables hold, as the store contract digests them.
pub(crate) fn manifest() -> Vec<String> {
    let mut manifest = Table::layout(&Table::FROZEN);
    manifest.push(format!(
        "file_arenas=blob.0,blob.1;record=xxh64lo32-le+payload;chunk={}",
        crate::arena::CHUNK
    ));
    manifest.push("log=frame-synced-through".to_owned());
    manifest.extend(
        [
            "active_generation=published-pointer",
            "next_generation=monotonic-allocation",
            "active_contract=published-semantic-contract",
            "candidate_generation=unpublished-pointer",
            "candidate_source=active-generation-at-creation",
            "candidate_contract=target-semantic-contract",
            "candidate_copy_state=origin-copy-phase",
            "candidate_materialize_state=materialization-phase",
            "candidate_finalize_state=physical-finalize-phase",
            "candidate_copy_cursor=origin-copy-cursor",
            "candidate_materialize_cursor=origin-materialize-cursor",
            "candidate_queue_policy_state=queue-policy-phase",
            "candidate_queue_policy_cursor=queue-policy-cursor",
            "deleted_generations=deferred-cleanup-set",
            "commit_ts_floor_ns=store-global-timestamp-floor",
            "leader_fence=browser-coordinator-monotonic-fence",
            "deployment=deployment-metadata-value",
            "next_content=monotonic-content-id",
            "arenas=active-arena,live-bytes",
            "outbox=synced-epoch,synced-end",
        ]
        .map(|line| format!("bootstrap:{line}")),
    );
    manifest
}
