//! `bench-store twin reborn`: a held text's seed and view once its last record leaves, hand built
//! where the drawn histories do not reach (docs/spec/fields/log.yaml, Unlanded, Removed;
//! docs/spec/fields/held.yaml, Moved; docs/spec/fields/base.yaml, Device).
//!
//! - `released`: a device's record writing "two" over a row seeded "one" is folded by its
//!   writer's status in the transition whose unstarted answer lands the row as "two". The record
//!   leaves the field in that transition, so the field is born from the answer's row: it shows
//!   "two" seeded at its digest, and the next write "two!" costs what it costs over a field seeded
//!   "two".
//! - `vacated`, `forgotten`: a removal of an empty text (a record of no ops stating the key gone)
//!   leaves by refusal or by being let go: the view moves, the key shows again.

use remote::held::{Admission, Answer, Chunks, Fields, Held, Page, Transition, Verdict};
use sequence::{Kind, Writer};
use storage::held::{Dot, Field, Mutation, digest};
use value::Value;

use super::Out;
use super::deployment::held;

const NAME: &str = "body";

fn text(value: &str) -> Value {
    Value::String(value.to_owned())
}

fn shown(value: &Value) -> String {
    match value {
        Value::Null => "absent".to_owned(),
        Value::String(text) => format!("\"{text}\""),
        _ => "?".to_owned(),
    }
}

/// `field` written `value` as its writer: the record's counter.
fn write(field: &mut Field, value: &Value) -> Out<i64> {
    let version = field.sequence();
    field
        .write(value, version, (0, Mutation::default()), &mut || Ok(true))
        .map_err(held)?
        .ok_or_else(|| "the write made no record".to_owned())
}

/// The commands "two!" costs over a field seeded "two", derived apart from the held state.
fn fresh() -> Out<usize> {
    let mut field = Field::seed(&Kind::Text, Some(&text("two"))).map_err(held)?;
    let counter = write(&mut field, &text("two!"))?;
    Ok(field.commands(counter))
}

fn released() -> Out<bool> {
    let writer = Writer::replica("twin reborn");
    let mut field = Field::seed(&Kind::Text, Some(&text("one"))).map_err(held)?;
    field.write_as(writer).map_err(held)?;
    let mut fields = Fields::new();
    fields.insert(NAME.to_owned(), field);
    let mut device = Held::new(writer);
    device.hold(NAME);
    let counter = write(fields.get_mut(NAME).ok_or("no field")?, &text("two"))?;
    let mut cursor = None;
    let (_, _, fence) = device
        .minted(&mut fields, NAME, counter, &mut cursor)
        .map_err(|error| error.to_string())?;
    device
        .fly(&mut fields, &[(NAME.to_owned(), counter)], fence)
        .map_err(|error| error.to_string())?;
    device
        .answer(
            &mut fields,
            Answer::Ran {
                ts: 5,
                verdicts: vec![Verdict::Applied],
                chunks: Vec::new(),
            },
        )
        .map_err(|error| error.to_string())?;
    let row = text("two");
    device
        .land(
            &mut fields,
            Transition {
                ts: 10,
                status: vec![(writer, NAME.to_owned(), None, Admission::default())],
                chunks: vec![(
                    NAME.to_owned(),
                    Chunks::Unstarted {
                        page: Page {
                            row: None,
                            digest: digest(&row),
                        },
                        own: None,
                        value: Some(std::sync::Arc::new(row.clone())),
                    },
                )],
                ..Transition::default()
            },
        )
        .map_err(|error| error.to_string())?;
    let field = fields.get_mut(NAME).ok_or("no field")?;
    let pending = field.pending();
    let seeded = field.origin() == Some(digest(&row));
    let shown_value = field.read().map_err(held)?;
    let next = write(field, &text("two!"))?;
    let (commands, want) = (field.commands(next), fresh()?);
    let exact = !pending && seeded && shown_value == row && commands == want;
    println!(
        "reborn: released: pending {pending}, seeded at the answer's row {seeded}, shows {}, \"two!\" costs {commands} commands (over a field seeded \"two\": {want}): {}",
        shown(&shown_value),
        if exact {
            "exact"
        } else {
            "RED: the field kept its old seed under the answer's row"
        }
    );
    Ok(exact)
}

/// A removal of an empty text, its view rendered, then the record leaving by `leave`.
fn left(name: &str, leave: &dyn Fn(&mut Field, i64) -> Out<()>) -> Out<bool> {
    let mut field = Field::seed(&Kind::Text, Some(&text(""))).map_err(held)?;
    let counter = write(&mut field, &Value::Null)?;
    let since = field.sequence();
    let removed = field.read().map_err(held)?;
    field.moved(since).map_err(held)?;
    leave(&mut field, counter)?;
    let moved = field.moved(since).map_err(held)?;
    let after = field.read().map_err(held)?;
    let exact = removed == Value::Null && moved && after == text("");
    println!(
        "reborn: {name}: a removal of \"\" shows {}; once it leaves, moved {moved}, shows {}: {}",
        shown(&removed),
        shown(&after),
        if exact {
            "exact"
        } else {
            "RED: the key came back with no render"
        }
    );
    Ok(exact)
}

/// `twin reborn`: [`released`], then an emptied record vacated and forgotten.
pub(super) fn reborn() -> bool {
    let vacated = |field: &mut Field, counter: i64| field.refuse(&[counter]).map_err(held);
    let forgotten = |field: &mut Field, counter: i64| field.forget(Dot::own(counter)).map_err(held);
    let ran = [
        ("released", released()),
        ("vacated", left("vacated", &vacated)),
        ("forgotten", left("forgotten", &forgotten)),
    ];
    let mut exact = true;
    for (name, run) in ran {
        exact &= run.unwrap_or_else(|error| {
            println!("reborn: {name}: threw {error}");
            false
        });
    }
    exact
}
