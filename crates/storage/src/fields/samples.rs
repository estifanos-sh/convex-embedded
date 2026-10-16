use sequence::v2::{EditForm, Hashes, Interval, OpForm, Range, Tag, TextEdit, TextOp, Under};
use sequence::{direct, v2, Diff, Edit, Fix, Id, Kind, Own, Record, Row, State, Step, Writer};
use value::{Object, Value};

use super::codec::Codec;
use super::engine;
use super::meta::{Kept, Meta, Pending, Replica, Status, Unsent};
use super::paged::Paged;
use super::prefix::Prefix;
use super::records::Records;
use super::writes::Writes;
use crate::error::StorageError;
use crate::keyspace::fields::Place;
use crate::keyspace::table::Table;
use crate::keyspace::Keys;
use crate::types::push::Image;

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
            Table::FieldOrder | Table::FieldView | Table::FieldGone => Self::pages(keys, table),
            Table::FieldRecords => Self::record(keys),
            Table::FieldPending => Self::pending(keys),
            Table::FieldRows | Table::FieldBases => Self::whole(keys, table),
            Table::FieldPins => keys.field_pin_write(IDENTITY, "body", Some(7)),
            Table::FieldReplica => {
                for (writer, reclaimed) in
                    [(Some(Writer::replica("replica")), Some(3)), (None, None)]
                {
                    keys.field_replica_write(
                        IDENTITY,
                        &Replica {
                            writer,
                            next: 4,
                            clock: 9,
                            base: 2,
                            reclaimed,
                            low: 1,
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
                meta.generation = 2;
                meta.tick = 8;
                meta.version = 5;
                meta.tops = vec![1, 2, 3];
            }
            keys.write(prefix.meta, meta.encode());
        }
        Ok(())
    }

    /// A plain text's pages as feed steps write them: its first version, then a second that
    /// deletes, drops and places a Head's run, which retires pages of the first and, as a
    /// snapshot's swap does, a whole generation.
    fn pages(keys: &mut Keys<'_>, table: Table) -> Result<(), StorageError> {
        let prefix = Self::prefix(keys, "body")?;
        let mut staged = Writes::default();
        let mut text = v2::Text::new(0);
        let insert = TextOp::Insert {
            left: None,
            first: Self::id(1),
            text: "héllo".to_owned(),
        };
        text.apply(&OpForm::Text(insert), Tag::new(1, 0), None)
            .map_err(engine)?;
        // An override's branch of the run's codec, with the floor it stands on.
        text.order
            .update(0, 1, &mut |run| {
                let extra = run.extra();
                extra.under = Some(Under::Start);
                extra.pin = 1;
            })
            .map_err(engine)?;
        let mut paged = Paged::new(keys, &prefix, 1);
        paged.stamp(1);
        text.persist(&mut paged, &mut Hashes::default())
            .map_err(engine)?;
        paged.finish(&mut staged, None)?;
        std::mem::take(&mut staged).apply(keys);
        if table != Table::FieldOrder {
            let delete = TextOp::Delete(Interval {
                first: Self::id(2),
                last: Self::id(3),
            });
            text.apply(&OpForm::Text(delete), Tag::new(2, 0), None)
                .map_err(engine)?;
            text.order.drop_run(&Self::id(2), 1, 3).map_err(engine)?;
            let head = TextOp::Insert {
                left: Some(Self::id(1)),
                first: Id {
                    writer: Writer::head(Writer::replica("replica"), 4),
                    clock: 0,
                },
                text: "a".to_owned(),
            };
            text.apply(
                &OpForm::Text(head),
                Tag::new(4, 0),
                Some(Writer::replica("replica")),
            )
            .map_err(engine)?;
            let mut paged = Paged::new(keys, &prefix, 1);
            paged.stamp(2);
            text.persist(&mut paged, &mut Hashes::default())
                .map_err(engine)?;
            paged.drop_generation(0);
            paged.finish(&mut staged, None)?;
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
            resolved: Vec::new(),
        };
        let mut ops = Vec::new();
        direct(&mut state, &own, 1, &mut ops).map_err(engine)?;
        let prefix = Self::prefix(keys, "doc")?;
        match table {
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

    /// A field's records: a text's pending ones, with and without a kept after-image, and another
    /// kind's pending, doomed and refused ones.
    fn pending(keys: &mut Keys<'_>) -> Result<(), StorageError> {
        let prefix = Self::prefix(keys, "draft")?;
        let mut staged = Writes::default();
        let mut records = Records::default();
        records.put(
            &prefix,
            &mut staged,
            1,
            Pending {
                base: 3,
                pin: 2,
                clock: 4,
                resolved: Self::resolved(),
                ..Pending::default()
            },
        );
        records.put(
            &prefix,
            &mut staged,
            2,
            Pending {
                base: 3,
                pin: 3,
                clock: 6,
                resolved: Self::resolved(),
                image: Some(Value::String("ab".to_owned())),
                ..Pending::default()
            },
        );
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

    /// A plain text's record in the v2 form: an insert between two ids, and a delete.
    fn resolved() -> Vec<v2::Edit> {
        vec![
            v2::Edit {
                path: Vec::new(),
                form: EditForm::Text(TextEdit::Insert {
                    left: Some(Self::id(1)),
                    right: None,
                    first: Self::id(4),
                    text: "é".to_owned(),
                }),
            },
            v2::Edit {
                path: Vec::new(),
                form: EditForm::Text(TextEdit::Delete(Range {
                    first: Self::id(1),
                    last: Self::id(2),
                    frame: 1,
                })),
            },
        ]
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
                        since: 0,
                        fields: vec![sequence::Write {
                            field: b"body".to_vec(),
                            base: 2,
                            cap: sent.then_some([1; 16]),
                            edits: if sent {
                                sequence::Edits::Resolved(Self::resolved())
                            } else {
                                sequence::Edits::Positional {
                                    view: [4; 32],
                                    edits: vec![Edit {
                                        path: Vec::new(),
                                        change: sequence::Change::Insert {
                                            rank: 0,
                                            text: "é".to_owned(),
                                        },
                                    }],
                                }
                            },
                            sig: None,
                        }],
                    },
                    mutation: "runner:1".to_owned(),
                    status,
                    answered: sent,
                    places: vec![(TABLE.to_owned(), ROW.to_owned(), "body".to_owned())],
                    floors: vec![1],
                    left: 1,
                    kept: (status == Status::Sent).then(|| Kept {
                        time: 5.0,
                        images: vec![
                            Image::Value {
                                table: TABLE.to_owned(),
                                row_id: ROW.to_owned(),
                                value: Value::Object(Object::new()),
                                collaborative: vec!["body".to_owned()],
                                creation_time: 4.0,
                            },
                            Image::Deleted {
                                table: TABLE.to_owned(),
                                row_id: ROW.to_owned(),
                            },
                        ],
                    }),
                },
            )?;
        }
        Ok(())
    }
}
