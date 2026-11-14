//! The sequenced protocol's wire fixtures (`wire` contract, docs/spec/sync/contracts.yaml,
//! Identities): fixed messages of every form, written by the shipped codec, and the digests both
//! languages derive, one line each as `name hex`. `tools/generate.ts` digests this output;
//! `bench/walker.ts frames` prints the same lines from the TypeScript port, so a codec or digest
//! the two ports part on shows as a line.
use sequence::fold::Fold;
use sequence::v2::{
    self, Content, EditForm, Interval, KeyedEdit, ListEdit, ListOp, MarkEdit, MarkOp, OpForm,
    Range, TextEdit, TextOp,
};
use sequence::{
    Answer, Change, Claim, Diff, Edit, Edits, Entry, Id, Key, Kind, Own, Record, Step, Write,
    Writer,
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
        let branch = run.extra().branch();
        branch.under = Some(v2::Under::After(id(9)));
        branch.pin = 7;
        branch.owner = Some(Writer::deployment());
        branch.authored.push((writer, 3));
    });
    let moved = text.order.update(5, 6, &mut |run| {
        let extra = run.extra();
        extra.item = Some(id(30));
        extra.next = Some(id(31));
        extra.latest = Some(id(32));
        let branch = extra.branch();
        branch.under = Some(v2::Under::Start);
        branch.pin = 3;
        branch.retracted = Some(v2::Tag::new(5, 1));
    });
    let mut memory = v2::Memory::new();
    memory.stamp(1);
    let (Ok(()), Ok(())) = (owned, moved) else {
        println!("pages.v2 refused");
        return;
    };
    text.reclaim(Writer::replica("reclaimed"), Writer::replica("successor"));
    let Ok(roots) = text.persist(&mut memory, &mut v2::Hashes::default()) else {
        println!("pages.v2 refused");
        return;
    };
    let tops = roots.encode();
    line("roots", &tops);
    match sequence::v2::Roots::decode(&tops) {
        Ok(read) => line("roots.read", &read.encode()),
        Err(_) => println!("roots.read refused"),
    }
    let top = |item: Option<&v2::Item>| match item.map(|item| &item.node) {
        Some(v2::Node::Page(key)) => Some(key.clone()),
        _ => None,
    };
    let trees = [
        ("order", roots.order.as_ref().map(|child| child.key.clone())),
        ("view", top(roots.view.as_ref())),
        ("marks", top(roots.marks.as_ref())),
        ("starts", top(roots.starts.as_ref())),
    ];
    for (tree, key) in trees {
        if !walk(&memory, tree, key) {
            return;
        }
    }
}

/// Lines `tree`'s pages from `key` top down; false once a page refuses to read.
fn walk(memory: &v2::Memory, tree: &str, key: Option<v2::Key>) -> bool {
    let mut stack: Vec<v2::Key> = key.into_iter().collect();
    let mut at = 0;
    while let Some(key) = stack.pop() {
        let Ok(page) = v2::Nodes::read(memory, &key) else {
            println!("page.{tree} refused");
            return false;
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
    true
}

/// One write of `value` onto `field` as a device authors it: its changes against the field,
/// renumbered to the record's mint walk, then resolved; the field's value after it.
fn wrote(
    field: &mut v2::Field,
    value: &Value,
    writer: Writer,
    clock: &mut u64,
    name: &str,
) -> Option<Value> {
    let out = (|| -> Result<Value, sequence::Error> {
        let mut changes = Diff::edits(&*field, value, writer, *clock)?;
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
        let edits = field.resolve(changes.clone(), &placing, &mut mint)?;
        *clock = mint.clock;
        let mut bytes = value::Writer::new();
        let mut ids = v2::codec::Writers::default();
        for edit in &edits {
            edit.write(&mut bytes, &mut ids);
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

/// A fold's seeds, which the deployment keeps (docs/spec/fields/merge.yaml, Seed), each a line: every
/// run step, a gap, differenced mark stamps under two keys, and texts nested in a list.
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
    // A text's edits in the v2 record form: an insert by its left origin, a framed range.
    let resolved = vec![
        v2::Edit {
            path: Vec::new(),
            form: EditForm::Text(TextEdit::Insert {
                left: Some(id(1)),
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
                cap: Some(sequence::Capability {
                    seq: 9,
                    seal: [7; 16],
                }),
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
    // A text's entry: v2 ops in id form, and a drop, the collection watermark.
    let typed = Entry {
        seq: 79,
        writer: Writer::deployment(),
        counter: 79,
        head_of: Some((writer, 7)),
        refused: Some(sequence::Failure::Rejected {
            data: Some(Value::String("no".to_owned())),
        }),
        root: Some([9; 32]),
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
        out.raw(&Edits::resolved_bytes(&resolved));
        out.finish()
    };
    line("head.text", &head);
    match Own::head(writer, 7, &head) {
        Ok(own) => line("head.resolved", &Edits::resolved_bytes(&own.resolved)),
        Err(_) => println!("head.resolved refused"),
    }
    // Every other kind's v2 forms, each in a container of its own, named by its path: a map's
    // key, or a key under a tree node, what a record and an entry carry for every kind.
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
            value: Some(string("b1")),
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
                (id(5), Content::Item(id(4), Some(string("b1")))),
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
        refused: None,
        root: Some([8; 32]),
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
        line(&format!("value.{at}"), &value.encode());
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
        let Ok(mut field) = v2::Field::new(&kind) else {
            println!("{name} refused");
            continue;
        };
        wrote(&mut field, &written, writer, &mut 1000, name);
    }
    persisted(writer);
    seeds(writer);
}
