//! The sequenced protocol's wire fixtures (`wire` contract, docs/spec/sync/contracts.yaml,
//! Identities): fixed messages of every form, written by the shipped codec, and the digests both
//! languages derive, one line each as `name hex`. `tools/generate.ts` digests this output;
//! `bench/walker.ts frames` prints the same lines from the TypeScript port, so a codec or digest
//! the two ports part on shows as a line.
use sequence::fold::Fold;
use sequence::{Change, Edit, Id, Key, Kind, Step, Writer};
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
    reason = "one fixture per seed shape, spelled out"
)]
fn seeds(writer: Writer) {
    let other = Writer::replica("other");
    let mark = |from: f64, key: &str, to: f64, value: Value| {
        object(vec![
            ("from", Value::Float64(from)),
            ("key", string(key)),
            ("to", Value::Float64(to)),
            ("value", value),
        ])
    };
    let rich = |text: &str, marks: Vec<Value>| {
        object(vec![("marks", Value::Array(marks)), ("text", string(text))])
    };
    let item = |body: Value| object(vec![("body", body)]);
    let list = |body: Kind| Kind::List(Box::new(Kind::Map(vec![("body".to_owned(), body)])));
    let typed = |words: &[&str]| words.iter().map(|word| (writer, string(word))).collect();
    for (name, kind, written) in [
        (
            "seed.text",
            Kind::Text,
            vec![(writer, string("hello")), (other, string("hel-lo!"))],
        ),
        (
            "seed.rich",
            Kind::Rich,
            vec![
                (
                    writer,
                    rich("hello", vec![mark(1.0, "b", 3.0, Value::Boolean(true))]),
                ),
                (
                    other,
                    rich("hel-lo", vec![mark(1.0, "b", 3.0, Value::Null)]),
                ),
            ],
        ),
        (
            "seed.nested",
            list(Kind::Text),
            vec![(
                writer,
                Value::Array(vec![item(string("ab")), item(string("cd"))]),
            )],
        ),
        (
            "seed.backward",
            Kind::Text,
            typed(&["a", "ba", "cba", "dcba"]),
        ),
        (
            "seed.deleted",
            Kind::Text,
            typed(&["a", "ab", "abc", "abcd", "abcde", "abde"]),
        ),
        (
            "seed.marks",
            Kind::Rich,
            vec![
                (writer, rich("hello", Vec::new())),
                (
                    writer,
                    rich("hello", vec![mark(0.0, "b", 2.0, Value::Boolean(true))]),
                ),
                (
                    other,
                    rich(
                        "hello",
                        vec![
                            mark(0.0, "b", 2.0, Value::Boolean(true)),
                            mark(2.0, "b", 5.0, string("red")),
                            mark(1.0, "c", 4.0, Value::Boolean(true)),
                        ],
                    ),
                ),
            ],
        ),
        (
            "seed.nestedrich",
            list(Kind::Rich),
            vec![(
                writer,
                Value::Array(vec![
                    item(rich("ab", vec![mark(0.0, "b", 1.0, Value::Boolean(true))])),
                    item(rich("cd", Vec::new())),
                ]),
            )],
        ),
    ] {
        let mut fold = Fold::new(kind, Fold::TOP);
        let mut clocks: Vec<(Writer, u64, u64)> = Vec::new();
        let mut seeded = Ok(());
        for (at, (by, value)) in written.iter().enumerate() {
            let held = clocks.iter().position(|(named, _, _)| named == by);
            let slot = held.unwrap_or_else(|| {
                clocks.push((*by, 0, 0));
                clocks.len() - 1
            });
            let (_, counter, clock) = &mut clocks[slot];
            *counter += 1;
            let (counter, mint) = (*counter, *clock);
            seeded = seeded
                .and_then(|()| fold.write(None, (by, counter), (by, mint), value))
                .and_then(|ops| {
                    *clock += ops.iter().map(sequence::fold::Op::minted).sum::<u64>();
                    fold.settle(by, counter, at as u64 + 1)
                });
        }
        match seeded.and_then(|()| fold.encode()) {
            Ok(bytes) => line(name, &bytes),
            Err(_) => println!("{name} refused"),
        }
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "one fixture per message form, spelled out"
)]
pub(crate) fn run() {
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
        string("issues|0123456789abcdef0123456789abcdef1c75"),
        string("é|0123456789abcdef0123456789abcdefec87"),
        string("issues|0123456789ABCDEF0123456789abcdef1c75"),
        string("issues|0123456789abcdef0123456789abcdef1c76"),
        string("a|b|0123456789abcdef0123456789abcdef1c75"),
        string("|0123456789abcdef0123456789abcdef1c75"),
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
    match Edit::decode(&Edit::bytes(&edits)) {
        Ok(read) => line("edits", &Edit::bytes(&read)),
        Err(_) => println!("edits refused"),
    }
    line("writer", &writer.0);
    line("writer.head", &Writer::head(writer, 5).0);
    println!("id {}", item.text());
    for (at, value) in values.iter().enumerate() {
        line(&format!("key.{at}"), &Key::of(value));
        line(&format!("value.{at}"), &value.encode());
    }
    seeds(writer);
}
