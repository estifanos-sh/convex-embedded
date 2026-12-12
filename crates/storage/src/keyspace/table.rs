//! docs/spec/storage/layout.md, Tables

use std::ops::{Bound, ControlFlow};

use super::Keys;
use super::key::{self, Fields, Key, Spelled};
use super::names::Kind;
use crate::error::StorageError;
use crate::types::{Order, Walk};

#[derive(Clone, Copy)]
struct Bounds<'b> {
    floor: Option<&'b [u8]>,
    after: Option<&'b [u8]>,
    order: lsm::Order,
    limit: usize,
    admit: lsm::Admit,
}

const TABLES: u8 = 0x13;

pub(crate) type Visit<'v> = dyn FnMut(Fields<'_>, &[u8]) -> Result<bool, StorageError> + 'v;

pub(crate) type Move<'m> = dyn FnMut(&[u8], Vec<u8>) -> Result<Vec<u8>, StorageError> + 'm;

pub(crate) type Entries = Vec<(Vec<u8>, Vec<u8>)>;

#[cfg(feature = "counters")]
pub(crate) type Entry = (String, Vec<u8>, Vec<u8>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Table {
    Bootstrap = 0,
    Origin = 1,
    FileContents = 4,
    FileBodies = 5,
    FileHolds = 7,
    Meta = 10,
    Mutations = 13,
    Revs = 15,
    DirtyHeads = 16,
    DirtyRevisionsBySeq = 17,
    Memberships = 29,
    MembershipsByRow = 30,
    Results = 31,
    Replicas = 33,
    Files = 34,
    IdMappings = 35,
    IdMappingsDeletedByConvex = 37,
    Uploads = 38,
    Schedules = 42,
    SchedulesByState = 43,
    RemoteEnvelopes = 45,
    UploadsByCreated = 46,
    Counts = 48,
    RemoteHeldPages = 50,
    ResultsByMember = 52,
    RemoteSettled = 54,
    Downloads = 57,
    SchedulesLocalByState = 58,
    FileHolders = 60,
    FileHoldersByFile = 61,
    FilesByCreated = 62,
    SchedulesByCreated = 63,
    ResultsLeft = 66,
    ResultDigests = 67,
    FieldMeta = 68,
    FieldRows = 73,
    FieldReplica = 74,
    FieldUnanswered = 78,
    Fronts = 85,
    DocumentCounts = 86,
    SchedulesByExpiry = 87,
    ResultsKept = 91,
    Lineages = 93,
    Refs = 94,
    Subscriptions = 95,
    RemoteSettledRows = 97,
    FieldCaps = 101,
    FieldDeferred = 105,
    RemoteHeldPrints = 103,
    ResultsLive = 104,
    Withheld = 106,
    WithheldByRow = 107,
    FieldKept = 108,
    RefsByHolder = 109,
    FieldOwed = 110,
    DirtyHeadsByCommit = 111,
    RemoteSettledTables = 112,
    FieldHeld = 113,
    FieldHeldDocs = 114,
    FieldHeldRecords = 115,
    Book = 116,
    FieldBases = 120,
    Keyrings = 121,
    FieldAsks = 122,
    RoomFrames = 127,
    RoomFacts = 128,
    FieldWindow = 131,
}

impl Table {
    /// docs/spec/storage/layout.md, Tables
    pub(crate) const FROZEN: [Self; 5] = [
        Self::Bootstrap,
        Self::Origin,
        Self::FileContents,
        Self::FileBodies,
        Self::FileHolds,
    ];

    pub(crate) const GENERATION: [Self; 62] = [
        Self::Meta,
        Self::Mutations,
        Self::Revs,
        Self::DirtyHeads,
        Self::DirtyRevisionsBySeq,
        Self::DirtyHeadsByCommit,
        Self::Memberships,
        Self::MembershipsByRow,
        Self::Withheld,
        Self::WithheldByRow,
        Self::Subscriptions,
        Self::Results,
        Self::Replicas,
        Self::Files,
        Self::IdMappings,
        Self::IdMappingsDeletedByConvex,
        Self::Lineages,
        Self::Refs,
        Self::RefsByHolder,
        Self::Uploads,
        Self::Schedules,
        Self::SchedulesByState,
        Self::RemoteEnvelopes,
        Self::UploadsByCreated,
        Self::Counts,
        Self::RemoteHeldPages,
        Self::RemoteHeldPrints,
        Self::ResultsByMember,
        Self::RemoteSettled,
        Self::RemoteSettledRows,
        Self::RemoteSettledTables,
        Self::Downloads,
        Self::SchedulesLocalByState,
        Self::FileHolders,
        Self::FileHoldersByFile,
        Self::FilesByCreated,
        Self::SchedulesByCreated,
        Self::SchedulesByExpiry,
        Self::ResultsLeft,
        Self::ResultsKept,
        Self::ResultDigests,
        Self::ResultsLive,
        Self::FieldMeta,
        Self::FieldRows,
        Self::FieldReplica,
        Self::FieldUnanswered,
        Self::FieldWindow,
        Self::Fronts,
        Self::DocumentCounts,
        Self::FieldCaps,
        Self::FieldDeferred,
        Self::FieldBases,
        Self::FieldKept,
        Self::FieldOwed,
        Self::FieldHeld,
        Self::FieldHeldDocs,
        Self::FieldHeldRecords,
        Self::Book,
        Self::FieldAsks,
        Self::Keyrings,
        Self::RoomFrames,
        Self::RoomFacts,
    ];

    /// docs/spec/storage/migration.md, Carried
    pub(crate) const CARRIED: [Self; 45] = [
        Self::FieldMeta,
        Self::FieldWindow,
        Self::FieldBases,
        Self::FieldHeld,
        Self::FieldHeldDocs,
        Self::FieldHeldRecords,
        Self::FieldCaps,
        Self::FieldDeferred,
        Self::FieldOwed,
        Self::FieldKept,
        Self::FieldRows,
        Self::FieldReplica,
        Self::FieldUnanswered,
        Self::IdMappings,
        Self::IdMappingsDeletedByConvex,
        Self::Lineages,
        Self::Refs,
        Self::RefsByHolder,
        Self::Schedules,
        Self::SchedulesByState,
        Self::SchedulesLocalByState,
        Self::SchedulesByCreated,
        Self::SchedulesByExpiry,
        Self::Uploads,
        Self::UploadsByCreated,
        Self::Files,
        Self::FilesByCreated,
        Self::Memberships,
        Self::MembershipsByRow,
        Self::Withheld,
        Self::WithheldByRow,
        Self::Subscriptions,
        Self::Results,
        Self::ResultsByMember,
        Self::ResultsLeft,
        Self::ResultsKept,
        Self::ResultDigests,
        Self::ResultsLive,
        Self::Book,
        Self::FieldAsks,
        Self::Keyrings,
        Self::RoomFrames,
        Self::RoomFacts,
        Self::Counts,
        Self::Meta,
    ];

    pub(crate) fn layout(tables: &[Self]) -> Vec<String> {
        let mut layout = vec![
            "key=ordered-fields".to_owned(),
            "record=zigzag-varint-length-prefixed".to_owned(),
            format!("records={:016x}", super::record::PINNED),
        ];
        layout.extend(
            tables
                .iter()
                .map(|table| format!("table:{table:?}={}", *table as u8)),
        );
        layout
    }

    /// What every generation holds, as the store contract digests it. The wire contract is part
    /// of it: a rotation resets the deployment's state (docs/spec/sync/reset.md, Stamp), so a store
    /// holding what an older contract replicated is emptied at open, as one of another layout is.
    pub(crate) fn generation_manifest() -> Vec<String> {
        let mut manifest = Self::layout(&Self::GENERATION);
        manifest.push(
            concat!(
                "documents=rows,order,index,search(postings,totals,heads,documents,filters);",
                "unfiltered=order,index,postings,filters"
            )
            .to_owned(),
        );
        manifest.push(format!("wire={}", crate::CURRENT_WIRE_CONTRACT_ID));
        manifest
    }

    const fn frozen(self) -> bool {
        (self as u8) < Self::Meta as u8
    }
}

impl Keys<'_> {
    pub(crate) fn ordered_ids(
        &mut self,
        identity: &str,
        by_created: Table,
        by_id: Table,
        page: &Walk<'_>,
    ) -> Result<Vec<String>, StorageError> {
        let (prefix, at) = if page.created {
            let prefix = self.scoped(by_created, identity)?;
            let at = page.time.map(|time| {
                let key = prefix.clone().int(time);
                match page.id {
                    Some(id) => key.text(id),
                    None => key,
                }
            });
            (prefix, at)
        } else {
            let prefix = self.scoped(by_id, identity)?;
            let at = page
                .id
                .map(|id| self.keyed(by_id, identity, &[id]))
                .transpose()?;
            (prefix, at)
        };
        let (floor, after) = match (at, page.inclusive, page.order) {
            (Some(at), true, Order::Asc) => (Some(at.into_bytes()), None),
            (Some(at), true, Order::Desc) => (None, Some(at.end())),
            (at, _, _) => (None, at.map(Key::into_bytes)),
        };
        let created = page.created;
        let mut ids = Vec::new();
        self.range_from(
            &prefix,
            floor.as_deref().unwrap_or(prefix.as_bytes()),
            after.as_deref(),
            match page.order {
                Order::Asc => lsm::Order::Asc,
                Order::Desc => lsm::Order::Desc,
            },
            page.limit,
            lsm::Admit::Cache,
            &mut |mut fields, _| {
                if created {
                    fields.int()?;
                }
                ids.push(fields.text()?);
                Ok(true)
            },
        )?;
        Ok(ids)
    }

    pub(crate) fn scoped(&self, table: Table, identity: &str) -> Result<Key, StorageError> {
        Ok(self
            .table(table)
            .ordinal(self.ordinal(Kind::Identity, identity)?))
    }

    pub(crate) fn keyed(
        &self,
        table: Table,
        identity: &str,
        fields: &[&str],
    ) -> Result<Key, StorageError> {
        Ok(fields
            .iter()
            .fold(self.scoped(table, identity)?, |key, field| key.text(field)))
    }

    pub(crate) fn tabled(
        &self,
        table: Table,
        identity: &str,
        name: &str,
    ) -> Result<Key, StorageError> {
        self.table_named(self.scoped(table, identity)?, name)
    }

    pub(crate) fn rowed(
        &self,
        table: Table,
        identity: &str,
        name: &str,
        row: &str,
    ) -> Result<Key, StorageError> {
        self.row_named(self.scoped(table, identity)?, name, row)
    }

    pub(crate) fn table_named(&self, key: Key, name: &str) -> Result<Key, StorageError> {
        Ok(key.ordinal(self.ordinal(Kind::Table, name)?))
    }

    pub(crate) fn field_named(&self, key: Key, name: &str) -> Result<Key, StorageError> {
        Ok(key.ordinal(self.ordinal(Kind::Field, name)?))
    }

    pub(crate) fn row_named(&self, key: Key, name: &str, row: &str) -> Result<Key, StorageError> {
        Ok(super::documents::id_field(
            self.table_named(key, name)?,
            name,
            row,
        ))
    }

    pub(crate) fn row_of(&self, fields: &mut Fields<'_>) -> Result<(String, String), StorageError> {
        let table = self.table_of(fields)?;
        let row = super::documents::read_id(fields, &table)?;
        Ok((table, row))
    }

    pub(crate) fn identity_of(&self, fields: &mut Fields<'_>) -> Result<String, StorageError> {
        self.named(Kind::Identity, fields.ordinal()?)
    }

    pub(crate) fn table_of(&self, fields: &mut Fields<'_>) -> Result<String, StorageError> {
        self.named(Kind::Table, fields.ordinal()?)
    }

    pub(crate) fn table(&self, table: Table) -> Key {
        Self::table_in(self.key(TABLES), table, self.generation)
    }

    pub(crate) fn moved(
        &mut self,
        from: &Key,
        to: &Key,
        moved: &mut Move<'_>,
    ) -> Result<(), StorageError> {
        let mut entries = Vec::new();
        self.range(
            from,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |fields, value| {
                entries.push((fields.rest().to_vec(), value.to_vec()));
                Ok(true)
            },
        )?;
        if entries.is_empty() {
            return Ok(());
        }
        self.delete_range(from.as_bytes(), from.end());
        for (rest, value) in entries {
            let value = moved(&rest, value)?;
            let mut key = to.as_bytes().to_vec();
            key.extend_from_slice(&rest);
            self.write(key, value);
        }
        Ok(())
    }

    pub(crate) fn held<'k>(&self, prefix: impl Into<Spelled<'k>>) -> Result<bool, StorageError> {
        let mut held = false;
        self.range(prefix, None, lsm::Order::Asc, 1, &mut |_, _| {
            held = true;
            Ok(false)
        })?;
        Ok(held)
    }

    pub(crate) fn table_in_generation(&self, table: Table, generation: i64) -> Key {
        Self::table_in(self.key(TABLES), table, generation)
    }

    pub(crate) fn table_at(table: Table, generation: i64) -> Key {
        Self::table_in(Key::new(TABLES), table, generation)
    }

    fn table_in(key: Key, table: Table, generation: i64) -> Key {
        let generation = if table.frozen() { 0 } else { generation };
        key.ordinal(generation.cast_unsigned()).tag(table as u8)
    }

    pub(crate) fn range<'k>(
        &self,
        prefix: impl Into<Spelled<'k>>,
        after: Option<&[u8]>,
        order: lsm::Order,
        limit: usize,
        visit: &mut Visit<'_>,
    ) -> Result<(), StorageError> {
        let bounds = Bounds {
            floor: None,
            after,
            order,
            limit,
            admit: lsm::Admit::Cache,
        };
        self.range_spelled(prefix.into(), bounds, visit)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "range_as and the floor it starts at"
    )]
    pub(crate) fn range_from<'k>(
        &self,
        prefix: impl Into<Spelled<'k>>,
        floor: &[u8],
        after: Option<&[u8]>,
        order: lsm::Order,
        limit: usize,
        admit: lsm::Admit,
        visit: &mut Visit<'_>,
    ) -> Result<(), StorageError> {
        let bounds = Bounds {
            floor: Some(floor),
            after,
            order,
            limit,
            admit,
        };
        self.range_spelled(prefix.into(), bounds, visit)
    }

    fn range_spelled(
        &self,
        prefix: Spelled<'_>,
        bounds: Bounds<'_>,
        visit: &mut Visit<'_>,
    ) -> Result<(), StorageError> {
        let Bounds {
            floor,
            after,
            order,
            limit,
            admit,
        } = bounds;
        let mut end = self.spare_take();
        let held = prefix.as_bytes();
        key::end(held, &mut end);
        let floor = floor.unwrap_or(held);
        let skip = held.len();
        let (lower, upper) = match (after, order) {
            (Some(at), lsm::Order::Asc) if at >= floor => {
                (Bound::Excluded(at), Bound::Excluded(end.as_slice()))
            }
            (Some(at), lsm::Order::Desc) => (Bound::Included(floor), Bound::Excluded(at)),
            (_, _) => (Bound::Included(floor), Bound::Excluded(end.as_slice())),
        };
        let mut outcome: Result<bool, StorageError> = Ok(true);
        let visited = self.visit_as(lower, upper, order, limit, admit, &mut |key, value| {
            outcome = visit(Fields::new(key, skip), value);
            if matches!(outcome, Ok(true)) {
                ControlFlow::Continue(())
            } else {
                ControlFlow::Break(())
            }
        });
        self.spare_keep(end);
        self.done(prefix);
        visited?;
        outcome.map(|_| ())
    }

    pub(crate) fn clear(&mut self, prefix: &Key) {
        self.delete_range(prefix.as_bytes(), prefix.end());
    }

    /// docs/spec/storage/layout.md, Cleared
    pub(crate) fn clear_held(&mut self, prefix: &Key) -> Result<(), StorageError> {
        let mut end = self.spare_take();
        key::end(prefix.as_bytes(), &mut end);
        let mut held = false;
        self.visit(
            Bound::Included(prefix.as_bytes()),
            Bound::Excluded(&end),
            lsm::Order::Asc,
            1,
            &mut |_, _| {
                held = true;
                ControlFlow::Break(())
            },
        )?;
        if held {
            self.delete_range(prefix.as_bytes(), end);
        } else {
            self.spare_keep(end);
        }
        Ok(())
    }

    pub(crate) fn entries_under(&self, prefix: &Key) -> Result<Entries, StorageError> {
        let head = prefix.as_bytes();
        let mut out = Vec::new();
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |fields, value| {
                let mut key = Vec::with_capacity(head.len() + fields.rest().len());
                key.extend_from_slice(head);
                key.extend_from_slice(fields.rest());
                out.push((key, value.to_vec()));
                Ok(true)
            },
        )?;
        Ok(out)
    }

    pub(crate) fn tables_drop(&mut self, generation: i64) {
        self.clear(&Key::new(TABLES).ordinal(generation.cast_unsigned()));
    }

    pub(crate) fn identity_clear(&mut self, identity: &str) -> Result<(), StorageError> {
        for table in Table::GENERATION {
            let prefix = self.scoped(table, identity)?;
            self.clear(&prefix);
        }
        Ok(())
    }

    pub(crate) fn tables_drop_except(&mut self, generation: i64, kept: &[Table]) {
        for table in Table::GENERATION {
            if !kept.contains(&table) {
                self.clear(&Self::table_at(table, generation));
            }
        }
    }

    pub(crate) fn tables_drop_all(&mut self) {
        self.delete_range([TABLES].as_slice(), [TABLES + 1].as_slice());
    }

    #[cfg(feature = "counters")]
    pub(crate) fn entries(&mut self) -> Result<Vec<Entry>, StorageError> {
        let mut out = Vec::new();
        self.range(
            Key::default(),
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |fields, value| {
                let key = fields.rest().to_vec();
                out.push((label(&key)?, key, value.to_vec()));
                Ok(true)
            },
        )?;
        Ok(out)
    }
}

#[cfg(feature = "counters")]
pub(crate) fn label(key: &[u8]) -> Result<String, StorageError> {
    Ok(match key.first() {
        Some(&TABLES) => {
            let mut fields = Fields::new(key, 1);
            fields.ordinal()?;
            let tag = fields.tag()?;
            Table::FROZEN
                .iter()
                .chain(&Table::GENERATION)
                .find(|table| **table as u8 == tag)
                .map_or_else(|| format!("table {tag}"), |table| format!("{table:?}"))
        }
        Some(&super::documents::DOCUMENTS) => {
            let mut fields = Fields::new(key, 1);
            fields.ordinal()?;
            fields.ordinal()?;
            fields.ordinal()?;
            super::documents::Documents::space(fields.tag()?)
        }
        Some(&super::names::NAMES) => "Names".to_owned(),
        Some(&super::marks::MARKS) => "Marks".to_owned(),
        Some(space) => format!("space {space:#x}"),
        None => "empty".to_owned(),
    })
}
