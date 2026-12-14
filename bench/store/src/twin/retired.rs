//! `bench-store twin retired`: a chunk answer waits on a record of a retired writer only while a
//! status of that writer shows its push admitted (docs/spec/sync/reclaim.yaml, Wait, Owners),
//! hand built where the drawn histories cannot reach it: their records' pushes are their counters
//! past one skew, so a status never admits through a push below a record's own counter. The
//! device ran eight mutations before its first record of the field, so held counter 1 is
//! mutation 9; its writer retires, a status of the retired writer admits through 5, and the
//! field's chunk answer arrives. Mutation 9 is not admitted, so the answer must land; at an
//! admission of 9 it must wait.

use remote::held::{Admission, Held, Transition};
use sequence::Writer;
use storage::held::Mutation;
use value::Value;

use super::deployment::{Deployment, held};
use super::{Device, NAME, Out};

const PUSH: u64 = 9;

/// Whether the field's chunk answer waits once a status of the retired writer admits through
/// `ready`.
fn waits(ready: u64, dir: &std::path::Path) -> Out<bool> {
    let kind = sequence::Kind::Text;
    let seed = Value::String("xy".to_owned());
    let mut deployment = Deployment::new(kind.clone(), seed.clone());
    deployment.start()?;
    let mut device = Device::new(&kind, &seed, 1, dir)?;
    let retired = device.writer;
    deployment.name(1, retired.tie());
    let field = device.field()?;
    let version = field.sequence();
    let mutation = Mutation {
        push: Some(PUSH),
        ..Mutation::default()
    };
    let counter = field
        .write(
            &Value::String("xya".to_owned()),
            version,
            (0, mutation),
            &mut || Ok(true),
        )
        .map_err(held)?
        .ok_or("the write changed nothing")?;
    if counter != 1 {
        return Err(format!(
            "the field's first record took counter {counter}, not 1"
        ));
    }
    let fresh = Writer::replica("twin device fresh");
    device.field()?.write_as(fresh).map_err(held)?;
    device.persist()?;
    if device.field()?.writer_of(counter) != Some(retired) {
        return Err("the record does not stand under the retired writer".to_owned());
    }
    device.writer = fresh;
    device.held = Held::new(fresh);
    device.held.hold(NAME);
    device.held.heard = Some((retired, PUSH));
    let status = Transition {
        ts: 1,
        status: vec![(
            retired,
            NAME.to_owned(),
            None,
            Admission {
                ready: Some(ready),
                index: Some(1),
                next: None,
                sealed: false,
            },
        )],
        ..Transition::default()
    };
    device
        .held
        .land(&mut device.fields, status)
        .map_err(|error| format!("its status: {error}"))?;
    let chunks = Transition {
        ts: 2,
        pages: vec![(NAME.to_owned(), deployment.page())],
        chunks: vec![(NAME.to_owned(), deployment.chunks(retired, 1, None)?)],
        ..Transition::default()
    };
    device
        .held
        .land(&mut device.fields, chunks)
        .map_err(|error| format!("its chunk answer: {error}"))?;
    Ok(device.held.deferring().iter().any(|name| name == NAME))
}

pub(super) fn retired() -> bool {
    let root = std::env::temp_dir()
        .join("device-harness")
        .join(format!("twin-retired-{}", std::process::id()));
    let mut exact = true;
    for (ready, wanted) in [(5, false), (PUSH, true)] {
        let dir = root.join(format!("admitted{ready}"));
        std::fs::remove_dir_all(&dir).ok();
        match waits(ready, &dir) {
            Ok(waited) => {
                let held = waited == wanted;
                exact &= held;
                println!(
                    "retired: {}: held counter 1 is mutation {PUSH}, admitted through {ready}: the chunk answer {} (expected {})",
                    if held { "ok" } else { "RED" },
                    if waited { "waits" } else { "lands" },
                    if wanted { "waits" } else { "lands" },
                );
            }
            Err(error) => {
                exact = false;
                println!("retired: admitted through {ready}: threw {error}");
            }
        }
    }
    std::fs::remove_dir_all(&root).ok();
    exact
}
