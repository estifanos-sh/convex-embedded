//! `bench-store twin raw`: a held field going raw and back after a re-key the device has not
//! landed (docs/spec/fields/log.yaml, Raw, Repointed), hand built where the drawn histories cannot
//! reach it: they write values of the field's kind alone. A device lands the field's first state,
//! one chunk, or lands nothing before the raw answer; a server mutation's write past the bound
//! cuts that chunk into parts, writing its re-key maps; a plain write of a value the kind does not
//! take holds the field raw, and the device lands that answer, which carries the value in place of
//! the chunks; a write of the kind ends it, and the device lands again. Each landing asks at the
//! control version the device's held state sends (`Held::wants`), so an answer carries only the
//! chunks and maps folds past it wrote, as the component's `Answers.chunks` does: a raw landing
//! that moved that version past the head's would leave the cut chunk's parts and maps unsent, the
//! device's view not the row.

use remote::held::{Chunks, Code, Delivery, Transition};
use value::Value;

use super::deployment::Deployment;
use super::drain::{none, refusals, scratch};
use super::{Device, NAME, Out};

/// The control counter a landing asked at, none for no version, and the records it refused.
type Landed = (Option<u64>, Vec<(i64, Code)>);

struct Case {
    name: &'static str,
    kind: sequence::Kind,
    seed: Value,
    grown: Value,
}

fn cases() -> Vec<Case> {
    let line = |at: usize| format!("{at:04} {}", "x".repeat(96));
    vec![
        Case {
            name: "text",
            kind: sequence::Kind::Text,
            seed: Value::String("seed".to_owned()),
            grown: Value::String(format!("seed{}", "abcdefgh".repeat(1024))),
        },
        Case {
            name: "list",
            kind: sequence::Kind::List(Box::new(sequence::Kind::Value)),
            seed: Value::Array(vec![Value::String(line(0))]),
            grown: Value::Array((0..80).map(|at| Value::String(line(at))).collect()),
        },
    ]
}

/// The tail a write of the kind appends, ending the raw value.
fn appended(kind: &sequence::Kind, read: &Value) -> Value {
    match (kind, read) {
        (sequence::Kind::Text, Value::String(text)) => Value::String(format!("{text}!")),
        (_, Value::Array(items)) => {
            let mut items = items.clone();
            items.push(Value::String("tail".to_owned()));
            Value::Array(items)
        }
        _ => read.clone(),
    }
}

/// The device reads the row's page, then lands the chunk answer its held state asks for at the
/// version it sends: that version's counter, and the refusals.
fn landed(device: &mut Device, deployment: &Deployment) -> Out<Landed> {
    let paged = Transition {
        ts: u64::from(deployment.version),
        pages: vec![(NAME.to_owned(), deployment.page())],
        ..Transition::default()
    };
    let mut settled = device
        .held
        .transition(&mut device.fields, paged)
        .map_err(|error| format!("d{}'s page: {error}", device.index))?;
    let asked = device
        .held
        .wants(NAME)
        .chunks
        .ok_or_else(|| format!("d{} asks no chunks", device.index))?;
    let since = asked
        .map(|version| u32::try_from(version.counter))
        .transpose()
        .map_err(|error| error.to_string())?;
    let transition = Transition {
        ts: u64::from(deployment.version),
        pages: vec![(NAME.to_owned(), deployment.page())],
        chunks: vec![(
            NAME.to_owned(),
            deployment.chunks(device.writer, device.index, since)?,
        )],
        ..Transition::default()
    };
    settled.extend(
        device
            .held
            .transition(&mut device.fields, transition)
            .map_err(|error| format!("d{}'s landing: {error}", device.index))?,
    );
    device.at = deployment.version;
    device.persist()?;
    Ok((asked.map(|version| version.counter), refusals(&settled)))
}

fn sent(at: Option<u64>) -> String {
    at.map_or_else(|| "none".to_owned(), |at| at.to_string())
}

/// One kind's case, the device landing the field's first state before the re-key or first landing
/// the raw answer (`fresh`): what it asked at each landing, and whether its views were the row's.
fn run(case: &Case, dir: &std::path::Path, fresh: bool) -> Out<String> {
    let mut deployment = Deployment::new(case.kind.clone(), NAME, case.seed.clone());
    deployment.start()?;
    let mut device = Device::new(&case.kind, &case.seed, 1, dir)?;
    deployment.name(1, device.writer.tie());
    let first = if fresh {
        "-".to_owned()
    } else {
        let (first, refused) = landed(&mut device, &deployment)?;
        none(&refused)?;
        sent(first)
    };
    let held = deployment.version;
    let before = deployment.incarnations();
    deployment.outside(&mut |_| case.grown.clone())?;
    let cut = deployment.incarnations();
    let maps = match deployment.chunks(device.writer, 1, Some(held))? {
        Chunks::Started {
            landing: Delivery::Chunks { maps, .. },
            ..
        } => maps.len(),
        Chunks::Started { .. } | Chunks::Unstarted { .. } => 0,
    };
    if cut <= before || maps == 0 {
        return Err(format!(
            "the grown write re-keyed nothing: {before} incarnations, then {cut}, {maps} maps past v{held}"
        ));
    }
    let raw = Value::Float64(42.0);
    deployment.raw(raw.clone())?;
    let (during, refused) = landed(&mut device, &deployment)?;
    none(&refused)?;
    let shown = device.read()?;
    if shown != raw {
        return Err(format!(
            "the raw landing's view is not the row's value: {shown:?}"
        ));
    }
    let kind = case.kind.clone();
    deployment.outside(&mut |read| appended(&kind, read))?;
    let (after, refused) = landed(&mut device, &deployment)?;
    none(&refused)?;
    let view = device.read()?;
    let row = deployment.render()?;
    let line = format!(
        "{before} incarnation(s) cut into {cut} at v{} ({maps} map(s)), raw at v{}, back at v{}; asked at {}, {}, {}",
        held + 1,
        held + 2,
        deployment.version,
        first,
        sent(during),
        sent(after),
    );
    if view != row {
        return Err(format!("{line}: the view is not the row"));
    }
    Ok(line)
}

/// `twin raw`: each kind's case, whether each held.
pub(super) fn raw() -> bool {
    let dir = scratch("raw");
    let mut held = true;
    for case in cases() {
        for (fresh, how) in [(false, "landed before"), (true, "first landing raw")] {
            std::fs::remove_dir_all(&dir).ok();
            match run(&case, &dir, fresh) {
                Ok(line) => println!("raw: {} {how}: {line}: the view is the row", case.name),
                Err(error) => {
                    held = false;
                    println!("raw: {} {how}: RED {error}", case.name);
                }
            }
        }
    }
    std::fs::remove_dir_all(&dir).ok();
    held
}
