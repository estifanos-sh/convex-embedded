use std::collections::BTreeMap;

use sequence::text::pages::Builder;
use sequence::text::visible::Run;
use sequence::{Edit, Fix, Id, Kind, Record, Step, Writer};
use value::Value;

use super::copy::Copy;
use super::meta::{Meta, Pending, Replica, Unsent};
use super::text::{Prefix, Text};
use super::writes::Writes;
use crate::error::StorageError;
use crate::keyspace::merge::Place;
use crate::keyspace::table::Table;
use crate::keyspace::Keys;

/// The field store's records as the store's samples write them (`crate::store::records`): each
/// table through the writer the product fills it with, from fixed values.
pub(crate) struct Samples;

const IDENTITY: &str = "identity";
const TABLE: &str = "notes";
const ROW: &str = "notes|row";

impl Samples {
    fn kinds() -> Vec<Kind> {
        // One meta a kind, so every variant of the kind's codec is pinned.
        let every = |kind: &Kind| match kind {
            Kind::Text
            | Kind::Rich
            | Kind::List(_)
            | Kind::Tree(_)
            | Kind::Map(_)
            | Kind::Set
            | Kind::Count
            | Kind::Cell
            | Kind::Value => kind.clone(),
        };
        [
            Kind::Text,
            Kind::Rich,
            Kind::List(Box::new(Kind::Value)),
            Kind::Tree(Box::new(Kind::Map(vec![("body".to_owned(), Kind::Rich)]))),
            Kind::Map(vec![("count".to_owned(), Kind::Count)]),
            Kind::Set,
            Kind::Count,
            Kind::Cell,
            Kind::Value,
        ]
        .iter()
        .map(every)
        .collect()
    }

    fn id(clock: u64) -> Id {
        Id {
            writer: Writer::replica("deployment", "replica"),
            clock,
        }
    }

    fn prefix(keys: &Keys<'_>, field: &str) -> Result<Prefix, StorageError> {
        keys.field_prefix(Place {
            identity: IDENTITY,
            table: TABLE,
            row: ROW,
            field,
        })
    }

    /// Writes `table`'s samples.
    pub(crate) fn write(keys: &mut Keys<'_>, table: Table) -> Result<(), StorageError> {
        match table {
            Table::FieldMeta => Self::metas(keys),
            Table::FieldEvents => Self::events(keys),
            Table::FieldPages | Table::FieldCopy => Self::pages(keys, table),
            Table::FieldArchive => {
                let prefix = Self::prefix(keys, "body")?;
                keys.write(prefix.archived(3), Value::String("é".to_owned()).encode());
                Ok(())
            }
            Table::FieldRecords => Self::record(keys),
            Table::FieldReplica => {
                for writer in [Some(Writer::replica("deployment", "replica")), None] {
                    keys.field_replica_write(
                        IDENTITY,
                        &Replica {
                            writer,
                            next: 4,
                            clock: 9,
                        },
                    )?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn metas(keys: &mut Keys<'_>) -> Result<(), StorageError> {
        for (at, kind) in Self::kinds().into_iter().enumerate() {
            let field = format!("field{at}");
            let prefix = Self::prefix(keys, &field)?;
            let mut meta = Meta::new(kind, field.into_bytes());
            if at == 0 {
                meta.cap = Some([3; 16]);
                meta.seq = 7;
                meta.due = 7;
                meta.ready = true;
                meta.moved = true;
                meta.archived = 1;
                meta.generation = 2;
                meta.pending = BTreeMap::from([(
                    5,
                    Pending {
                        last: 4,
                        fixes: vec![Fix {
                            after: 4,
                            path: vec![Step::Key("items".to_owned()), Step::Item(Self::id(2))],
                            parent: Some(Self::id(1)),
                            pos: 3,
                            retract: true,
                        }],
                        deps: vec![4],
                    },
                )]);
                meta.next = 5;
                meta.frontier = vec![2, 4];
                meta.top = Some(([9; 32], 1));
                meta.count = 12;
                meta.own = BTreeMap::from([(3, (4, u32::MAX))]);
                meta.dirty = true;
                meta.root = 6;
            }
            keys.write(prefix.meta, meta.encode());
        }
        Ok(())
    }

    /// A text field's events as an edit writes them: an insertion, then a deletion.
    fn events(keys: &mut Keys<'_>) -> Result<(), StorageError> {
        let prefix = Self::prefix(keys, "body")?;
        let mut meta = Meta::new(Kind::Text, b"body".to_vec());
        meta.ready = true;
        let mut text = Text::open(keys, &prefix, meta)?;
        let mut writes = Writes::default();
        text.edit(keys, &prefix, &mut writes, 1, "héllo");
        text.edit(keys, &prefix, &mut writes, 2, "hlo");
        writes.apply(keys);
        Ok(())
    }

    /// A text field's visible pages and its copy, as a snapshot's install writes them.
    fn pages(keys: &mut Keys<'_>, table: Table) -> Result<(), StorageError> {
        let prefix = Self::prefix(keys, "body")?;
        let mut writes = Writes::default();
        if table == Table::FieldCopy {
            Copy::write(prefix.copy_of(1), "héllo", &mut writes);
        } else {
            let mut builder = Builder::default();
            builder.feed(&[Run {
                first: Self::id(1),
                text: "héllo".to_owned(),
            }]);
            let (_, _, pages) = builder.finish();
            for page in pages {
                writes.put(prefix.page(1, &page.id), page.encode());
            }
        }
        writes.apply(keys);
        Ok(())
    }

    fn record(keys: &mut Keys<'_>) -> Result<(), StorageError> {
        for sent in [true, false] {
            let counter = u64::from(sent);
            keys.field_record_write(
                IDENTITY,
                &Unsent {
                    record: Record {
                        counter,
                        clock: 3,
                        fields: vec![sequence::Write {
                            field: b"body".to_vec(),
                            base: 2,
                            cap: sent.then_some([1; 16]),
                            edits: vec![Edit {
                                path: Vec::new(),
                                change: sequence::Change::Insert {
                                    rank: 0,
                                    text: "é".to_owned(),
                                },
                            }],
                            sig: None,
                        }],
                    },
                    sent,
                    places: vec![(TABLE.to_owned(), ROW.to_owned(), "body".to_owned())],
                    left: 1,
                },
            )?;
        }
        Ok(())
    }
}
