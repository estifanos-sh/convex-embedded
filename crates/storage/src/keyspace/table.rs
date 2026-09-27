//! The store's own tables, each a keyspace `[TABLES][generation][table]` of records under their
//! primary key's fields ([`super::key`]) holding the other columns ([`super::record`]). A
//! secondary index is a table of its own whose keys end with the row's primary key and hold no
//! record; the subsystem that writes a table keeps its indexes. The bootstrap and origin tables
//! outlive every generation, so they sit under generation 0.

use std::ops::Bound;

use super::key::{Fields, Key};
use super::Keys;
use crate::error::StorageError;

const TABLES: u8 = 0x13;

/// Entries a range reads from the engine at once.
const BATCH: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Table {
    Bootstrap = 0,
    Origin = 1,
    OriginPayload = 2,
    OriginReachable = 3,
    Meta = 10,
    Commits = 11,
    CommitsByMutation = 12,
    Mutations = 13,
    Blobs = 14,
    Revs = 15,
    DirtyHeads = 16,
    DirtyHeadsBySeq = 17,
    MergeManifest = 18,
    MergeChangeVersions = 19,
    MergeEffects = 20,
    MergeCheckpoint = 21,
    LocalFields = 22,
    ProjectionRoots = 23,
    ProjectionPages = 24,
    ProjectionIndex = 25,
    ProjectionIndexByLabel = 26,
    Projections = 27,
    ProjectionsByServer = 28,
    Memberships = 29,
    MembershipsByRow = 30,
    Results = 31,
    ResultsByIdentity = 32,
    Replicas = 33,
    Files = 34,
    IdMappings = 35,
    IdMappingsByConvex = 36,
    IdMappingsDeletedByConvex = 37,
    Uploads = 38,
    Remote = 39,
    RemotePageReceipts = 40,
    RemotePageAttempts = 41,
    Schedules = 42,
    SchedulesByState = 43,
    MergeEffectsById = 44,
}

impl Table {
    /// Every table a generation holds.
    const GENERATION: [Self; 35] = [
        Self::Meta,
        Self::Commits,
        Self::CommitsByMutation,
        Self::Mutations,
        Self::Blobs,
        Self::Revs,
        Self::DirtyHeads,
        Self::DirtyHeadsBySeq,
        Self::MergeManifest,
        Self::MergeChangeVersions,
        Self::MergeEffects,
        Self::MergeCheckpoint,
        Self::LocalFields,
        Self::ProjectionRoots,
        Self::ProjectionPages,
        Self::ProjectionIndex,
        Self::ProjectionIndexByLabel,
        Self::Projections,
        Self::ProjectionsByServer,
        Self::Memberships,
        Self::MembershipsByRow,
        Self::Results,
        Self::ResultsByIdentity,
        Self::Replicas,
        Self::Files,
        Self::IdMappings,
        Self::IdMappingsByConvex,
        Self::IdMappingsDeletedByConvex,
        Self::Uploads,
        Self::Remote,
        Self::RemotePageReceipts,
        Self::RemotePageAttempts,
        Self::Schedules,
        Self::SchedulesByState,
        Self::MergeEffectsById,
    ];

    const fn frozen(self) -> bool {
        (self as u8) < Self::Meta as u8
    }
}

impl Keys<'_> {
    /// The prefix every key of `table` shares, in the active generation.
    pub(crate) fn table(&self, table: Table) -> Key {
        Self::table_at(table, self.generation)
    }

    pub(crate) fn table_at(table: Table, generation: i64) -> Key {
        let generation = if table.frozen() { 0 } else { generation };
        Key::new(TABLES)
            .ordinal(generation.cast_unsigned())
            .tag(table as u8)
    }

    /// Hands each entry under `prefix` to `visit` with the key's fields after the prefix, in
    /// `order` and resuming strictly past the full key `after`, until `limit` entries or `visit`
    /// answers `false`. Entries are read in batches, so a visit that stops early reads little past
    /// where it stopped.
    pub(crate) fn range(
        &mut self,
        prefix: &Key,
        after: Option<&[u8]>,
        order: lsm::Order,
        limit: usize,
        visit: &mut dyn FnMut(Fields<'_>, &[u8]) -> Result<bool, StorageError>,
    ) -> Result<(), StorageError> {
        let end = prefix.end();
        let skip = prefix.as_bytes().len();
        let mut resume = after.map(<[u8]>::to_vec);
        let mut left = limit;
        let mut outcome: Result<bool, StorageError> = Ok(true);
        while left > 0 {
            let (lower, upper) = match (&resume, order) {
                (Some(at), lsm::Order::Asc) => (Bound::Excluded(at.as_slice()), Bound::Excluded(end.as_slice())),
                (Some(at), lsm::Order::Desc) => (Bound::Included(prefix.as_bytes()), Bound::Excluded(at.as_slice())),
                (None, _) => (Bound::Included(prefix.as_bytes()), Bound::Excluded(end.as_slice())),
            };
            let batch = left.min(BATCH);
            let mut got = 0usize;
            let mut last = Vec::new();
            self.visit(lower, upper, order, batch, &mut |key, value| {
                got += 1;
                if matches!(outcome, Ok(true)) {
                    outcome = visit(Fields::new(key, skip), value);
                    last.clear();
                    last.extend_from_slice(key);
                }
            })?;
            if !matches!(outcome, Ok(true)) || got < batch {
                break;
            }
            left -= got;
            resume = Some(last);
        }
        outcome.map(|_| ())
    }

    /// Deletes every entry under `prefix`.
    pub(crate) fn clear(&mut self, prefix: &Key) {
        self.delete_range(prefix.as_bytes().to_vec(), prefix.end());
    }

    /// Deletes every table of `generation`.
    pub(crate) fn tables_drop(&mut self, generation: i64) {
        self.clear(&Key::new(TABLES).ordinal(generation.cast_unsigned()));
    }

    /// Deletes every record `identity` holds in the active generation: every table's key starts
    /// with the identity.
    pub(crate) fn identity_clear(&mut self, identity: &str) {
        for table in Table::GENERATION {
            let prefix = self.table(table).text(identity);
            self.clear(&prefix);
        }
    }

    /// Deletes every table of `generation` but those in `kept`.
    pub(crate) fn tables_drop_except(&mut self, generation: i64, kept: &[Table]) {
        for table in Table::GENERATION {
            if !kept.contains(&table) {
                self.clear(&Self::table_at(table, generation));
            }
        }
    }

    /// Deletes every table of every generation.
    pub(crate) fn tables_drop_all(&mut self) {
        self.delete_range(vec![TABLES], vec![TABLES + 1]);
    }
}
