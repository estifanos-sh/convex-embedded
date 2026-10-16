//! The sequenced protocol's wire fixtures (`wire` contract, D28): fixed messages of every form,
//! written by the shipped codec, and the digests both languages derive, one line each as
//! `name hex`. `tool contract` digests this output; `bench/walker.ts frames` prints the same lines
//! from the TypeScript port, so a codec or digest the two ports part on shows as a line.

use sequence::text::pages::Tree;
use sequence::text::pieces::Pieces;
use sequence::text::visible::Run;
use sequence::v2::{
    self, Content, EditForm, Interval, KeyedEdit, ListEdit, ListOp, MarkEdit, MarkOp, OpForm,
    Range, TextEdit, TextOp,
};
use sequence::{
    Answer, Canon, Change, Claim, Diff, Digest, Edit, Edits, Entry, Id, Key, Kind, Memory, Op, Own,
    Pager, Record, Scope, State, Step, Write, Writer,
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

/// Snapshot pages cross the wire: a rich text's order, view and mark pages as one version writes
/// them, its runs carrying every field the run codec holds, an override with the floor it stands
/// on among them. Each page is a line, its tree's pages top down.
fn pages(writer: Writer) {
    let id = |clock: u64| Id { writer, clock };
    let mut text = v2::Text::rich(3);
    let ops = [
        OpForm::Text(TextOp::Insert {
            left: None,
            first: id(1),
            text: "héllo".to_owned(),
        }),
        OpForm::Text(TextOp::Insert {
            left: Some(id(2)),
            first: id(10),
            text: "ab".to_owned(),
        }),
        OpForm::Mark(MarkOp {
            interval: Interval {
                first: id(1),
                last: id(2),
            },
            key: "b".to_owned(),
            value: Some(Value::Boolean(true)),
        }),
        OpForm::Text(TextOp::Delete(Interval {
            first: id(4),
            last: id(4),
        })),
    ];
    for (seq, op) in (1u64..).zip(&ops) {
        if text.apply(op, v2::Tag::new(seq, 0), None).is_err() {
            println!("pages.v2 refused");
            return;
        }
    }
    let owned = text.order.update(0, 1, &mut |run| {
        let extra = run.extra();
        extra.under = Some(v2::Under::After(id(9)));
        extra.pin = 7;
        extra.owner = Some(Writer::deployment());
        extra.authored.push((writer, 3));
    });
    let moved = text.order.update(5, 6, &mut |run| {
        let extra = run.extra();
        extra.under = Some(v2::Under::Start);
        extra.pin = 3;
        extra.item = Some(id(30));
        extra.next = Some(id(31));
        extra.latest = Some(id(32));
        extra.retracted = Some(v2::Tag::new(5, 1));
    });
    let mut memory = v2::Memory::new();
    memory.stamp(1);
    let (Ok(()), Ok(())) = (owned, moved) else {
        println!("pages.v2 refused");
        return;
    };
    let Ok(roots) = text.persist(&mut memory, &mut v2::Hashes::default()) else {
        println!("pages.v2 refused");
        return;
    };
    let top = |item: Option<&v2::Item>| match item.map(|item| &item.node) {
        Some(v2::Node::Page(key)) => Some(key.clone()),
        _ => None,
    };
    let trees = [
        ("order", roots.order.as_ref().map(|child| child.key.clone())),
        ("view", top(roots.view.as_ref())),
        ("marks", top(roots.marks.as_ref())),
    ];
    for (tree, key) in trees {
        let mut stack: Vec<v2::Key> = key.into_iter().collect();
        let mut at = 0;
        while let Some(key) = stack.pop() {
            let Ok(page) = v2::Nodes::read(&memory, &key) else {
                println!("page.{tree} refused");
                return;
            };
            line(&format!("page.{tree}.{at}"), &page.encode());
            at += 1;
            // A group's pages share its key, which their parent names once a page.
            let mut push = |child: &v2::Key| {
                if stack.last() != Some(child) {
                    stack.push(child.clone());
                }
            };
            match &*page {
                v2::Page::Order(order) => {
                    if let v2::Body::Branch(children) = &order.body {
                        for child in children.iter().rev() {
                            push(&child.key);
                        }
                    }
                }
                v2::Page::View(view) => {
                    for item in view.items.iter().rev() {
                        if let v2::Node::Page(child) = &item.node {
                            push(child);
                        }
                    }
                }
            }
        }
    }
}

/// One write of `value` onto `field` as a device authors it: its base projected, its changes
/// renumbered to the record's mint walk, then resolved; the field's value after it.
fn wrote(
    field: &mut v2::Field,
    value: &Value,
    writer: Writer,
    clock: &mut u64,
    name: &str,
) -> Option<Value> {
    let out = (|| -> Result<Value, sequence::Error> {
        let state = field.project()?;
        let mut changes = Diff::edits(&state, value, writer, *clock)?;
        line(&format!("field.{name}.diff"), &Edit::bytes(&changes));
        v2::Mint::renumber(&mut changes, writer, *clock);
        line(&format!("field.{name}.renumbered"), &Edit::bytes(&changes));
        let placing = v2::Placing {
            writer,
            base: 0,
            pin: 0,
            seq: v2::FOLD + 1,
            own: true,
            names: false,
        };
        let mut mint = v2::Mint::new(writer, *clock);
        let edits = field.resolve(&changes, &placing, &mut mint)?;
        *clock = mint.clock;
        let mut bytes = value::Writer::new();
        for edit in &edits {
            edit.write(&mut bytes);
        }
        line(&format!("field.{name}.edits"), &bytes.finish());
        line(
            &format!("field.{name}.root"),
            &field.root(&mut v2::Hashes::default())?,
        );
        field.value()
    })();
    match out {
        Ok(rendered) => {
            line(&format!("field.{name}.value"), &rendered.encode());
            Some(rendered)
        }
        Err(sequence::Error::Limit(_)) => {
            println!("field.{name} limitExceeded");
            None
        }
        Err(_) => {
            println!("field.{name} refused");
            None
        }
    }
}

/// A document of every kind written through the write law onto a v2 field (a move and items it
/// places in one write), written to pages and opened again; and a tree whose merge would render
/// past Convex's nesting bound.
fn persisted(writer: Writer) {
    let block = |body: &str, children: Vec<Value>| {
        object(vec![
            ("body", string(body)),
            ("children", Value::Array(children)),
        ])
    };
    let kind = Kind::Map(vec![
        (
            "blocks".to_owned(),
            Kind::Tree(Box::new(Kind::Map(vec![("body".to_owned(), Kind::Text)]))),
        ),
        ("n".to_owned(), Kind::Count),
        ("tags".to_owned(), Kind::Set),
    ]);
    let Ok(mut field) = v2::Field::new(&kind) else {
        println!("field refused");
        return;
    };
    let mut clock = 1000;
    let first = object(vec![
        (
            "blocks",
            Value::Array(vec![
                block("a", vec![block("b", Vec::new())]),
                block("c", Vec::new()),
            ]),
        ),
        ("n", Value::Float64(2.0)),
        ("plain", string("x")),
        ("tags", Value::Array(vec![string("t")])),
    ]);
    let Some(rendered) = wrote(&mut field, &first, writer, &mut clock, "first") else {
        return;
    };
    let Some(Value::Array(blocks)) = rendered.get("blocks").cloned() else {
        println!("field refused");
        return;
    };
    let mut moved = blocks.into_iter().rev().collect::<Vec<_>>();
    moved.push(block("d", vec![block("e", Vec::new())]));
    let second = object(vec![
        ("blocks", Value::Array(moved)),
        ("n", Value::Float64(5.0)),
        ("plain", string("y")),
        ("tags", Value::Array(vec![string("t"), string("u")])),
    ]);
    if wrote(&mut field, &second, writer, &mut clock, "second").is_none() {
        return;
    }
    let mut memory = v2::Memory::default();
    memory.stamp(1);
    let Ok(tops) = field.persist(&mut memory, &mut v2::Hashes::default()) else {
        println!("field.persist refused");
        return;
    };
    line("field.tops", &tops);
    match v2::Field::open(&kind, &memory, &tops)
        .and_then(|mut opened| Ok((opened.value()?, opened.root(&mut v2::Hashes::default())?)))
    {
        Ok((value, root)) => {
            line("field.opened", &value.encode());
            line("field.opened.root", &root);
        }
        Err(_) => println!("field.opened refused"),
    }
    let tree = Kind::Tree(Box::new(Kind::Map(Vec::new())));
    let Ok(mut deep) = v2::Field::new(&tree) else {
        println!("field refused");
        return;
    };
    let mut nested = Value::Array(Vec::new());
    for _ in 0..40 {
        nested = Value::Array(vec![object(vec![("children", nested)])]);
    }
    let mut clock = 5000;
    wrote(&mut deep, &nested, writer, &mut clock, "deep");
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
    // A text's edits in the v2 record form: an insert by its origins, a framed range.
    let resolved = vec![
        v2::Edit {
            path: Vec::new(),
            form: EditForm::Text(TextEdit::Insert {
                left: Some(id(1)),
                right: Some(id(4)),
                first: id(100),
                text: "hé".to_owned(),
            }),
        },
        v2::Edit {
            path: Vec::new(),
            form: EditForm::Text(TextEdit::Delete(Range {
                first: id(1),
                last: id(3),
                frame: 1,
            })),
        },
    ];
    let record = Record {
        counter: 42,
        clock: 100,
        since: 40,
        fields: vec![
            Write {
                field: b"notes:body".to_vec(),
                base: 9,
                cap: Some([7; 16]),
                edits: Edits::Positional {
                    view: [5; 32],
                    edits,
                },
                sig: Some([3; 64]),
            },
            Write {
                field: b"notes:alpha".to_vec(),
                base: 0,
                cap: None,
                edits: Edits::Resolved(resolved.clone()),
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
        resolved: Vec::new(),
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
    // A text's entry: v2 ops in id form, and a drop, the collection watermark.
    let typed = Entry {
        seq: 79,
        writer: Writer::deployment(),
        counter: 79,
        head_of: Some((writer, 7)),
        root: [9; 32],
        ops: Vec::new(),
        resolved: vec![
            v2::Op {
                path: Vec::new(),
                form: OpForm::Text(TextOp::Insert {
                    left: None,
                    first: id(1),
                    text: "ab".to_owned(),
                }),
            },
            v2::Op {
                path: Vec::new(),
                form: OpForm::Text(TextOp::Delete(Interval {
                    first: id(2),
                    last: id(2),
                })),
            },
            v2::Op {
                path: Vec::new(),
                form: OpForm::Drop(vec![(id(9), 3)]),
            },
        ],
    };
    match Entry::decode(&typed.encode()) {
        Ok(read) => line("entry.text", &read.encode()),
        Err(_) => println!("entry.text refused"),
    }
    // A Head's record form as its log row keeps it, and the feed answers it.
    let head = {
        let mut out = value::Writer::new();
        out.u64(4);
        out.u64(0);
        out.bytes(&Edit::bytes(&[]));
        out.bytes(&[0]);
        out.count(resolved.len());
        for edit in &resolved {
            edit.write(&mut out);
        }
        out.finish()
    };
    line("head.text", &head);
    match Own::head(writer, 7, &head) {
        Ok(own) => line("head.resolved", &Edits::resolved_bytes(&own.resolved)),
        Err(_) => println!("head.resolved refused"),
    }
    // Every other kind's v2 forms, each in a container of its own, named by its path: a map's
    // key, or a key under a tree node, what a record and an entry carry once every kind is
    // resolved (wave 3).
    let path = |at: u32| -> sequence::Path {
        if at % 2 == 1 {
            vec![Step::Key(format!("c{at}"))]
        } else {
            vec![
                Step::Key("blocks".to_owned()),
                Step::Item(id(u64::from(at))),
                Step::Key("content".to_owned()),
            ]
        }
    };
    let kinds = vec![
        EditForm::Mark(MarkEdit {
            range: Range {
                first: id(1),
                last: id(2),
                frame: 0,
            },
            key: "b".to_owned(),
            value: Some(Value::Boolean(true)),
        }),
        EditForm::Mark(MarkEdit {
            range: Range {
                first: id(3),
                last: id(3),
                frame: 1,
            },
            key: "b".to_owned(),
            value: None,
        }),
        EditForm::List(ListEdit::Place {
            parent: Some(item),
            left: Some(id(5)),
            right: None,
            values: vec![object(vec![("type", string("p"))]), Value::Int64(2)],
        }),
        EditForm::List(ListEdit::Retract(Range {
            first: id(5),
            last: id(6),
            frame: 2,
        })),
        EditForm::List(ListEdit::Move {
            item: id(5),
            leaves: id(5),
            parent: None,
            left: None,
            right: Some(id(6)),
        }),
        EditForm::Keyed(KeyedEdit::Assign {
            key: "k".to_owned(),
            value: Value::Int64(1),
        }),
        EditForm::Keyed(KeyedEdit::Unset {
            key: "k".to_owned(),
        }),
        EditForm::Keyed(KeyedEdit::Add { value: string("m") }),
        EditForm::Keyed(KeyedEdit::Remove { value: string("m") }),
        EditForm::Keyed(KeyedEdit::Count { value: -3.0 }),
        EditForm::Keyed(KeyedEdit::Cell { value: Value::Null }),
        EditForm::Keyed(KeyedEdit::Clear),
    ];
    let kinds: Vec<v2::Edit> = (1u32..)
        .zip(kinds)
        .map(|(at, form)| v2::Edit {
            path: path(at),
            form,
        })
        .collect();
    match Edits::decode_resolved(&Edits::resolved_bytes(&kinds)) {
        Ok(read) => {
            line("edits.kinds", &Edits::resolved_bytes(&read));
            println!(
                "minted.kinds {}",
                read.iter().map(v2::Edit::minted).sum::<u64>()
            );
        }
        Err(_) => println!("edits.kinds refused"),
    }
    let forms = vec![
        OpForm::Mark(MarkOp {
            interval: Interval {
                first: id(1),
                last: id(2),
            },
            key: "b".to_owned(),
            value: Some(Value::Boolean(true)),
        }),
        OpForm::List(ListOp::Place {
            parent: Some(item),
            left: Some(id(5)),
            items: vec![
                (id(20), Content::Value(Value::Int64(2))),
                (id(5), Content::Item(id(4))),
            ],
        }),
        OpForm::List(ListOp::Retract(Interval {
            first: id(5),
            last: id(6),
        })),
        OpForm::List(ListOp::Unplace {
            target: id(21),
            retract: true,
            fixup: false,
        }),
        OpForm::List(ListOp::Unplace {
            target: id(22),
            retract: false,
            fixup: true,
        }),
        OpForm::Keyed(KeyedEdit::Count { value: 12.0 }),
        OpForm::Drop(vec![(id(9), 3), (id(30), 1)]),
    ];
    let every = Entry {
        seq: 80,
        writer: Writer::deployment(),
        counter: 80,
        head_of: None,
        root: [8; 32],
        ops: Vec::new(),
        resolved: (1u32..)
            .zip(forms)
            .map(|(at, form)| v2::Op {
                path: path(at),
                form,
            })
            .collect(),
    };
    match Entry::decode(&every.encode()) {
        Ok(read) => line("entry.kinds", &read.encode()),
        Err(_) => println!("entry.kinds refused"),
    }
    match Edits::decode_resolved(&Edits::resolved_bytes(&resolved)) {
        Ok(read) => line("edits.resolved", &Edits::resolved_bytes(&read)),
        Err(_) => println!("edits.resolved refused"),
    }
    // A snapshot's tops: an order top by its key, summary and tags, and a view top page's item.
    let roots = {
        let key = |level: u8| {
            let mut out = value::Writer::new();
            out.byte(0);
            out.u32(0);
            out.byte(level);
            out.bytes(&id(1).bytes());
            out.u64(7);
            out.finish()
        };
        let mut out = value::Writer::new();
        out.byte(1);
        out.raw(&key(2));
        for count in [3, 2, 3, 5] {
            out.u64(count);
        }
        out.u32(1);
        out.u64(0);
        out.u64(0);
        out.byte(0);
        out.byte(0);
        out.u64(4);
        out.i64(-1);
        out.byte(1);
        out.byte(1);
        out.raw(&key(1));
        out.u64(30);
        out.byte(0);
        out.byte(1);
        out.raw(&[6; 32]);
        out.byte(2);
        out.u64(2);
        out.u64(1);
        // A rich text's mark view: its top a leaf, with the value it renders beside its bytes.
        out.byte(1);
        out.byte(0);
        out.bytes(&key(0));
        out.u64(1);
        out.bytes(&[0x0A, 1, 2]);
        out.byte(1);
        out.bytes(&Value::Boolean(true).encode());
        out.byte(0);
        out.byte(0);
        out.u64(1);
        out.u64(1);
        out.finish()
    };
    line("roots", &roots);
    match sequence::v2::Roots::decode(&roots) {
        Ok(read) => line("roots.read", &read.encode()),
        Err(_) => println!("roots.read refused"),
    }
    pages(writer);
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
            resolved: Vec::new(),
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
    persisted(writer);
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
