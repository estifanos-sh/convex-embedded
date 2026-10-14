//! The sequenced protocol's wire fixtures (`wire` contract, D28): fixed messages of every form,
//! written by the shipped codec, and the digests both languages derive, one line each as
//! `name hex`. `tool contract` digests this output; `bench/walker.ts frames` prints the same lines
//! from the TypeScript port, so a codec or digest the two ports part on shows as a line.

use sequence::text::pages::Tree;
use sequence::text::pieces::Pieces;
use sequence::text::visible::Run;
use sequence::{
    Answer, Canon, Change, Claim, Diff, Digest, Edit, Entry, Id, Key, Kind, Memory, Op, Pager,
    Record, Scope, State, Step, Write, Writer,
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

#[expect(
    clippy::too_many_lines,
    reason = "one fixture per message form, spelled out"
)]
fn main() {
    let writer = Writer::replica("replica");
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
        Edit {
            path: Vec::new(),
            change: Change::Clear,
        },
    ];
    let record = Record {
        counter: 42,
        clock: 100,
        fields: vec![
            Write {
                field: b"notes:body".to_vec(),
                base: 9,
                view: [5; 32],
                cap: Some([7; 16]),
                edits: edits.clone(),
                sig: Some([3; 64]),
            },
            Write {
                field: b"notes:alpha".to_vec(),
                base: 0,
                view: Digest::text(None),
                cap: None,
                edits: edits[..1].to_vec(),
                sig: None,
            },
        ],
    };
    line("record", &record.encode());
    println!("commands {}", record.commands());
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
        Op::Clear,
    ];
    let entry = Entry {
        seq: 77,
        writer: Writer::deployment(),
        counter: 77,
        head_of: Some((writer, 5)),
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
    let merged = Entry {
        seq: 78,
        writer,
        counter: 6,
        head_of: None,
        ops: entry.ops[..1].to_vec(),
        ..entry
    };
    match Entry::decode(&merged.encode()) {
        Ok(read) => line("entry.merge", &read.encode()),
        Err(_) => println!("entry.merge refused"),
    }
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
    // Each answer read back and written again: the codec's decoder takes what its encoder writes.
    for (at, answer) in answers.iter().enumerate() {
        let Ok(read) = Answer::decode(&answer.encode()) else {
            println!("answer.{at} refused");
            continue;
        };
        line(&format!("answer.{at}"), &read.encode());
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
    line("writer.head", &Writer::head(writer, 5).0);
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
        // A pager that remembers an earlier state reaches the root one built afresh does.
        let mut remembering = Pager::remembering();
        remembering.root(&State::new(state.kind.clone()));
        line(&format!("remembered.{name}"), &remembering.root(&state));
        line(&format!("render.{name}"), &state.render(&[]).encode());
    }
    // A text paged through the store's port reaches the root a whole state's digest does.
    let text: String = (0..600u32)
        .filter_map(|at| char::from_u32(97 + at % 26))
        .collect();
    let empty = Memory::default();
    let mut memory = Memory::default();
    let scope = Scope::Field(b"notes:body".to_vec());
    let (top, count) = {
        let mut tree = Tree::new(&empty, scope.clone(), None, 0);
        let edited = tree
            .replace(
                0,
                0,
                &[Run {
                    first: id(250),
                    text: text.clone(),
                }],
            )
            .and_then(|()| tree.replace(100, 130, &[]));
        if edited.is_err() {
            println!("pages refused");
            return;
        }
        if tree.flush(&mut memory).is_err() {
            println!("pages refused");
            return;
        }
        (tree.top(), tree.count())
    };
    let reopened = Tree::new(&memory, scope, top, count);
    line("pages.text", &reopened.root());
    let mut state = State::new(Kind::Text);
    let ops = [
        Op::Insert {
            rank: 0,
            left: None,
            first: id(250),
            text,
        },
        Op::Delete {
            rank: 100,
            len: 30,
            first: id(350),
        },
    ];
    for (at, op) in ops.into_iter().enumerate() {
        let canon = Canon {
            path: Vec::new(),
            op,
            fixup: false,
        };
        if state
            .apply(&canon, (1, u32::try_from(at).unwrap_or(0)))
            .is_err()
        {
            println!("pager refused");
            return;
        }
    }
    let canonical = Pager::default().root(&state);
    line("pager.text", &canonical);
    let mut pieces = Pieces::new(10);
    line("pieces.whole", &pieces.root(&canonical));
    pieces.insert(3, id(500), "xy");
    pieces.insert(5, id(502), "z");
    pieces.delete(0, 2);
    pieces.insert(8, id(900), "é");
    pieces.delete(4, 3);
    line("pieces.edited", &pieces.root(&canonical));
    let mut back = Pieces::new(4);
    back.insert(2, id(7), "ab");
    back.delete(2, 2);
    line("pieces.back", &back.root(&canonical));
}
