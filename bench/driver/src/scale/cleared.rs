//! `cleared`: a member's record framed and answered, its partition cleared with nothing queued,
//! and its next record framed (docs/spec/sync/auth/partitions.yaml, Clear;
//! docs/spec/sync/peers.yaml, Stamp): the directory keeps the member's author index, so the
//! frames its new writer numbers go under a draw no frame before the clear went under, or a
//! member holding one meets two frames at one turn.

use std::path::Path;

use remote::{Command, Input};
use storage::{RunEffects, RunFinish, RunPush, RunRoom, RunStart, RunWrite, Turn};
use value::{Object, Value};

use super::driver::{queue, watching};

const ME: u32 = 1;

fn answer() -> String {
    r#"{"outcome":"none","readyThrough":0,"rows":[[]],"effects":{"inserts":[[]],"schedules":[],"uploads":[],"revisions":[]}}"#.to_owned()
}

fn patched(store: &storage::EmbeddedStore) -> Result<(), storage::StorageError> {
    let run = store.run();
    run.start(RunStart {
        device: false,
        args: Some(Value::Object(Object::new())),
        call: None,
        push: Some(RunPush {
            mutation_id: "first".to_owned(),
            function: "notes:move".to_owned(),
            id_paths: Vec::new(),
            schema_hash: "0".repeat(64),
            module_graph_hash: "0".repeat(64),
            handed: None,
            declared: Vec::new(),
        }),
    })?;
    let mut row = Object::new();
    row.insert("title", Value::String("one".to_owned()));
    run.write(
        &RunWrite::Patch {
            table: "notes".to_owned(),
            id: "r0".to_owned(),
            unset: Vec::new(),
            time: None,
            root: true,
        },
        RunRoom {
            read: usize::MAX,
            written: usize::MAX,
        },
        &Value::Object(row).encode(),
    )?;
    run.finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    Ok(())
}

fn spelled(turns: &[Turn]) -> String {
    turns
        .iter()
        .map(|turn| format!("({}, {})", turn.draw, turn.counter))
        .collect::<Vec<_>>()
        .join(" ")
}

fn turns(store: &storage::EmbeddedStore) -> Result<Vec<Turn>, String> {
    Ok(store
        .session()
        .frames(ME, Turn::default())
        .map_err(|error| error.to_string())?
        .into_iter()
        .map(|(frame, _)| frame.turn())
        .collect())
}

pub fn run(dir: &Path) -> Result<bool, String> {
    let mut deployment = watching(dir, "cleared", 1, None)?;
    deployment.drain()?;
    let store = std::sync::Arc::clone(&deployment.store);
    let err = |error: storage::StorageError| error.to_string();
    store.session().open(ME).map_err(err)?;
    patched(&store).map_err(err)?;
    let before = turns(&store)?;
    deployment.input(Input::Call {
        call: 3,
        command: Command::Pull {
            local_progress: true,
        },
    });
    deployment.drain()?;
    if deployment.pushes.is_empty() {
        return Err("the driver sent no push of the framed record".to_owned());
    }
    deployment.commit(&answer());
    deployment.drain()?;
    let queued = store
        .remote()
        .envelope()
        .after(None)
        .map_err(err)?
        .is_some();
    store.identity().clear(&[]).map_err(err)?;
    store.session().open(ME).map_err(err)?;
    queue(&store, "second", None).map_err(err)?;
    let after = turns(&store)?;
    let again = after.iter().filter(|turn| before.contains(turn)).count();
    println!(
        "cleared: {} frame(s) before the clear at {}, queue empty at the clear {}, {} after at {}, {again} at a turn framed before (0 is the law)",
        before.len(),
        spelled(&before),
        !queued,
        after.len(),
        spelled(&after)
    );
    Ok(!queued && before.len() == 1 && after.len() == 1 && again == 0)
}
