use sequence::v2::{
    EditForm, Hashes, Interval, OpForm, Placing, Range, Tag, TextEdit, TextOp, Under,
};
use sequence::{v2, Diff, Edit, Id, Kind, Record, Step, Writer};
use value::{Object, Value};

use super::engine;
use super::meta::{Drawn, Kept, Meta, Pending, Replica, Status, Unsent};
use super::paged::Paged;
use super::prefix::Prefix;
use super::records::Records;
use super::steps::{Item, Step as Logged};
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
            Table::FieldOrder | Table::FieldView | Table::FieldGone | Table::FieldRuns => {
                Self::pages(keys, table)
            }
            Table::FieldRecords => Self::record(keys),
            Table::FieldPending => Self::pending(keys),
            Table::FieldPins => keys.field_pin_write(IDENTITY, "body", Some(7)),
            Table::FieldSteps => Self::steps(keys),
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

    /// What a field keeps beside its tops, from a list whose item holds a text: the item's
    /// directory key among those an open restores.
    fn lists() -> Result<Vec<u8>, StorageError> {
        let kind = Kind::List(Box::new(Kind::Map(vec![("body".to_owned(), Kind::Text)])));
        let mut field = v2::Field::new(&kind).map_err(engine)?;
        let item = Value::Object(Object::from([("body", Value::String("b".to_owned()))]));
        let writer = Writer::replica("replica");
        let changes = Diff::edits(&field, &Value::Array(vec![item]), writer, 1).map_err(engine)?;
        let placing = Placing {
            writer,
            base: 0,
            pin: 0,
            seq: 1,
            own: true,
            names: false,
        };
        field
            .resolve(changes, &placing, &mut v2::Mint::new(writer, 1))
            .map_err(engine)?;
        Ok(field.lists())
    }

    fn metas(keys: &mut Keys<'_>) -> Result<(), StorageError> {
        let lists = Self::lists()?;
        for (at, kind) in Self::kinds().into_iter().enumerate() {
            let field = format!("field{at}");
            let prefix = Self::prefix(keys, &field)?;
            let mut meta = Meta::new(kind, field.into_bytes());
            if at == 0 {
                meta.cap = Some([3; 16]);
                meta.seq = 7;
                meta.mark = Some([4; 16]);
                meta.due = 7;
                meta.ready = true;
                meta.generation = 2;
                meta.version = 5;
                meta.tops = vec![1, 2, 3];
                meta.lists.clone_from(&lists);
                meta.checkpoint = 4;
                meta.logged = 40;
                meta.cost = 900;
                meta.overlay = Some(Drawn {
                    version: 5,
                    stamp: 2,
                    tops: vec![4, 5, 6],
                    lists: lists.clone(),
                    through: 9,
                });
                meta.past = 12;
                meta.weight = 40;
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
                let branch = run.extra().branch();
                branch.under = Some(Under::Start);
                branch.pin = 1;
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
            Self::field(keys, &mut staged)?;
            Self::tree(keys, &mut staged)?;
        }
        staged.apply(keys);
        Ok(())
    }

    /// A tree's pages: a node holding a child, so its directory files a sibling list beside the
    /// root's and the runs naming which list holds each placement.
    fn tree(keys: &mut Keys<'_>, staged: &mut Writes) -> Result<(), StorageError> {
        let prefix = Self::prefix(keys, "outline")?;
        let kind = Kind::Tree(Box::new(Kind::Map(vec![("n".to_owned(), Kind::Count)])));
        let mut field = v2::Field::new(&kind).map_err(engine)?;
        let child = Value::Object(Object::from([("n", Value::Float64(2.0))]));
        let node = Value::Object(Object::from([
            ("n", Value::Float64(1.0)),
            ("children", Value::Array(vec![child])),
        ]));
        let writer = Writer::replica("replica");
        let changes = Diff::edits(&field, &Value::Array(vec![node]), writer, 1).map_err(engine)?;
        let placing = Placing {
            writer,
            base: 0,
            pin: 0,
            seq: 1,
            own: true,
            names: false,
        };
        field
            .resolve(changes, &placing, &mut v2::Mint::new(writer, 1))
            .map_err(engine)?;
        let mut paged = Paged::new(keys, &prefix, 1);
        paged.stamp(1);
        field
            .persist(&mut paged, &mut Hashes::default())
            .map_err(engine)?;
        paged.finish(staged, None)
    }

    /// Another kind's pages: a map whose set's pages its directory entry holds, beside an empty
    /// text's entry, which holds none.
    fn field(keys: &mut Keys<'_>, staged: &mut Writes) -> Result<(), StorageError> {
        let prefix = Self::prefix(keys, "doc")?;
        let kind = Kind::Map(vec![
            ("tags".to_owned(), Kind::Set),
            ("body".to_owned(), Kind::Text),
        ]);
        let mut field = v2::Field::new(&kind).map_err(engine)?;
        let tags = v2::Op {
            path: vec![Step::Key("tags".to_owned())],
            form: OpForm::Keyed(v2::KeyedEdit::Add {
                value: Value::String("tag".to_owned()),
            }),
        };
        field.apply(&tags, Tag::new(1, 0), None).map_err(engine)?;
        let mut paged = Paged::new(keys, &prefix, 1);
        paged.stamp(1);
        field
            .persist(&mut paged, &mut Hashes::default())
            .map_err(engine)?;
        paged.finish(staged, None)
    }
    /// A field's records: a text's pending ones, with and without a kept after-image, and another
    /// kind's.
    fn pending(keys: &mut Keys<'_>) -> Result<(), StorageError> {
        let prefix = Self::prefix(keys, "draft")?;
        let mut staged = Writes::default();
        let mut records = Records::default();
        records.put(
            (keys, &prefix, &mut staged),
            1,
            Pending {
                base: 3,
                pin: 2,
                clock: 4,
                edits: Pending::encoded(&Self::resolved()),
                ..Pending::default()
            },
        )?;
        records.put(
            (keys, &prefix, &mut staged),
            2,
            Pending {
                base: 3,
                pin: 3,
                clock: 6,
                edits: Pending::encoded(&Self::resolved()),
                authored: 2,
                tops: vec![1, 2, 3],
                from: 1,
                settled: Some(5),
                refused: Some(7),
                image: Some(Some(Value::String("ab".to_owned()))),
            },
        )?;
        let prefix = Self::prefix(keys, "doc")?;
        records.put(
            (keys, &prefix, &mut staged),
            3,
            Pending {
                base: 6,
                pin: 6,
                clock: 11,
                edits: Pending::encoded(&[
                    v2::Edit {
                        path: vec![Step::Key("items".to_owned())],
                        form: EditForm::List(v2::ListEdit::Move {
                            item: Self::id(2),
                            leaves: Self::id(2),
                            parent: None,
                            left: Some(Self::id(1)),
                            value: None,
                        }),
                    },
                    v2::Edit {
                        path: vec![Step::Key("tags".to_owned())],
                        form: EditForm::Keyed(v2::KeyedEdit::Add {
                            value: Value::Int64(1),
                        }),
                    },
                ]),
                image: Some(Some(Value::Object(Object::from([(
                    "items",
                    Value::Array(Vec::new()),
                )])))),
                ..Pending::default()
            },
        )?;
        staged.apply(keys);
        Ok(())
    }

    /// Steps past a checkpoint: one of another writer's entry and an own record's placement
    /// by a replica, and one with neither author nor items.
    fn steps(keys: &mut Keys<'_>) -> Result<(), StorageError> {
        let prefix = Self::prefix(keys, "body")?;
        let mut staged = Writes::default();
        let writer = Writer::replica("replica");
        let step = Logged {
            author: Some(writer),
            pin: 3,
            items: vec![
                Item::Apply {
                    seq: 4,
                    owner: Some(writer),
                    ops: vec![v2::Op {
                        path: Vec::new(),
                        form: OpForm::Text(TextOp::Delete(Interval {
                            first: Self::id(1),
                            last: Self::id(2),
                        })),
                    }],
                },
                Item::Place {
                    placing: Placing {
                        writer,
                        base: 3,
                        pin: 2,
                        seq: 5,
                        own: true,
                        names: true,
                    },
                    minter: writer,
                    clock: 4,
                    edits: Self::resolved(),
                },
            ],
        };
        step.put(&prefix, &mut staged, 5);
        Logged::default().put(&prefix, &mut staged, 6);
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
            keys.field_record_author(
                IDENTITY,
                &Unsent {
                    record: Record {
                        counter,
                        clock: 3,
                        since: 0,
                        fields: vec![sequence::Write {
                            field: b"body".to_vec(),
                            base: 2,
                            cap: sent.then_some(sequence::Capability {
                                seq: 2,
                                seal: [1; 16],
                            }),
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
            if sent {
                keys.field_record_answered(IDENTITY, counter)?;
            }
        }
        Ok(())
    }
}
