//! `blind`: a held row (`wrote`, `left` as it was) or a row the device inserted that no page lists
//! (`minted`), patched and answered by nothing (docs/spec/mutations/settlement.yaml, Written).

use std::path::Path;

use remote::{Command, Input};
use storage::{RunEffects, RunFinish, RunPush, RunRoom, RunStart, RunWrite};
use value::{Object, Value};

use super::driver::{queue, report, watching, Deployment};

const HOSTED: usize = 900_002;
const FIRST: u64 = 1_762_000_000_000_000_000 / 1024 * 1024;

fn answer(rows: &str, inserts: &str) -> String {
    format!(
        r#"{{"outcome":"none","readyThrough":0,"rows":[{rows}],"effects":{{"inserts":[{inserts}],"schedules":[],"uploads":[],"revisions":[]}}}}"#
    )
}

fn patch(deployment: &Deployment, mutation_id: &str, id: &str, title: &str) -> Result<(), String> {
    let run = deployment.store.run();
    (|| {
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
            }),
        })?;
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
        )?;
        run.finish(RunFinish::Returned {
            result: None,
            commit_ts: false,
            effects: RunEffects::default(),
            changes: false,
        })
    })()
    .map(|_| ())
    .map_err(|error| error.to_string())
}

fn send(deployment: &mut Deployment, what: &str) -> Result<(), String> {
    deployment.input(Input::Call {
        call: 3,
        command: Command::Pull {
            local_progress: true,
        },
    });
    deployment.drain()?;
    if deployment.pushes.is_empty() {
        return Err(format!("the driver sent no push of {what}"));
    }
    Ok(())
}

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

fn answered(deployment: &mut Deployment, changed: Option<&str>) {
    let updates = deployment
        .watching
        .iter()
        .map(|(query, id)| {
            let answer = match changed {
                Some(changed) if id == "pg0" => changed.to_owned(),
                _ => format!(r#"{{"pageId":"{id}","removed":[],"changes":[],"files":[]}}"#),
            };
            (*query, answer)
        })
        .collect::<Vec<_>>();
    let end = deployment.version.1.max(FIRST) + 1;
    deployment.transition_to(deployment.version.0, &updates, end);
}

fn held(dir: &Path, n: usize, wrote: bool) -> Result<(Option<String>, Option<String>), String> {
    let mut deployment = watching(dir, &format!("blind-{wrote}-{n}"), n, None)?;
    answered(&mut deployment, None);
    deployment.drain()?;
    if title(&deployment, "r0")?.as_deref() != Some("") {
        return Err("the held page's row is not held".to_owned());
    }
    patch(&deployment, "blind", "r0", "new")?;
    send(&mut deployment, "blind")?;
    deployment.commit(&answer("", ""));
    deployment.drain()?;
    let kept = title(&deployment, "r0")?;
    let changed = Deployment::page(Some("pg0"), 0, "h", "x")
        .replace(r#""body":"x""#, r#""body":"x","title":"new""#);
    answered(&mut deployment, wrote.then_some(changed.as_str()));
    deployment.drain()?;
    Ok((kept, title(&deployment, "r0")?))
}

fn minted(dir: &Path, n: usize) -> Result<(Option<String>, Option<String>), String> {
    let mut deployment = watching(dir, &format!("blind-minted-{n}"), n, None)?;
    answered(&mut deployment, None);
    deployment.drain()?;
    queue(&deployment.store, "pushed", None).map_err(|error| error.to_string())?;
    send(&mut deployment, "insert")?;
    let hosted = super::store::convex_id(HOSTED);
    deployment.commit(&answer(
        &format!(r#"{{"op":"put","table":"notes","rowId":"{hosted}","fields":{{"body":"x"}},"plainHash":"h"}}"#),
        &format!(r#"{{"ordinal":0,"table":"notes","id":"{hosted}"}}"#),
    ));
    deployment.drain()?;
    if title(&deployment, &hosted)?.as_deref() != Some("") {
        return Err("the inserted row is not held under its hosted id".to_owned());
    }
    patch(&deployment, "blind", &hosted, "new")?;
    answered(&mut deployment, None);
    deployment.drain()?;
    send(&mut deployment, "blind")?;
    deployment.commit(&answer("", ""));
    deployment.drain()?;
    let kept = title(&deployment, &hosted)?;
    answered(&mut deployment, None);
    deployment.drain()?;
    Ok((kept, title(&deployment, &hosted)?))
}

pub(super) fn run(dir: &Path) -> Result<bool, String> {
    let n = 100;
    let new = Some("new".to_owned());
    let mut holds = true;
    for (case, ran, ran_m, settled) in [
        (
            "wrote",
            held(dir, n, true)?,
            held(dir, 10 * n, true)?,
            new.clone(),
        ),
        (
            "left",
            held(dir, n, false)?,
            held(dir, 10 * n, false)?,
            Some(String::new()),
        ),
        ("minted", minted(dir, n)?, minted(dir, 10 * n)?, None),
    ] {
        let kept = |(kept, _): &(Option<String>, Option<String>)| i64::from(*kept == new);
        let ended = |(_, ended): &(Option<String>, Option<String>)| i64::from(*ended == settled);
        holds &= report(
            &format!("blind: {case}: an unanswered write keeps the device's row until released"),
            "rows kept",
            n,
            kept(&ran),
            kept(&ran_m),
            "= 1",
            kept(&ran) == 1 && kept(&ran_m) == 1,
        );
        holds &= report(
            &format!("blind: {case}: released, the row is the deployment's last answer"),
            "rows settled",
            n,
            ended(&ran),
            ended(&ran_m),
            "= 1",
            ended(&ran) == 1 && ended(&ran_m) == 1,
        );
    }
    Ok(holds)
}
