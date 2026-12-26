//! The sequenced protocol's wire fixtures (`wire` contract, docs/spec/sync/contracts.yaml,
//! Identities): fixed messages of every form, written by the shipped codec, and the digests both
//! languages derive, one line each as `name hex`. `tools/generate.ts` digests this output.
use sequence::{Change, Edit, Id, Key, Step, Writer};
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
}
