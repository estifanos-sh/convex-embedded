//! The bootstrap table, which outlives every generation: `[bootstrap][key]` → the value's bytes.

use std::ops::Bound;

use super::table::Table;
use super::Keys;
use crate::error::StorageError;

pub(crate) const ACTIVE_GENERATION_KEY: &str = "active_generation";
pub(crate) const NEXT_GENERATION_KEY: &str = "next_generation";
pub(crate) const ACTIVE_CONTRACT_KEY: &str = "active_contract";
pub(crate) const ACTIVE_SETUP_HASH_KEY: &str = "active_setup_hash";
pub(crate) const CANDIDATE_GENERATION_KEY: &str = "candidate_generation";
pub(crate) const CANDIDATE_SOURCE_KEY: &str = "candidate_source";
pub(crate) const CANDIDATE_CONTRACT_KEY: &str = "candidate_contract";
pub(crate) const CANDIDATE_SETUP_HASH_KEY: &str = "candidate_setup_hash";
pub(crate) const CANDIDATE_COPY_STATE_KEY: &str = "candidate_copy_state";
pub(crate) const CANDIDATE_MATERIALIZE_STATE_KEY: &str = "candidate_materialize_state";
pub(crate) const CANDIDATE_SETUP_STATE_KEY: &str = "candidate_setup_state";
pub(crate) const CANDIDATE_FINALIZE_STATE_KEY: &str = "candidate_finalize_state";
pub(crate) const CANDIDATE_COPY_CURSOR_KEY: &str = "candidate_copy_cursor";
pub(crate) const CANDIDATE_MATERIALIZE_CURSOR_KEY: &str = "candidate_materialize_cursor";
pub(crate) const CANDIDATE_QUEUE_POLICY_STATE_KEY: &str = "candidate_queue_policy_state";
pub(crate) const CANDIDATE_QUEUE_POLICY_CURSOR_KEY: &str = "candidate_queue_policy_cursor";
pub(crate) const CANDIDATE_DELETE_STATE_KEY: &str = "candidate_delete_state";
pub(crate) const DELETED_GENERATIONS_KEY: &str = "deleted_generations";
pub(crate) const PAYLOAD_CLEANUP_GENERATION_KEY: &str = "payload_cleanup_generation";
pub(crate) const PAYLOAD_CLEANUP_STATE_KEY: &str = "payload_cleanup_state";
pub(crate) const PAYLOAD_CLEANUP_CURSOR_KEY: &str = "payload_cleanup_cursor";
pub(crate) const COMMIT_TS_FLOOR_KEY: &str = "commit_ts_floor_ns";
pub(crate) const LEADER_FENCE_KEY: &str = "leader_fence";
pub(crate) const CREATION_TIME_FLOOR_PREFIX: &str = "creation_time_floor_ms:";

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
        self.read(self.table(Table::Bootstrap).text(key).as_bytes())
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
        let prefix = self.table(Table::Bootstrap);
        let mut held = false;
        self.range(&prefix, None, lsm::Order::Asc, 1, &mut |_, _| {
            held = true;
            Ok(false)
        })?;
        if held {
            return Ok(Layout::Bootstrapped);
        }
        let mut any = false;
        self.visit(
            Bound::Unbounded,
            Bound::Unbounded,
            lsm::Order::Asc,
            1,
            &mut |_, _| {
                any = true;
            },
        )?;
        Ok(if any { Layout::Foreign } else { Layout::Empty })
    }
}

/// What the bootstrap and origin tables hold, as the store contract digests them.
pub(crate) fn manifest() -> Vec<String> {
    let mut manifest = Table::layout(&[Table::Bootstrap, Table::Origin, Table::OriginPayload]);
    manifest.extend(
        [
            "active_generation=published-pointer",
            "next_generation=monotonic-allocation",
            "active_contract=published-semantic-contract",
            "active_setup_hash=published-setup-plan-identity",
            "candidate_generation=unpublished-pointer",
            "candidate_source=active-generation-at-creation",
            "candidate_contract=target-semantic-contract",
            "candidate_setup_hash=target-setup-identity",
            "candidate_copy_state=origin-copy-phase",
            "candidate_materialize_state=materialization-phase",
            "candidate_setup_state=application-setup-phase",
            "candidate_finalize_state=physical-finalize-phase",
            "candidate_copy_cursor=origin-copy-cursor",
            "candidate_materialize_cursor=origin-materialize-cursor",
            "candidate_queue_policy_state=queue-policy-phase",
            "candidate_queue_policy_cursor=queue-policy-cursor",
            "deleted_generations=deferred-cleanup-set",
            "commit_ts_floor_ns=store-global-timestamp-floor",
            "leader_fence=browser-coordinator-monotonic-fence",
        ]
        .map(|line| format!("bootstrap:{line}")),
    );
    manifest
}
