//! `bench-store twin removed`: a held field's removal on the device (docs/spec/fields/log.yaml,
//! Removed), hand built where the drawn histories cannot reach it: they write values, never a
//! patch naming the field `undefined`. Each kind (a text, a map, a count) runs three cases.
//!
//! - A device seeds the row and removes the field, `null` as the store's commit hands it: its
//!   view reads absent at once and again after a reopen, its record stating the key gone. A second
//!   removal writes nothing. Another writer's plain write moves the row before the field is born,
//!   and the removal, re-keyed onto the moved value as the landing keys it, leaves what the other
//!   write added, what the removal deleted staying deleted.
//! - A removal, then a write of the kind's empty value: a record of no ops states the key, the
//!   view reads the empty value; a second such write records nothing, and a write of the seeded
//!   value shows it.
//! - The removal of an empty value the row holds: a record of no ops takes the key.

use storage::held::Mutation;
use value::{Object, Value};

use super::deployment::{Deployment, held};
use super::pairs::landed;
use super::{Device, NAME, Out};

struct Case {
    name: &'static str,
    kind: sequence::Kind,
    seeded: Value,
    moved: Value,
    empty: Value,
    beside: Value,
}

fn map(entries: &[(&str, &str)]) -> Value {
    let mut out = Object::with_capacity(entries.len());
    for (key, value) in entries {
        out.insert(*key, Value::String((*value).to_owned()));
    }
    Value::Object(out)
}

fn shown(value: &Value) -> String {
    match value {
        Value::Null => "absent".to_owned(),
        Value::String(text) => format!("\"{text}\""),
        Value::Float64(number) => format!("{number}"),
        Value::Object(fields) => {
            let entries: Vec<String> = fields
                .iter()
                .map(|(key, field)| format!("{key}:{}", shown(field)))
                .collect();
            format!("{{{}}}", entries.join(","))
        }
        _ => "?".to_owned(),
    }
}

fn cases() -> Vec<Case> {
    vec![
        Case {
            name: "text",
            kind: sequence::Kind::Text,
            seeded: Value::String("written".to_owned()),
            moved: Value::String("written and pushed".to_owned()),
            empty: Value::String(String::new()),
            beside: Value::String(" and pushed".to_owned()),
        },
        Case {
            name: "map",
            kind: sequence::Kind::Map(Vec::new()),
            seeded: map(&[("a", "1")]),
            moved: map(&[("a", "1"), ("b", "2")]),
            empty: map(&[]),
            beside: map(&[("b", "2")]),
        },
        Case {
            name: "count",
            kind: sequence::Kind::Count,
            seeded: Value::Float64(3.0),
            moved: Value::Float64(5.0),
            empty: Value::Float64(0.0),
            beside: Value::Float64(2.0),
        },
    ]
}

/// A call's whole write of the field, `null` for a removal, over a row that holds its key: its
/// record and the commands it holds, none where it changes nothing.
fn wrote(device: &mut Device, value: &Value) -> Out<Option<(i64, usize)>> {
    let field = device.field()?;
    let version = field.sequence();
    let counter = field
        .write(value, version, (0, Mutation::default()), &mut || Ok(true))
        .map_err(held)?;
    let commands = counter.map_or(0, |counter| field.commands(counter));
    if let Some(counter) = counter {
        device.held.author(NAME, counter, 0);
    }
    device.persist()?;
    Ok(counter.map(|counter| (counter, commands)))
}

fn record(made: Option<(i64, usize)>) -> String {
    made.map_or_else(
        || "none".to_owned(),
        |(counter, commands)| format!("#{counter} ({commands} commands)"),
    )
}

const fn verdict(exact: bool) -> &'static str {
    if exact {
        "exact"
    } else {
        "MISAPPLIED: a removal showed a value, an empty write showed none, or what a removal deleted came back"
    }
}

/// A removal: shown absent, absent after a reopen, again nothing, and beside a moved row.
fn removal(case: &Case, dir: &std::path::Path) -> Out<bool> {
    let mut deployment = Deployment::new(case.kind.clone(), NAME, case.seeded.clone());
    let mut device = Device::new(&case.kind, &case.seeded, 1, dir)?;
    deployment.name(1, device.writer.tie());
    let first = wrote(&mut device, &Value::Null)?;
    let view = device.read()?;
    {
        let writer = device.writer;
        device.reopen(&case.kind, true, &mut |index| (writer, index))?
    };
    let reopened = device.read()?;
    let again = wrote(&mut device, &Value::Null)?;
    deployment.plain(&mut |_| case.moved.clone())?;
    deployment.start()?;
    let (refused, _) = landed(&mut device, &deployment)?;
    let after = device.read()?;
    let exact = first.is_some_and(|(_, commands)| commands > 0)
        && view == Value::Null
        && reopened == Value::Null
        && again.is_none()
        && refused.is_empty()
        && after == case.beside;
    println!(
        "removed: {}: removal {} shows {}, reopened {}, again {}, beside a moved row lands {}: {}",
        case.name,
        record(first),
        shown(&view),
        shown(&reopened),
        record(again),
        if refused.is_empty() {
            shown(&after)
        } else {
            format!("refusing [{}]", refused.join(", "))
        },
        verdict(exact),
    );
    Ok(exact)
}

/// A removal, then the empty value written: the key back with no op, then the seeded value.
fn emptied(case: &Case, dir: &std::path::Path) -> Out<bool> {
    let mut device = Device::new(&case.kind, &case.seeded, 1, dir)?;
    let removal = wrote(&mut device, &Value::Null)?;
    let empty = wrote(&mut device, &case.empty)?;
    let view = device.read()?;
    let again = wrote(&mut device, &case.empty)?;
    let rewritten = wrote(&mut device, &case.seeded)?;
    let after = device.read()?;
    let exact = removal.is_some()
        && empty.is_some_and(|(_, commands)| commands == 0)
        && view == case.empty
        && again.is_none()
        && rewritten.is_some()
        && after == case.seeded;
    println!(
        "removed: {}: removal {}, then empty {} shows {}, again {}, rewritten {} shows {}: {}",
        case.name,
        record(removal),
        record(empty),
        shown(&view),
        record(again),
        record(rewritten),
        shown(&after),
        verdict(exact),
    );
    Ok(exact)
}

/// The removal of an empty value the row holds: a record of no ops takes the key.
fn unheld(case: &Case, dir: &std::path::Path) -> Out<bool> {
    let mut device = Device::new(&case.kind, &case.empty, 1, dir)?;
    let removal = wrote(&mut device, &Value::Null)?;
    let view = device.read()?;
    let again = wrote(&mut device, &Value::Null)?;
    let exact = removal.is_some_and(|(_, commands)| commands == 0)
        && view == Value::Null
        && again.is_none();
    println!(
        "removed: {}: removal of the empty value {} shows {}, again {}: {}",
        case.name,
        record(removal),
        shown(&view),
        record(again),
        verdict(exact),
    );
    Ok(exact)
}

/// `twin removed`: each kind's removal, again, beside another writer's, then written empty, and
/// of an empty value.
pub(super) fn removed() -> bool {
    let dir = std::env::temp_dir()
        .join("device-harness")
        .join(format!("twin-removed-{}", std::process::id()));
    let mut held = true;
    for case in cases() {
        for run in [removal, emptied, unheld] {
            std::fs::remove_dir_all(&dir).ok();
            held &= run(&case, &dir).unwrap_or_else(|error| {
                println!("removed: {}: threw {error}", case.name);
                false
            });
        }
    }
    std::fs::remove_dir_all(&dir).ok();
    held
}
