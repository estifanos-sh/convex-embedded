//! The chunk codec's parity: seeded chunks typed by device and deployment authors, their mark
//! sections from stretches split and shuffled, rows whose spans stand in any offset order, and
//! answers. Each line holds the bytes in hex, which `bench/walker.ts chunk codec` prints the same;
//! the canonical mark spelling and every round trip are checked here.

use std::rc::Rc;

use sequence::chunk::codec::Chunk;
use sequence::chunk::key::{Author, El, Key, Run, Who};
use sequence::chunk::marks::{Marks, Stretch};
use sequence::chunk::mint::mint;
use sequence::chunk::op::{Answer, Logged, Op, Row};
use sequence::chunk::router::{Entry, Router};
use sequence::chunk::text::{Seg, Span, Text};
use serde_json::json;
use value::Value;

use super::world::{Out, Random, TIE, fault};

const SEEDS: u32 = 64;
const KEYS: [&str; 3] = ["bold", "italic", "link"];

/// Writer `who`'s index: past 63, so two-byte references are spelled too.
fn index(who: usize) -> u32 {
    u32::try_from(who * 40).unwrap_or(u32::MAX)
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 15)]));
    }
    out
}

fn shuffle<T>(r: &mut Random, items: &mut [T]) {
    for at in (1..items.len()).rev() {
        items.swap(at, r.below(at + 1));
    }
}

/// Each typist's tie stands apart from [`TIE`], the rows' own, as the deployment refuses a writer
/// whose tie another holds: a place under the own tie spells and reads back as the own writer's.
fn typed(r: &mut Random, router: &Router) -> Out<Text> {
    let run: Run = Rc::from([El::inc(1)].as_slice());
    let mut text = Text::new(vec![Seg::new(run, 0, "seed".to_owned())]);
    let mut counters = [1i64; 8];
    for _ in 0..r.below(24) {
        let who = r.below(4);
        let deployed = r.next() < 0.25;
        let author = if deployed {
            Author::deployment(Who::Index(index(who)))
        } else {
            Author::device(Who::Index(index(who)))
        };
        let slot = who + if deployed { 4 } else { 0 };
        let n = text.chars();
        let pos = r.below(n + 1);
        let len = 1 + r.below(3);
        let left = pos.checked_sub(1).and_then(|at| text.at(at));
        let right = text.at(pos);
        let counter = counters.get_mut(slot).ok_or("a counter")?;
        let made = mint(
            left.as_ref().map(|s| Key::char(&s.run, s.off)).as_ref(),
            right.as_ref().map(|s| Key::char(&s.run, s.off)).as_ref(),
            len,
            (author, TIE ^ u64::try_from(who + 1).unwrap_or_default()),
            counter,
            router,
        )
        .map_err(fault)?;
        let letters: String = (0..len)
            .map(|at| char::from(b'a' + u8::try_from((pos + at) % 26).unwrap_or(0)))
            .collect();
        text.place(router, Seg::new(made.run, made.off, letters))
            .map_err(fault)?;
    }
    Ok(text)
}

fn stretches(r: &mut Random, chars: usize) -> Vec<Stretch> {
    let mut held: Vec<Stretch> = Vec::new();
    for _ in 0..r.below(6) {
        let start = r.below(chars);
        let len = 1 + r.below(5.min(chars - start));
        let key = KEYS.get(r.below(KEYS.len())).copied().unwrap_or("bold");
        let value = if key == "link" {
            Value::String(format!("https://{}", r.below(3)))
        } else {
            Value::Boolean(true)
        };
        let (start, len) = (
            u32::try_from(start).unwrap_or(u32::MAX),
            u32::try_from(len).unwrap_or(u32::MAX),
        );
        let overlaps = held.iter().any(|each| {
            each.key == key && each.start < start + len && start < each.start + each.len
        });
        if !overlaps {
            held.push(Stretch {
                start,
                len,
                key: key.to_owned(),
                id: super::world::named(Some(&value)).unwrap_or_default(),
            });
        }
    }
    held
}

fn split(r: &mut Random, held: &[Stretch]) -> Vec<Stretch> {
    let mut pieces = Vec::new();
    for stretch in held {
        let mut start = stretch.start;
        let end = stretch.start + stretch.len;
        while start < end {
            let len =
                1 + u32::try_from(r.below(usize::try_from(end - start).unwrap_or(1))).unwrap_or(0);
            pieces.push(Stretch {
                start,
                len,
                key: stretch.key.clone(),
                id: stretch.id,
            });
            start += len;
        }
    }
    shuffle(r, &mut pieces);
    pieces
}

fn spans(r: &mut Random, text: &Text) -> Vec<Span> {
    let mut out = Vec::new();
    for _ in 0..=r.below(3) {
        if let Some(span) = text.at(r.below(text.chars()))
            && !out.contains(&span)
        {
            out.push(span);
        }
    }
    shuffle(r, &mut out);
    out
}

#[expect(
    clippy::too_many_lines,
    reason = "one fixture: a chunk, a row and an answer"
)]
fn line(seed: u32) -> Out<serde_json::Value> {
    let mut r = Random::new(seed);
    let router = Router::new(vec![Entry {
        inc: 1,
        version: 1,
        chars: 0,
    }]);
    let text = typed(&mut r, &router)?;
    let held = stretches(&mut r, text.chars());
    let mut chunk = Chunk::new(1, text.clone());
    chunk.marks = Marks::new(split(&mut r, &held));
    let bytes = chunk.encode().map_err(fault)?;
    let mut canonical = Chunk::new(1, text.clone());
    canonical.marks = Marks::new(held.clone());
    if canonical.encode().map_err(fault)? != bytes {
        return Err(format!(
            "seed {seed}: split stretches spelled apart from whole ones"
        ));
    }
    let back = Chunk::decode(&bytes, 1).map_err(|refusal| format!("seed {seed}: {refusal}"))?;
    if back.encode().map_err(fault)? != bytes {
        return Err(format!("seed {seed}: a chunk read back spelled apart"));
    }
    let mut marked = spans(&mut r, &text);
    marked.reverse();
    let at = r.below(text.chars() + 1);
    let left = at.checked_sub(1).and_then(|at| text.at(at));
    let right = text.at(at);
    let len = 1 + r.below(3);
    let made = mint(
        left.as_ref().map(|s| Key::char(&s.run, s.off)).as_ref(),
        right.as_ref().map(|s| Key::char(&s.run, s.off)).as_ref(),
        len,
        (Author::device(Who::OWN), TIE),
        &mut 1,
        &router,
    )
    .map_err(fault)?;
    let inserted = vec![Span {
        run: made.run,
        off: made.off,
        len,
    }];
    let ops = vec![
        Op::Delete {
            spans: spans(&mut r, &text),
        },
        Op::Mark {
            key: "bold".to_owned(),
            value: if r.next() < 0.5 {
                Some(Value::Boolean(true))
            } else {
                None
            },
            spans: marked,
        },
        Op::Insert {
            text: "x".repeat(inserted.iter().map(|span| span.len).sum()),
            spans: inserted,
        },
    ];
    let row = Row { ops: ops.clone() }
        .encode(Row::OWN, Some(TIE))
        .map_err(fault)?;
    if Row::decode(&row, Row::OWN, Some(TIE))
        .map_err(|refusal| format!("seed {seed}: {refusal}"))?
        .ops
        != ops
    {
        return Err(format!("seed {seed}: a row read back apart"));
    }
    let answer = Answer {
        logged: vec![
            Logged {
                counter: i64::from(seed),
                ops,
            },
            Logged {
                counter: -i64::from(seed),
                ops: Vec::new(),
            },
        ],
        router: vec![
            Entry {
                inc: 1,
                version: seed,
                chars: u32::try_from(text.chars()).unwrap_or(u32::MAX),
            },
            Entry {
                inc: 3,
                version: seed + 1,
                chars: 0,
            },
        ],
    }
    .encode(TIE)
    .map_err(fault)?;
    if Answer::decode(&answer, TIE)
        .map_err(|refusal| format!("seed {seed}: {refusal}"))?
        .encode(TIE)
        .map_err(fault)?
        != answer
    {
        return Err(format!("seed {seed}: an answer read back apart"));
    }
    let mut bare = Chunk::new(1, text.clone());
    bare.marks = Marks::default();
    Ok(json!({
        "codec": seed,
        "chars": text.chars(),
        "stretches": held.len(),
        "markBytes": bytes.len() - bare.encode().map_err(fault)?.len() + 1,
        "chunk": hex(&bytes),
        "row": hex(&row),
        "answer": hex(&answer),
    }))
}

/// A chunk of two chars whose second holds six marks: its last stretch names entry 5 with 3 bytes
/// left, so an entry read as a count of what follows is refused.
fn short() -> Out<serde_json::Value> {
    let run: Run = Rc::from([El::inc(1)].as_slice());
    let mut chunk = Chunk::new(1, Text::new(vec![Seg::new(run, 0, "ab".to_owned())]));
    chunk.marks = Marks::new(
        (0..6)
            .map(|at| Stretch {
                start: 1,
                len: 1,
                key: format!("k{at}"),
                id: u32::try_from(at).unwrap_or_default(),
            })
            .collect(),
    );
    let bytes = chunk.encode().map_err(fault)?;
    let back = Chunk::decode(&bytes, 1).map_err(|refusal| format!("short: {refusal}"))?;
    if back.encode().map_err(fault)? != bytes {
        return Err("short: a chunk read back spelled apart".to_owned());
    }
    Ok(json!({ "codec": "short", "chunk": hex(&bytes) }))
}

pub(super) fn run() -> Out<()> {
    for seed in 1..=SEEDS {
        println!("{}", line(seed)?);
    }
    println!("{}", short()?);
    Ok(())
}
