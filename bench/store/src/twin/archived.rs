//! `bench-store twin archived`: a refused held text record's archive is the after-image its
//! device showed once it was written (docs/spec/mutations/revisions.yaml, Shown), hand
//! built where the drawn histories do not reach: they refuse a record as it is written, never
//! after a landing or beside an earlier refusal, and never under the writer a copy of the store
//! pushed. Each case writes `xya` and `xyab` on `xy` offline and checks each refused record's
//! archive against what its write showed.
//!
//! - A landing since: another writer's `Z` lands before both are refused in one call.
//! - An earlier refusal: `xya` is refused in one call, `xyab` in the next.
//! - A copy's rows: a copy of the store under the same writer pushed `T` first, as a restored
//!   store's twin does (docs/spec/sync/reclaim.yaml, Rotate), and its row lands before the
//!   refusal; and again with the store closed and opened between the writes and the landing.

use remote::held::{Answer, Code, Settled, Verdict};
use storage::held::{Field, Mutation};
use value::Value;

use super::deployment::{Deployment, Ran, held};
use super::pairs::landed;
use super::{Device, NAME, Out};

const SEED: &str = "xy";

fn text(value: &str) -> Value {
    Value::String(value.to_owned())
}

fn shown(value: &Value) -> String {
    match value {
        Value::String(text) => format!("\"{text}\""),
        _ => "?".to_owned(),
    }
}

/// The device's write of `next`, its record's counter and the view it showed.
fn written(device: &mut Device, next: &str) -> Out<(i64, Value)> {
    let field = device.field()?;
    let version = field.sequence();
    let counter = field
        .write(&text(next), version, (0, Mutation::default()), &mut || {
            Ok(true)
        })
        .map_err(held)?
        .ok_or("the write changed nothing")?;
    device.held.author(NAME, counter, 0);
    device.persist()?;
    Ok((counter, device.read()?))
}

/// One call carrying `counters`, each refused: the archive each refusal keeps.
fn refused(device: &mut Device, counters: &[i64], ts: u64) -> Out<Vec<(i64, Value)>> {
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
    device
        .held
        .fly(&mut device.fields, &entries, fence)
        .map_err(|error| format!("its call: {error}"))?;
    let settled = device
        .held
        .answer(
            &mut device.fields,
            Answer::Ran {
                ts,
                verdicts: vec![Verdict::Refused(Code::Rejected); counters.len()],
                chunks: Vec::new(),
            },
        )
        .map_err(|error| format!("its answer: {error}"))?;
    device.persist()?;
    Ok(settled
        .into_iter()
        .filter_map(|each| match each {
            Settled::Refused { counter, shown, .. } => Some((counter, shown)),
            Settled::Folded { .. } => None,
        })
        .collect())
}

/// What the device's text keeps for its pending records' images: landings, the cells they took
/// out, and images kept.
fn kept(device: &mut Device) -> Out<(usize, u32, usize)> {
    match device.field()? {
        Field::Text(chars) => Ok((
            chars.arrived.len(),
            chars
                .arrived
                .values()
                .flat_map(|arrived| arrived.hid.iter())
                .map(|(_, len)| *len)
                .sum(),
            chars.images.len(),
        )),
        Field::Kinds(_) => Err("not a text".to_owned()),
    }
}

/// The copy's write of `next` pushed and applied.
fn pushed(copy: &mut Device, deployment: &mut Deployment, next: &str) -> Out<()> {
    landed(copy, deployment)?;
    let (counter, _) = written(copy, next)?;
    let mut cursor = None;
    let minted = copy
        .held
        .minted(&mut copy.fields, NAME, counter, &mut cursor)
        .map_err(|error| format!("its mint: {error}"))?;
    let call = copy
        .held
        .fly(&mut copy.fields, &[(NAME.to_owned(), counter)], minted.3)
        .map_err(|error| format!("its call: {error}"))?;
    let verdicts = deployment.push(
        (copy.index, copy.writer.tie()),
        (call.records.as_slice(), call.pairs.as_slice()),
        (&std::collections::BTreeSet::new(), &|_| Ran::As),
        &mut |_, expected| expected.clone(),
    )?;
    if verdicts.iter().any(|verdict| *verdict != Verdict::Applied) {
        return Err(format!("the copy's push answered {verdicts:?}"));
    }
    Ok(())
}

/// One case: whether every archive is the after-image its write showed.
fn case(name: &str, dir: &std::path::Path) -> Out<bool> {
    let kind = sequence::Kind::Text;
    let mut deployment = Deployment::new(kind.clone(), NAME, text(SEED));
    deployment.start()?;
    let mut device = Device::new(&kind, &text(SEED), 1, &dir.join("device"))?;
    deployment.name(1, device.writer.tie());
    landed(&mut device, &deployment)?;
    if name.starts_with("a copy's rows") {
        let mut copy = Device::new(&kind, &text(SEED), 1, &dir.join("copy"))?;
        pushed(&mut copy, &mut deployment, "xyT")?;
    }
    let first = written(&mut device, "xya")?;
    let second = written(&mut device, "xyab")?;
    if name == "a landing since" {
        deployment.outside(&mut |_| text("Zxy"))?;
    }
    if name.ends_with("across a reopen")
        && let Some(lost) = device.reopen(&kind, true)?
    {
        return Err(lost);
    }
    let (landing, _) = landed(&mut device, &deployment)?;
    let view = device.read()?;
    let held = kept(&mut device)?;
    let ts = u64::from(deployment.version) + 1;
    let archives = if name == "an earlier refusal" {
        let mut archives = refused(&mut device, &[first.0], ts)?;
        archives.extend(refused(&mut device, &[second.0], ts + 1)?);
        archives
    } else {
        refused(&mut device, &[first.0, second.0], ts)?
    };
    let left = kept(&mut device)?;
    let expected = [first, second];
    let exact = landing.is_empty()
        && archives.len() == expected.len()
        && expected.iter().all(|(counter, image)| {
            archives
                .iter()
                .any(|(archived, shown)| archived == counter && shown == image)
        });
    let listed = |pairs: &[(i64, Value)]| {
        pairs
            .iter()
            .map(|(counter, value)| format!("#{counter} {}", shown(value)))
            .collect::<Vec<_>>()
            .join(", ")
    };
    println!(
        "archived: {name}: showed {}, landed {}{} (kept {} landings, {} cells taken out, {} images; after {}, {}, {}), archived {}: {}",
        listed(&expected),
        shown(&view),
        if landing.is_empty() {
            String::new()
        } else {
            format!(" refusing [{}]", landing.join(", "))
        },
        held.0,
        held.1,
        held.2,
        left.0,
        left.1,
        left.2,
        listed(&archives),
        if exact {
            "exact"
        } else {
            "MISBUILT: an archive is not the after-image its write showed"
        }
    );
    Ok(exact)
}

/// `twin archived`: each case's archives against what each write showed.
pub(super) fn archived() -> bool {
    let dir = std::env::temp_dir()
        .join("device-harness")
        .join(format!("twin-archived-{}", std::process::id()));
    let mut exact = true;
    for name in [
        "a landing since",
        "an earlier refusal",
        "a copy's rows",
        "a copy's rows across a reopen",
    ] {
        std::fs::remove_dir_all(&dir).ok();
        exact &= case(name, &dir).unwrap_or_else(|error| {
            println!("archived: {name}: threw {error}");
            false
        });
    }
    std::fs::remove_dir_all(&dir).ok();
    exact
}
