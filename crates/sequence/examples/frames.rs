//! The sequenced protocol's wire fixtures (`wire` contract, D28): fixed messages of every form,
//! written by the shipped codec, and the digests both languages derive, one line each as
//! `name hex`. `tool contract` digests this output; `bench/walker.ts frames` prints the same lines
//! from the TypeScript port, so a codec or digest the two ports part on shows as a line.

use sequence::{
    Answer, Canon, Change, Claim, Diff, Digest, Edit, Entry, Id, Key, Kind, Op, Pager, Record,
    State, Step, Write, Writer,
};
use value::{Hex, Object, Value};

fn string(text: &str) -> Value {
    Value::String(text.to_owned())
}

fn object(fields: Vec<(&str, Value)>) -> Value {
    Value::Object(fields.into_iter().collect::<Object>())
}

fn line(name: &str, bytes: &[u8]) {
    println!("{name} {}", Hex::encode(bytes));
}

fn main() {
    let writer = Writer::replica("deployment", "replica");
    let id = |clock: u64| Id { writer, clock };
    let item = id(7);
    let values = [
        Value::Null,
        Value::Boolean(false),
        Value::Boolean(true),
        Value::Int64(-129),
        Value::Int64(70_000),
        Value::Float64(-1.5),
        Value::Float64(0.0),
        Value::Float64(1e21),
        string("b\0c"),
        Value::Bytes(vec![0, 255]),
        Value::Array(vec![Value::Int64(1), string("x")]),
        object(vec![("", Value::Null), ("z", Value::Float64(2.0))]),
    ];
    let edits = vec![
        Edit {
            path: Vec::new(),
            change: Change::Insert {
                rank: 3,
                text: "héllo".to_owned(),
            },
        },
        Edit {
            path: vec![Step::Key("title".to_owned())],
            change: Change::Delete { rank: 1, len: 2 },
        },
        Edit {
            path: vec![Step::Key("title".to_owned())],
            change: Change::Mark {
                from: 0,
                to: 4,
                key: "b".to_owned(),
                value: Some(Value::Boolean(true)),
                covers: vec![(id(1), 2), (id(9), 2)],
            },
        },
        Edit {
            path: vec![Step::Key("blocks".to_owned())],
            change: Change::Place {
                parent: Some(item),
                rank: 0,
                values: vec![object(vec![("type", string("p"))])],
            },
        },
        Edit {
            path: vec![Step::Key("blocks".to_owned()), Step::Item(item)],
            change: Change::Retract {
                parent: None,
                rank: 2,
                id: id(8),
            },
        },
        Edit {
            path: Vec::new(),
            change: Change::Move {
                from: None,
                at: 1,
                to: Some(item),
                rank: 0,
                id: id(5),
            },
        },
        Edit {
            path: Vec::new(),
            change: Change::Assign {
                key: "k".to_owned(),
                value: Value::Int64(1),
            },
        },
        Edit {
            path: Vec::new(),
            change: Change::Unset {
                key: "k".to_owned(),
            },
        },
        Edit {
            path: Vec::new(),
            change: Change::Add { value: string("m") },
        },
        Edit {
            path: Vec::new(),
            change: Change::Remove { value: string("m") },
        },
        Edit {
            path: Vec::new(),
            change: Change::Count { delta: -3 },
        },
        Edit {
            path: Vec::new(),
            change: Change::Cell { value: Value::Null },
        },
    ];
    let record = Record {
        counter: 42,
        clock: 100,
        fields: vec![
            Write {
                field: b"notes:body".to_vec(),
                base: 9,
                cap: Some([7; 16]),
                edits: edits.clone(),
                sig: Some([3; 64]),
            },
            Write {
                field: b"notes:alpha".to_vec(),
                base: 0,
                cap: None,
                edits: edits[..1].to_vec(),
                sig: None,
            },
        ],
    };
    line("record", &record.encode());
    let ops = vec![
        Op::Insert {
            rank: 0,
            left: None,
            first: id(1),
            text: "ab".to_owned(),
        },
        Op::Delete {
            rank: 1,
            len: 1,
            first: id(2),
        },
        Op::Mark {
            rank: 0,
            len: 1,
            key: "c".to_owned(),
            value: None,
            first: id(1),
            last: id(1),
        },
        Op::Place {
            parent: None,
            rank: 0,
            left: Some(item),
            items: vec![(id(3), Some(Value::Int64(4))), (id(4), None)],
        },
        Op::Unplace {
            parent: Some(item),
            rank: 0,
            len: 2,
            first: id(3),
            retract: true,
        },
        Op::Assign {
            key: "k".to_owned(),
            value: Value::Float64(0.5),
        },
        Op::Unset {
            key: "k".to_owned(),
        },
        Op::Add {
            value: Value::Bytes(vec![1]),
        },
        Op::Remove {
            value: Value::Bytes(vec![1]),
        },
        Op::Count { value: 12.0 },
        Op::Cell { value: string("v") },
    ];
    let entry = Entry {
        seq: 77,
        writer: Writer::deployment(),
        counter: 77,
        root: Digest::text(None),
        ops: ops
            .into_iter()
            .enumerate()
            .map(|(at, op)| Canon {
                path: vec![Step::Key("f".to_owned())],
                op,
                fixup: at % 2 == 1,
            })
            .collect(),
    };
    line("entry", &entry.encode());
    let answers = [
        Answer::Merge { counter: 1 },
        Answer::Head { counter: 2 },
        Answer::None { counter: 3 },
        Answer::Rejected {
            counter: 4,
            data: Some(object(vec![("code", string("NOPE"))])),
        },
        Answer::Rejected {
            counter: 5,
            data: None,
        },
        Answer::Acked { counter: 6 },
        Answer::OutOfOrder {
            counter: 9,
            ready_through: 7,
        },
        Answer::Clock {
            counter: 10,
            clock: 1 << 40,
        },
    ];
    for (at, answer) in answers.iter().enumerate() {
        line(&format!("answer.{at}"), &answer.encode());
    }
    let claim = Claim {
        deployment: b"deployment",
        replica: b"replica",
        mutation: 42,
        fingerprint: b"fingerprint",
        runtime: b"node",
        function: b"notes:edit",
        args: &Value::Array(vec![string("a")]).encode(),
        id_paths: &[],
        time: 1_700_000_000_000,
        seed: b"seed",
        schedules: &[],
        uploads: &[],
        revisions: &[],
        inserts: &[],
    };
    line("claim", &claim.digest(&record));
    line("writer", &writer.0);
    println!("id {}", item.text());
    for (at, value) in values.iter().enumerate() {
        line(&format!("key.{at}"), &Key::of(value));
    }
    for (name, kind, written) in [
        ("text", Kind::Text, string("hello")),
        (
            "rich",
            Kind::Rich,
            object(vec![
                (
                    "marks",
                    Value::Array(vec![object(vec![
                        ("from", Value::Float64(1.0)),
                        ("key", string("b")),
                        ("to", Value::Float64(3.0)),
                        ("value", Value::Boolean(true)),
                    ])]),
                ),
                ("text", string("hello")),
            ]),
        ),
        (
            "list",
            Kind::List(Box::new(Kind::Map(Vec::new()))),
            Value::Array(vec![object(vec![("v", Value::Int64(1))])]),
        ),
        (
            "ids",
            Kind::List(Box::new(Kind::Value)),
            Value::Array(vec![string("a"), string("b"), string("a")]),
        ),
        (
            "tree",
            Kind::Tree(Box::new(Kind::Map(Vec::new()))),
            Value::Array(vec![object(vec![(
                "children",
                Value::Array(vec![object(Vec::new())]),
            )])]),
        ),
        (
            "map",
            Kind::Map(vec![("tags".to_owned(), Kind::Set)]),
            object(vec![
                ("a", Value::Int64(1)),
                ("bb", Value::Null),
                ("tags", Value::Array(values.to_vec())),
            ]),
        ),
        ("count", Kind::Count, Value::Float64(5.0)),
        ("cell", Kind::Cell, object(vec![("x", Value::Null)])),
    ] {
        let mut state = State::new(kind);
        let Ok(edits) = Diff::edits(&state, &written, writer, 1000) else {
            println!("{name} refused");
            continue;
        };
        let own = sequence::Own {
            counter: 1,
            base: 0,
            clock: 1000,
            writer,
            edits,
            fixes: Vec::new(),
        };
        let mut ops = Vec::new();
        if sequence::direct(&mut state, &own, 1, &mut ops).is_err() {
            println!("{name} refused");
            continue;
        }
        line(&format!("edits.{name}"), &Edit::bytes(&own.edits));
        line(&format!("root.{name}"), &Pager::default().root(&state));
        line(&format!("render.{name}"), &state.render(&[]).encode());
    }
}
