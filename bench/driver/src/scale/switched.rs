//! A rejected write on a row a room's landing switched (docs/spec/sync/peers.yaml, Released;
//! docs/spec/sync/pages.yaml, Rejected): a held row with one pending own write, in a partition no
//! room's render stands on, whose answer a room holding a frame of it switches
//! (`rooms().landed(.., holds = true)`, as the core's `Rooms::landed` does for every row a settle
//! names while a room holds a frame of it). The deployment then rejects the pending write: the row
//! goes back to the deployment's copy, as the same rejection does with no switch. Review 4's
//! B4-1: the switch overwrote the row's landed copy with a record holding none, so the rejected
//! value stayed for good.

#![expect(clippy::use_debug, reason = "a row prints the titles it compares")]

use std::path::Path;

use storage::{RunEffects, RunFinish, RunPush, RunRoom, RunStart, RunWrite};
use value::{Object, Value};

use super::driver::{Deployment, watching};

/// The push `mutation_id` patching row `id`'s title to `title`, committed.
fn patch(
    store: &storage::EmbeddedStore,
    mutation_id: &str,
    id: &str,
    title: &str,
) -> Result<(), String> {
    let run = store.run();
    let failed = |error: storage::StorageError| error.to_string();
    run.start(RunStart {
        device: false,
        args: Some(Value::Object(Object::new())),
        call: None,
        push: Some(RunPush {
            mutation_id: mutation_id.to_owned(),
            function: "notes:move".to_owned(),
            id_paths: Vec::new(),
            schema_hash: "0".repeat(64),
            module_graph_hash: "0".repeat(64),
            handed: None,
            declared: Vec::new(),
        }),
    })
    .map_err(failed)?;
    let mut row = Object::new();
    row.insert("title", Value::String(title.to_owned()));
    run.write(
        &RunWrite::Patch {
            table: "notes".to_owned(),
            id: id.to_owned(),
            unset: Vec::new(),
            time: None,
            root: true,
        },
        RunRoom {
            read: usize::MAX,
            written: usize::MAX,
        },
        &Value::Object(row).encode(),
    )
    .map_err(failed)?;
    run.finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })
    .map_err(failed)?;
    Ok(())
}

/// Row `id`'s title as a query reads it, none where the store holds no row.
fn title(deployment: &Deployment, id: &str) -> Result<Option<String>, String> {
    let image = deployment
        .store
        .doc()
        .image("notes", id)
        .map_err(|error| error.to_string())?;
    Ok(match image {
        Some(Value::Object(row)) => match row.get("title") {
            Some(Value::String(title)) => Some(title.clone()),
            _ => Some(String::new()),
        },
        _ => None,
    })
}

/// The held row r0's title, then r0's title once its pending write is rejected, `switched` by a
/// room's landing between the write and its rejection or not.
fn rejected(dir: &Path, switched: bool) -> Result<(Option<String>, Option<String>), String> {
    let mut deployment = watching(dir, &format!("switched-{switched}"), 10, None)?;
    let updates = deployment
        .watching
        .iter()
        .map(|(query, id)| {
            (
                *query,
                format!(r#"{{"pageId":"{id}","removed":[],"changes":[],"files":[]}}"#),
            )
        })
        .collect::<Vec<_>>();
    let end = deployment
        .version
        .1
        .max(1_762_000_000_000_000_000 / 1024 * 1024)
        + 1;
    deployment.transition_to(deployment.version.0, &updates, end);
    deployment.drain()?;
    let before = title(&deployment, "r0")?;
    patch(&deployment.store, "p1", "r0", "rejected")?;
    if switched {
        deployment
            .store
            .rooms()
            .landed("notes", "r0", true)
            .map_err(|error| error.to_string())?;
    }
    deployment.input(remote::Input::Call {
        call: 3,
        command: remote::Command::Pull {
            local_progress: true,
        },
    });
    deployment.drain()?;
    if deployment.pushes.is_empty() {
        return Err("the write queued no push".to_owned());
    }
    deployment.commit(
        r#"{"outcome":"rejected","readyThrough":0,"rows":[],"error":{"code":"EMBEDDED_REJECTED","reason":"no"}}"#,
    );
    deployment.drain()?;
    Ok((before, title(&deployment, "r0")?))
}

/// Green where the switched row reverts as the unswitched one does.
///
/// # Errors
/// A store or driver failure.
pub fn run(dir: &Path) -> Result<bool, String> {
    let (held, control) = rejected(dir, false)?;
    let (_, switched) = rejected(dir, true)?;
    let green = control == switched && control == held;
    println!(
        "{} switched: held r0 title {held:?}; its pending write rejected with no switch: {control:?}; switched by a room's landing with no render standing: {switched:?}",
        if green { "green" } else { "RED" }
    );
    Ok(green)
}
