//! `bench-store twin read`: a device's read of a held list once its own write landed and no
//! record stands, beside the deployment's read of the same head (docs/spec/fields/base.yaml,
//! Device). Unstarted, the device's read of its seed is the row, whose items name no `_id`, as
//! the deployment's read of an unstarted row is. A page carries the row as the run that wrote it left it, its items naming no `_id`
//! (docs/spec/fields/log.yaml, Hosted), while the deployment's read renders the head, each item by
//! the `_id` its fold placed. The device appends an item and its push lands; its read of the row a
//! page then carries must name every `_id` the deployment's read does. A server write the device
//! has not landed moves the row past its head, which then trails: the read shows the row, and
//! once the device lands it, the head again with its `_id`s. A write of the value as read authors
//! nothing (docs/spec/fields/base.yaml, Device).

use value::{Object, Value};

use super::deployment::{Deployment, held};
use super::pairs::landed;
use super::spread::{pushed, write};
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

fn items(value: &Value) -> &[Value] {
    match value.get("items") {
        Some(Value::Array(items)) => items,
        _ => &[],
    }
}

/// `value` with `item` appended to its list.
fn appended(value: &Value, item: Value) -> Value {
    let mut next = value.clone();
    if let Value::Object(fields) = &mut next {
        let mut list = items(value).to_vec();
        list.push(item);
        fields.insert("items", Value::Array(list));
    }
    next
}

/// The row as a run that writes the field whole leaves it: its items naming no `_id`.
fn unnamed(value: &Value) -> Value {
    let mut next = value.clone();
    if let Value::Object(fields) = &mut next {
        let list = items(value)
            .iter()
            .map(|item| {
                let mut item = item.clone();
                if let Value::Object(fields) = &mut item {
                    fields.remove("_id");
                }
                item
            })
            .collect();
        fields.insert("items", Value::Array(list));
    }
    next
}

fn ids(value: &Value) -> Vec<String> {
    items(value)
        .iter()
        .map(|item| match item.get("_id") {
            Some(Value::String(id)) => id.clone(),
            _ => "-".to_owned(),
        })
        .collect()
}

/// The device's read of the row a page carries as `row`: what its document shows.
fn shown(device: &mut Device, row: &Value) -> Out<Value> {
    let field = device.field()?;
    Ok(field
        .shows(Some(row), None, (&mut None, &mut |_| Ok(())))
        .map_err(held)?
        .unwrap_or_else(|| row.clone()))
}

/// `twin read`: the device's read of its landed list beside the deployment's, then of a row past
/// its head, then of that row landed.
pub(super) fn reads() -> Out<bool> {
    let dir = std::env::temp_dir()
        .join("device-harness")
        .join(format!("twin-read-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    let schema = kind();
    let row = object(vec![("items", Value::Array(vec![n(1.0)]))]);
    let mut deployment = Deployment::new(schema.clone(), NAME, row.clone());
    let mut device = Device::new(&schema, &row, 1, &dir)?;
    deployment.name(1, device.writer.tie());
    let seeded = shown(&mut device, &row)?;
    let mut lines = vec![format!(
        "read: unstarted, the row names {:?}; device reads {:?}",
        ids(&row),
        ids(&seeded),
    )];
    let next = appended(&row, n(2.0));
    let counter = write(&mut device, &next, &row)?.ok_or("the append authored no record")?;
    let pushed = pushed(&mut device, &mut deployment, &[counter], &|read| {
        appended(read, n(2.0))
    })?;
    let (refused, _) = landed(&mut device, &deployment)?;
    let pending = device.field()?.pending();
    let theirs = deployment.render()?;
    let page = unnamed(&theirs);
    let mine = shown(&mut device, &page)?;
    lines.push(format!(
        "read: push {pushed:?}; landing refused {refused:?}; pending {pending}; deployment reads \
         {:?}; device reads {:?}",
        ids(&theirs),
        ids(&mine),
    ));
    lines.push(format!("read: device {mine:?}; deployment {theirs:?}"));
    let back = write(&mut device, &mine, &page)?;
    lines.push(format!(
        "read: written back as read: {}",
        back.map_or_else(|| "none".to_owned(), |n| format!("#{n}"))
    ));
    let landed_named = !pending && refused.is_empty() && mine == theirs && back.is_none();
    deployment.outside(&mut |read| appended(read, n(3.0)))?;
    let moved = unnamed(&deployment.render()?);
    let trailing = shown(&mut device, &moved)?;
    lines.push(format!(
        "read: a row past the head shows {:?}",
        if trailing == moved {
            "the row"
        } else {
            "the stale head"
        }
    ));
    let (refused, _) = landed(&mut device, &deployment)?;
    let theirs = deployment.render()?;
    let caught = shown(&mut device, &unnamed(&theirs))?;
    lines.push(format!(
        "read: landed again (refused {refused:?}): deployment reads {:?}; device reads {:?}",
        ids(&theirs),
        ids(&caught),
    ));
    let exact = seeded == row
        && landed_named
        && trailing == moved
        && refused.is_empty()
        && caught == theirs;
    for line in lines {
        println!("{line}");
    }
    println!(
        "read: {}",
        if exact {
            "exact"
        } else {
            "UNNAMED: the device's read names other `_id`s than the deployment's read of its head"
        }
    );
    drop(device);
    std::fs::remove_dir_all(&dir).ok();
    Ok(exact)
}
