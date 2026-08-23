#[path = "oplog/change_store.rs"]
mod change_store;
#[path = "oplog/loro_dag.rs"]
pub(crate) mod loro_dag;
#[path = "oplog/pending_changes.rs"]
mod pending_changes;

use std::sync::Arc;

use loro_common::{HasCounterSpan, HasIdSpan, IdSpan};
use rle::{HasLength, Sliceable};

use self::{change_store::ChangeStoreRollback, pending_changes::PendingChangesRollback};
pub(crate) use self::{
    change_store::{BlockChangeRef, ChangeStore},
    loro_dag::{AppDag, AppDagNode},
};
use crate::{
    LoroError,
    arena::{SharedArena, SharedArenaRollback},
    change::Change,
    configure::Configure,
    sync::AtomicUsize,
    version::{ImVersionVector, VersionVector},
};

pub(crate) struct OpLog {
    pub(crate) dag: AppDag,
    pub(crate) arena: SharedArena,
    visible_op_count: Arc<AtomicUsize>,
    change_store: ChangeStore,
    pub(crate) pending_changes: pending_changes::PendingChanges,
    pub(crate) batch_importing: bool,
    pub(crate) configure: Configure,
    pub(crate) uncommitted_change: Option<Change>,
    pub(crate) import_rollback: Option<ImportRollback>,
}

pub(crate) struct ImportRollback {
    pub(crate) old_vv: VersionVector,
    pub(crate) arena: SharedArenaRollback,
    pub(crate) change_store: ChangeStoreRollback,
    pub(crate) pending: PendingChangesRollback,
}

impl std::fmt::Debug for OpLog {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("OpLog")
            .field("dag", &self.dag)
            .field("pending_changes", &self.pending_changes)
            .finish()
    }
}

impl OpLog {
    pub(crate) fn new(visible_op_count: Arc<AtomicUsize>) -> Self {
        let arena = SharedArena::new();
        let configure = Configure::default();
        let change_store = ChangeStore::new_mem(&arena, configure.merge_interval_in_s.clone());
        Self {
            dag: AppDag::new(change_store.clone()),
            arena,
            visible_op_count,
            change_store,
            pending_changes: pending_changes::PendingChanges::default(),
            batch_importing: false,
            configure,
            uncommitted_change: None,
            import_rollback: None,
        }
    }

    pub(crate) fn begin_import_rollback(&mut self) {
        debug_assert!(self.import_rollback.is_none());
        let old_vv = self.vv().clone();
        self.dag.begin_import_rollback();
        self.import_rollback = Some(ImportRollback {
            arena: self.arena.checkpoint_for_rollback(),
            change_store: ChangeStoreRollback::new(old_vv.clone()),
            old_vv,
            pending: PendingChangesRollback::default(),
        });
    }

    pub(crate) fn commit_import_rollback(&mut self) {
        self.dag.commit_import_rollback();
        self.import_rollback = None;
    }

    pub(crate) fn rollback_import(&mut self) {
        let Some(rollback) = self.import_rollback.take() else {
            return;
        };

        self.change_store.rollback_import(rollback.change_store);
        self.dag.rollback_import();
        rollback.pending.rollback(&mut self.pending_changes);
        self.arena.rollback(rollback.arena);
        self.refresh_visible_op_count();
    }

    pub(crate) fn insert_new_change(&mut self, change: Change, from_local: bool) {
        let rollback_old_vv = self
            .import_rollback
            .as_ref()
            .and_then(|rollback| (!rollback.old_vv.is_empty()).then_some(&rollback.old_vv));
        self.dag
            .handle_new_change(&change, from_local, rollback_old_vv);
        self.register_container_and_parent_link(&change);
        if let Some(rollback) = self.import_rollback.as_mut() {
            self.change_store.insert_change_with_rollback(
                change,
                true,
                from_local,
                &mut rollback.change_store,
            );
        } else {
            self.change_store.insert_change(change, true, from_local);
        }
        self.refresh_visible_op_count();
    }

    pub(crate) fn trim_the_known_part_of_change(&self, change: Change) -> Option<Change> {
        let Some(&end) = self.dag.vv().get(&change.id.peer) else {
            return Some(change);
        };
        if change.id.counter >= end {
            return Some(change);
        }
        if change.ctr_end() <= end {
            return None;
        }

        let offset = (end - change.id.counter) as usize;
        Some(change.slice(offset, change.atom_len()))
    }

    pub(crate) fn import_unknown_lamport_pending_changes(
        &mut self,
        changes: Vec<Change>,
    ) -> Result<(), LoroError> {
        self.extend_pending_changes_with_unknown_lamport(changes)
    }

    pub(crate) fn vv(&self) -> &VersionVector {
        self.dag.vv()
    }

    pub(crate) fn shallow_since_vv(&self) -> &ImVersionVector {
        self.dag.shallow_since_vv()
    }

    pub(crate) fn export_blocks_in_range<W: std::io::Write>(
        &self,
        spans: &[IdSpan],
        writer: &mut W,
    ) -> std::io::Result<()> {
        self.change_store.export_blocks_in_range(spans, writer)
    }

    pub(crate) fn change_peers(&self) -> std::collections::BTreeSet<loro_common::PeerID> {
        let mut peers = std::collections::BTreeSet::new();
        self.change_store.visit_all_changes(&mut |change| {
            peers.insert(change.peer());
        });
        peers
    }

    fn refresh_visible_op_count(&self) {
        let total = self.dag.vv().values().sum::<i32>() as usize;
        let shallow = self
            .dag
            .shallow_since_vv()
            .iter()
            .map(|(_, operations)| *operations)
            .sum::<i32>() as usize;
        self.visible_op_count
            .store(total - shallow, std::sync::atomic::Ordering::Release);
    }
}
