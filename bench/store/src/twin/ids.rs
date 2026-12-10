//! `bench-store twin minted [inserts]`: the `minted` product check hand built, which a drawn
//! history cannot reach (docs/spec/storage/ids.md, Named). A device inserts `inserts`
//! blocks, each writing the id it minted for the row into a plain-value list of a parent, and the
//! deployment's handler files each row under another id, so every answer replaces the id the
//! record wrote (`Ran::More`), as a held field's correction does (`server/heads.ts`). The device
//! pushes after every `every` inserts, and the last shape never pushes until all are written.
//! Every device's view must be the deployment's list, naming each block by the hosted id and in
//! the order written. Every write names each id as the view holds its row, as the store does
//! (docs/spec/fields/lineage.yaml, Held), so a trim of one item, and one more naming every item by
//! the id the device minted for it, each hold one command; and a settled row the view no longer
//! holds, written back by the id the device minted for it, is named by its hosted id.

use std::collections::BTreeSet;

use remote::held::{Answer, Call};
use storage::held::Mutation;
use value::{Object, Value};

use super::deployment::{Deployment, Ran, held};
use super::drain::{broke, landed, mint, none, refusals, scratch, since};
use super::{Device, NAME, Out};

pub(super) fn items(view: &Value) -> Vec<String> {
    let Value::Object(body) = view else {
        return Vec::new();
    };
    match body.get("blocks") {
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| match item {
                Value::String(text) => text.clone(),
                _ => "?".to_owned(),
            })
            .collect(),
        _ => Vec::new(),
    }
}

pub(super) fn list(items: &[String]) -> Value {
    let mut body = Object::with_capacity(1);
    body.insert(
        "blocks",
        Value::Array(items.iter().map(|id| Value::String(id.clone())).collect()),
    );
    Value::Object(body)
}

/// The deployment files the row under its own id: every minted id the list names, hosted.
pub(super) fn hosted(value: &Value) -> Value {
    list(
        &items(value)
            .iter()
            .map(|id| id.replacen('m', "h", 1))
            .collect::<Vec<_>>(),
    )
}

fn answered(device: &mut Device, deployment: &mut Deployment, call: &Call) -> Out<()> {
    let index = device.index;
    let verdicts = deployment.push(
        (index, device.writer.tie()),
        (call.records.as_slice(), call.pairs.as_slice()),
        (&BTreeSet::new(), &|_| Ran::More, &i64::unsigned_abs, &|_| 0),
        &mut |_, value| hosted(value),
    )?;
    let chunks = deployment.chunks(device.writer, index, since(device))?;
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
        .map_err(|error| broke(index, "answer", &error))?;
    device.at = deployment.version;
    device.persist()?;
    none(&refusals(&settled))
}

/// The other id of the row `id` names: its hosted id for the one it was minted, and back
/// (docs/spec/fields/lineage.yaml, Pair).
fn pair(id: &str) -> String {
    match id.strip_prefix('m') {
        Some(rest) => format!("h{rest}"),
        None => id.replacen('h', "m", 1),
    }
}

/// Writes `next` as the device's call, each id named as its view holds the row, as the store
/// names a held write's ids (docs/spec/fields/lineage.yaml, Held): the commands its record holds
/// (docs/spec/fields/kinds.yaml, Commands).
pub(super) fn written(device: &mut Device, next: &[String]) -> Out<usize> {
    let field = device.field()?;
    let spelling = field.spelling().map_err(held)?;
    let next: Vec<String> = next
        .iter()
        .map(|id| {
            spelling
                .spelled(id, &pair(id), id.starts_with('m'))
                .unwrap_or_else(|| id.clone())
        })
        .collect();
    let version = field.sequence();
    let Some(counter) = field
        .write(&list(&next), version, (0, Mutation::default()), &mut || {
            Ok(true)
        })
        .map_err(held)?
    else {
        return Ok(0);
    };
    let commands = field.commands(counter);
    device.held.author(NAME, counter, 0);
    device.queue.push(counter);
    device.persist()?;
    Ok(commands)
}

fn insert(device: &mut Device, id: String, first: bool) -> Out<usize> {
    let mut next = items(&device.read()?);
    if first {
        next.insert(0, id);
    } else {
        next.push(id);
    }
    written(device, &next)
}

fn shape(inserts: usize, every: usize, follow: bool) -> Out<String> {
    let dir = scratch("minted-ids");
    std::fs::remove_dir_all(&dir).ok();
    let schema = sequence::Kind::Map(vec![(
        "blocks".to_owned(),
        sequence::Kind::List(Box::new(sequence::Kind::Value)),
    )]);
    let empty = Value::Object(Object::with_capacity(0));
    let mut deployment = Deployment::new(schema.clone(), NAME, empty.clone());
    let mut writer = Device::new(&schema, &empty, 1, &dir)?;
    let mut reader = Device::new(&schema, &empty, 2, &dir)?;
    deployment.name(1, writer.writer.tie());
    deployment.name(2, reader.writer.tie());
    none(&landed(&mut writer, &deployment)?)?;
    none(&landed(&mut reader, &deployment)?)?;
    let mut extra = 0;
    let mut most = 0;
    for at in 0..inserts {
        most = most.max(insert(&mut writer, format!("m{at}"), false)?);
        if every != 0 && (at + 1) % every == 0 {
            let call = mint(&mut writer, &deployment, true)?.ok_or("no call")?;
            answered(&mut writer, &mut deployment, &call)?;
            if follow {
                none(&landed(&mut reader, &deployment)?)?;
                if at % 7 == 6 {
                    insert(&mut reader, format!("m_r{extra}"), extra % 2 == 0)?;
                    extra += 1;
                    let call = mint(&mut reader, &deployment, true)?.ok_or("no call")?;
                    answered(&mut reader, &mut deployment, &call)?;
                    none(&landed(&mut writer, &deployment)?)?;
                }
            }
        }
    }
    while !writer.queue.is_empty() {
        let call = mint(&mut writer, &deployment, true)?.ok_or("no call")?;
        answered(&mut writer, &mut deployment, &call)?;
    }
    none(&landed(&mut writer, &deployment)?)?;
    none(&landed(&mut reader, &deployment)?)?;
    let row = deployment.render()?;
    for device in [&mut writer, &mut reader] {
        let view = device.read()?;
        if view != row {
            return Err(format!(
                "d{}'s view is not the row: {} items against {}",
                device.index,
                items(&view).len(),
                items(&row).len()
            ));
        }
    }
    let inserts = inserts + extra;
    if items(&row).len() != inserts || items(&row).iter().any(|id| id.starts_with('m')) {
        return Err(format!(
            "the row holds {} of {inserts} items, one named by a minted id",
            items(&row).len()
        ));
    }
    let mut trimmed = items(&writer.read()?);
    trimmed.pop();
    let trim = written(&mut writer, &trimmed)?;
    let gone = trimmed.pop().ok_or("no item to trim")?;
    let renamed: Vec<String> = trimmed.iter().map(|id| pair(id)).collect();
    let other = written(&mut writer, &renamed)?;
    let mut back = items(&writer.read()?);
    back.push(pair(&gone));
    written(&mut writer, &back)?;
    let readded = items(&writer.read()?).last().cloned().unwrap_or_default();
    drop((writer, reader));
    if readded != gone {
        return Err(format!(
            "a settled row the view no longer holds, written back by its minted id {}, is named {readded}, not its hosted id {gone}",
            pair(&gone)
        ));
    }
    std::fs::remove_dir_all(&dir).ok();
    if trim > 1 || other > 1 {
        return Err(format!(
            "a trim of one item holds {trim} commands, a second naming each item by its other id {other}"
        ));
    }
    Ok(format!(
        "{} commits, {} incarnations, at most {most} commands an insert's record, {trim} the trim's, {other} a second trim's naming each item by its other id",
        deployment.version,
        deployment.incarnations()
    ))
}

/// Every shape once: whether each held.
pub(super) fn ids(inserts: usize) -> bool {
    let mut held = true;
    for (every, follow) in [(1, false), (5, false), (0, false), (1, true), (5, true)] {
        let how = format!(
            "push every {every}{}",
            if follow { ", followed" } else { "" }
        );
        match shape(inserts, every, follow) {
            Ok(said) => println!("minted: {inserts} inserts, {how}: {said}"),
            Err(error) => {
                held = false;
                println!("minted: {inserts} inserts, {how}: {error}");
            }
        }
    }
    held
}
