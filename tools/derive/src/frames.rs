//! The sequenced protocol's wire fixtures (`wire` contract, docs/spec/sync/contracts.yaml,
//! Identities): fixed messages of every form, written by the shipped codec, and the digests both
//! languages derive, one line each as `name hex`. `tools/generate.ts` digests this output.
use sequence::{Key, Writer};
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

pub(crate) fn run() {
    let writer = Writer::replica("replica");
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
    line("born.apart", &sequence::chunk::fold::APART.to_be_bytes());
    line("writer", &writer.0);
    line("writer.head", &Writer::head(writer, 5).0);
    for (at, value) in values.iter().enumerate() {
        line(&format!("key.{at}"), &Key::of(value));
        line(&format!("value.{at}"), &value.encode());
    }
}
