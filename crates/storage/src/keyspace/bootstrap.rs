//! The bootstrap table, which outlives every generation: `[bootstrap][key]` → the value's bytes.

use super::Keys;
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
/// docs/spec/storage/durability.md, Marker
pub(crate) const SENT_KEY: &str = "sends";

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
        Unstarted = "unstarted",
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
        Unstarted = "unstarted",
        Started = "started",
        Documents = "documents",
        Complete = "complete",
    }
}

states! {
    /// Whether a candidate's cutover has started.
    FinalizeState {
        Unstarted = "unstarted",
        Started = "started",
    }
}

states! {
    /// Where a candidate's queued-mutation policy stands.
    PolicyState {
        Collection = "collection",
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
pub(crate) fn number(value: i64) -> Number {
    let mut digits = [0; 20];
    let mut buffer = std::fmt::NumBuffer::new();
    let text = value.format_into(&mut buffer).as_bytes();
    let len = text.len().min(digits.len());
    digits[..len].copy_from_slice(&text[..len]);
    Number { digits, len }
}

/// A number's decimal text, held in place: an `i64` spells at most twenty bytes.
pub(crate) struct Number {
    digits: [u8; 20],
    len: usize,
}

impl std::ops::Deref for Number {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        self.digits.get(..self.len).unwrap_or_default()
    }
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

    /// The number a bootstrap key holds as its text, read where the engine keeps it.
    pub(crate) fn bootstrap_number(&mut self, key: &str) -> Result<Option<i64>, StorageError> {
        self.decoded(self.table(Table::Bootstrap).text(key), |bytes| {
            std::str::from_utf8(bytes)
                .ok()
                .and_then(|text| text.parse().ok())
                .ok_or_else(|| unnumbered(key))
        })
    }

    /// [`Self::bootstrap_read`] of a key read every commit and rarely written ([`Keys::kept`]).
    pub(crate) fn bootstrap_kept(&mut self, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        self.kept(self.table(Table::Bootstrap).text(key))
    }

    pub(crate) fn bootstrap_write(&mut self, key: &str, value: &[u8]) {
        let key = self.table(Table::Bootstrap).text(key).into_bytes();
        self.write_with(key, &mut |out| out.extend_from_slice(value));
    }

    /// docs/spec/storage/durability.md, Marker: the sends the store has fenced, each stretch's first
    /// and each room frame, every partition's, which no clear takes back.
    pub(crate) fn sends(&mut self) -> Result<u32, StorageError> {
        let Some(bytes) = self.bootstrap_kept(SENT_KEY)? else {
            return Ok(0);
        };
        std::str::from_utf8(&bytes)
            .ok()
            .and_then(|text| text.parse::<i64>().ok())
            .ok_or_else(|| unnumbered(SENT_KEY))
            .map(|sends| u32::try_from(sends).unwrap_or_default())
    }

    /// docs/spec/storage/durability.md, Marker: one more send fenced, in its commit; the count.
    pub(crate) fn sends_add(&mut self) -> Result<u32, StorageError> {
        let sends = self.sends()?.saturating_add(1);
        self.bootstrap_write(SENT_KEY, &number(i64::from(sends)));
        Ok(sends)
    }

    pub(crate) fn bootstrap_delete(&mut self, key: &str) {
        let key = self.table(Table::Bootstrap).text(key).into_bytes();
        self.delete(key);
    }

    /// Reads the bootstrap table before the whole keyspace: an unbounded seek touches every
    /// segment, and a bootstrapped store answers without one.
    pub(crate) fn layout(&mut self) -> Result<Layout, StorageError> {
        if self.held(self.table(Table::Bootstrap))? {
            return Ok(Layout::Bootstrapped);
        }
        Ok(if self.held(&[][..])? {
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
    // docs/spec/storage/outbox.md, Batch: the log is the outbox's batches.
    manifest.push("log=outbox-batch-synced-through".to_owned());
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

#[cold]
#[optimize(size)]
#[inline(never)]
fn unnumbered(key: &str) -> StorageError {
    StorageError::IncompatibleStore(format!("bootstrap {key} is not an integer"))
}
