//! `bench-store twin spread`: a handler that reads a held object field and spreads it back into
//! its patch, as the notes demo's `rewritten` does (docs/spec/fields/kinds.yaml, Plain), hand
//! built where the drawn histories cannot reach it: they write one part of the value each time.
//! The row holds a plain key beside a list of objects; the device writes the field back exactly as
//! it read it, and again beside a change to its plain key, the list's items named by the `_id`s
//! the read gave. The first write must author nothing, the second only its key, and the push must
//! land on the deployment with the handler, replayed there, writing back what it read.

use storage::held::Mutation;
use value::{Object, Value};

use std::collections::BTreeSet;

use remote::held::{Answer, Settled};

use super::deployment::{Deployment, Ran, held};
use super::pairs::landed;
use super::{Device, NAME, Out};

fn object(entries: Vec<(&str, Value)>) -> Value {
    let mut out = Object::with_capacity(entries.len());
    for (key, value) in entries {
        out.insert(key, value);
    }
    Value::Object(out)
}

fn n(value: f64) -> Value {
    object(vec![("n", Value::Float64(value))])
}

fn kind() -> sequence::Kind {
    use sequence::Kind as Schema;
    Schema::Map(vec![(
        "items".to_owned(),
        Schema::List(Box::new(Schema::Map(Vec::new()))),
    )])
}

/// The written value: what was read, its plain key `inner` set to `to` where one is given.
fn spread(read: &Value, to: Option<Value>) -> Value {
    let mut next = read.clone();
    if let (Value::Object(fields), Some(to)) = (&mut next, to) {
        fields.insert("inner", to);
    }
    next
}

/// The device's write of `next`, as the store's commit takes it: while the field holds no pending
/// record its read was the row's document `doc`, whose items the write names by the field's ids.
pub(super) fn write(device: &mut Device, next: &Value, doc: &Value) -> Out<Option<i64>> {
    let field = device.field()?;
    let named = if field.pending() {
        None
    } else {
        field.named(next, doc).map_err(held)?
    };
    let next = named.as_ref().unwrap_or(next);
    let version = field.sequence();
    let counter = field
        .write(next, version, (0, Mutation::default()), &mut || Ok(true))
        .map_err(held)?;
    if let Some(counter) = counter {
        device.held.author(NAME, counter, 0);
    }
    device.persist()?;
    Ok(counter)
}

/// The device's unsent records pushed in one call, the deployment's replayed handler writing
/// `wrote` over what it read; the verdicts, and the records the answer refused.
pub(super) fn pushed(
    device: &mut Device,
    deployment: &mut Deployment,
    counters: &[i64],
    wrote: &dyn Fn(&Value) -> Value,
) -> Out<(String, Vec<String>)> {
    if !device
        .held
        .keys(&mut device.fields, NAME, None, false)
        .map_err(|error| error.to_string())?
    {
        landed(device, deployment)?;
    }
    let mut cursor = None;
    let mut fence = false;
    let mut entries = Vec::with_capacity(counters.len());
    for counter in counters {
        let minted = device
            .held
            .minted(&mut device.fields, NAME, *counter, &mut cursor)
            .map_err(|error| format!("its mint: {error}"))?;
        fence |= minted.3;
        entries.push((NAME.to_owned(), *counter));
    }
    let call = device
        .held
        .fly(&mut device.fields, &entries, fence)
        .map_err(|error| format!("its call: {error}"))?;
    deployment.start()?;
    let read = deployment.render()?;
    let whom = (device.index, device.writer.tie());
    let verdicts = deployment.push(
        whom,
        (call.records.as_slice(), call.pairs.as_slice()),
        (&BTreeSet::new(), &|_| Ran::More, &i64::unsigned_abs, &|_| 0),
        &mut |_, _| wrote(&read),
    )?;
    let said = format!("{verdicts:?}");
    let chunks = deployment.chunks(device.writer, device.index, None)?;
    let settled = device
        .held
        .answer(
            &mut device.fields,
            Answer::Ran {
                ts: u64::from(deployment.version),
                verdicts,
                chunks: vec![(NAME.to_owned(), chunks)],
            },
        )
        .map_err(|error| format!("its answer: {error}"))?;
    device.persist()?;
    let refused = settled
        .into_iter()
        .filter_map(|each| match each {
            Settled::Refused { counter, code, .. } => Some(format!("#{counter} {code:?}")),
            Settled::Folded { .. } | Settled::Replaced { .. } => None,
        })
        .collect();
    Ok((said, refused))
}

/// `twin spread`: the spread-back's records, its push and its landing.
pub(super) fn spreads() -> Out<bool> {
    let dir = std::env::temp_dir()
        .join("device-harness")
        .join(format!("twin-spread-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    let schema = kind();
    let row = object(vec![
        ("inner", n(1.0)),
        ("items", Value::Array(vec![n(1.0)])),
    ]);
    let mut deployment = Deployment::new(schema.clone(), NAME, row.clone());
    let mut device = Device::new(&schema, &row, 1, &dir)?;
    deployment.name(1, device.writer.tie());
    // A held field holding no pending record reads as its row's document, which names no item's
    // `_id` while the field never started (docs/spec/fields/base.yaml, Device).
    let read = row.clone();
    let again = write(&mut device, &spread(&read, None), &row)?;
    let moved = write(&mut device, &spread(&read, Some(n(2.0))), &row)?;
    let view = device.read()?;
    let mut lines = vec![format!(
        "spread: read {read:?}; spread back {}; beside a plain key {}; shows {view:?}",
        again.map_or_else(|| "none".to_owned(), |n| format!("#{n}")),
        moved.map_or_else(|| "none".to_owned(), |n| format!("#{n}")),
    )];
    if let Some(field) = device.fields.get(NAME)
        && let storage::held::Field::Kinds(containers) = field
    {
        for (counter, draft) in &containers.records {
            lines.push(format!("spread: #{counter} {:?}", draft.edits));
        }
    }
    let counters: Vec<i64> = again.into_iter().chain(moved).collect();
    let pushed = pushed(&mut device, &mut deployment, &counters, &|read| {
        spread(read, Some(n(2.0)))
    });
    let landing = landed(&mut device, &deployment).map(|(refused, _)| refused);
    let after = device.read();
    lines.push(format!(
        "spread: push {pushed:?}; landing {landing:?}; shows {after:?}; deployment {:?}",
        deployment.render()
    ));
    let exact = again.is_none()
        && moved.is_some()
        && pushed.as_ref().is_ok_and(|(_, refused)| refused.is_empty())
        && landing.as_ref().is_ok_and(Vec::is_empty)
        && after.as_ref().is_ok_and(|after| *after == view);
    for line in lines {
        println!("{line}");
    }
    println!(
        "spread: {}",
        if exact {
            "exact"
        } else {
            "MISAPPLIED: a spread-back authored more than it changed, or did not land"
        }
    );
    drop(device);
    std::fs::remove_dir_all(&dir).ok();
    Ok(exact)
}
