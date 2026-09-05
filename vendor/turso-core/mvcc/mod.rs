//! Residue of the upstream MVCC engine.
//!
//! This fork ships a WAL-only build: nothing can install an `MvStore`
//! (`Connection::mv_store` returns a compile-time `None` and
//! `journal_mode::open_mv_store` refuses without the `mvcc` feature), so every
//! `if let Some(mv_store)` arm in the engine is statically dead. The upstream
//! implementation — `database/`, `cursor.rs`, `persistent_storage/`, and the
//! vendored `skiplist/` it allocated through — has been deleted outright, and
//! this module keeps only:
//!
//! - the type surface those dead arms still name, as uninhabited stubs whose
//!   method bodies are `match self.never {}`, so the arms typecheck and the
//!   linker drops them;
//! - `clock`, `yield_points`, and `yield_hooks`, which are live infrastructure
//!   shared with the B-tree and WAL state machines.

#[cfg(feature = "mvcc")]
compile_error!(
    "the MVCC engine was deleted from this fork; the `mvcc` feature can no longer be built"
);

pub mod clock;
#[cfg(any(test, injected_yields))]
pub(crate) mod yield_hooks;
pub mod yield_points;
pub use clock::MvccClock;
pub use database::MvStore;

pub mod persistent_storage {
    use std::fmt::Debug;

    /// Object-safe marker for a caller-supplied MVCC log store. The engine is
    /// gone, so no method of the upstream trait can ever be invoked; the trait
    /// survives only because `Option<Arc<dyn DurableStorage>>` threads through
    /// the database-open signatures.
    pub trait DurableStorage: Send + Sync + Debug {}
}

pub mod database {
    use std::marker::PhantomData;

    use crate::alloc::{ConcurrentAllocator, TursoAllocator};
    use crate::mvcc::clock::LogicalClock;
    use crate::schema::{Schema, Sequence};
    use crate::state_machine::{StateMachine, StateTransition, TransitionResult};
    use crate::storage::pager::SavepointResult;
    use crate::storage::sqlite3_ondisk::DatabaseHeader;
    use crate::storage::wal::{CheckpointMode, CheckpointResult};
    use crate::sync::Arc;
    use crate::types::IOResult;
    use crate::{Connection, LimboError, PageSize, Pager, Result, SyncMode};

    pub type TxID = u64;

    pub(crate) const MVCC_META_TABLE_NAME: &str = "__turso_internal_mvcc_meta";

    /// A table ID for MVCC. Always negative; the matching rootpage entry in
    /// sqlite_schema carries the same negative value until checkpointed.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
    #[repr(transparent)]
    pub struct MVTableId(i64);

    impl From<i64> for MVTableId {
        fn from(value: i64) -> Self {
            Self(value)
        }
    }

    impl From<MVTableId> for i64 {
        fn from(value: MVTableId) -> Self {
            value.0
        }
    }

    /// Convert a sequence backing-table row into the exclusive upper bound used
    /// by sync scans. Live outside MVCC: the sequence watermark plumbing calls
    /// it on the WAL path too.
    pub(crate) fn first_unsafe_sequence_watermark(
        seq: &Sequence,
        value: i64,
        is_called: bool,
    ) -> i64 {
        if !is_called {
            return value;
        }
        if seq.increment_by > 0 && !seq.cycle {
            value.checked_add(seq.increment_by).unwrap_or(value)
        } else {
            value
        }
    }

    /// Sub-state for `MvStore::bootstrap_nonblock`, held across yields by the
    /// async open path. Never advances past its default because the bootstrap
    /// itself is unreachable.
    #[derive(Debug, Default)]
    pub struct BootstrapState;

    pub(crate) enum Never {}

    pub struct MvStore<Clock: LogicalClock, A: ConcurrentAllocator = TursoAllocator> {
        never: Never,
        _marker: PhantomData<(Clock, A)>,
    }

    impl<Clock: LogicalClock, A: ConcurrentAllocator> MvStore<Clock, A> {
        pub(crate) fn allocator(&self) -> A {
            match self.never {}
        }

        pub fn bootstrap(&self, _bootstrap_conn: Arc<Connection>) -> Result<()> {
            match self.never {}
        }

        pub fn bootstrap_nonblock(
            &self,
            _bootstrap_conn: &Arc<Connection>,
            _st: &mut BootstrapState,
        ) -> Result<IOResult<()>> {
            match self.never {}
        }

        pub fn begin_tx(&self, _pager: Arc<Pager>) -> Result<TxID> {
            match self.never {}
        }

        pub fn begin_tx_with_schema_generation(
            &self,
            _pager: Arc<Pager>,
            _expected_schema_generation: Option<u64>,
        ) -> Result<TxID> {
            match self.never {}
        }

        pub fn begin_exclusive_tx(
            &self,
            _pager: Arc<Pager>,
            _maybe_existing_tx_id: Option<TxID>,
            _connection: &Connection,
            _expected_schema_generation: Option<u64>,
        ) -> Result<TxID> {
            match self.never {}
        }

        pub fn commit_tx(
            self: &Arc<Self>,
            _tx_id: TxID,
            _connection: &Arc<Connection>,
            _db_id: usize,
        ) -> Result<StateMachine<Box<CommitStateMachine<Clock, A>>>> {
            match self.never {}
        }

        pub fn rollback_tx(
            &self,
            _tx_id: TxID,
            _pager: Arc<Pager>,
            _connection: &Connection,
            _db: usize,
        ) {
            match self.never {}
        }

        pub fn is_tx_rollbackable(&self, _tx_id: TxID) -> bool {
            match self.never {}
        }

        pub fn tx_should_abort(&self, _tx_id: u64) -> bool {
            match self.never {}
        }

        pub fn is_exclusive_tx(&self, _tx_id: &TxID) -> bool {
            match self.never {}
        }

        pub fn with_header<T, F>(&self, _f: F, _tx_id: Option<&TxID>) -> Result<T>
        where
            F: Fn(&DatabaseHeader) -> T,
        {
            match self.never {}
        }

        pub fn set_global_page_size(&self, _size: PageSize) {
            match self.never {}
        }

        pub fn begin_savepoint(&self, _tx_id: TxID) {
            match self.never {}
        }

        pub fn begin_named_savepoint(
            &self,
            _tx_id: TxID,
            _name: String,
            _starts_transaction: bool,
            _deferred_fk_violations: isize,
        ) {
            match self.never {}
        }

        pub fn release_savepoint(&self, _tx_id: TxID) {
            match self.never {}
        }

        pub fn release_named_savepoint(&self, _tx_id: TxID, _name: &str) -> Result<SavepointResult> {
            match self.never {}
        }

        pub fn rollback_first_savepoint(&self, _tx_id: u64) -> Result<bool> {
            match self.never {}
        }

        pub fn rollback_to_named_savepoint(
            &self,
            _tx_id: TxID,
            _name: &str,
        ) -> Result<Option<isize>> {
            match self.never {}
        }

        pub fn register_sequence_allocation(
            &self,
            _tx_id: TxID,
            _sequence_name: &str,
            _sequence_value: i64,
        ) -> Result<()> {
            match self.never {}
        }

        pub fn set_sequence_watermark(&self, _sequence_name: &str, _watermark: i64) {
            match self.never {}
        }

        pub fn sequence_watermark(&self, _sequence_name: &str) -> Option<i64> {
            match self.never {}
        }

        pub fn get_table_id_from_root_page(&self, _root_page: i64) -> MVTableId {
            match self.never {}
        }

        pub fn get_next_table_id(&self) -> i64 {
            match self.never {}
        }

        pub fn is_btree_allocated(&self, _table_id: &MVTableId) -> bool {
            match self.never {}
        }

        pub(crate) fn try_begin_vacuum_gate(&self) -> Result<()> {
            match self.never {}
        }

        pub(crate) fn release_vacuum_gate(&self) {
            match self.never {}
        }

        pub(crate) fn has_uncheckpointed_log(&self) -> Result<bool> {
            match self.never {}
        }

        pub(crate) fn reset_after_vacuum(&self, _header: DatabaseHeader, _schema: &Schema) {
            match self.never {}
        }

        pub(crate) fn resolve_schema_negative_roots(&self, _schema: &mut Schema) {
            match self.never {}
        }

        pub fn set_gc_threshold(&self, _threshold: i64) {
            match self.never {}
        }

        pub fn gc_threshold(&self) -> i64 {
            match self.never {}
        }

        pub fn set_checkpoint_threshold(&self, _threshold: i64) {
            match self.never {}
        }

        pub fn checkpoint_threshold(&self) -> i64 {
            match self.never {}
        }

        pub(crate) fn schema_generation(&self) -> u64 {
            match self.never {}
        }

        pub(crate) fn resolve_root_page(&self, _root_page: i64) -> i64 {
            match self.never {}
        }

        pub fn with_header_mut<T, F>(&self, _f: F, _tx_id: Option<&TxID>) -> Result<T>
        where
            F: Fn(&mut DatabaseHeader) -> T,
        {
            match self.never {}
        }

        pub fn get_real_table_id(&self, _table_id: i64) -> i64 {
            match self.never {}
        }
    }

    impl<Clock: LogicalClock, A: ConcurrentAllocator> std::fmt::Debug for MvStore<Clock, A> {
        fn fmt(&self, _f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match self.never {}
        }
    }

    pub struct CommitStateMachine<Clock: LogicalClock, A: ConcurrentAllocator = TursoAllocator> {
        never: Never,
        _marker: PhantomData<(Clock, A)>,
    }

    impl<Clock: LogicalClock, A: ConcurrentAllocator> CommitStateMachine<Clock, A> {
        pub(crate) fn cleanup_mvcc_checkpoint_state(&mut self) {
            match self.never {}
        }
    }

    impl<Clock: LogicalClock, A: ConcurrentAllocator> std::fmt::Debug
        for CommitStateMachine<Clock, A>
    {
        fn fmt(&self, _f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match self.never {}
        }
    }

    impl<Clock: LogicalClock, A: ConcurrentAllocator> StateTransition
        for CommitStateMachine<Clock, A>
    {
        type Context = Arc<MvStore<Clock, A>>;
        type SMResult = ();

        fn step(&mut self, _context: &Self::Context) -> Result<TransitionResult<Self::SMResult>> {
            match self.never {}
        }

        fn finalize(&mut self, _context: &Self::Context) -> Result<()> {
            match self.never {}
        }

        fn is_finalized(&self) -> bool {
            match self.never {}
        }
    }

    pub struct CheckpointStateMachine<Clock: LogicalClock, A: ConcurrentAllocator = TursoAllocator>
    {
        never: Never,
        _marker: PhantomData<(Clock, A)>,
    }

    impl<Clock: LogicalClock, A: ConcurrentAllocator> CheckpointStateMachine<Clock, A> {
        #[allow(clippy::too_many_arguments)]
        pub fn new(
            _pager: Arc<Pager>,
            _mvstore: Arc<MvStore<Clock, A>>,
            _connection: Arc<Connection>,
            _update_transaction_state: bool,
            _sync_mode: SyncMode,
            _database_id: usize,
            _mode: CheckpointMode,
        ) -> Self {
            unreachable!("an MvStore cannot exist in this build")
        }

        pub fn cleanup_after_external_io_error(&mut self, _err: LimboError) -> Result<()> {
            match self.never {}
        }
    }

    impl<Clock: LogicalClock, A: ConcurrentAllocator> StateTransition
        for CheckpointStateMachine<Clock, A>
    {
        type Context = ();
        type SMResult = CheckpointResult;

        fn step(&mut self, _context: &Self::Context) -> Result<TransitionResult<Self::SMResult>> {
            match self.never {}
        }

        fn finalize(&mut self, _context: &Self::Context) -> Result<()> {
            match self.never {}
        }

        fn is_finalized(&self) -> bool {
            match self.never {}
        }
    }
}

pub mod cursor {
    use std::marker::PhantomData;

    use crate::alloc::{ConcurrentAllocator, TursoAllocator};
    use crate::mvcc::clock::LogicalClock;
    use crate::mvcc::database::{MvStore, Never};
    use crate::storage::btree::{BTreeKey, CursorTrait};
    use crate::sync::Arc;
    use crate::types::{IOResult, ImmutableRecord, IndexInfo, SeekKey, SeekOp, SeekResult};
    use crate::vdbe::Register;
    use crate::{Connection, Pager, Result, Value};

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum MvccCursorType {
        Table,
        Index(Arc<IndexInfo>),
    }

    pub enum NextRowidResult {
        /// We need to go to the last rowid and initialize the allocator.
        Uninitialized,
        /// It was initialized, so we get a new rowid.
        Next {
            new_rowid: i64,
            prev_rowid: Option<i64>,
        },
        /// We reached the end of available rowids (i64::MAX); find a random one.
        FindRandom,
    }

    pub struct MvccLazyCursor<Clock: LogicalClock, A: ConcurrentAllocator = TursoAllocator> {
        never: Never,
        _marker: PhantomData<(Clock, A)>,
    }

    impl<Clock: LogicalClock + 'static, A: ConcurrentAllocator> MvccLazyCursor<Clock, A> {
        pub fn new(
            _db: Arc<MvStore<Clock, A>>,
            _connection: &Arc<Connection>,
            _tx_id: u64,
            _root_page_or_table_id: i64,
            _mv_cursor_type: MvccCursorType,
            _btree_cursor: Box<dyn CursorTrait>,
        ) -> Result<MvccLazyCursor<Clock, A>> {
            unreachable!("an MvStore cannot exist in this build")
        }

        pub fn start_new_rowid(&mut self) -> Result<IOResult<NextRowidResult>> {
            match self.never {}
        }

        pub fn initialize_max_rowid(&mut self, _max_rowid: Option<i64>) -> Result<()> {
            match self.never {}
        }

        pub fn allocate_next_rowid(&self) -> Option<(i64, Option<i64>)> {
            match self.never {}
        }

        pub fn end_new_rowid(&mut self) {
            match self.never {}
        }
    }

    impl<Clock: LogicalClock + 'static, A: ConcurrentAllocator> CursorTrait
        for MvccLazyCursor<Clock, A>
    {
        fn last(&mut self) -> Result<IOResult<()>> {
            match self.never {}
        }

        fn next(&mut self) -> Result<IOResult<()>> {
            match self.never {}
        }

        fn prev(&mut self) -> Result<IOResult<()>> {
            match self.never {}
        }

        fn rowid(&mut self) -> Result<IOResult<Option<i64>>> {
            match self.never {}
        }

        fn record(&mut self) -> Result<IOResult<Option<&ImmutableRecord>>> {
            match self.never {}
        }

        fn seek(&mut self, _key: SeekKey<'_>, _op: SeekOp) -> Result<IOResult<SeekResult>> {
            match self.never {}
        }

        fn seek_unpacked(
            &mut self,
            _registers: &[Register],
            _op: SeekOp,
        ) -> Result<IOResult<SeekResult>> {
            match self.never {}
        }

        fn insert(&mut self, _key: &BTreeKey) -> Result<IOResult<()>> {
            match self.never {}
        }

        fn delete(&mut self) -> Result<IOResult<()>> {
            match self.never {}
        }

        fn set_null_flag(&mut self, _flag: bool) {
            match self.never {}
        }

        fn get_null_flag(&self) -> bool {
            match self.never {}
        }

        fn exists(&mut self, _key: &Value) -> Result<IOResult<bool>> {
            match self.never {}
        }

        fn clear_btree(&mut self) -> Result<IOResult<Option<usize>>> {
            match self.never {}
        }

        fn btree_destroy(&mut self) -> Result<IOResult<Option<usize>>> {
            match self.never {}
        }

        fn count(&mut self) -> Result<IOResult<usize>> {
            match self.never {}
        }

        fn is_empty(&self) -> bool {
            match self.never {}
        }

        fn root_page(&self) -> i64 {
            match self.never {}
        }

        fn rewind(&mut self) -> Result<IOResult<()>> {
            match self.never {}
        }

        fn has_record(&self) -> bool {
            match self.never {}
        }

        fn set_has_record(&mut self, _has_record: bool) {
            match self.never {}
        }

        fn get_index_info(&self) -> &Arc<IndexInfo> {
            match self.never {}
        }

        fn seek_end(&mut self) -> Result<IOResult<()>> {
            match self.never {}
        }

        fn seek_to_last(&mut self) -> Result<IOResult<()>> {
            match self.never {}
        }

        fn is_mvcc(&self) -> bool {
            match self.never {}
        }

        fn invalidate_record(&mut self) {
            match self.never {}
        }

        fn has_rowid(&self) -> bool {
            match self.never {}
        }

        fn get_pager(&self) -> Arc<Pager> {
            match self.never {}
        }

        fn get_skip_advance(&self) -> bool {
            match self.never {}
        }
    }
}
