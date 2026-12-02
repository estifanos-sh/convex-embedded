//! `bench-store twin inserts [inserts]`: the `inserts` product check hand built, which a drawn
//! history cannot reach (its calls are never cut and its lists stay under a chunk's bound). A
//! device inserts `inserts` blocks one after another, each after the last, writing the id it minted
//! for the row into a list of a parent, and the deployment files each row under its hosted id
//! (`Ran::More`). Its push lane sends a call every `every` inserts while the device writes on,
//! and the call's room ends after `room` records: the rest go first in the next call as minted
//! (`Verdict::NotRun`). One call's fold re-keys the list past the bound more than once, so its
//! answer carries the map of a chunk made and retired since the device's version, which reaches
//! the list's container through the map that made it (docs/spec/fields/log.yaml, Repointed). The
//! device's view must read after every answer, and every device's view be the deployment's list,
//! every block in it once.

use std::collections::BTreeSet;

use remote::held::{Answer, Call, Verdict};
use value::Value;

use super::deployment::{Deployment, Ran};
use super::drain::{broke, landed, mint, none, refusals, scratch, since};
use super::ids::{hosted, items, written};
use super::{Device, NAME, Out};

/// A Convex id's length: past the chunk bound in bytes at about 130 items, as the live check's.
const ID: usize = 32;

fn minted(at: usize) -> String {
    format!("m{at:0>width$}", width = ID - 1)
}

/// A call the deployment ran, its answer not yet landed: the records past `room` not run.
struct Flight {
    call: Call,
    verdicts: Vec<Verdict>,
    version: u32,
    chunks: remote::held::Chunks,
}

fn flown(device: &mut Device, deployment: &mut Deployment, room: usize) -> Out<Option<Flight>> {
    let Some(call) = mint(device, deployment, true)? else {
        return Ok(None);
    };
    let ran = call.records.len().min(room);
    let mut verdicts = deployment.push(
        (device.index, device.writer.tie()),
        (&call.records[..ran], call.pairs.as_slice()),
        (&BTreeSet::new(), &|_| Ran::More, &i64::unsigned_abs),
        &mut |_, value| hosted(value),
    )?;
    verdicts.resize(call.records.len(), Verdict::NotRun);
    let chunks = deployment.chunks(device.writer, device.index, since(device))?;
    Ok(Some(Flight {
        call,
        verdicts,
        version: deployment.version,
        chunks,
    }))
}

/// The device lands `flight`'s answer, its records not run first in the next call: how many.
fn answered(device: &mut Device, flight: Flight) -> Out<usize> {
    let index = device.index;
    let kept: Vec<i64> = flight
        .call
        .records
        .iter()
        .zip(&flight.verdicts)
        .filter(|(_, verdict)| **verdict == Verdict::NotRun)
        .map(|((_, counter, _), _)| *counter)
        .collect();
    let settled = device
        .held
        .answer(
            &mut device.fields,
            Answer::Ran {
                ts: u64::from(flight.version),
                verdicts: flight.verdicts,
                chunks: vec![(NAME.to_owned(), flight.chunks)],
            },
        )
        .map_err(|error| broke(index, "answer", &error))?;
    device.at = device.at.max(flight.version);
    let cut = kept.len();
    device.queue.splice(0..0, kept);
    device.persist()?;
    none(&refusals(&settled))?;
    device
        .read()
        .map_err(|error| format!("its view at {}: {error}", device.at))?;
    Ok(cut)
}

fn insert(device: &mut Device, at: usize) -> Out<()> {
    let mut next = items(&device.read()?);
    next.push(minted(at));
    written(device, &next)?;
    Ok(())
}

fn shape(inserts: usize, every: usize, room: usize) -> Out<String> {
    let dir = scratch("inserts");
    std::fs::remove_dir_all(&dir).ok();
    let schema = sequence::Kind::Map(vec![(
        "blocks".to_owned(),
        sequence::Kind::List(Box::new(sequence::Kind::Value)),
    )]);
    let empty = Value::Object(value::Object::with_capacity(0));
    let mut deployment = Deployment::new(schema.clone(), NAME, empty.clone());
    let mut writer = Device::new(&schema, &empty, 1, &dir)?;
    let mut reader = Device::new(&schema, &empty, 2, &dir)?;
    deployment.name(1, writer.writer.tie());
    deployment.name(2, reader.writer.tie());
    none(&landed(&mut writer, &deployment)?)?;
    none(&landed(&mut reader, &deployment)?)?;
    let mut flight: Option<Flight> = None;
    let mut cut = 0usize;
    for at in 0..inserts {
        insert(&mut writer, at).map_err(|error| format!("insert {at}: {error}"))?;
        if (at + 1) % every != 0 {
            continue;
        }
        if let Some(flying) = flight.take() {
            cut += answered(&mut writer, flying)
                .map_err(|error| format!("the answer at insert {at}: {error}"))?;
        }
        flight = flown(&mut writer, &mut deployment, room)
            .map_err(|error| format!("the call at insert {at}: {error}"))?;
    }
    if let Some(flying) = flight.take() {
        cut +=
            answered(&mut writer, flying).map_err(|error| format!("the last answer: {error}"))?;
    }
    while !writer.queue.is_empty() {
        let flying = flown(&mut writer, &mut deployment, room)?.ok_or("no call")?;
        cut +=
            answered(&mut writer, flying).map_err(|error| format!("a drain's answer: {error}"))?;
    }
    none(&landed(&mut writer, &deployment)?)?;
    none(&landed(&mut reader, &deployment)?)?;
    let row = deployment.render()?;
    for device in [&mut writer, &mut reader] {
        let view = device
            .read()
            .map_err(|error| format!("d{}'s view: {error}", device.index))?;
        if view != row {
            return Err(format!(
                "d{}'s view is not the row: {} items against {}",
                device.index,
                items(&view).len(),
                items(&row).len()
            ));
        }
    }
    let held = items(&row);
    let distinct: BTreeSet<&String> = held.iter().collect();
    if held.len() != inserts || distinct.len() != inserts {
        return Err(format!(
            "the row holds {} of {inserts} items, {} distinct",
            held.len(),
            distinct.len()
        ));
    }
    drop((writer, reader));
    std::fs::remove_dir_all(&dir).ok();
    Ok(format!(
        "{} commits, {} incarnations, {cut} records cut",
        deployment.version,
        deployment.incarnations()
    ))
}

/// Every shape once: whether each held.
pub(super) fn inserts(inserts: usize) -> bool {
    let mut held = true;
    for (every, room) in [
        (1, 64),
        (8, 5),
        (40, 33),
        (100, 64),
        (inserts, 64),
        (inserts, 40),
    ] {
        match shape(inserts, every, room) {
            Ok(said) => {
                println!("inserts: {inserts} inserts, a call every {every}, room {room}: {said}");
            }
            Err(error) => {
                held = false;
                println!("inserts: {inserts} inserts, a call every {every}, room {room}: {error}");
            }
        }
    }
    held
}
