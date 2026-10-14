use sequence::text::pages::Builder;
use sequence::text::visible::Run;
use sequence::{direct, Diff, Edit, Fix, Id, Kind, Own, Record, Row, State, Step, Writer};
use value::{Object, Value};

use super::codec::Codec;
use super::copy::Copy;
use super::meta::{Meta, Pending, Replica, Status, Unsent};
use super::records::Records;
use super::text::{engine, Prefix, Text};
use super::writes::Writes;
use crate::error::StorageError;
use crate::keyspace::fields::Place;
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
            writer: Writer::replica("replica"),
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
            Table::FieldPending => Self::pending(keys),
            Table::FieldAnchor => {
                let prefix = Self::prefix(keys, "body")?;
                let mut staged = Writes::default();
                Copy::write(prefix.anchor, "héllo", &mut staged);
                staged.apply(keys);
                Ok(())
            }
            Table::FieldState | Table::FieldRows | Table::FieldBases => Self::whole(keys, table),
            Table::FieldPins => keys.field_pin_write(IDENTITY, "body", Some(7)),
            Table::FieldReplica => {
                for writer in [Some(Writer::replica("replica")), None] {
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
                meta.archived = 1;
                meta.generation = 2;
                meta.tick = 8;
                meta.next = 5;
                meta.frontier = vec![2, 4];
                meta.top = Some(([9; 32], 1));
                meta.count = 12;
                meta.dirty = true;
                meta.root = 6;
                meta.anchor = Some(vec![2, 4]);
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
        let mut staged = Writes::default();
        text.edit(keys, &prefix, &mut staged, 1, "héllo", 0)?;
        text.edit(keys, &prefix, &mut staged, 2, "hlo", 5)?;
        staged.apply(keys);
        Ok(())
    }

    /// A text field's visible pages and its copy, as a snapshot's install writes them.
    fn pages(keys: &mut Keys<'_>, table: Table) -> Result<(), StorageError> {
        let prefix = Self::prefix(keys, "body")?;
        let mut staged = Writes::default();
        if table == Table::FieldCopy {
            Copy::write(prefix.copy_of(1), "héllo", &mut staged);
        } else {
            let mut builder = Builder::default();
            builder.feed(&[Run {
                first: Self::id(1),
                text: "héllo".to_owned(),
            }]);
            let (_, _, pages) = builder.finish();
            for page in pages {
                staged.put(prefix.page(1, &page.id), page.encode());
            }
        }
        staged.apply(keys);
        Ok(())
    }

    /// A document of every container kind, written once by the write law, as its canonical
    /// state, its entry with the record it merged and without, and a base.
    fn whole(keys: &mut Keys<'_>, table: Table) -> Result<(), StorageError> {
        let kind = Kind::Map(vec![
            ("body".to_owned(), Kind::Rich),
            (
                "items".to_owned(),
                Kind::List(Box::new(Kind::Map(vec![("n".to_owned(), Kind::Count)]))),
            ),
            ("ids".to_owned(), Kind::List(Box::new(Kind::Value))),
            (
                "tree".to_owned(),
                Kind::Tree(Box::new(Kind::Map(Vec::new()))),
            ),
            ("tags".to_owned(), Kind::Set),
            ("cell".to_owned(), Kind::Cell),
            ("unset".to_owned(), Kind::Cell),
        ]);
        let mark = Value::Object(Object::from([
            ("from", Value::Float64(0.0)),
            ("key", Value::String("bold".to_owned())),
            ("to", Value::Float64(1.0)),
            ("value", Value::Boolean(true)),
        ]));
        let written = Value::Object(Object::from([
            (
                "body",
                Value::Object(Object::from([
                    ("marks", Value::Array(vec![mark])),
                    ("text", Value::String("hé".to_owned())),
                ])),
            ),
            (
                "items",
                Value::Array(vec![Value::Object(Object::from([
                    ("n", Value::Float64(2.0)),
                    ("title", Value::String("a".to_owned())),
                ]))]),
            ),
            (
                "ids",
                Value::Array(vec![
                    Value::String("a".to_owned()),
                    Value::String("b".to_owned()),
                ]),
            ),
            (
                "tree",
                Value::Array(vec![Value::Object(Object::from([(
                    "children",
                    Value::Array(vec![Value::Object(Object::from([(
                        "children",
                        Value::Array(Vec::new()),
                    )]))]),
                )]))]),
            ),
            ("tags", Value::Array(vec![Value::String("x".to_owned())])),
            ("cell", Value::Int64(3)),
            ("plain", Value::Null),
        ]));
        let writer = Writer::replica("replica");
        let mut state = State::new(kind);
        let edits = Diff::edits(&state, &written, writer, 1).map_err(engine)?;
        let own = Own {
            counter: 1,
            base: 0,
            clock: 1,
            writer,
            edits,
            fixes: Vec::new(),
        };
        let mut ops = Vec::new();
        direct(&mut state, &own, 1, &mut ops).map_err(engine)?;
        let prefix = Self::prefix(keys, "doc")?;
        match table {
            Table::FieldState => keys.write(prefix.state, Codec::state(&state)),
            Table::FieldBases => keys.write(Prefix::at(&prefix.bases, 1), Codec::state(&state)),
            _ => {
                for (seq, own) in [(1, Some(own)), (2, None)] {
                    let row = Row {
                        seq,
                        writer,
                        counter: seq,
                        head_of: (seq == 2).then_some((writer, 1)),
                        ops: ops.clone(),
                        own,
                    };
                    keys.write(Prefix::at(&prefix.rows, seq), Codec::row(&row));
                }
            }
        }
        Ok(())
    }

    /// A field's records: a text's pending one and one the feed placed, and another kind's
    /// pending, doomed and refused ones.
    fn pending(keys: &mut Keys<'_>) -> Result<(), StorageError> {
        let prefix = Self::prefix(keys, "draft")?;
        let mut staged = Writes::default();
        let mut records = Records::default();
        let text = |settled: Option<u64>, place: u32| Pending {
            first: 3,
            last: 4,
            place,
            reauthored: settled.is_none(),
            authored: 1,
            settled,
            ..Pending::default()
        };
        records.put(&prefix, &mut staged, 1, text(None, u32::MAX));
        records.put(&prefix, &mut staged, 2, text(Some(5), 6));
        let prefix = Self::prefix(keys, "doc")?;
        let whole = |doomed: Option<u64>, settled: Option<u64>| Pending {
            base: 6,
            clock: 11,
            edits: vec![Edit {
                path: vec![Step::Key("items".to_owned())],
                change: sequence::Change::Place {
                    parent: None,
                    rank: 0,
                    values: vec![Value::Int64(1)],
                },
            }],
            fixes: vec![Fix {
                after: 4,
                path: vec![Step::Key("items".to_owned()), Step::Item(Self::id(2))],
                parent: Some(Self::id(1)),
                pos: 3,
                retract: true,
            }],
            authored: 2,
            doomed,
            settled,
            ..Pending::default()
        };
        records.put(&prefix, &mut staged, 3, whole(None, None));
        records.put(&prefix, &mut staged, 4, whole(Some(3), None));
        records.put(&prefix, &mut staged, 5, whole(None, Some(3)));
        staged.apply(keys);
        Ok(())
    }

    fn record(keys: &mut Keys<'_>) -> Result<(), StorageError> {
        for (counter, status) in [(0, Status::Held), (1, Status::Sent), (2, Status::Again)] {
            let sent = status != Status::Held;
            keys.field_record_write(
                IDENTITY,
                &Unsent {
                    record: Record {
                        counter,
                        clock: 3,
                        fields: vec![sequence::Write {
                            field: b"body".to_vec(),
                            base: 2,
                            view: [4; 32],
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
                    mutation: "runner:1".to_owned(),
                    status,
                    answered: sent,
                    places: vec![(TABLE.to_owned(), ROW.to_owned(), "body".to_owned())],
                    left: 1,
                },
            )?;
        }
        Ok(())
    }
}
