//! Lane 8's kernel gates (build5.md §9.2, §9.3): the acknowledged floor over a held field with a
//! client whose port closes, at N and 10N landings, and the second handler run when landings
//! pass between a client's hand-out and its local run.

use kernel::acks::{Acks, Token};
use kernel::rerun::{Ran, run};
use sequence::chunk::key::{Author, Key, Run, Who};
use sequence::chunk::mint::{Minted, mint};
use sequence::chunk::op::Op;
use sequence::chunk::text::Span;
use storage::held::{Cell, Chars, Field, Mutation};

use super::world::Out;

fn held(error: &impl std::fmt::Display) -> String {
    error.to_string()
}

/// A run's failure as the gate reports it.
struct Failed(String);

impl From<storage::StorageError> for Failed {
    fn from(error: storage::StorageError) -> Self {
        Self(error.to_string())
    }
}

/// Another writer's landing: `text` after the field's last shown char, or that char deleted.
fn land(field: &mut Chars, counter: &mut i64, text: Option<&str>) -> Out<()> {
    let router = field.view.router.clone();
    let mut keys: Vec<(Run, i64)> = Vec::new();
    for piece in field.view.pieces() {
        if piece.hidden > 0 {
            continue;
        }
        if let Cell::Keyed { run, off } = &piece.cell {
            for k in 0..piece.len {
                keys.push((Run::clone(run), off + i64::from(k)));
            }
        }
    }
    let ops = if let Some(text) = text {
        let left = keys.last().map(|(run, off)| Key::char(run, *off));
        let len = text.chars().count();
        let Minted { run, off } = mint(
            left.as_ref(),
            None,
            len,
            Author::device(Who::Index(9)),
            counter,
            &router,
        )
        .map_err(|error| error.to_string())?;
        vec![Op::Insert {
            spans: vec![Span { run, off, len }],
            text: text.to_owned(),
        }]
    } else {
        let (run, off) = keys.last().cloned().ok_or("a char to delete")?;
        vec![Op::Delete {
            spans: vec![Span { run, off, len: 1 }],
        }]
    };
    field
        .apply(&[(9, None, ops.as_slice())], Vec::new(), router, None)
        .map_err(|error| held(&error))
}

/// One client stays at the field's seed while another acknowledges each of `n` landings; then
/// the first one's port closes. Answers the landings retained before and after, and its token's
/// path afterwards.
fn floor(n: usize, close: bool) -> Out<(usize, usize, Token)> {
    let mut field = Chars::seed("ab").map_err(|error| held(&error))?;
    let mut acks = Acks::default();
    let mut counter = 1;
    let (stuck, live) = (1, 2);
    acks.ack(stuck, field.sequence);
    acks.ack(live, field.sequence);
    field
        .ack(stuck, field.sequence)
        .map_err(|error| held(&error))?;
    for _ in 0..n {
        land(&mut field, &mut counter, Some("x"))?;
        acks.ack(live, field.sequence);
        field
            .ack(live, field.sequence)
            .map_err(|error| held(&error))?;
    }
    let before = field.retained.len();
    if close {
        acks.leave(stuck);
        field.leave(stuck).map_err(|error| held(&error))?;
    }
    let after = field.retained.len();
    Ok((before, after, acks.ack(stuck, 0)))
}

/// A client acknowledges the landing `n` and then, out of order, an older one: the floor stays at
/// the newer.
fn replayed(n: usize) -> Out<(u64, u64)> {
    let mut field = Chars::seed("ab").map_err(|error| held(&error))?;
    let mut counter = 1;
    let client = 3;
    for _ in 0..n {
        land(&mut field, &mut counter, Some("x"))?;
    }
    let newest = field.sequence;
    field.ack(client, newest).map_err(|error| held(&error))?;
    field.ack(client, 1).map_err(|error| held(&error))?;
    Ok((newest, field.floor()))
}

/// Runs `argument` as `client`'s call against its base at the seed after `landings` passed,
/// under a handler capping the value at `cap` chars, with or without the second run.
fn capped(second: bool) -> Out<(String, Ran)> {
    let mut seeded = Chars::seed("abc").map_err(|error| held(&error))?;
    let client = 7;
    let version = seeded.sequence;
    seeded.ack(client, version).map_err(|error| held(&error))?;
    let mut counter = 1;
    land(&mut seeded, &mut counter, Some("XY"))?;
    let mut field = Field::Text(Box::new(seeded));
    let mut handler = |value: &value::Value| -> Result<value::Value, Failed> {
        Ok(value::Value::String(text(value).chars().take(4).collect()))
    };
    let argument = value::Value::String("abcd".to_owned());
    let ran = if second {
        run(
            &mut field,
            &argument,
            version,
            client,
            &Mutation::default(),
            &mut handler,
        )
        .map_err(|Failed(error)| error)?
    } else {
        let written = value::Value::String("abcd".chars().take(4).collect());
        let record = field
            .write(&written, version, client, Mutation::default())
            .map_err(|error| held(&error))?;
        Ran { record, runs: 1 }
    };
    Ok((field.chars().map_or_else(String::new, Chars::render), ran))
}

/// wbase.md's feed point between hand-out and local run on "ax": after the client is handed it,
/// B deletes the x and C types another (`X`, which reads as one); the client deletes the x it
/// was handed. By wbase's ground truth the value is "aX": the x handed gone, the one never
/// handed kept.
fn handed() -> Out<(String, Ran)> {
    let mut seeded = Chars::seed("ax").map_err(|error| held(&error))?;
    let client = 7;
    let version = seeded.sequence;
    seeded.ack(client, version).map_err(|error| held(&error))?;
    let mut counter = 1;
    land(&mut seeded, &mut counter, None)?;
    land(&mut seeded, &mut counter, Some("X"))?;
    let mut field = Field::Text(Box::new(seeded));
    let mut handler = |value: &value::Value| -> Result<value::Value, Failed> { Ok(value.clone()) };
    let argument = value::Value::String("a".to_owned());
    let ran = run(
        &mut field,
        &argument,
        version,
        client,
        &Mutation::default(),
        &mut handler,
    )
    .map_err(|Failed(error)| error)?;
    Ok((field.chars().map_or_else(String::new, Chars::render), ran))
}

/// The kernel gates; `control` is `open` (the port's close not reaching the floor) or `once` (no
/// second run), each of which must go red.
pub(super) fn gate(control: Option<&str>) -> Out<()> {
    let close = control != Some("open");
    let second = control != Some("once");
    let mut red = Vec::new();
    for n in [100, 1_000] {
        let (before, after, token) = floor(n, close)?;
        println!(
            "{}",
            serde_json::json!({"driver": "floor", "landings": n, "retainedBefore": before, "retainedAfterClose": after, "tokenAfter": format!("{token:?}")})
        );
        if after != 0 || token != Token::Closed {
            red.push(format!("floor at {n}: {after} retained after the close"));
        }
    }
    let (newest, floor) = replayed(4)?;
    println!(
        "{}",
        serde_json::json!({"driver": "replayed", "acked": newest, "floor": floor})
    );
    if floor != newest {
        red.push(format!(
            "replayed: floor {floor} after an older ack, not {newest}"
        ));
    }
    let (value, ran) = capped(second)?;
    println!(
        "{}",
        serde_json::json!({"driver": "rerun", "case": "cap 4 after a landing", "value": value, "runs": ran.runs})
    );
    if value.chars().count() > 4 {
        red.push(format!("rerun: {value} past the cap"));
    }
    let (value, ran) = handed()?;
    println!(
        "{}",
        serde_json::json!({"driver": "rerun", "case": "handed x deleted", "value": value, "runs": ran.runs})
    );
    if value != "aX" {
        red.push(format!("handed: {value}, not aX"));
    }
    match (control, red.is_empty()) {
        (None, true) | (Some(_), false) => Ok(()),
        (None, false) => Err(format!("chunk driver kernel: {}", red.join("; "))),
        (Some(control), true) => Err(format!(
            "chunk driver kernel: the control {control} failed nothing"
        )),
    }
}

/// A text field's value as a handler reads it.
fn text(value: &value::Value) -> &str {
    match value {
        value::Value::String(text) => text,
        _ => "",
    }
}
