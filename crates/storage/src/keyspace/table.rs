//! The store's own tables, each a keyspace `[TABLES][generation][table]` of records under their
//! primary key's fields ([`super::key`]) holding the other columns ([`super::record`]). A
//! secondary index is a table of its own whose keys end with the row's primary key and hold no
//! record; the subsystem that writes a table keeps its indexes. The bootstrap and origin tables
//! outlive every generation, so they sit under generation 0.

use std::ops::{Bound, ControlFlow};

use super::Keys;
use super::key::{self, Fields, Key, Spelled};
use super::names::Kind;
use crate::error::StorageError;
use crate::types::{Order, Walk};

/// Where a range scan under a prefix starts and runs: at or past `floor` (the prefix when
/// `None`), strictly past `after`, in `order`, for at most `limit` entries.
#[derive(Clone, Copy)]
struct Bounds<'b> {
    floor: Option<&'b [u8]>,
    after: Option<&'b [u8]>,
    order: lsm::Order,
    limit: usize,
    admit: lsm::Admit,
}

const TABLES: u8 = 0x13;

/// What a range hands each entry to: the key's fields after the prefix, and the value; it answers
/// whether to go on.
pub(crate) type Visit<'v> = dyn FnMut(Fields<'_>, &[u8]) -> Result<bool, StorageError> + 'v;

/// What a move hands each entry to: the key's bytes past the prefix, and the value; it answers
/// the value the entry moves with.
pub(crate) type Move<'m> = dyn FnMut(&[u8], Vec<u8>) -> Result<Vec<u8>, StorageError> + 'm;

/// Entries by their whole keys, with their values.
pub(crate) type Entries = Vec<(Vec<u8>, Vec<u8>)>;

/// One entry as the layout samples read it: its label, key and value.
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
    FieldPending = 78,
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
    Session = 117,
    SessionFrames = 118,
    SessionCells = 119,
    FieldBases = 120,
    Keyrings = 121,
    SessionFields = 122,
    SessionUnasked = 123,
    SessionUnfiled = 124,
    SessionLanded = 125,
    SessionRows = 126,
    RoomFrames = 127,
    RoomFacts = 128,
    RoomUnits = 129,
    RoomMoves = 130,
    FieldWindow = 131,
}

impl Table {
    /// Every table outside the generations.
    pub(crate) const FROZEN: [Self; 5] = [
        Self::Bootstrap,
        Self::Origin,
        Self::FileContents,
        Self::FileBodies,
        Self::FileHolds,
    ];

    /// Every table a generation holds.
    pub(crate) const GENERATION: [Self; 71] = [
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
        Self::FieldPending,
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
        Self::Session,
        Self::SessionFrames,
        Self::SessionCells,
        Self::SessionFields,
        Self::SessionUnasked,
        Self::SessionUnfiled,
        Self::SessionLanded,
        Self::SessionRows,
        Self::Keyrings,
        Self::RoomFrames,
        Self::RoomFacts,
        Self::RoomUnits,
        Self::RoomMoves,
    ];

    /// What a candidate copies from its source generation entry for entry (its keys name every
    /// partition, table, row and field by ordinals every generation shares, so only the
    /// generation in front changes): the field store, the id mappings with the synced rows' heads
    /// they hold and the rows' lineages, scheduled jobs, uploads, stored files, page memberships and retained results, the
    /// address book, which no browse rebuilds on a schema change, the keyrings a device verified, and a session's state, whose
    /// cells stand on the rows the copy carries; and of `Counts`
    /// and `Meta`, only the upload count, the identity state and its results' confirmation. Nothing else of a generation
    /// outlives a schema change.
    pub(crate) const CARRIED: [Self; 54] = [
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
        Self::FieldPending,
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
        Self::Session,
        Self::SessionFrames,
        Self::SessionCells,
        Self::SessionFields,
        Self::SessionUnasked,
        Self::SessionUnfiled,
        Self::SessionLanded,
        Self::SessionRows,
        Self::Keyrings,
        Self::RoomFrames,
        Self::RoomFacts,
        Self::RoomUnits,
        Self::RoomMoves,
        Self::Counts,
        Self::Meta,
    ];

    /// Each of `tables` by name and tag, and the encodings every table shares.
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
                "documents=rows,order,index,search(postings,totals,heads,documents);",
                "unfiltered=order,index,postings"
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
    /// The ids of `identity`'s entries `page` walks: by `by_created`, keyed `[identity][created
    /// time][id]`, or by `by_id`, keyed `[identity][id]`.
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

    /// `table`'s prefix in `identity`'s partition, the identity by its ordinal.
    pub(crate) fn scoped(&self, table: Table, identity: &str) -> Result<Key, StorageError> {
        Ok(self
            .table(table)
            .ordinal(self.ordinal(Kind::Identity, identity)?))
    }

    /// The key of `table` in `identity`'s partition that `fields` spell after it, each a text
    /// field.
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

    /// `table`'s prefix in `identity`'s partition with the store table `name` after it.
    pub(crate) fn tabled(
        &self,
        table: Table,
        identity: &str,
        name: &str,
    ) -> Result<Key, StorageError> {
        self.table_named(self.scoped(table, identity)?, name)
    }

    /// `table`'s key of the row `row` of the store table `name` in `identity`'s partition, the
    /// row as a document key holds it ([`super::documents::id_field`]).
    pub(crate) fn rowed(
        &self,
        table: Table,
        identity: &str,
        name: &str,
        row: &str,
    ) -> Result<Key, StorageError> {
        self.row_named(self.scoped(table, identity)?, name, row)
    }

    /// `key` with the store table `name` after it, by its ordinal.
    pub(crate) fn table_named(&self, key: Key, name: &str) -> Result<Key, StorageError> {
        Ok(key.ordinal(self.ordinal(Kind::Table, name)?))
    }

    /// `key` with the field `name` after it, by its ordinal.
    pub(crate) fn field_named(&self, key: Key, name: &str) -> Result<Key, StorageError> {
        Ok(key.ordinal(self.ordinal(Kind::Field, name)?))
    }

    /// `key` with the row `row` of the store table `name` after it: the table by its ordinal,
    /// the row as a document key holds it ([`super::documents::id_field`]).
    pub(crate) fn row_named(&self, key: Key, name: &str, row: &str) -> Result<Key, StorageError> {
        Ok(super::documents::id_field(
            self.table_named(key, name)?,
            name,
            row,
        ))
    }

    /// The store table and row a key's next fields name, as [`Self::row_named`] files them.
    pub(crate) fn row_of(&self, fields: &mut Fields<'_>) -> Result<(String, String), StorageError> {
        let table = self.table_of(fields)?;
        let row = super::documents::read_id(fields, &table)?;
        Ok((table, row))
    }

    /// The identity a key's next field names.
    pub(crate) fn identity_of(&self, fields: &mut Fields<'_>) -> Result<String, StorageError> {
        self.named(Kind::Identity, fields.ordinal()?)
    }

    /// The store table a key's next field names.
    pub(crate) fn table_of(&self, fields: &mut Fields<'_>) -> Result<String, StorageError> {
        self.named(Kind::Table, fields.ordinal()?)
    }

    /// The prefix every key of `table` shares, in the active generation.
    pub(crate) fn table(&self, table: Table) -> Key {
        Self::table_in(self.key(TABLES), table, self.generation)
    }

    /// Moves every entry under `from` to the same key under `to`, each value as `moved` answers
    /// it from the key's bytes past the prefix and the value.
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

    /// Whether any entry lies under `prefix`.
    pub(crate) fn held<'k>(&self, prefix: impl Into<Spelled<'k>>) -> Result<bool, StorageError> {
        let mut held = false;
        self.range(prefix, None, lsm::Order::Asc, 1, &mut |_, _| {
            held = true;
            Ok(false)
        })?;
        Ok(held)
    }

    /// `table`'s prefix in `generation`, in a buffer an earlier key left.
    pub(crate) fn table_in_generation(&self, table: Table, generation: i64) -> Key {
        Self::table_in(self.key(TABLES), table, generation)
    }

    pub(crate) fn table_at(table: Table, generation: i64) -> Key {
        Self::table_in(Key::new(TABLES), table, generation)
    }

    /// `table`'s prefix in `generation`, built after `key`, a key of [`TABLES`] alone.
    fn table_in(key: Key, table: Table, generation: i64) -> Key {
        let generation = if table.frozen() { 0 } else { generation };
        key.ordinal(generation.cast_unsigned()).tag(table as u8)
    }

    /// Hands each entry under `prefix` to `visit` with the key's fields after the prefix, in
    /// `order` and resuming strictly past the full key `after`, until `limit` entries or `visit`
    /// answers `false`: one scan, which reads nothing past where it stopped.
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

    /// [`Self::range`] over the entries under `prefix` at or past `floor`, keeping what the
    /// engine decodes in its cache as `admit` says.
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

    /// Deletes every entry under `prefix`.
    pub(crate) fn clear(&mut self, prefix: &Key) {
        self.delete_range(prefix.as_bytes(), prefix.end());
    }

    /// [`Self::clear`] only when an entry lies under `prefix`, so a prefix that holds nothing
    /// leaves no range deletion, which a memtable would paint into its ranges and every later scan
    /// of its log would merge past.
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

    /// Every entry under `prefix`, by its whole key.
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

    /// Deletes every table of `generation`.
    pub(crate) fn tables_drop(&mut self, generation: i64) {
        self.clear(&Key::new(TABLES).ordinal(generation.cast_unsigned()));
    }

    /// Deletes every record `identity` holds in the active generation: every table's key starts
    /// with the identity.
    pub(crate) fn identity_clear(&mut self, identity: &str) -> Result<(), StorageError> {
        for table in Table::GENERATION {
            let prefix = self.scoped(table, identity)?;
            self.clear(&prefix);
        }
        Ok(())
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
        self.delete_range([TABLES].as_slice(), [TABLES + 1].as_slice());
    }

    /// Every entry the engine holds, labelled by keyspace, or by table under [`TABLES`].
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

/// The keyspace `key` lies in, or its table under [`TABLES`].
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
