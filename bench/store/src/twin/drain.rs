//! `bench-store twin drain [keystrokes] [prefill] [seed]`: the product check `drain-text` hand
//! built, which a drawn history cannot reach (its outside writes are a token each). The text holds
//! `prefill` chars a server mutation typed, so the field was born empty and its log is not the
//! seed of the row the devices open on. The returning device goes offline, its seed of that row
//! landed first or not, and the deployment writes the whole text three times past the chunk bound
//! (`checks.ts`, `BULK`), re-keying it while the device is away. Both devices type `keystrokes`
//! each, the one online pushing as it types; the returning one comes back, lands the field
//! (born from another value than its seed: docs/spec/fields/log.yaml, Unlanded), keys and pushes.
//! Each answer carries the chunks written since the version the device last landed, as the
//! component's do. Every device's view must be the row, holding every mark typed and not deleted.
//!
//! Then the same landing with records on the seed: a device keyed records on the seed of an
//! unstarted field, one call of them on the wire and the rest minted, when a plain write moves the
//! row and the field starts from it. The call runs at head, its ops dropped and each record
//! retracted, out of the view at its answer (docs/spec/fields/log.yaml, Unlanded); the minted ones
//! key again on the log and fold.

use std::collections::BTreeSet;

use remote::held::{Answer, Call, Chunks, Code, Settled, Transition};
use sequence::chunk::rank::{CHAIN, PRINCIPAL};
use storage::held::Mutation;
use value::Value;

use super::deployment::{Deployment, Ran, held};
use super::values::{By, Tokens, observe};
use super::{Device, Kind, NAME, Out};

/// The most records one call carries (docs/spec/mutations/nested.yaml).
const CALL: usize = 64;

/// The bench's own bulk fill: past the chunk bound in chars and bytes.
const BULK: usize = 4096;

const MARKS: u32 = 0xf_0000;

fn chars(value: &Value) -> Vec<char> {
    match value {
        Value::String(text) => text.chars().collect(),
        _ => Vec::new(),
    }
}

fn marks(value: &Value) -> BTreeSet<char> {
    chars(value)
        .into_iter()
        .filter(|c| u32::from(*c) >= MARKS)
        .collect()
}

/// A keystroke as `checks.ts` types it: a marker scalar at the cursor, or one back.
fn typed(view: &Value, mark: u32, at: usize, back: bool) -> Value {
    let mut chars = chars(view);
    let at = at.min(chars.len());
    if back && at > 0 {
        chars.remove(at - 1);
    } else {
        chars.insert(at, char::from_u32(MARKS + mark).unwrap_or('?'));
    }
    Value::String(chars.into_iter().collect())
}

fn bulk(deployment: &mut Deployment) -> Out<()> {
    for at in 0..3u8 {
        deployment.outside(&mut |read| {
            let fill = char::from(b'a' + at).to_string();
            Value::String(fill.repeat(BULK.max(chars(read).len() + 1)))
        })?;
    }
    Ok(())
}

fn prefilled(prefill: usize) -> Value {
    Value::String(
        "abcdefghijklmnopqrstuvwxyz "
            .repeat(prefill.div_ceil(27))
            .chars()
            .take(prefill)
            .collect(),
    )
}

/// The control version the device's last chunk answer named, none before its first.
pub(super) const fn since(device: &Device) -> Option<u32> {
    if device.at == 0 {
        None
    } else {
        Some(device.at)
    }
}

/// The device lands the deployment's chunk answer: its refusals.
pub(super) fn landed(device: &mut Device, deployment: &Deployment) -> Out<Vec<(i64, Code)>> {
    let transition = Transition {
        ts: u64::from(deployment.version),
        pages: vec![(NAME.to_owned(), deployment.page())],
        chunks: vec![(
            NAME.to_owned(),
            deployment.chunks(device.writer, device.index, since(device))?,
        )],
        ..Transition::default()
    };
    let settled = device
        .held
        .transition(&mut device.fields, transition)
        .map_err(|error| format!("d{}'s landing: {error}", device.index))?;
    device.at = deployment.version;
    device.persist()?;
    Ok(refusals(&settled))
}

pub(super) fn refusals(settled: &[Settled]) -> Vec<(i64, Code)> {
    settled
        .iter()
        .filter_map(|each| match each {
            Settled::Refused { counter, code, .. } => Some((*counter, *code)),
            Settled::Folded { .. } | Settled::Replaced { .. } => None,
        })
        .collect()
}

pub(super) fn none(refused: &[(i64, Code)]) -> Out<()> {
    match refused.first() {
        Some((counter, code)) => Err(format!("#{counter} refused {code:?}")),
        None => Ok(()),
    }
}

pub(super) fn broke(index: u32, what: &str, error: &remote::RemoteError) -> String {
    format!("d{index}'s {what}: {error}")
}

/// Keys the device's first unsent records, as its push lane mints them, landing its chunk answer
/// first when its keys wait on one; `fly` puts them on the wire.
pub(super) fn mint(device: &mut Device, deployment: &Deployment, fly: bool) -> Out<Option<Call>> {
    let index = device.index;
    let keys = |device: &mut Device| {
        device
            .held
            .keys(&mut device.fields, NAME, None, false)
            .map_err(|error| broke(index, "keys", &error))
    };
    if !keys(device)? {
        none(&landed(device, deployment)?)?;
        if !keys(device)? {
            return Err(format!("d{index} still waits on its chunk answer"));
        }
    }
    let mut cursor = None;
    let mut fence = false;
    let mut entries = Vec::with_capacity(CALL);
    for counter in device.queue.iter().take(CALL) {
        let minted = device
            .held
            .minted(&mut device.fields, NAME, *counter, &mut cursor)
            .map_err(|error| broke(index, "mint", &error))?;
        fence |= minted.3;
        entries.push((NAME.to_owned(), *counter));
    }
    if !fly {
        return Ok(None);
    }
    let call = device
        .held
        .fly(&mut device.fields, &entries, fence)
        .map_err(|error| broke(index, "call", &error))?;
    let sent: BTreeSet<i64> = entries.iter().map(|(_, counter)| *counter).collect();
    device.queue.retain(|counter| !sent.contains(counter));
    Ok(Some(call))
}

/// The deployment runs `call` and the device lands its answer: its refusals.
fn answered(
    device: &mut Device,
    deployment: &mut Deployment,
    call: &Call,
) -> Out<Vec<(i64, Code)>> {
    let index = device.index;
    let verdicts = deployment.push(
        (index, device.writer.tie()),
        (call.records.as_slice(), call.pairs.as_slice()),
        (&BTreeSet::new(), &|_| Ran::As),
        &mut |_, expected| expected.clone(),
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
    Ok(refusals(&settled))
}

/// docs/spec/fields/log.yaml, Unlanded: a text the device's push holds bare, the row its call
/// inserted, while a record the device wrote after that push went on the wire stands unsent, keyed
/// on its head. The bare answer makes the head the seed of the row's value and keys the record
/// again onto it, so its push applies on the started field: the row is every char typed, no
/// record ran at head, and the view is the row.
pub(super) fn bare() -> Out<String> {
    let dir = scratch("bare");
    std::fs::remove_dir_all(&dir).ok();
    let schema = Kind::Text.schema();
    let row = Value::String("ab".to_owned());
    let mut deployment = Deployment::new(schema.clone(), NAME, row.clone());
    let mut device = Device::new(&schema, &row, 1, &dir)?;
    deployment.name(1, device.writer.tie());
    none(&landed(&mut device, &deployment)?)?;
    written(&mut device, &Value::String("abX".to_owned()))?;
    let first = mint(&mut device, &deployment, true)?.ok_or("no call")?;
    written(&mut device, &Value::String("abXY".to_owned()))?;
    let index = device.index;
    let verdicts = deployment.push(
        (index, device.writer.tie()),
        (first.records.as_slice(), first.pairs.as_slice()),
        (&BTreeSet::new(), &|_| Ran::As),
        &mut |_, expected| expected.clone(),
    )?;
    deployment.bare()?;
    let chunks = Chunks::Unstarted {
        page: deployment.page(),
        own: Some(index),
    };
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
    none(&refusals(&settled))?;
    drained(&mut device, &mut deployment)?;
    none(&landed(&mut device, &deployment)?)?;
    let row = deployment.render()?;
    let view = device.read()?;
    drop(device);
    std::fs::remove_dir_all(&dir).ok();
    let text = |value: &Value| match value {
        Value::String(text) => text.clone(),
        _ => "?".to_owned(),
    };
    if text(&row) != "abXY" || view != row || deployment.moved > 0 {
        return Err(format!(
            "the row is {}, the view {}, {} record(s) run at head",
            text(&row),
            text(&view),
            deployment.moved
        ));
    }
    Ok(format!(
        "the row {}, the view the row, no record run at head",
        text(&row)
    ))
}

/// docs/spec/fields/log.yaml, Unlanded, for the containers (`Containers::reborn`): a list, a
/// tree, a map or an object the device's push holds bare while records it wrote after that push
/// went on the wire stand unsent, keyed on its head, each drawn over the view the one before left
/// (`(pick, at)` as `values.ts` draws them), so a later record names an item an earlier one
/// inserted. The bare answer re-keys them onto the seed of the row's value: their push applies,
/// none runs at head or is refused, the row is what the device last wrote, and the view is the
/// row; `session`, this device's place in a peer session it writes in.
pub(super) fn reborn(
    kind: Kind,
    (size, named): (usize, bool),
    writes: &[(f64, f64)],
    session: Option<u32>,
) -> Out<String> {
    let dir = scratch(&format!(
        "reborn-{}-{size}-{named}-{session:?}",
        kind.name()
    ));
    std::fs::remove_dir_all(&dir).ok();
    let schema = kind.schema();
    let mut tokens = Tokens::default();
    let row = tokens.seed(kind, size, named);
    let mut deployment = Deployment::new(schema.clone(), NAME, row.clone());
    let mut device = Device::new(&schema, &row, 1, &dir)?;
    deployment.name(1, device.writer.tie());
    none(&landed(&mut device, &deployment)?)?;
    device.field()?.name(session);
    let (first, rest) = writes.split_first().ok_or("no write")?;
    let view = device.read()?;
    written(
        &mut device,
        &tokens.write(kind, &view, *first, By::Device).0,
    )?;
    let call = mint(&mut device, &deployment, true)?.ok_or("no call")?;
    for draw in rest {
        let view = device.read()?;
        written(&mut device, &tokens.write(kind, &view, *draw, By::Device).0)?;
    }
    let meant = observe(kind, &device.read()?);
    let index = device.index;
    let unnamed = deployment.unnamed();
    deployment.name(unnamed, device.writer.tie());
    let verdicts = deployment.push(
        (unnamed, device.writer.tie()),
        (call.records.as_slice(), call.pairs.as_slice()),
        (&BTreeSet::new(), &|_| Ran::As),
        &mut |_, expected| expected.clone(),
    )?;
    deployment.bare()?;
    let chunks = Chunks::Unstarted {
        page: deployment.page(),
        own: Some(unnamed),
    };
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
    none(&refusals(&settled))?;
    let queued = device.queue.len();
    drained(&mut device, &mut deployment)?;
    none(&landed(&mut device, &deployment)?)?;
    let row = deployment.render()?;
    let view = device.read()?;
    drop(device);
    std::fs::remove_dir_all(&dir).ok();
    let held = observe(kind, &row);
    if held != meant || view != row || deployment.moved > 0 {
        return Err(format!(
            "the row reads {held}, the device wrote {meant}; the view {} the row; {} record(s) run at head",
            if view == row { "is" } else { "is not" },
            deployment.moved
        ));
    }
    Ok(format!(
        "{queued} record(s) keyed again and applied, the row what the device wrote, the view the row"
    ))
}

/// docs/spec/fields/log.yaml, Unlanded, beside docs/spec/sync/peers.yaml, Placed: a list the
/// device writes at place 0 of a peer session while its first push holds the field bare, and the
/// record member 1 wrote over what that push inserted (`(pick, at)`, a drop or a set of the last
/// item), placed on the device. The bare answer names the device's items under the index the
/// judge gave it; the placed record names them by that id from then on, so the view the answer
/// lands is the one it showed before.
pub(super) fn placed(named: bool, draw: (f64, f64)) -> Out<String> {
    let kind = Kind::List;
    let dir = scratch(&format!("placed-{named}-{}", draw.0));
    std::fs::remove_dir_all(&dir).ok();
    let schema = kind.schema();
    let mut tokens = Tokens::default();
    let row = tokens.seed(kind, 3, named);
    let mut deployment = Deployment::new(schema.clone(), NAME, row.clone());
    let mut device = Device::new(&schema, &row, 1, &dir)?;
    let mut member = Device::new(&schema, &row, 2, &dir)?;
    deployment.name(1, device.writer.tie());
    none(&landed(&mut device, &deployment)?)?;
    none(&landed(&mut member, &deployment)?)?;
    device.field()?.name(Some(0));
    member.field()?.name(Some(1));
    let view = device.read()?;
    written(
        &mut device,
        &tokens.write(kind, &view, (0.1, 1.0), By::Device).0,
    )?;
    let counter = *device.queue.last().ok_or("no record")?;
    framed((&mut device, 0), &mut member, (counter, 1))?;
    let call = mint(&mut device, &deployment, true)?.ok_or("no call")?;
    let view = member.read()?;
    written(&mut member, &tokens.write(kind, &view, draw, By::Device).0)?;
    let theirs = *member.queue.last().ok_or("no placed record")?;
    framed((&mut member, 1), &mut device, (theirs, 2))?;
    let meant = observe(kind, &device.read()?);
    if meant == observe(kind, &view) {
        return Err("the placed record changed nothing".to_owned());
    }
    let index = device.index;
    let unnamed = deployment.unnamed();
    deployment.name(unnamed, device.writer.tie());
    let verdicts = deployment.push(
        (unnamed, device.writer.tie()),
        (call.records.as_slice(), call.pairs.as_slice()),
        (&BTreeSet::new(), &|_| Ran::As),
        &mut |_, expected| expected.clone(),
    )?;
    deployment.bare()?;
    let chunks = Chunks::Unstarted {
        page: deployment.page(),
        own: Some(unnamed),
    };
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
    none(&refusals(&settled))?;
    let shown = observe(kind, &device.read()?);
    drop((device, member));
    std::fs::remove_dir_all(&dir).ok();
    if shown != meant {
        return Err(format!(
            "the view shows {shown} after the bare answer, {meant} before it"
        ));
    }
    Ok(format!(
        "the view after the bare answer the one before it, {shown}"
    ))
}

/// Own record `counter` of the member at `place` stamped `stamp` and placed on `on`, its
/// author's pushes decided through none, so it enters the view.
fn framed(
    (from, place): (&mut Device, u32),
    on: &mut Device,
    (counter, stamp): (i64, u64),
) -> Out<()> {
    let field = from.field()?;
    field.restamp(&[counter], stamp).map_err(held)?;
    let rows = field
        .framed(counter, place)
        .map_err(held)?
        .ok_or("no frame")?;
    let writer = from.writer;
    from.persist()?;
    let field = on.field()?;
    field
        .place(
            (place, writer),
            counter,
            (stamp, stamp, stamp, [0; CHAIN]),
            &rows,
            [1; PRINCIPAL],
        )
        .map_err(held)?;
    field.decide(place, None).map_err(held)?;
    on.persist()
}

pub(super) fn drained(device: &mut Device, deployment: &mut Deployment) -> Out<()> {
    while !device.queue.is_empty() {
        let call = mint(device, deployment, true)?.ok_or("no call")?;
        none(&answered(device, deployment, &call)?)?;
    }
    Ok(())
}

fn written(device: &mut Device, next: &Value) -> Out<()> {
    let field = device.field()?;
    let version = field.sequence();
    if let Some(counter) = field
        .write(next, version, (0, Mutation::default()), &mut || Ok(true))
        .map_err(held)?
    {
        device.held.author(NAME, counter, 0);
        device.queue.push(counter);
    }
    device.persist()
}

/// Both devices' views are the row, which holds `expected`'s marks and no other.
fn agreed(
    devices: [&mut Device; 2],
    deployment: &Deployment,
    expected: &BTreeSet<char>,
) -> Out<()> {
    let row = deployment.render()?;
    for device in devices {
        let view = device.read()?;
        if view != row {
            let (v, r) = (chars(&view), chars(&row));
            let mv = marks(&view);
            let mr = marks(&row);
            return Err(format!(
                "d{}'s view is not the row: {} chars against {}, marks {} against {}, {} only in the view, {} only in the row; plain {} against {}",
                device.index,
                v.len(),
                r.len(),
                mv.len(),
                mr.len(),
                mv.difference(&mr).count(),
                mr.difference(&mv).count(),
                v.iter().filter(|c| u32::from(**c) < MARKS).count(),
                r.iter().filter(|c| u32::from(**c) < MARKS).count(),
            ));
        }
    }
    let shown = marks(&row);
    if shown != *expected {
        return Err(format!(
            "the row holds {} marks, {} lost and {} not typed",
            shown.len(),
            expected.difference(&shown).count(),
            shown.difference(expected).count()
        ));
    }
    Ok(())
}

pub(super) fn scratch(name: &str) -> std::path::PathBuf {
    std::env::temp_dir()
        .join("device-harness")
        .join(format!("twin-{name}-{}", std::process::id()))
}

/// The drain: `landed`, whether the returning device landed the field before it went offline.
fn drain(keystrokes: usize, prefill: usize, seed: u32, landed_first: bool) -> Out<String> {
    let dir = scratch("drain");
    std::fs::remove_dir_all(&dir).ok();
    let schema = Kind::Text.schema();
    let mut deployment = Deployment::new(schema.clone(), NAME, Value::String(String::new()));
    deployment.outside(&mut |_| prefilled(prefill))?;
    let row = deployment.value.clone();
    let mut typist = Device::new(&schema, &row, 1, &dir)?;
    let mut returning = Device::new(&schema, &row, 2, &dir)?;
    deployment.name(1, typist.writer.tie());
    deployment.name(2, returning.writer.tie());
    none(&landed(&mut typist, &deployment)?)?;
    if landed_first {
        none(&landed(&mut returning, &deployment)?)?;
    }
    bulk(&mut deployment)?;
    none(&landed(&mut typist, &deployment)?)?;
    let mut draw = seed;
    let mut next = || {
        draw = draw.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (draw >> 8) as usize
    };
    let (mut ours, mut theirs) = (0usize, 0usize);
    for stroke in 0..keystrokes {
        let mark = u32::try_from(stroke).map_err(|e| e.to_string())?;
        for (device, cursor, mark) in [
            (&mut typist, &mut ours, mark * 2),
            (&mut returning, &mut theirs, mark * 2 + 1),
        ] {
            let view = device.read()?;
            let len = chars(&view).len();
            if next() % 19 == 0 {
                *cursor = next() % (len + 1);
            }
            *cursor = (*cursor).min(len);
            let back = *cursor > 0 && next() % 9 == 0;
            written(device, &typed(&view, mark, *cursor, back))?;
            if back {
                *cursor -= 1;
            } else {
                *cursor += 1;
            }
        }
        if stroke % 5 == 4 {
            let call = mint(&mut typist, &deployment, true)?.ok_or("no call")?;
            none(&answered(&mut typist, &mut deployment, &call)?)?;
        }
    }
    drained(&mut typist, &mut deployment)?;
    let mut expected = marks(&typist.read()?);
    expected.extend(marks(&returning.read()?));
    drained(&mut returning, &mut deployment)?;
    none(&landed(&mut typist, &deployment)?)?;
    none(&landed(&mut returning, &deployment)?)?;
    agreed([&mut typist, &mut returning], &deployment, &expected)?;
    drop((typist, returning));
    std::fs::remove_dir_all(&dir).ok();
    Ok(format!(
        "{} commits, {} marks",
        deployment.version,
        expected.len()
    ))
}

/// Records on the seed of an unstarted field when a plain write moves the row and the field
/// starts from it: one call on the wire, run at head and retracted, and the rest minted, keyed
/// again on the log.
fn minted(keystrokes: usize, prefill: usize) -> Out<String> {
    let dir = scratch("minted");
    std::fs::remove_dir_all(&dir).ok();
    let schema = Kind::Text.schema();
    let empty = Value::String(String::new());
    let mut deployment = Deployment::new(schema.clone(), NAME, empty.clone());
    let mut typist = Device::new(&schema, &empty, 1, &dir)?;
    let mut returning = Device::new(&schema, &empty, 2, &dir)?;
    deployment.name(1, typist.writer.tie());
    deployment.name(2, returning.writer.tie());
    none(&landed(&mut returning, &deployment)?)?;
    let half = keystrokes.div_ceil(2).min(CALL);
    let mut sent = BTreeSet::new();
    for stroke in 0..keystrokes {
        let mark = u32::try_from(stroke).map_err(|e| e.to_string())?;
        let view = returning.read()?;
        let at = chars(&view).len();
        written(&mut returning, &typed(&view, mark, at, false))?;
        if stroke < half {
            sent.insert(char::from_u32(MARKS + mark).unwrap_or('?'));
        }
    }
    let unsent: BTreeSet<char> = marks(&returning.read()?)
        .difference(&sent)
        .copied()
        .collect();
    let queue = std::mem::take(&mut returning.queue);
    let (first, rest) = queue.split_at(half.min(queue.len()));
    returning.queue = first.to_vec();
    let call = mint(&mut returning, &deployment, true)?;
    returning.queue = rest.to_vec();
    if !returning.queue.is_empty() {
        mint(&mut returning, &deployment, false)?;
    }
    deployment.plain(&mut |_| prefilled(prefill))?;
    bulk(&mut deployment)?;
    none(&landed(&mut returning, &deployment)?)?;
    if let Some(call) = call {
        let retracted = deployment.retracted;
        let refused = answered(&mut returning, &mut deployment, &call)?;
        let ran = deployment.retracted - retracted;
        let shown = marks(&returning.read()?);
        let kept = shown.intersection(&sent).count();
        if !refused.is_empty() || usize::try_from(ran).ok() != Some(call.records.len()) || kept > 0
        {
            return Err(format!(
                "the call on the seed: {} of {} records retracted, {} refused; {kept} of its {} marks still in the view",
                ran,
                call.records.len(),
                refused.len(),
                sent.len()
            ));
        }
    }
    drained(&mut returning, &mut deployment)?;
    none(&landed(&mut typist, &deployment)?)?;
    none(&landed(&mut returning, &deployment)?)?;
    agreed([&mut typist, &mut returning], &deployment, &unsent)?;
    drop((typist, returning));
    std::fs::remove_dir_all(&dir).ok();
    Ok(format!(
        "{} ran at head and retracted, out of the view at the answer, {} keyed again and folded",
        sent.len(),
        unsent.len()
    ))
}

/// Every shape once: whether each held.
pub(super) fn drains(keystrokes: usize, prefill: usize, seed: u32) -> bool {
    let shapes: [(&str, Out<String>); 3] = [
        (
            "landed before offline",
            drain(keystrokes, prefill, seed, true),
        ),
        ("seeded offline", drain(keystrokes, prefill, seed, false)),
        ("records on the seed", minted(keystrokes, prefill.max(1))),
    ];
    let mut held = true;
    for (name, outcome) in shapes {
        match outcome {
            Ok(said) => {
                println!("drain: {name}: {keystrokes} keystrokes, prefill {prefill}: {said}");
            }
            Err(error) => {
                held = false;
                println!("drain: {name}: {keystrokes} keystrokes, prefill {prefill}: {error}");
            }
        }
    }
    held
}
